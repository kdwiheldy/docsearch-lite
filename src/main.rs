use actix_web::{middleware::Logger, web, App, HttpServer};
use docsearch_lite::api::configure_routes;
use docsearch_lite::config::Config;
use docsearch_lite::state::AppState;

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    // Load .env if present (missing .env is fine; defaults or real env vars take over).
    dotenvy::dotenv().ok();
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("info"));

    let config = Config::from_env().map_err(|err| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, err.to_string())
    })?;

    let bind_addr = config.bind_address();
    log::info!("Starting DocSearch Lite on http://{}", bind_addr);

    let state = web::Data::new(AppState::default());

    HttpServer::new(move || {
        App::new()
            .wrap(Logger::default())
            .app_data(state.clone())
            .configure(configure_routes)
    })
    .bind(&bind_addr)?
    .run()
    .await
}
