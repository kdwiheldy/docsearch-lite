/// Shared application state injected into Actix handlers and shared across layers.
/// Slice 1 starts with index counts; later slices will hold Config, SQLite storage, and the BM25 index.
#[derive(Debug, Default)]
pub struct AppState {
    pub documents_count: usize,
    pub chunks_count: usize,
}
