//! REST API surface for a XandVault node.

mod covers;
pub mod dto;
pub mod error;
mod folders;
pub(crate) mod games;
mod peers;
mod settings;
mod storage;
mod transfers;

use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde_json::json;
use tower_http::cors::CorsLayer;

use crate::state::AppState;

/// Cover/hero uploads: generous enough for a high-res hero shot, small
/// enough to not be a DoS vector. Scoped to just this route — every other
/// endpoint exchanges small JSON payloads and doesn't need it.
const MAX_IMAGE_UPLOAD_BYTES: usize = 25 * 1024 * 1024;

/// Starting a transfer embeds the *entire* file manifest (one entry per
/// file, path + size + BLAKE3 hash) plus any cover/hero art as base64 —
/// for a big, many-file title (AAA games routinely ship tens of thousands
/// of small asset files) that easily blows past Axum's 2MB default body
/// limit, well before the actual game bytes are ever touched (those move
/// over WebDAV/rclone separately and are unaffected by this limit). Scoped
/// to just this route for the same reason as the image upload cap above.
const MAX_TRANSFER_START_BYTES: usize = 256 * 1024 * 1024;

/// Build the full application router (API + static dashboard).
pub fn router(state: AppState, web_dir: std::path::PathBuf) -> Router {
    let api = Router::new()
        // Games
        .route("/games", get(games::list))
        .route("/games/import", post(games::import))
        .route(
            "/games/{id}",
            get(games::get).patch(games::update).delete(games::delete_entry),
        )
        .route("/games/{id}/manifest", get(games::manifest))
        .route("/games/{id}/enrich", post(games::enrich))
        .route("/games/{id}/apply-metadata", post(games::apply_metadata))
        .route(
            "/games/{id}/image/{kind}",
            // `Multipart` defaults to a 2MB body cap — too small for a lot
            // of cover/hero art (SteamGridDB heroes alone often run 2-5MB+),
            // so raise it just for this route.
            post(games::upload_image).layer(DefaultBodyLimit::max(MAX_IMAGE_UPLOAD_BYTES)),
        )
        .route("/games/{id}/archive", post(games::archive))
        .route("/games/{id}/restore", post(games::restore))
        .route("/games/{id}/install", post(games::install))
        .route("/games/{id}/serve", post(games::serve))
        .route("/games/{id}/files", delete(games::delete_files))
        .route("/installers/state", get(games::installers_state))
        // Covers: one background scan over every game (Steam, keyless)
        .route("/covers/scan", get(covers::status).post(covers::start))
        // Metadata: search providers for candidates to apply to a game
        .route("/metadata/search", post(games::search_metadata))
        // Marketplace: aggregated local + peers catalog
        .route("/catalog", get(games::catalog))
        // Transfers
        .route(
            "/transfers",
            get(transfers::list)
                .post(transfers::create_inbound)
                .layer(DefaultBodyLimit::max(MAX_TRANSFER_START_BYTES)),
        )
        .route("/transfers/clear", post(transfers::clear_finished))
        .route(
            "/transfers/{id}",
            get(transfers::get).delete(transfers::delete_entry),
        )
        .route("/transfers/{id}/progress", patch_progress())
        .route("/transfers/{id}/cancel", post(transfers::cancel))
        // Serve lifecycle
        .route("/serve/{id}/stop", post(transfers::stop_serve))
        // Peers
        .route("/peers", get(peers::list).post(peers::create))
        .route("/peers/{id}", delete(peers::delete_entry))
        .route("/peers/{id}/pull", post(peers::pull))
        // Folders
        .route("/folders", get(folders::list).post(folders::create))
        .route("/folders/{id}", delete(folders::delete_entry))
        .route("/scan", post(folders::scan))
        // Settings
        .route("/settings", get(settings::get).put(settings::update))
        // Storage: local fixed-drive capacity/usage
        .route("/storage", get(storage::usage))
        .layer(middleware::from_fn_with_state(state.clone(), auth))
        .with_state(state.clone());

    let public = Router::new()
        .route("/health", get(health))
        // Unauthenticated so it can be used directly as an `<img src>` (both
        // from this node's own dashboard and from a peer's browser/app).
        .route("/games/{id}/image/{kind}", get(games::serve_image))
        .with_state(state);

    let static_files = tower_http::services::ServeDir::new(&web_dir)
        .fallback(tower_http::services::ServeFile::new(web_dir.join("index.html")));

    Router::new()
        .nest("/api", api.merge(public))
        .fallback_service(static_files)
        .layer(CorsLayer::permissive())
}

fn patch_progress() -> axum::routing::MethodRouter<AppState> {
    axum::routing::patch(transfers::progress)
}

async fn health() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok", "service": "xandvault-node" }))
}

/// Bearer-token auth middleware. Compares the `Authorization: Bearer <token>`
/// header against this node's configured `api_token`.
async fn auth(
    State(state): State<AppState>,
    req: Request<axum::body::Body>,
    next: Next,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let cfg = state.config_snapshot().await;
    let provided = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(str::trim);

    match provided {
        Some(token) if token == cfg.api_token => Ok(next.run(req).await),
        _ => Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid or missing bearer token" })),
        )),
    }
}
