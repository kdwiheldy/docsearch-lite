use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::core::chunker::chunk_text;
use crate::core::index::Bm25Index;
use crate::error::ApiError;
use crate::models::ChunkDraft;
use crate::state::AppState;

const SUPPORTED_EXTENSIONS: [&str; 2] = ["txt", "md"];

/// Result of one `POST /ingest` call.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct IngestReport {
    pub documents_indexed: usize,
    pub chunks_indexed: usize,
    pub skipped: Vec<SkippedFile>,
}

/// A file inside the requested folder that was not ingested, and why.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkippedFile {
    pub file: String,
    pub reason: String,
}

/// Why a single file could not be ingested.
#[derive(Debug, PartialEq, Eq)]
enum FileProblem {
    TooLarge { limit: usize },
    Unreadable(String),
    NotUtf8,
    Empty,
}

impl FileProblem {
    fn reason(&self) -> String {
        match self {
            FileProblem::TooLarge { limit } => {
                format!("file is larger than the {}-byte limit", limit)
            }
            FileProblem::Unreadable(err) => format!("file could not be read: {}", err),
            FileProblem::NotUtf8 => "file is not valid UTF-8 text".to_string(),
            FileProblem::Empty => "file is empty".to_string(),
        }
    }

    /// The error returned when the caller asked for this one file directly.
    fn into_api_error(self) -> ApiError {
        match self {
            FileProblem::TooLarge { .. } => ApiError::PayloadTooLarge(self.reason()),
            _ => ApiError::Unprocessable(self.reason()),
        }
    }
}

/// A file that was read and chunked, ready to be saved.
struct PreparedDocument {
    file_name: String,
    source_path: String,
    content: String,
    drafts: Vec<ChunkDraft>,
}

/// Ingest a `.txt`/`.md` file, or every such file directly inside a folder, from `INGEST_ROOT`.
///
/// - A **single file** request fails as a whole with a clear status (413 too large, 422 unusable).
/// - A **folder** request ingests the good files and reports the bad ones in `skipped`,
///   so one broken file does not block the rest.
///
/// Example trace: `{"path": "."}` with `leave.txt`, `huge.txt` (2 MiB) and `photo.png` in the root
///   1. resolve "." -> the canonical ingest root (inside root, OK)
///   2. list files  -> [huge.txt, leave.txt] (photo.png has an unsupported extension)
///   3. huge.txt    -> skipped: "file is larger than the 1048576-byte limit"
///   4. leave.txt   -> read, chunk_text() -> 3 drafts
///   5. save to SQLite, rebuild the BM25 index -> {documents_indexed: 1, chunks_indexed: 3, skipped: [huge.txt]}
pub fn ingest_path(state: &AppState, requested: &str) -> Result<IngestReport, ApiError> {
    let requested = requested.trim();
    if requested.is_empty() {
        return Err(ApiError::BadRequest("`path` must not be empty".to_string()));
    }

    let config = &state.config;
    let root = config.ingest_root.canonicalize().map_err(|err| {
        ApiError::Internal(format!(
            "ingest root {} is not accessible: {}",
            config.ingest_root.display(),
            err
        ))
    })?;
    let target = resolve_inside_root(&root, requested)?;

    let mut prepared = Vec::new();
    let mut skipped = Vec::new();

    if target.is_file() {
        if !is_supported(&target) {
            return Err(ApiError::Unprocessable(
                "only .txt and .md files can be ingested".to_string(),
            ));
        }
        let content = read_text_file(&target, config.max_file_size_bytes)
            .map_err(FileProblem::into_api_error)?;
        prepared.push(prepare(&root, &target, content, state));
    } else if target.is_dir() {
        let files = list_supported_files(&root, &target, &mut skipped)?;
        if files.is_empty() && skipped.is_empty() {
            return Err(ApiError::Unprocessable(format!(
                "no .txt or .md files found in '{}'",
                requested
            )));
        }
        for path in files {
            match read_text_file(&path, config.max_file_size_bytes) {
                Ok(content) => prepared.push(prepare(&root, &path, content, state)),
                Err(problem) => skipped.push(SkippedFile {
                    file: relative_path(&root, &path),
                    reason: problem.reason(),
                }),
            }
        }
    } else {
        return Err(ApiError::Unprocessable(format!(
            "'{}' is neither a file nor a folder",
            requested
        )));
    }

    let report = IngestReport {
        documents_indexed: prepared.len(),
        chunks_indexed: prepared.iter().map(|doc| doc.drafts.len()).sum(),
        skipped,
    };
    save_and_reindex(state, prepared)?;
    Ok(report)
}

