//! XandVault node: a symmetric storage/archive service that moves game
//! folders between machines with checksum-verified, resumable transfers.

mod api;
mod config;
mod fs_ready;
mod state;
mod transfer_engine;

use std::path::PathBuf;

use anyhow::{Context, Result};
use config::NodeConfig;
use state::AppState;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cfg = NodeConfig::load_or_init().context("Failed to load config")?;
    tracing::info!("XandVault node '{}' starting", cfg.node_name);
    tracing::info!("data dir: {}", cfg.data_dir.display());
    tracing::info!("storage root: {}", cfg.storage_root);
    tracing::info!("api token: {}", cfg.api_token);

    // Ensure key directories exist.
    std::fs::create_dir_all(&cfg.storage_root).ok();
    std::fs::create_dir_all(cfg.image_dir()).ok();

    let db_path = cfg.db_path();
    let db_path_str = db_path.to_string_lossy().to_string();
    let pool = xandvault_core::db::open(&db_path_str)
        .await
        .context("Failed to open catalog database")?;

    let bind_addr = cfg.bind_addr.clone();
    let state = AppState::new(cfg, pool);

    // Recover from any interrupted transfers before serving requests.
    if let Err(e) = transfer_engine::reconcile_on_startup(&state).await {
        tracing::warn!("startup reconciliation failed: {e:#}");
    }

    let web_dir = resolve_web_dir();
    tracing::info!("serving dashboard from {}", web_dir.display());

    let app = api::router(state, web_dir);

    let listener = tokio::net::TcpListener::bind(&bind_addr)
        .await
        .with_context(|| format!("Failed to bind {bind_addr}"))?;
    tracing::info!("listening on http://{bind_addr}");
    axum::serve(listener, app)
        .await
        .context("server error")?;
    Ok(())
}

/// Resolve where the built dashboard static files live. Honors
/// `XANDVAULT_WEB_DIR`, then a `web` folder next to the binary, then the dev
/// path under the crate.
fn resolve_web_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("XANDVAULT_WEB_DIR") {
        return PathBuf::from(dir);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("web");
            if candidate.is_dir() {
                return candidate;
            }
        }
    }
    // Dev fallback: crates/node/web/dist relative to the manifest.
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("web/dist")
}
