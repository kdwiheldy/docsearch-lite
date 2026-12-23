use actix_web::{get, post, web, HttpResponse};
use serde::{Deserialize, Serialize};

use crate::core::tokenizer::tokenize;
use crate::error::ApiError;
use crate::ingest::{ingest_path, IngestReport};
use crate::models::{Document, SearchHit};
use crate::state::AppState;

/// Longest accepted search query, to keep request handling cheap and predictable.
const MAX_QUERY_CHARS: usize = 1_000;
/// Largest accepted JSON request body (an ingest request is just a short path).
const MAX_JSON_BODY_BYTES: usize = 4_096;

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct HealthResponse {
    pub status: String,
    pub documents: usize,
    pub chunks: usize,
}

#[get("/health")]
async fn health(state: web::Data<AppState>) -> HttpResponse {
    match state.counts() {
        Ok((documents, chunks)) => HttpResponse::Ok().json(HealthResponse {
            status: "ok".to_string(),
            documents,
            chunks,
        }),
        Err(err) => {
            // Log the details server-side; don't leak internal errors to clients.
            log::error!("health check failed: {}", err);
            HttpResponse::ServiceUnavailable().json(serde_json::json!({ "status": "unavailable" }))
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct IngestRequest {
    pub path: String,
}

#[post("/ingest")]
async fn ingest(
    state: web::Data<AppState>,
    body: web::Json<IngestRequest>,
) -> Result<web::Json<IngestReport>, ApiError> {
    let path = body.into_inner().path;
    // File reads and SQLite writes block, so run them on actix's blocking thread pool
    // instead of stalling the async worker that also serves searches.
    let report = web::block(move || ingest_path(&state, &path))
        .await
        .map_err(|err| ApiError::Internal(err.to_string()))??;
    Ok(web::Json(report))
}

#[derive(Debug, Deserialize)]
pub struct SearchParams {
    pub q: Option<String>,
    pub k: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SearchResponse {
    pub query: String,
    pub k: usize,
    pub results: Vec<SearchHit>,
}

#[get("/search")]
async fn search(
    state: web::Data<AppState>,
    params: web::Query<SearchParams>,
) -> Result<web::Json<SearchResponse>, ApiError> {
    let query = params.q.as_deref().unwrap_or("").trim();
    if query.is_empty() {
        return Err(ApiError::BadRequest(
            "query parameter `q` must not be empty".to_string(),
        ));
    }
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(ApiError::BadRequest(format!(
            "query parameter `q` must be at most {} characters",
            MAX_QUERY_CHARS
        )));
    }
    // e.g. "?!" is not empty but has no letters or digits, so nothing could ever match it.
    if tokenize(query).is_empty() {
        return Err(ApiError::BadRequest(
            "query parameter `q` contains no searchable words".to_string(),
        ));
    }

    let max_k = state.config.max_top_k;
    let k = params.k.unwrap_or(state.config.default_top_k);
    if k == 0 || k > max_k {
        return Err(ApiError::BadRequest(format!(
            "query parameter `k` must be between 1 and {}",
            max_k
        )));
    }

    let results = state.index.read()?.search(query, k);
    Ok(web::Json(SearchResponse {
        query: query.to_string(),
        k,
        results,
    }))
}

#[get("/documents/{id}")]
async fn get_document(
    state: web::Data<AppState>,
    id: web::Path<i64>,
) -> Result<web::Json<Document>, ApiError> {
    let id = id.into_inner();
    let document = state.storage.lock()?.get_document(id)?;
    document
        .map(web::Json)
        .ok_or_else(|| ApiError::NotFound(format!("document {} not found", id)))
}

/// Register all HTTP routes. Shared between `main.rs` and tests so both use identical wiring.
///
/// The extractor configs make malformed input (bad JSON, `k=abc`, `/documents/abc`) return the
/// same JSON error shape as every other error, instead of actix's default plain-text responses.
pub fn configure_routes(cfg: &mut web::ServiceConfig) {
    cfg.app_data(
        web::JsonConfig::default()
            .limit(MAX_JSON_BODY_BYTES)
            .error_handler(|err, _req| {
                ApiError::BadRequest(format!("invalid JSON body: {}", err)).into()
            }),
    )
    .app_data(web::QueryConfig::default().error_handler(|err, _req| {
        ApiError::BadRequest(format!("invalid query parameters: {}", err)).into()
    }))
    .app_data(web::PathConfig::default().error_handler(|err, _req| {
        ApiError::BadRequest(format!("invalid path parameter: {}", err)).into()
    }))
    .service(health)
    .service(ingest)
    .service(search)
    .service(get_document);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::core::chunker::chunk_text;
    use crate::storage::Storage;
    use actix_web::{http::StatusCode, test, App};

    #[actix_web::test]
    async fn health_endpoint_returns_ok_and_index_size() {
        let text = "Cuti tahunan 12 hari. Cuti sakit wajib disertai surat dokter.";
        let drafts = chunk_text(text, 30, 5);
        let mut storage = Storage::open_in_memory().unwrap();
        storage
            .replace_document("cuti.txt", "docs/cuti.txt", text, &drafts)
            .unwrap();
        let state = web::Data::new(AppState::load(Config::default(), storage).unwrap());

        let app = test::init_service(
            App::new()
                .app_data(state)
                .configure(configure_routes),
        )
        .await;

        let req = test::TestRequest::get().uri("/health").to_request();
        let resp = test::call_service(&app, req).await;

        assert_eq!(resp.status(), StatusCode::OK);

        let body: HealthResponse = test::read_body_json(resp).await;
        println!("\n[health] {:?}", body);
        assert_eq!(
            body,
            HealthResponse {
                status: "ok".to_string(),
                documents: 1,
                chunks: drafts.len(),
            }
        );
    }
}
