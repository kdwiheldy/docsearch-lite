# AI Usage Disclosure

## 1. AI Tools Used & How They Were Used

I used two AI tools for this assignment: Google Antigravity (Gemini) for Slices 1 to 3, and Claude Code (Claude Opus 5.5) from Slice 4 onward, once my Antigravity session reached its usage limit.

**Google Antigravity (Slices 1–3)**

I didn't let it generate the whole project at once; instead, we worked slice by slice. For each slice, we agreed on the architecture and the trade-offs first, then it generated small modules that I could review, and I ran the tests locally before committing. I also asked it to add step-by-step trace comments and verbose test printouts, so I could see what is actually happening inside each function instead of just trusting that the tests pass.

I used it for:
- Clarifying the assignment requirements, the rubric, and the Git PR workflow.
- Discussing trade-offs, such as `rusqlite` vs `sqlx` vs SQLite FTS5 for persistence, and Okapi BM25 vs TF-IDF for ranking.
- Writing Slice 1 (config, health endpoint, server setup), Slice 2 (models, tokenizer, chunker) and Slice 3 (BM25 scoring and the inverted index), along with their unit tests.
- Drafting the first outlines of `README.md` and this file.

**Claude Code (Slice 4 onward)**

When I switched tools, the first thing I did was ask Claude Code to quiz me on Slices 1 to 3 the way an interviewer would, and to explain whatever I got wrong (BM25's `k1` and `b`, Lucene's IDF, why ties are broken by `chunk_id`). I wanted to make sure I actually understood the code before building anything on top of it. I'm continuing this after submitting, with end-to-end quizzes on every slice, including Slices 4 to 6, which Claude Code wrote, until I can explain and change any part of the code on my own.

I used it for:
- Slice 4: SQLite persistence (`src/storage.rs`, `src/state.rs`).
- Slice 5: the `/ingest`, `/search` and `/documents/{id}` endpoints, the JSON error type, and the end-to-end tests (`src/ingest.rs`, `src/error.rs`, `tests/api_e2e.rs`).
- Slice 6: the `Dockerfile`, `docker-compose.yml`, and `scripts/generate_evidence.sh`, which generates `EVIDENCE.md` from real runs.
- Writing parts of the README (API reference, error table, how BM25 works), a first draft of the PR description, and rewriting this file in my own writing style based on my notes.
- Sample documents: it wrote the second half of `sample_docs/DocSearch.txt` and all of `sample_docs/KNP.txt`, which is based on the product page of one of my own apps. I wrote `ALS.txt`, `SCM.txt`, `UICS.txt` and the beginning of `DocSearch.txt` myself.

## 2. Examples Where I Rejected, Corrected, or Improved AI Output

**1. Moving `AppState` out of the HTTP layer (`src/state.rs`, `src/models.rs`, `src/core/`)**

In Slice 1, Antigravity put `AppState` inside `src/api.rs`. I questioned whether application state really belongs in the HTTP handler module, and moved it into its own `src/state.rs`, so `src/api.rs` stays a thin layer that only deals with HTTP. I also proposed `src/models.rs` for the shared types, and putting all the pure logic under `src/core/`, so every part can be unit-tested without starting the server.

**2. Finding a real chunker bug by replacing a synthetic test (`src/core/chunker.rs`)**

I asked for tests that show the trade-off between different overlap sizes, and the test it wrote just repeated a short paragraph 8 times (`paragraph.repeat(8)`). That didn't look like a realistic document, so I replaced it with a ~4,000-character passage with abbreviations, em-dashes and long sentences, and the test failed: 80% overlap only produced 18 chunks, compared to 13 for 20% overlap, where I expected more than double.

Looking at the printed chunk ranges, I found that `find_best_break` was snapping the next chunk back onto the exact same period (`"8.5°C."`) that ended the previous chunk. This created duplicate chunks that were just a subset of the previous one, and caused `compute_next_start` to drop the overlap entirely. We fixed it by making `find_best_break` only accept a break after the previous chunk's end (`prev_end`), and added a check to all chunker tests that every chunk must end later than the one before it.

**3. Correcting Claude Code's explanation of result ordering (`src/core/index.rs`)**

Claude Code told me that results with the same score could come out in a different order "every restart", because of how `HashMap` orders its values. I questioned it: the score map is created fresh on every search, so wouldn't it be random on every search instead of on every restart? It checked with a small demo program and admitted it was wrong. Then I pointed out another gap: since ties are broken by `chunk_id`, the final order never actually changes; the randomness only happens before sorting.

**4. Documenting the tokenizer's limitations instead of a last-minute fix**

One of the quizzes showed that words like `don't` and `e-KTP` get split into fragments (`don`, `t`, `e`, `ktp`). Fixing it would break the handling of Indonesian reduplication (`undang-undang`), which I chose deliberately. So instead of risking changes to the ranking on the deadline day, I listed it under Known Limitations, along with a possible fix (indexing the joined form as well).

## 3. Parts I Designed or Drove Mainly Myself

- **Architecture and technology choices:** Rust with `actix-web`, embedded SQLite (`rusqlite`) as the stretch goal, a custom BM25 in Rust instead of SQLite FTS5, keeping stopwords on purpose for bilingual text, and the module structure (`src/core/`, `src/models.rs`, `src/state.rs`) so each part can be tested on its own.
- **Testing and debugging:** asking for tests that prove the trade-offs with visible intermediate values, providing realistic test data, and tracking down the `find_best_break` bug.
- **Scope decisions under time pressure:** keeping the persistence stretch goal, keeping Docker even though it's only recommended, and making sure the evidence comes from real runs, not just a statement that it works.
- **Sample data:** most of the sample documents are about my own projects (an automatic warehouse lighting system, PPE safety monitoring, and an industrial control system), which I wrote myself.
- **Ownership and verification:** I reviewed Slices 1 to 3 and ran all the tests locally before every commit, and I managed the branch and commit history myself. Slices 4 to 6 were written by Claude Code under my direction; I know what each part does, and I'm going through them line by line after submitting, through the quizzes described above.

## 4. How I Worked on This

I didn't complete this assignment in a single sitting. Because of family matters and other work commitments, I worked on it across several sessions, and most of the work happened on the final day. This also affected how I used AI: with limited time left, I relied on Claude Code more for Slices 4 to 6 than I relied on Antigravity for Slices 1 to 3, which is why I'm still going through those slices line by line after submitting. In total, my time went over the 4-hour time-box, and I'd rather be upfront about that than leave it out.
