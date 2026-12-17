use anyhow::Context;
use api::{auth::Jwt, router, AppState, Config};
use infra::{crypto::Crypto, process::Settings, Ctx};
use integrations::Integrations;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // `api openapi` → 스펙을 stdout으로 (DB 없이 동작)
    if std::env::args().nth(1).as_deref() == Some("openapi") {
        println!("{}", api::openapi::spec().to_pretty_json()?);
        return Ok(());
    }

    let json_logs = std::env::var("LOG_FORMAT").as_deref() == Ok("json");
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,tower_http=info"));
    if json_logs {
        tracing_subscriber::fmt()
            .json()
            .with_env_filter(filter)
            .init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }

    let database_url =
        std::env::var("DATABASE_URL").context("DATABASE_URL 환경 변수가 필요해요")?;
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);
    let config = Config {
        cors_origins: std::env::var("CORS_ORIGINS")
            .unwrap_or_else(|_| "http://localhost:5173".into())
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
    };

    let pool = infra::db::connect(&database_url).await?;
    if std::env::var("RUN_MIGRATIONS").as_deref() != Ok("false") {
        infra::db::migrate(&pool).await?;
    }

    let ext = Integrations::from_env()?;
    tracing::info!(
        payments = ext.payments.info().provider,
        messaging = ext.messenger.info().provider,
        "integrations"
    );
    let ctx = Ctx::new(pool, Crypto::from_env()?, ext, Settings::from_env());
    let app = router(AppState::new(ctx, Jwt::from_env()?), &config);
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    tracing::info!(port, "api listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
