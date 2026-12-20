use serde::{Deserialize, Serialize};

/// A stored source document with metadata and full text.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Document {
    pub id: i64,
    pub file_name: String,
    pub source_path: String,
    pub content: String,
    pub char_count: usize,
    pub byte_size: usize,
    pub ingested_at: i64,
}

/// An unsaved chunk produced by the pure chunker before persistence assigns IDs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChunkDraft {
    pub chunk_index: usize,
    pub text: String,
    pub start_offset: usize,
    pub end_offset: usize,
}

/// A persisted and indexed chunk belonging to a document.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Chunk {
    pub id: i64,
    pub document_id: i64,
    pub file_name: String,
    pub chunk_index: usize,
    pub text: String,
    pub start_offset: usize,
    pub end_offset: usize,
}

/// A ranked search hit returned by the BM25 index.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchHit {
    pub chunk_id: i64,
    pub document_id: i64,
    pub file_name: String,
    pub snippet: String,
    pub score: f64,
    pub start_offset: usize,
    pub end_offset: usize,
}
