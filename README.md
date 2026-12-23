# DocSearch Lite

DocSearch Lite is a fully offline HTTP document ingestion and search service built in Rust (`actix-web`). It ingests bilingual (English and Bahasa Indonesia) text documents, splits them into overlapping boundary-aware chunks with exact Unicode character offsets, ranks results with Okapi BM25, and persists documents and chunks in SQLite (`rusqlite`) so the index survives restarts.

## Quick Start

### Prerequisites

- **Docker** with Docker Compose (tested with Docker 28.3), **or**
- **Rust & Cargo** 1.89 or newer (tested with `rustc 1.100.1`). SQLite is compiled in, so no database needs to be installed.

### Configuration

Configuration is read from environment variables (with optional `.env` loading via `dotenvy` and safe defaults in `src/config.rs`). Copy `.env.example` to `.env` to override defaults—no secrets are committed to this repository.

| Variable | Default | Description |
| --- | --- | --- |
| `HOST` | `127.0.0.1` | Bind host address |
| `PORT` | `8080` | HTTP server port |
| `DATABASE_PATH` | `./docsearch.db` | Local SQLite database file path |
| `INGEST_ROOT` | `./sample_docs` | The only folder `POST /ingest` may read from; request paths are resolved relative to it |
| `MAX_FILE_SIZE_BYTES` | `1048576` | Maximum allowed file size per document (1 MiB) |
| `CHUNK_SIZE` | `500` | Target chunk length in Unicode characters |
| `CHUNK_OVERLAP` | `100` | Overlap between consecutive chunks in Unicode characters (20% of default chunk size) |
| `DEFAULT_TOP_K` | `5` | Default number of search results returned when `k` is omitted |
| `MAX_TOP_K` | `50` | Upper bound on `k` to protect response sizes |
| `RUST_LOG` | `info` | Log verbosity (`error`, `warn`, `info`, `debug`, `trace`) |

### Run the Service

```bash
docker compose up --build
```

The service listens on `http://localhost:8080`. Then ingest the bundled sample documents and search:

```bash
curl -X POST localhost:8080/ingest -H 'Content-Type: application/json' -d '{"path": "."}'
curl 'localhost:8080/search?q=cuti%20tahunan'
```

- `./sample_docs` is mounted read-only as the ingest root, so documents can be added or edited without rebuilding the image.
- The SQLite database lives in the `docsearch-data` volume, so ingested documents survive `docker compose down` / `up`. Use `docker compose down -v` to start from an empty index.
- The image is a two-stage build: compiled in `rust:1.100-slim-trixie`, run from `debian:trixie-slim` as a non-root user (about 111 MB).

**Without Docker:** `cargo run` starts the same service using the defaults above (database at `./docsearch.db`, ingest root `./sample_docs`).

### Run the Tests

```bash
cargo test
```

This runs the unit tests (tokenizer, chunker, BM25 scoring and ranking, config, storage) and the end-to-end API tests in `tests/api_e2e.rs`. No running server or Docker is needed.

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

Ingests one `.txt`/`.md` file, or every `.txt`/`.md` file directly inside a folder (not recursive). The `path` is resolved relative to `INGEST_ROOT`.

```bash
curl -X POST localhost:8080/ingest -H 'Content-Type: application/json' -d '{"path": "."}'
```

```json
{
  "documents_indexed": 2,
  "chunks_indexed": 2,
  "skipped": [
    { "file": "binary.txt", "reason": "file is not valid UTF-8 text" },
    { "file": "too_large.txt", "reason": "file is larger than the 1048576-byte limit" }
  ]
}
```

- **Folder request:** good files are ingested and bad ones (too large, not UTF-8, empty, unreadable) are listed in `skipped`, so one broken file does not block the rest. Other extensions are ignored.
- **Single-file request:** a bad file fails the whole request with `413` (too large) or `422` (unusable).
- **Re-ingesting the same path replaces** the earlier version, and the document gets a new `id`.

### `GET /search?q=...&k=5`

| Parameter | Required | Rules |
| --- | --- | --- |
| `q` | yes | Not blank, at most 1,000 characters, and must contain at least one letter or digit |
| `k` | no | `1..=MAX_TOP_K`, defaults to `DEFAULT_TOP_K` |

```bash
curl 'localhost:8080/search?q=cuti%20tahunan&k=3'
```

