//! End-to-end API tests: real routes, real SQLite, real files on disk, driven over HTTP.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use actix_web::{http::StatusCode, test, web, App};
use serde_json::{json, Value};

use docsearch_lite::api::configure_routes;
use docsearch_lite::config::Config;
use docsearch_lite::state::AppState;
use docsearch_lite::storage::Storage;

const LEAVE_POLICY: &str = "Kebijakan Cuti Karyawan\n\n\
    Setiap karyawan tetap berhak atas cuti tahunan selama 12 hari kerja. \
    Pengajuan cuti tahunan dilakukan paling lambat tujuh hari sebelumnya.";

const SECURITY_POLICY: &str = "Data Security Policy\n\n\
    All laptops must use full-disk encryption. \
    Passwords must be rotated every ninety days.";

/// A fresh, uniquely named folder per test so parallel tests never share files.
fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "docsearch-e2e-{}-{}-{}",
        label,
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Ingest root with two good documents and three files that must be skipped.
fn write_corpus(root: &Path) {
    fs::write(root.join("leave_policy.txt"), LEAVE_POLICY).unwrap();
    fs::write(root.join("security_policy.md"), SECURITY_POLICY).unwrap();
    fs::write(root.join("empty.txt"), "   \n  ").unwrap();
    fs::write(root.join("binary.txt"), [0xff, 0xfe, 0x00, 0x81]).unwrap();
    fs::write(root.join("too_large.txt"), "a".repeat(2_000)).unwrap();
    fs::write(root.join("ignored.pdf"), "not a supported extension").unwrap();
}

fn test_config(root: &Path) -> Config {
    Config {
        ingest_root: root.to_path_buf(),
        max_file_size_bytes: 1_000,
        ..Config::default()
    }
}

/// Characters `[start, end)` of `text`, the way API offsets are defined.
fn char_slice(text: &str, start: usize, end: usize) -> String {
    text.chars().skip(start).take(end - start).collect()
}

