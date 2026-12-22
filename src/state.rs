use std::sync::{Mutex, RwLock};

use thiserror::Error;

use crate::config::Config;
use crate::core::index::Bm25Index;
use crate::storage::{Storage, StorageError};

#[derive(Debug, Error)]
pub enum StateError {
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("a shared lock was poisoned by a panicking thread")]
    LockPoisoned,
}

/// Shared application state injected into Actix handlers (wrapped in `web::Data`, i.e. an `Arc`).
///
/// - `storage` uses a `Mutex` because a rusqlite `Connection` is `Send` but not `Sync`:
///   only one thread may use it at a time.
/// - `index` uses an `RwLock` because searches (many readers) vastly outnumber ingests (rare writer).
/// - Lock order is always `storage` before `index`, so two handlers can never deadlock.
#[derive(Debug)]
pub struct AppState {
    pub config: Config,
    pub storage: Mutex<Storage>,
    pub index: RwLock<Bm25Index>,
}

impl AppState {
    /// Build the state and rebuild the in-memory BM25 index from everything stored in SQLite.
    pub fn load(config: Config, storage: Storage) -> Result<Self, StateError> {
        let mut index = Bm25Index::new();
        index.add_chunks(storage.load_all_chunks()?);
        Ok(Self {
            config,
            storage: Mutex::new(storage),
            index: RwLock::new(index),
        })
    }

    /// Current `(documents, chunks)` counts: documents from SQLite, chunks from the live index.
    pub fn counts(&self) -> Result<(usize, usize), StateError> {
        let documents = self
            .storage
            .lock()
            .map_err(|_| StateError::LockPoisoned)?
            .count_documents()?;
        let chunks = self
            .index
            .read()
            .map_err(|_| StateError::LockPoisoned)?
            .len();
        Ok((documents, chunks))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::chunker::chunk_text;

    #[test]
    fn index_is_rebuilt_from_storage_so_search_survives_restart() {
        let mut storage = Storage::open_in_memory().unwrap();
        let text = "Cuti tahunan karyawan adalah 12 hari kerja.";
        storage
            .replace_document("cuti.txt", "docs/cuti.txt", text, &chunk_text(text, 500, 100))
            .unwrap();

        // Simulates a restart: a fresh AppState built only from what SQLite holds.
        let state = AppState::load(Config::default(), storage).unwrap();
        let hits = state.index.read().unwrap().search("cuti tahunan", 5);
        println!("\n[state reload] counts {:?}, hits {:?}", state.counts().unwrap(), hits);

        assert_eq!(state.counts().unwrap(), (1, 1));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].file_name, "cuti.txt");
        assert_eq!(hits[0].snippet, text);
    }
}