```json
{
  "query": "cuti tahunan",
  "k": 3,
  "results": [
    {
      "chunk_id": 1,
      "document_id": 1,
      "file_name": "leave_policy.txt",
      "snippet": "Kebijakan Cuti Karyawan\n\nSetiap karyawan tetap berhak atas cuti tahunan ...",
      "score": 1.9698,
      "start_offset": 0,
      "end_offset": 163
    }
  ]
}
```

`start_offset`/`end_offset` are 0-based Unicode character positions in the source document (`[start, end)`), so `content.chars().skip(start).take(end - start)` reproduces `snippet` exactly. Results are sorted by score (highest first), with ties broken by `chunk_id`. A valid query with no matches returns `200` with an empty `results` list.

### `GET /documents/{id}`

Returns a document's metadata and full original text, or `404` for an unknown id.

```json
{
  "id": 1,
  "file_name": "leave_policy.txt",
  "source_path": "leave_policy.txt",
  "content": "Kebijakan Cuti Karyawan\n\n...",
  "char_count": 163,
  "byte_size": 163,
  "ingested_at": 1766448000
}
```

`source_path` is relative to `INGEST_ROOT`, so responses never reveal the server's directory layout.

### Error Handling

Every error uses the same JSON shape, including malformed JSON bodies, non-numeric `k` and non-numeric document ids:

```json
{ "error": "not_found", "message": "document 999 not found" }
```

| Status | `error` | When |
| --- | --- | --- |
| `400` | `bad_request` | Blank/missing/punctuation-only `q`, `k` out of range or not a number, blank `path`, invalid JSON, non-numeric document id |
| `403` | `forbidden` | Ingest `path` resolves outside `INGEST_ROOT` (e.g. `../`, `/etc`, or a symlink pointing out) |
| `404` | `not_found` | Unknown document id, or ingest `path` does not exist |
| `413` | `payload_too_large` | Single ingested file larger than `MAX_FILE_SIZE_BYTES` |
| `422` | `unprocessable_entity` | Single file that is not UTF-8, empty, or not `.txt`/`.md`; folder with no `.txt`/`.md` files |
| `500` | `internal_error` | Unexpected server failure (details are logged, never returned) |

## Architecture & Design Decisions

### Project Structure (Modular & Independently Testable)

The crate exposes a library (`src/lib.rs`) alongside a thin binary entrypoint (`src/main.rs`) so every layer can be unit-tested in isolation without spinning up the HTTP server:

- `src/models.rs` — Shared domain types (`Document`, `ChunkDraft`, `Chunk`, `SearchHit`). Separating `ChunkDraft` (pre-persistence) from `Chunk` (post-persistence) ensures the chunker stays pure while the index and API only handle chunks with real database IDs.
- `src/config.rs` — Environment-variable parsing with injectable lookup (`Config::from_lookup`) so config unit tests run in parallel without mutating process-global env vars.
- `src/core/` — Pure, zero-IO domain logic:
  - `src/core/tokenizer.rs` — Bilingual EN/ID tokenization.
  - `src/core/chunker.rs` — Boundary-aware chunking with Unicode character offsets.
  - `src/core/scoring.rs` — Pure Okapi BM25 formulas (`lucene_idf`, `bm25_term_score`).
  - `src/core/index.rs` — In-memory inverted index and ranked top-`k` search.
- `src/storage.rs` — Embedded SQLite repository (`rusqlite` with `bundled`): schema creation, transactional document + chunk writes, and chunk loading for index rebuilds.
- `src/ingest.rs` — Folder/file ingestion: path containment checks, bounded UTF-8 file reads, chunking, saving, and index rebuild.
- `src/error.rs` — `ApiError`, the single place that maps errors to HTTP status codes and the JSON error shape.
- `tests/api_e2e.rs` — End-to-end tests over HTTP with real files and SQLite: happy path, every error case, and restart persistence.
- `src/state.rs` — Shared application state passed to Actix handlers (kept outside `src/api.rs` so HTTP transport stays thin): `Mutex<Storage>` (a SQLite connection is not `Sync`) and `RwLock<Bm25Index>` (many concurrent searches, rare ingests).
- `src/api.rs` — Thin `actix-web` HTTP handlers and route wiring (`configure_routes`).

### Ranking (Okapi BM25)

#### How BM25 Works

Each chunk's score is the sum, over the distinct query terms it contains, of:

