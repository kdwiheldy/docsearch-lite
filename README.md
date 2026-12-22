# DocSearch Lite

DocSearch Lite is a fully offline HTTP document ingestion and search service built in Rust (`actix-web`). It ingests bilingual (English and Bahasa Indonesia) text documents, splits them into overlapping boundary-aware chunks with exact Unicode character offsets, ranks results with Okapi BM25, and persists documents and chunks in SQLite (`rusqlite`) so the index survives restarts.

## Quick Start

### Prerequisites

- Rust & Cargo (tested with `rustc 1.90.0` / `cargo 1.90.0`)
- *(Optional: Docker, if added in Slice 6)*

### Configuration

Configuration is read from environment variables (with optional `.env` loading via `dotenvy` and safe defaults in `src/config.rs`). Copy `.env.example` to `.env` to override defaults—no secrets are committed to this repository.

| Variable | Default | Description |
| --- | --- | --- |
| `HOST` | `127.0.0.1` | Bind host address |
| `PORT` | `8080` | HTTP server port |
| `DATABASE_PATH` | `./docsearch.db` | Local SQLite database file path |
| `MAX_FILE_SIZE_BYTES` | `1048576` | Maximum allowed file size per document (1 MiB) |
| `CHUNK_SIZE` | `500` | Target chunk length in Unicode characters |
| `CHUNK_OVERLAP` | `100` | Overlap between consecutive chunks in Unicode characters (20% of default chunk size) |
| `DEFAULT_TOP_K` | `5` | Default number of search results returned when `k` is omitted |
| `MAX_TOP_K` | `50` | Upper bound on `k` to protect response sizes |
| `RUST_LOG` | `info` | Log verbosity (`error`, `warn`, `info`, `debug`, `trace`) |

### Run the Service

```bash
cargo run
```

*(Note: Once Slice 6 is complete, confirm whether the final documented command is `cargo run`, `make run`, or `docker compose up`.)*

### Run the Tests

```bash
cargo test
```

## API Reference

### `GET /health`

Returns service health and current index counts (`200 OK`):

```json
{
  "status": "ok",
  "documents": 0,
  "chunks": 0
}
```

### `POST /ingest`

<!-- TODO (Slice 5): Document request format, example response with ingested document & chunk counts, and validation rules. -->

### `GET /search?q=...&k=5`

<!-- TODO (Slice 5): Document query params, example ranked hits with document_id, file_name, snippet, score, start_offset, end_offset. -->

### `GET /documents/{id}`

<!-- TODO (Slice 5): Document full document response and 404 handling for unknown IDs. -->

### Error Handling

<!-- TODO (Slice 5): Document consistent JSON error schema and status codes (400, 404, 413, 422, 500). -->

## Architecture & Design Decisions

### Project Structure (Modular & Independently Testable)

The crate exposes a library (`src/lib.rs`) alongside a thin binary entrypoint (`src/main.rs`) so every layer can be unit-tested in isolation without spinning up the HTTP server:

- `src/models.rs` — Shared domain types (`Document`, `ChunkDraft`, `Chunk`, `SearchHit`). Separating `ChunkDraft` (pre-persistence) from `Chunk` (post-persistence) ensures the chunker stays pure while the index and API only handle chunks with real database IDs.
- `src/config.rs` — Environment-variable parsing with injectable lookup (`Config::from_lookup`) so config unit tests run in parallel without mutating process-global env vars.
- `src/core/` — Pure, zero-IO domain logic:
  - `src/core/tokenizer.rs` — Bilingual EN/ID tokenization.
  - `src/core/chunker.rs` — Boundary-aware chunking with Unicode character offsets.
  - `src/core/index.rs` — *(Planned in Slice 3)* In-memory Okapi BM25 ranking engine.
