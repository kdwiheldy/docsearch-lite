use actix_web::{get, web, HttpResponse};
use serde::{Deserialize, Serialize};

use crate::state::AppState;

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

/// Register all HTTP routes. Shared between `main.rs` and tests so both use identical wiring.
pub fn configure_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(health);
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