```
idf(t) * tf * (k1 + 1) / (tf + k1 * (1 - b + b * len / avg_len))
idf(t) = ln(1 + (N - df + 0.5) / (df + 0.5))        (Lucene-style smoothing)
```

- `tf`: how often the term appears in the chunk. `df`: how many chunks contain it. `N`: number of chunks. `len` / `avg_len`: token count of this chunk and of the average chunk.
- **IDF** rewards rare terms: a term in 1 of 3 chunks weighs about twice as much as one in 2 of 3.
- **`k1 = 1.2`** caps term frequency: repeats add less and less, and the multiplier can never exceed `k1 + 1`.
- **`b = 0.75`** normalizes for length: at equal `tf`, a chunk half the average length scores about 1.26×, and one twice the average about 0.71×.

**Implementation (`src/core/`):** `scoring.rs` holds the pure formulas. `index.rs` keeps an inverted index (`term → [(chunk, tf)]`), so a search only visits chunks that contain at least one query term; the length of a term's posting list is its `df`. Query terms are deduplicated (`cuti cuti` scores like `cuti`), and ties are broken by `chunk_id` because `HashMap` iteration order is random, which would otherwise make result order change between runs.

**Worked example:** chunks `"Cuti tahunan karyawan adalah 12 hari."`, `"Cuti sakit wajib disertai surat dokter."`, `"Laptop kantor wajib dikembalikan."` and the query `cuti tahunan`: chunk 1 scores 0.447 (`cuti`) + 0.933 (`tahunan`) = **1.380**, chunk 2 scores **0.447** (`cuti` only), and chunk 3 is never visited.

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
- Ingestion takes a folder path on the server (one of the two options in the brief) rather than file uploads, limited to `INGEST_ROOT` so callers cannot read arbitrary server files.
- Folder ingestion is non-recursive and only picks up `.txt` and `.md` files.
- Documents are identified by their path relative to `INGEST_ROOT`: re-ingesting the same path replaces the old version (new `id`, old id returns `404`).

## Known Limitations

- **In-memory BM25 index:** RAM footprint and startup rebuild time grow linearly with total corpus size; suited for small-to-medium on-premise collections.
- **Lexical matching only:** No semantic embeddings, synonym expansion, typo tolerance, or Indonesian/English morphological stemming.
- **Naive sentence punctuation detection:** Common abbreviations ending in `.` (e.g., `Dr.`, `No.`, `a.m.`) can trigger early sentence breaks inside `find_best_break`, though word boundaries and exact offsets remain intact.
- **Plain text only:** No PDF or DOCX extraction in this Lite scope.
- **Tokenization edge cases:** splitting on every non-alphanumeric character means contractions and prefixed terms split into fragments (`don't` → `don`, `t`; `e-KTP` → `e`, `ktp`), so a query written in a different form (`ektp`) will not match. This was kept deliberately because the same rule makes Indonesian reduplication (`undang-undang`) searchable by its base word. There is also no accent folding (`café` ≠ `cafe`).
- **Full index rebuild per ingest:** after each `POST /ingest` the BM25 index is rebuilt from SQLite. This is simple and always consistent (including when files are replaced), but costs time proportional to the whole corpus; searches keep using the old index until the new one is swapped in.
- **Blocking SQLite calls in handlers:** `/ingest` runs on actix's blocking thread pool, but `/documents/{id}` and `/health` take the SQLite `Mutex` directly on the async worker. Fine for small documents; a connection pool would be the next step under load.
- **Per-document transactions:** a database failure halfway through a folder ingest keeps the documents already written (each document itself is all-or-nothing).
- **Single-node SQLite concurrency:** Not designed for high-concurrency multi-writer workloads.

## What I Would Do Next

- **Incremental indexing:** Store per-file SHA-256 content hashes to re-index only modified files and prune deleted files.
- **Retrieval evaluation suite:** Add a labelled bilingual query set (10+ EN/ID queries) and report `Precision@k` and `MRR` to tune `CHUNK_SIZE`, `CHUNK_OVERLAP`, `k1`, and `b` empirically.
- **On-disk inverted index:** Move from in-memory BM25 to an on-disk index (such as Tantivy or SQLite FTS5 with a custom bilingual tokenizer) for larger corpora.
- **Richer document parsing & security:** Add tenant-based access control, abbreviation-aware sentence segmentation, and a GitHub Actions CI workflow.