- `src/storage.rs` — Embedded SQLite repository (`rusqlite` with `bundled`): schema creation, transactional document + chunk writes, and chunk loading for index rebuilds.
- `src/state.rs` — Shared application state passed to Actix handlers (kept outside `src/api.rs` so HTTP transport stays thin): `Mutex<Storage>` (a SQLite connection is not `Sync`) and `RwLock<Bm25Index>` (many concurrent searches, rare ingests).
- `src/api.rs` — Thin `actix-web` HTTP handlers and route wiring (`configure_routes`).

### Ranking (Okapi BM25)

#### How BM25 Works

<!-- TODO (Slice 3): Add final implementation notes after building src/core/index.rs (k1, b, Lucene-style smoothed IDF ln(1 + (N - df + 0.5)/(df + 0.5)), inverted index structure). -->

#### BM25 vs TF-IDF

- **Term-frequency saturation (`k1`):** Raw TF-IDF scales linearly with term count, so repeating a keyword 20 times heavily dominates a chunk mentioning it twice. BM25 applies diminishing returns so early matches matter most and repetitive text cannot game ranking.
- **Chunk-length normalization (`b`):** Longer chunks naturally have more chances to contain query words. BM25 normalizes by chunk length relative to average chunk length (`avgdl`), favoring concise, relevant passages—important when trailing chunks of documents are shorter than full windows.
- **Small-corpus safety (Lucene-style smoothed IDF):** Classic unsmoothed BM25 IDF can become negative if a term appears in more than half of all chunks (common in small demo corpora). Adding `1 + ...` inside the `ln(...)` keeps scores non-negative while still penalizing common terms.
- **Transparency & testability:** Building BM25 directly in Rust (~60–80 lines) instead of delegating to SQLite FTS5 gives full control over bilingual tokenization and makes ranking independently unit-testable.

### Bilingual Text Processing (English & Bahasa Indonesia)

- **Case & punctuation normalization:** Text is split on non-alphanumeric Unicode characters (`!c.is_alphanumeric()`) and lowercased via `.to_lowercase()`.
- **Indonesian reduplication & English compounds:** Splitting on hyphens turns Indonesian reduplicated words (`undang-undang`, `masing-masing`) into `["undang", "undang"]` and English compounds (`on-premise`) into `["on", "premise"]`, so queries for either the full form or base word match cleanly.
- **Deliberate stopword choice (keep all tokens):** Stopwords are intentionally **not** stripped. BM25's IDF already down-weights high-frequency glue words (`the`, `of`, `yang`, `dan`, `di`) automatically, while keeping tokens prevents cross-language false removals (e.g., short words meaningful in one language) and preserves negation queries like `"tidak ada"`.
- **Stemming trade-off:** Stemming (such as Indonesian affixes `me-`/`di-`/`-kan` or English Porter stemming) is intentionally omitted to stay predictable, lightweight, and free of cross-language over-stemming within the time-box.

### Chunking Strategy

- **Window & overlap (`500` chars / `100` chars overlap, ~20%):**
  - `500` Unicode characters (~60–100 words / 3–5 sentences) captures a coherent paragraph for snippets while keeping BM25 scoring sharp.
  - `100` chars (20%) overlap preserves context across boundaries without bloating the index or flooding top-`k` with near-duplicate snippets. Both defaults are configurable via env vars and verified by unit tests in `src/core/chunker.rs`.
- **Boundary-aware snapping with strict progress:**
  - Rather than cutting words mid-token, `find_best_break` prefers breaking at newlines, then sentence terminators (`.`, `!`, `?` followed by whitespace), then clause boundaries (`;`, `:`, `,` followed by whitespace so numbers like `1,420` and times like `5:30` are never split), then whitespace, only hard-cutting if a single unbroken token exceeds `chunk_size`.
  - Tracking `prev_end` ensures every chunk strictly advances past the previous chunk's end (`chunk.end_offset > prev_end`), preventing duplicate subset chunks on long prose passages with high overlap.