/// Resolve `requested` relative to the ingest root and refuse anything outside it.
/// `canonicalize` resolves `..` and symlinks first, so "../../etc" cannot slip past the check.
fn resolve_inside_root(root: &Path, requested: &str) -> Result<PathBuf, ApiError> {
    let target = root.join(requested).canonicalize().map_err(|_| {
        ApiError::NotFound(format!(
            "path '{}' was not found under the ingest root",
            requested
        ))
    })?;
    if !target.starts_with(root) {
        return Err(ApiError::Forbidden(
            "path must be inside the ingest root".to_string(),
        ));
    }
    Ok(target)
}

/// Supported files directly inside `dir` (not recursive), sorted so ingest order and IDs are stable.
fn list_supported_files(
    root: &Path,
    dir: &Path,
    skipped: &mut Vec<SkippedFile>,
) -> Result<Vec<PathBuf>, ApiError> {
    let entries = fs::read_dir(dir)
        .map_err(|err| ApiError::Unprocessable(format!("folder could not be read: {}", err)))?;

    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || !is_supported(&path) {
            continue;
        }
        // A symlink inside the folder could still point outside the ingest root.
        match path.canonicalize() {
            Ok(real) if real.starts_with(root) => files.push(real),
            _ => skipped.push(SkippedFile {
                file: relative_path(root, &path),
                reason: "file points outside the ingest root".to_string(),
            }),
        }
    }
    files.sort();
    Ok(files)
}

fn is_supported(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| SUPPORTED_EXTENSIONS.contains(&ext.to_lowercase().as_str()))
        .unwrap_or(false)
}

/// Read a file as UTF-8 text, never loading more than `limit + 1` bytes into memory.
fn read_text_file(path: &Path, limit: usize) -> Result<String, FileProblem> {
    let file = File::open(path).map_err(|err| FileProblem::Unreadable(err.to_string()))?;
    let mut bytes = Vec::new();
    // Reading one byte past the limit is enough to know the file is too large.
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| FileProblem::Unreadable(err.to_string()))?;
    if bytes.len() > limit {
        return Err(FileProblem::TooLarge { limit });
    }
    let text = String::from_utf8(bytes).map_err(|_| FileProblem::NotUtf8)?;
    if text.trim().is_empty() {
        return Err(FileProblem::Empty);
    }
    Ok(text)
}

fn prepare(root: &Path, path: &Path, content: String, state: &AppState) -> PreparedDocument {
    let drafts = chunk_text(
        &content,
        state.config.chunk_size,
        state.config.chunk_overlap,
    );
    PreparedDocument {
        file_name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        source_path: relative_path(root, path),
        content,
        drafts,
    }
}

/// Paths are stored relative to the ingest root so responses never reveal server directories.
fn relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

/// Save documents to SQLite, then rebuild the in-memory index from SQLite (the source of truth).
/// A full rebuild is simple and always correct, including when re-ingesting replaced old chunks.
fn save_and_reindex(state: &AppState, documents: Vec<PreparedDocument>) -> Result<(), ApiError> {
    if documents.is_empty() {
        return Ok(());
    }

    // Lock order is always storage, then index (same as AppState::counts), so no deadlocks.
    let mut storage = state.storage.lock()?;
    for doc in &documents {
        storage.replace_document(&doc.file_name, &doc.source_path, &doc.content, &doc.drafts)?;
    }

    // Build the new index first: searches keep using the old one until the instant swap below.
    let mut fresh = Bm25Index::new();
    fresh.add_chunks(storage.load_all_chunks()?);
    *state.index.write()? = fresh;
    Ok(())
}
