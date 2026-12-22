use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension, Row};
use thiserror::Error;

use crate::models::{Chunk, ChunkDraft, Document};

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

/// Schema notes:
/// - `AUTOINCREMENT` guarantees IDs are never reused after a document is replaced, so an old
///   `/documents/{id}` link returns 404 instead of silently pointing at a different document.
/// - `source_path UNIQUE` lets re-ingesting the same file replace the earlier version.
/// - `ON DELETE CASCADE` removes a document's chunks automatically when the document is deleted.
/// - `UNIQUE (document_id, chunk_index)` also acts as the index for "chunks of document X".
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS documents (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    file_name   TEXT    NOT NULL,
    source_path TEXT    NOT NULL UNIQUE,
    content     TEXT    NOT NULL,
    char_count  INTEGER NOT NULL,
    byte_size   INTEGER NOT NULL,
    ingested_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS chunks (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    document_id  INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    chunk_index  INTEGER NOT NULL,
    text         TEXT    NOT NULL,
    start_offset INTEGER NOT NULL,
    end_offset   INTEGER NOT NULL,
    UNIQUE (document_id, chunk_index)
);
";

/// Embedded SQLite repository for documents and chunks.
///
/// SQLite is the single source of truth: the in-memory BM25 index is only a cache that is
/// rebuilt from `load_all_chunks()` on startup, so the index survives restarts.
#[derive(Debug)]
pub struct Storage {
    conn: Connection,
}

impl Storage {
    /// Open (or create) the database file at `path` and ensure the schema exists.
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        Self::init(Connection::open(path)?)
    }

    /// Open a throwaway in-memory database (used by tests).
    pub fn open_in_memory() -> Result<Self, StorageError> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self, StorageError> {
        // SQLite ships with foreign keys OFF; turning them on makes ON DELETE CASCADE work.
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    /// Store a document and its chunks in one transaction, replacing any earlier version
    /// ingested from the same `source_path`.
    ///
    /// Example trace: ingesting "docs/cuti.txt" a second time
    ///   1. DELETE the old documents row -> CASCADE deletes its old chunks
    ///   2. INSERT the new documents row -> new id (never reuses the old one)
    ///   3. INSERT one chunks row per draft
    ///   4. COMMIT -> all of it becomes visible at once; any error rolls everything back
    pub fn replace_document(
        &mut self,
        file_name: &str,
        source_path: &str,
        content: &str,
        drafts: &[ChunkDraft],
    ) -> Result<Document, StorageError> {
        let char_count = content.chars().count();
        let byte_size = content.len();
        let ingested_at = unix_now();

        // If any statement fails, `tx` is dropped without commit and SQLite rolls back.
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM documents WHERE source_path = ?1",
            params![source_path],
        )?;
        tx.execute(
            "INSERT INTO documents (file_name, source_path, content, char_count, byte_size, ingested_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![file_name, source_path, content, char_count, byte_size, ingested_at],
        )?;
        let document_id = tx.last_insert_rowid();

        {
            let mut insert_chunk = tx.prepare(
                "INSERT INTO chunks (document_id, chunk_index, text, start_offset, end_offset)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for draft in drafts {
                insert_chunk.execute(params![
                    document_id,
                    draft.chunk_index,
                    draft.text,
                    draft.start_offset,
                    draft.end_offset
                ])?;
            }
        }
        tx.commit()?;

        Ok(Document {
            id: document_id,
            file_name: file_name.to_string(),
            source_path: source_path.to_string(),
            content: content.to_string(),
            char_count,
            byte_size,
            ingested_at,
        })
    }

    /// Fetch one document with its full text, or `None` if the id is unknown.
    pub fn get_document(&self, id: i64) -> Result<Option<Document>, StorageError> {
        let document = self
            .conn
            .query_row(
                "SELECT id, file_name, source_path, content, char_count, byte_size, ingested_at
                 FROM documents WHERE id = ?1",
                params![id],
                row_to_document,
            )
            .optional()?;
        Ok(document)
    }

    /// Load every chunk (joined with its document's file name) to rebuild the BM25 index.
    pub fn load_all_chunks(&self) -> Result<Vec<Chunk>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.document_id, d.file_name, c.chunk_index, c.text, c.start_offset, c.end_offset
             FROM chunks c
             JOIN documents d ON d.id = c.document_id
             ORDER BY c.id",
        )?;
        let chunks = stmt
            .query_map([], row_to_chunk)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(chunks)
    }

    pub fn count_documents(&self) -> Result<usize, StorageError> {
        let count = self
            .conn
            .query_row("SELECT COUNT(*) FROM documents", [], |row| row.get(0))?;
        Ok(count)
    }

    pub fn count_chunks(&self) -> Result<usize, StorageError> {
        let count = self
            .conn
            .query_row("SELECT COUNT(*) FROM chunks", [], |row| row.get(0))?;
        Ok(count)
    }
}

