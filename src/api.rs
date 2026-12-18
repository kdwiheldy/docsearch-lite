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
    HttpResponse::Ok().json(HealthResponse {
        status: "ok".to_string(),
        documents: state.documents_count,
        chunks: state.chunks_count,
    })
}

/// Register all HTTP routes. Shared between `main.rs` and tests so both use identical wiring.
pub fn configure_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(health);
}

#[cfg(test)]
mod tests {
    use super::*;
    use actix_web::{http::StatusCode, test, App};

    #[actix_web::test]
    async fn health_endpoint_returns_ok_and_index_size() {
        let state = web::Data::new(AppState {
            documents_count: 3,
            chunks_count: 12,
        });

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
        assert_eq!(
            body,
            HealthResponse {
                status: "ok".to_string(),
                documents: 3,
                chunks: 12,
            }
        );
    }
}
