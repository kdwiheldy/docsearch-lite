use actix_web::{middleware::Logger, web, App, HttpServer};
use docsearch_lite::api::configure_routes;
use docsearch_lite::config::Config;
use docsearch_lite::state::AppState;
use docsearch_lite::storage::Storage;

/// Turn any startup error into an `io::Error` so `main` exits cleanly (code 1) with a message.
fn startup_error(err: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(err.to_string())
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    // Load .env if present (missing .env is fine; defaults or real env vars take over).
    dotenvy::dotenv().ok();
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("info"));

    let config = Config::from_env().map_err(startup_error)?;
    let bind_addr = config.bind_address();

    // Open SQLite and rebuild the in-memory BM25 index from it, so data survives restarts.
    let storage = Storage::open(&config.database_path).map_err(startup_error)?;
    let database_path = config.database_path.display().to_string();
    let state = AppState::load(config, storage).map_err(startup_error)?;
    let (documents, chunks) = state.counts().map_err(startup_error)?;
    log::info!(
        "Loaded {} documents / {} chunks from {}",
        documents,
        chunks,
        database_path
    );

    let state = web::Data::new(state);
    log::info!("Starting DocSearch Lite on http://{}", bind_addr);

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