fn row_to_document(row: &Row) -> rusqlite::Result<Document> {
    Ok(Document {
        id: row.get(0)?,
        file_name: row.get(1)?,
        source_path: row.get(2)?,
        content: row.get(3)?,
        char_count: row.get(4)?,
        byte_size: row.get(5)?,
        ingested_at: row.get(6)?,
    })
}

fn row_to_chunk(row: &Row) -> rusqlite::Result<Chunk> {
    Ok(Chunk {
        id: row.get(0)?,
        document_id: row.get(1)?,
        file_name: row.get(2)?,
        chunk_index: row.get(3)?,
        text: row.get(4)?,
        start_offset: row.get(5)?,
        end_offset: row.get(6)?,
    })
}

/// Seconds since the Unix epoch (0 if the system clock is before 1970).
fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::chunker::chunk_text;
    use std::path::PathBuf;

    /// A unique database file per test so parallel tests never share a file.
    fn temp_db_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "docsearch-{}-{}-{}.db",
            label,
            std::process::id(),
            nanos
        ))
    }

    const CUTI_TEXT: &str = "Karyawan berhak atas cuti tahunan selama 12 hari kerja. \
        Cuti sakit wajib disertai surat dokter.";

    #[test]
    fn documents_and_chunks_survive_reopening_the_database() {
        let path = temp_db_path("reopen");
        let drafts = chunk_text(CUTI_TEXT, 60, 10);

        let saved = {
            let mut storage = Storage::open(&path).unwrap();
            storage
                .replace_document("cuti.txt", "docs/cuti.txt", CUTI_TEXT, &drafts)
                .unwrap()
            // `storage` is dropped here, closing the connection like a server shutdown.
        };

        let reopened = Storage::open(&path).unwrap();
        let loaded_doc = reopened.get_document(saved.id).unwrap();
        let loaded_chunks = reopened.load_all_chunks().unwrap();
        println!(
            "\n[storage reopen] doc {:?}, {} chunks: {:?}",
            loaded_doc.as_ref().map(|d| &d.file_name),
            loaded_chunks.len(),
            loaded_chunks.iter().map(|c| &c.text).collect::<Vec<_>>()
        );

        assert_eq!(loaded_doc, Some(saved.clone()));
        assert_eq!(loaded_chunks.len(), drafts.len());
        for (chunk, draft) in loaded_chunks.iter().zip(&drafts) {
            assert_eq!(chunk.document_id, saved.id);
            assert_eq!(chunk.file_name, "cuti.txt");
            assert_eq!(chunk.chunk_index, draft.chunk_index);
            assert_eq!(chunk.text, draft.text);
            assert_eq!(chunk.start_offset, draft.start_offset);
            assert_eq!(chunk.end_offset, draft.end_offset);
        }

        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn reingesting_same_path_replaces_document_and_its_old_chunks() {
        let mut storage = Storage::open_in_memory().unwrap();
        let first = storage
            .replace_document("a.txt", "docs/a.txt", CUTI_TEXT, &chunk_text(CUTI_TEXT, 40, 5))
            .unwrap();
        let chunks_before = storage.count_chunks().unwrap();

        let new_text = "Versi baru dokumen.";
        let second = storage
            .replace_document("a.txt", "docs/a.txt", new_text, &chunk_text(new_text, 40, 5))
            .unwrap();
        println!(
            "\n[storage replace] first id {} ({} chunks) -> second id {} ({} chunks)",
            first.id,
            chunks_before,
            second.id,
            storage.count_chunks().unwrap()
        );

        assert!(chunks_before > 1);
        assert_eq!(storage.count_documents().unwrap(), 1);
        assert_eq!(storage.count_chunks().unwrap(), 1, "old chunks must be cascaded away");
        assert_ne!(first.id, second.id, "AUTOINCREMENT must not reuse the old id");
        assert_eq!(storage.get_document(first.id).unwrap(), None);
        assert_eq!(storage.get_document(second.id).unwrap().unwrap().content, new_text);
    }

    #[test]
    fn unknown_document_id_returns_none() {
        let storage = Storage::open_in_memory().unwrap();
        assert_eq!(storage.get_document(999).unwrap(), None);
        assert_eq!(storage.count_documents().unwrap(), 0);
        assert!(storage.load_all_chunks().unwrap().is_empty());
    }
}
