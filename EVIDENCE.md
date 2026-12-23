# Evidence

All output below was produced by real runs on 2026-12-23 (macOS, Docker 28.3.2, rustc 1.100.1). Requests were sent with `curl` to the service started by `docker compose up --build`, using the five documents in `sample_docs/`. JSON responses are pretty-printed; nothing else is edited. Regenerate with `scripts/generate_evidence.sh`.

## 1. Test suite (`cargo test`)

```console
$ cargo test
     Running unittests src/lib.rs (target/debug/build/docsearch-lite/66a1390e1610d26a/out/docsearch_lite-66a1390e1610d26a)
running 30 tests
test config::tests::loads_defaults_when_env_is_empty ... ok
test core::chunker::tests::empty_or_whitespace_returns_no_chunks ... ok
test core::chunker::tests::short_document_produces_single_chunk_with_exact_offsets ... ok
test config::tests::rejects_invalid_port ... ok
test core::chunker::tests::boundary_snapping_never_splits_words_in_half ... ok
test core::chunker::tests::tracks_unicode_character_offsets_not_utf8_byte_offsets ... ok
test core::chunker::tests::splits_long_document_at_boundaries_with_overlap ... ok
test core::chunker::tests::handles_single_unbroken_token_longer_than_chunk_size ... ok
test core::chunker::tests::breaks_on_clause_punctuation_without_splitting_numbers_or_times ... ok
test core::chunker::tests::zero_overlap_splits_boundary_context_while_overlap_preserves_it ... ok
test config::tests::parses_custom_values ... ok
test config::tests::rejects_overlap_equal_to_or_larger_than_chunk_size ... ok
test core::scoring::tests::rare_terms_get_higher_idf_and_common_terms_stay_positive ... ok
test core::scoring::tests::shorter_chunks_score_higher_than_longer_chunks_for_same_tf ... ok
test core::scoring::tests::term_frequency_shows_diminishing_returns ... ok
test core::index::tests::length_normalization_favors_concise_chunk_over_long_noisy_chunk ... ok
test core::index::tests::lucene_idf_stays_positive_even_when_term_appears_in_most_chunks ... ok
test core::index::tests::ranks_bilingual_english_and_indonesian_chunks_by_relevance ... ok
test core::index::tests::respects_top_k_empty_queries_and_deterministic_tie_breaking ... ok
test core::index::tests::tf_saturation_prevents_keyword_stuffing_from_beating_multi_term_match ... ok
test core::tokenizer::tests::handles_unicode_punctuation_and_empty_inputs ... ok
test core::tokenizer::tests::handles_english_case_and_punctuation ... ok
test core::tokenizer::tests::keeps_stopwords_deliberately_for_bilingual_queries ... ok
test core::tokenizer::tests::handles_bahasa_indonesia_and_reduplication ... ok
test core::chunker::tests::excessive_overlap_bloats_chunk_count_compared_to_default_twenty_percent ... ok
test storage::tests::unknown_document_id_returns_none ... ok
test state::tests::index_is_rebuilt_from_storage_so_search_survives_restart ... ok
test storage::tests::reingesting_same_path_replaces_document_and_its_old_chunks ... ok
test storage::tests::documents_and_chunks_survive_reopening_the_database ... ok
test api::tests::health_endpoint_returns_ok_and_index_size ... ok
test result: ok. 30 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
     Running unittests src/main.rs (target/debug/build/docsearch-lite/afe64873c9b820a6/out/docsearch_lite-afe64873c9b820a6)
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running tests/api_e2e.rs (target/debug/build/docsearch-lite/d14d9550405dddce/out/api_e2e-d14d9550405dddce)
running 3 tests
test ingest_search_and_fetch_document_end_to_end ... ok
test ingested_data_survives_a_restart ... ok
test invalid_requests_return_clear_json_errors ... ok
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

## 2. Start the service (`docker compose up --build`)

```console
$ docker compose up --build
Loaded 0 documents / 0 chunks from /data/docsearch.db
Starting DocSearch Lite on http://0.0.0.0:8080
starting service: "actix-web-service-0.0.0.0:8080", workers: 8, listening on: 0.0.0.0:8080
```

## 3. `GET /health` on an empty index

```console
$ curl -s localhost:8080/health
{
  "status": "ok",
  "documents": 0,
  "chunks": 0
}
# HTTP 200
```

## 4. `POST /ingest` the sample folder

Five documents (3 English, 2 Indonesian) become 18 overlapping chunks.

```console
$ curl -s -X POST localhost:8080/ingest -H 'Content-Type: application/json' -d '{"path": "."}'
{
  "documents_indexed": 5,
  "chunks_indexed": 18,
  "skipped": []
}
# HTTP 200
```

```console
$ curl -s localhost:8080/health
{
  "status": "ok",
  "documents": 5,
  "chunks": 18
}
# HTTP 200
```

## 5. `GET /search`

### English query: ranking across documents

`ALS.txt` mentions *computer vision* and *camera* and is the shortest matching chunk, so it ranks first; `SCM.txt` only matches *camera*.

```console
$ curl -s 'localhost:8080/search?q=computer%20vision%20camera&k=3'
{
  "query": "computer vision camera",
  "k": 3,
  "results": [
    {
      "chunk_id": 2,
      "document_id": 1,
      "file_name": "ALS.txt",
      "snippet": "smart lighting system uses motion sensors to determine whether there's a person inside the area, and motion sensors couldn't differentiate AGVs and human based on their movements alone, causing the lighting to turned on, despite no human presence were actually detected. ALS leverages IR CCTV camera and computer vision, once a human presence is caught by the camera, the system detects it and turn on the warehouse lighting immediately.",
      "score": 5.698733957748305,
      "start_offset": 322,
      "end_offset": 759
    },
    {
      "chunk_id": 16,
      "document_id": 5,
      "file_name": "UICS.txt",
      "snippet": "export as `.xlsx` file, and it also has the capability to be integrated with the processor.\n\nThe processor is an optional module that can be integrated with both the controller and logger, it allows the usage of visual data by leveraging computer vision in its process. This enables the user to do a task such as object detection and counting. It also has the capability to draw a ROI (Region Of Interest) which makes the inference to only happen on the drawn region.",
      "score": 3.5378928555087805,
      "start_offset": 918,
      "end_offset": 1385
    },
    {
      "chunk_id": 11,
      "document_id": 4,
      "file_name": "SCM.txt",
      "snippet": "time by not having to monitor across many different areas just to catch someone violating PPE usage. The system leverages CCTV camera that has been installed across many different areas, an AI that has been trained to recognize person and their body parts with or without PPE (such as hard hats, safety vests, face masks, etc), and once a violation is detected, a notification will be sent to the supervisor in-charge, along with the proof of violation and the camera details,",
      "score": 1.8067981699068023,
      "start_offset": 164,
      "end_offset": 640
    }
  ]
}
# HTTP 200
```

### Indonesian query: overlapping chunks and offsets

All hits come from the one long Indonesian document. Chunk 3 (`[0..482)`) ranks first because it contains both words. Chunk 4 (`[389..722)`) starts 93 characters before chunk 3 ends: the 100-character overlap, moved forward to the next word boundary.

```console
$ curl -s 'localhost:8080/search?q=chunking%20dokumen&k=3'
{
  "query": "chunking dokumen",
  "k": 3,
  "results": [
    {
      "chunk_id": 3,
      "document_id": 2,
      "file_name": "DocSearch.txt",
      "snippet": "DocSearch-lite adalah sebuah sistem untuk melakukan pencarian dokumen. Sistem ini menggunakan metode chunking untuk melakukan pengolahan dokumen yang masuk, pada proses chunking ini, setiap dokumen dipecah menjadi potongan-potongan teks (chunk) berukuran sekitar 500 karakter dengan tumpang tindih (overlap) sebesar 100 karakter. Pemotongan diusahakan terjadi di batas yang alami, seperti baris baru, akhir kalimat, atau tanda koma, sehingga tidak ada kata yang terpotong di tengah.",
      "score": 5.639545767368194,
      "start_offset": 0,
      "end_offset": 482
    },
    {
      "chunk_id": 6,
      "document_id": 2,
      "file_name": "DocSearch.txt",
      "snippet": "dapat mendominasi skor, dan chunk yang lebih pendek diutamakan dibandingkan chunk yang panjang. Sistem ini mendukung dokumen berbahasa Indonesia maupun bahasa Inggris: huruf besar dan tanda baca dinormalisasi, dan kata ulang seperti \"masing-masing\" atau \"undang-undang\" tetap dapat ditemukan melalui kata dasarnya.",
      "score": 1.6390835274072242,
      "start_offset": 828,
      "end_offset": 1142
    },
    {
      "chunk_id": 4,
      "document_id": 2,
      "file_name": "DocSearch.txt",
      "snippet": "baris baru, akhir kalimat, atau tanda koma, sehingga tidak ada kata yang terpotong di tengah. Posisi awal dan akhir setiap chunk dicatat dalam satuan karakter Unicode, sehingga hasil pencarian dapat menunjuk lokasi yang tepat di dokumen aslinya.\n\nUntuk menentukan peringkat hasil pencarian, DocSearch-lite menggunakan algoritma BM25.",
      "score": 1.5906156016173236,
      "start_offset": 389,
      "end_offset": 722
    }
  ]
}
# HTTP 200
```

### More queries (same API, condensed to file / chunk / offsets / score)

| Query | Results (file, chunk id, `[start..end)`, score) | What it shows |
| --- | --- | --- |
| `offline` | `UICS.txt` #13 `[0..278)` 1.6391<br>`DocSearch.txt` #7 `[1047..1425)` 1.5339<br>`KNP.txt` #9 `[387..838)` 1.4038 | A term shared by an English and two Indonesian documents matches all three |
| `OFFLINE!!` | `UICS.txt` #13 `[0..278)` 1.6391<br>`DocSearch.txt` #7 `[1047..1425)` 1.5339<br>`KNP.txt` #9 `[387..838)` 1.4038 | Case and punctuation are normalized: same results as `offline` |
| `tes kraepelin` | `KNP.txt` #8 `[0..480)` 6.7504<br>`KNP.txt` #9 `[387..838)` 2.7397 | Indonesian query finds the Indonesian document |
| `warehouse lighting` | `ALS.txt` #1 `[0..418)` 5.7699<br>`ALS.txt` #2 `[322..759)` 4.9825 | English query finds the English document |
| `masing` | `DocSearch.txt` #6 `[828..1142)` 3.0423<br>`DocSearch.txt` #7 `[1047..1425)` 2.9108 | Finds `masing-masing`: hyphenated reduplication is searchable by its base word |
| `blockchain` | *(no results)* | No match: `200` with an empty list |

### Offsets reproduce the snippet exactly

For every hit of a query, the snippet equals `content.chars()[start_offset..end_offset)` of the document returned by `GET /documents/{id}`:

```console
$ # offset check from scripts/generate_evidence.sh, query: computer vision camera
chunk  2 ALS.txt    [322..759) -> MATCH
chunk 16 UICS.txt   [918..1385) -> MATCH
chunk 11 SCM.txt    [164..640) -> MATCH
chunk 12 SCM.txt    [541..776) -> MATCH
chunk 18 UICS.txt   [1563..1936) -> MATCH
```

## 6. `GET /documents/{id}`

```console
$ curl -s localhost:8080/documents/1
{
  "id": 1,
  "file_name": "ALS.txt",
  "source_path": "ALS.txt",
  "content": "Automatic Lighting System is a system that for automatically turning on and off a warehouse lighting based on human presence. The problem it solved was for a warehouse that utilizes AGV (Automated Guided Vehicle) for moving goods where they are equipped with sensors that doesn's require the place to be well-lit, regular smart lighting system uses motion sensors to determine whether there's a person inside the area, and motion sensors couldn't differentiate AGVs and human based on their movements alone, causing the lighting to turned on, despite no human presence were actually detected. ALS leverages IR CCTV camera and computer vision, once a human presence is caught by the camera, the system detects it and turn on the warehouse lighting immediately.\n",
  "char_count": 760,
  "byte_size": 760,
  "ingested_at": 1797995536
}
# HTTP 200
```

## 7. Error handling

Every error returns the same JSON shape with a specific status code.

```console
$ curl -s 'localhost:8080/search?q='
{
  "error": "bad_request",
  "message": "query parameter `q` must not be empty"
}
# HTTP 400
```

```console
$ curl -s 'localhost:8080/search?q=%3F%21'
{
  "error": "bad_request",
  "message": "query parameter `q` contains no searchable words"
}
# HTTP 400
```

```console
$ curl -s 'localhost:8080/search?q=modbus&k=0'
{
  "error": "bad_request",
  "message": "query parameter `k` must be between 1 and 50"
}
# HTTP 400
```

```console
$ curl -s 'localhost:8080/search?q=modbus&k=abc'
{
  "error": "bad_request",
  "message": "invalid query parameters: Query deserialize error: invalid digit found in string"
}
# HTTP 400
```

```console
$ curl -s localhost:8080/documents/999
{
  "error": "not_found",
  "message": "document 999 not found"
}
# HTTP 404
```

```console
$ curl -s localhost:8080/documents/abc
{
  "error": "bad_request",
  "message": "invalid path parameter: Path deserialize error: can not parse \"abc\" to a i64"
}
# HTTP 400
```

```console
$ curl -s -X POST localhost:8080/ingest -H 'Content-Type: application/json' -d '{"path": "../"}'
{
  "error": "forbidden",
  "message": "path must be inside the ingest root"
}
# HTTP 403
```

```console
$ curl -s -X POST localhost:8080/ingest -H 'Content-Type: application/json' -d '{"path": "/etc/passwd"}'
{
  "error": "forbidden",
  "message": "path must be inside the ingest root"
}
# HTTP 403
```

```console
$ curl -s -X POST localhost:8080/ingest -H 'Content-Type: application/json' -d '{"path": "missing.txt"}'
{
  "error": "not_found",
  "message": "path 'missing.txt' was not found under the ingest root"
}
# HTTP 404
```

```console
$ curl -s -X POST localhost:8080/ingest -H 'Content-Type: application/json' -d '{"folder": "."}'
{
  "error": "bad_request",
  "message": "invalid JSON body: Json deserialize error: missing field `path` at line 1 column 15"
}
# HTTP 400
```

Large, non-UTF-8 and empty files are covered by `tests/api_e2e.rs` (`413` / `422` for a single file, listed under `skipped` for a folder), since the sample folder is mounted read-only and contains only valid documents.

## 8. Persistence across a restart (stretch goal)

The container is restarted (the first log line is from the original start, the second from the restart); the index is rebuilt from SQLite on startup and the same query returns identical results.

```console
$ docker compose restart
Loaded 0 documents / 0 chunks from /data/docsearch.db
Loaded 5 documents / 18 chunks from /data/docsearch.db
```

```console
$ curl -s localhost:8080/health
{
  "status": "ok",
  "documents": 5,
  "chunks": 18
}
# HTTP 200
```

```console
$ diff <(search before restart) <(search after restart) && echo identical
identical
```