#[actix_web::test]
async fn ingest_search_and_fetch_document_end_to_end() {
    let root = temp_dir("happy");
    write_corpus(&root);
    let state = AppState::load(test_config(&root), Storage::open_in_memory().unwrap()).unwrap();
    let app = test::init_service(
        App::new()
            .app_data(web::Data::new(state))
            .configure(configure_routes),
    )
    .await;

    // 1. Ingest the whole folder: 2 good documents, 3 skipped with reasons, .pdf ignored.
    let req = test::TestRequest::post()
        .uri("/ingest")
        .set_json(json!({ "path": "." }))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let report: Value = test::read_body_json(resp).await;
    println!("\n[e2e ingest] {}", report);
    assert_eq!(report["documents_indexed"], 2);
    assert!(report["chunks_indexed"].as_u64().unwrap() >= 2);
    let skipped: Vec<&str> = report["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["file"].as_str().unwrap())
        .collect();
    assert_eq!(skipped, vec!["binary.txt", "empty.txt", "too_large.txt"]);

    // 2. Health reflects the new index size.
    let req = test::TestRequest::get().uri("/health").to_request();
    let health: Value = test::call_and_read_body_json(&app, req).await;
    assert_eq!(health["documents"], 2);

    // 3. An Indonesian query ranks the Indonesian leave policy first, with exact offsets.
    let req = test::TestRequest::get()
        .uri("/search?q=cuti%20tahunan&k=3")
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = test::read_body_json(resp).await;
    println!("[e2e search] {}", body);
    let top = &body["results"][0];
    assert_eq!(top["file_name"], "leave_policy.txt");
    assert!(top["score"].as_f64().unwrap() > 0.0);
    let start = top["start_offset"].as_u64().unwrap() as usize;
    let end = top["end_offset"].as_u64().unwrap() as usize;
    assert_eq!(char_slice(LEAVE_POLICY, start, end), top["snippet"].as_str().unwrap());

    // 4. An English query finds the English document.
    let req = test::TestRequest::get()
        .uri("/search?q=ENCRYPTION")
        .to_request();
    let body: Value = test::call_and_read_body_json(&app, req).await;
    assert_eq!(body["results"][0]["file_name"], "security_policy.md");
    assert_eq!(body["k"], 5, "k defaults to DEFAULT_TOP_K");

    // 5. The document endpoint returns metadata and the full original text.
    let doc_id = top["document_id"].as_i64().unwrap();
    let req = test::TestRequest::get()
        .uri(&format!("/documents/{}", doc_id))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let doc: Value = test::read_body_json(resp).await;
    assert_eq!(doc["file_name"], "leave_policy.txt");
    assert_eq!(doc["source_path"], "leave_policy.txt", "paths are relative to the ingest root");
    assert_eq!(doc["content"], LEAVE_POLICY);
    assert_eq!(doc["char_count"], LEAVE_POLICY.chars().count());

    fs::remove_dir_all(&root).ok();
}

#[actix_web::test]
async fn invalid_requests_return_clear_json_errors() {
    let root = temp_dir("errors");
    write_corpus(&root);
    fs::create_dir_all(root.join("empty_folder")).unwrap();
    let state = AppState::load(test_config(&root), Storage::open_in_memory().unwrap()).unwrap();
    let app = test::init_service(
        App::new()
            .app_data(web::Data::new(state))
            .configure(configure_routes),
    )
    .await;

    let get = |uri: &str| test::TestRequest::get().uri(uri).to_request();
    let ingest = |body: Value| {
        test::TestRequest::post()
            .uri("/ingest")
            .set_json(body)
            .to_request()
    };

    let cases = vec![
        ("empty query", get("/search?q=%20%20"), 400, "bad_request"),
        ("missing query", get("/search"), 400, "bad_request"),
        ("punctuation-only query", get("/search?q=%3F%21"), 400, "bad_request"),
        ("k is zero", get("/search?q=cuti&k=0"), 400, "bad_request"),
        ("k above MAX_TOP_K", get("/search?q=cuti&k=51"), 400, "bad_request"),
        ("k not a number", get("/search?q=cuti&k=abc"), 400, "bad_request"),
        ("unknown document", get("/documents/999"), 404, "not_found"),
        ("non-numeric document id", get("/documents/abc"), 400, "bad_request"),
        ("empty ingest path", ingest(json!({ "path": " " })), 400, "bad_request"),
        ("missing ingest field", ingest(json!({ "folder": "." })), 400, "bad_request"),
        ("path does not exist", ingest(json!({ "path": "nope" })), 404, "not_found"),
        ("path escapes root", ingest(json!({ "path": "../" })), 403, "forbidden"),
        ("absolute path outside root", ingest(json!({ "path": "/etc" })), 403, "forbidden"),
        ("single file too large", ingest(json!({ "path": "too_large.txt" })), 413, "payload_too_large"),
        ("single file not UTF-8", ingest(json!({ "path": "binary.txt" })), 422, "unprocessable_entity"),
        ("single empty file", ingest(json!({ "path": "empty.txt" })), 422, "unprocessable_entity"),
        ("unsupported extension", ingest(json!({ "path": "ignored.pdf" })), 422, "unprocessable_entity"),
        ("folder without documents", ingest(json!({ "path": "empty_folder" })), 422, "unprocessable_entity"),
    ];

    for (label, req, expected_status, expected_code) in cases {
        let resp = test::call_service(&app, req).await;
        let status = resp.status().as_u16();
        let body: Value = test::read_body_json(resp).await;
        println!("[e2e error] {:<28} -> {} {}", label, status, body);
        assert_eq!(status, expected_status, "{}", label);
        assert_eq!(body["error"], expected_code, "{}", label);
        assert!(!body["message"].as_str().unwrap().is_empty(), "{}", label);
    }

    fs::remove_dir_all(&root).ok();
}

#[actix_web::test]
async fn ingested_data_survives_a_restart() {
    let root = temp_dir("restart");
    write_corpus(&root);
    let db_path = root.join("docsearch.db");

    // First "server run": ingest, then drop everything (like stopping the process).
    {
        let state = AppState::load(test_config(&root), Storage::open(&db_path).unwrap()).unwrap();
        let app = test::init_service(
            App::new()
                .app_data(web::Data::new(state))
                .configure(configure_routes),
        )
        .await;
        let req = test::TestRequest::post()
            .uri("/ingest")
            .set_json(json!({ "path": "leave_policy.txt" }))
            .to_request();
        assert_eq!(test::call_service(&app, req).await.status(), StatusCode::OK);
    }

    // Second "server run": only the database file carries state over.
    let state = AppState::load(test_config(&root), Storage::open(&db_path).unwrap()).unwrap();
    let app = test::init_service(
        App::new()
            .app_data(web::Data::new(state))
            .configure(configure_routes),
    )
    .await;
    let req = test::TestRequest::get().uri("/search?q=cuti").to_request();
    let body: Value = test::call_and_read_body_json(&app, req).await;
    println!("\n[e2e restart] {}", body);
    assert_eq!(body["results"][0]["file_name"], "leave_policy.txt");

    fs::remove_dir_all(&root).ok();
}