- **Exact Unicode character offsets:**
  - Rust `&str` indexing uses UTF-8 byte offsets, which differ from character indices on multi-byte characters (`“”`, `—`, `é`). `chunk_text` builds a `char_indices()` lookup table so slicing never panics and `[start_offset, end_offset)` are true 0-based Unicode character indices reproducing `chunk.text` verbatim.

### Persistence & Storage (Stretch Goal)

- **Why SQLite (`rusqlite` with `bundled`):** Compiles SQLite directly into the binary—zero external database servers, 100% offline, single-file persistence, and instant `:memory:` databases for fast unit tests.
- **Index lifecycle:** Documents and chunks are persisted in SQLite; on startup the service reloads chunks from SQLite to rebuild the in-memory BM25 index.
- **Schema:** two tables, `documents` (`id`, `file_name`, `source_path UNIQUE`, `content`, `char_count`, `byte_size`, `ingested_at`) and `chunks` (`id`, `document_id → documents.id ON DELETE CASCADE`, `chunk_index`, `text`, `start_offset`, `end_offset`, `UNIQUE(document_id, chunk_index)`).
- **SQLite is the source of truth:** the in-memory BM25 index is a cache rebuilt from `chunks` on startup. Changing the tokenizer therefore needs no data migration, just a restart.
- **Atomic writes:** each document and all of its chunks are written in one transaction, so a failure mid-ingest never leaves a document with missing chunks.
- **Re-ingesting the same path replaces it:** the old row is deleted (its chunks cascade away) and a new row is inserted. `AUTOINCREMENT` guarantees the old id is never reused, so a stale `/documents/{id}` returns 404 instead of a different document.
- **Checked integer conversions:** `rusqlite`'s `fallible_uint` feature converts Rust `usize` to SQLite's signed 64-bit integers and returns an error on overflow instead of silently wrapping.
- **Trade-offs:** Accepted single-writer SQLite locking (one `Mutex`-guarded connection) and linear startup rebuild time/RAM usage in exchange for zero operational overhead and full control over custom bilingual BM25.

## Assumptions

- Input documents are UTF-8 plain text files (e.g., `.txt`, `.md`).
- Character offsets (`start_offset`, `end_offset`) are 0-based Unicode scalar (`char`) indices, inclusive at start and exclusive at end (`[start, end)`), matching `source.chars().skip(start).take(end - start)`.
- Files exceeding `MAX_FILE_SIZE_BYTES` (default 1 MiB) or unreadable/non-UTF-8 files are rejected with clear error responses.
- *(Add ingestion duplicate-handling assumptions in Slice 5.)*

## Known Limitations

- **In-memory BM25 index:** RAM footprint and startup rebuild time grow linearly with total corpus size; suited for small-to-medium on-premise collections.
- **Lexical matching only:** No semantic embeddings, synonym expansion, typo tolerance, or Indonesian/English morphological stemming.
- **Naive sentence punctuation detection:** Common abbreviations ending in `.` (e.g., `Dr.`, `No.`, `a.m.`) can trigger early sentence breaks inside `find_best_break`, though word boundaries and exact offsets remain intact.
- **Plain text only:** No PDF or DOCX extraction in this Lite scope.
- **Single-node SQLite concurrency:** Not designed for high-concurrency multi-writer workloads.

## What I Would Do Next

- **Incremental indexing:** Store per-file SHA-256 content hashes to re-index only modified files and prune deleted files.
- **Retrieval evaluation suite:** Add a labelled bilingual query set (10+ EN/ID queries) and report `Precision@k` and `MRR` to tune `CHUNK_SIZE`, `CHUNK_OVERLAP`, `k1`, and `b` empirically.
- **On-disk inverted index:** Move from in-memory BM25 to an on-disk index (such as Tantivy or SQLite FTS5 with a custom bilingual tokenizer) for larger corpora.
- **Richer document parsing & security:** Add tenant-based access control, abbreviation-aware sentence segmentation, and a GitHub Actions CI workflow.
