//! `/api/transfers` and `/api/serve` handlers.

use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;
use xandvault_core::db;
use xandvault_core::domain::{Transfer, TransferStatus};

use super::dto::StartInboundRequest;
use super::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::transfer_engine;

pub async fn list(State(state): State<AppState>) -> ApiResult<Json<Vec<Transfer>>> {
    Ok(Json(db::list_transfers(state.pool()).await?))
}

pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Transfer>> {
    let t = db::get_transfer(state.pool(), &id)
        .await?
        .ok_or_else(|| ApiError::not_found("transfer not found"))?;
    Ok(Json(t))
}

/// Peer-facing endpoint: start an inbound transfer pulling a game from the
/// given webdav source into local storage.
pub async fn create_inbound(
    State(state): State<AppState>,
    Json(req): Json<StartInboundRequest>,
) -> ApiResult<Json<Transfer>> {
    let t = transfer_engine::start_inbound(&state, req)
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok(Json(t))
}

#[derive(Debug, Deserialize)]
pub struct ProgressBody {
    pub bytes_done: i64,
}

/// Allow a peer to push progress updates for a transfer it initiated on us.
pub async fn progress(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ProgressBody>,
) -> ApiResult<Json<serde_json::Value>> {
    db::update_transfer_progress(state.pool(), &id, body.bytes_done).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn cancel(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let t = db::get_transfer(state.pool(), &id)
        .await?
        .ok_or_else(|| ApiError::not_found("transfer not found"))?;
    if t.status.is_terminal() {
        return Err(ApiError::bad_request("transfer already finished"));
    }
    db::update_transfer_status(
        state.pool(),
        &id,
        TransferStatus::Cancelled,
        Some("cancelled by user"),
    )
    .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Delete a single finished (completed/failed/cancelled) transfer's history
/// entry. No-ops with a 400 if the transfer is still active. When the deleted
/// entry was a failed/cancelled transfer, its leftover staging directory is
/// reclaimed too (unless another transfer for the same game is still running).
pub async fn delete_entry(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    // Look the entry up before deleting so we know which game's abandoned
    // staging directory (if any) to reclaim afterwards.
    let entry = db::get_transfer(state.pool(), &id).await?;
    let deleted = db::delete_transfer(state.pool(), &id).await?;
    if !deleted {
        return Err(ApiError::bad_request(
            "transfer not found or still in progress — cancel it first",
        ));
    }
    if let Some(t) = entry {
        if matches!(t.status, TransferStatus::Failed | TransferStatus::Cancelled) {
            transfer_engine::cleanup_staging_for_game(&state, &t.game_id).await;
        }
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Clear every finished (completed/failed/cancelled) transfer's history in
/// one go. Active transfers are left untouched, as are any staging directories
/// they might still be resuming into. Failed/cancelled entries' leftover
/// staging directories are reclaimed.
pub async fn clear_finished(
    State(state): State<AppState>,
) -> ApiResult<Json<serde_json::Value>> {
    // Capture the game ids of failed/cancelled transfers before they're wiped
    // from history, so their abandoned partial copies can be reclaimed after.
    let reclaim: Vec<String> = db::list_transfers(state.pool())
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|t| matches!(t.status, TransferStatus::Failed | TransferStatus::Cancelled))
        .map(|t| t.game_id)
        .collect();
    let cleared = db::clear_terminal_transfers(state.pool()).await?;
    for game_id in reclaim {
        transfer_engine::cleanup_staging_for_game(&state, &game_id).await;
    }
    Ok(Json(serde_json::json!({ "ok": true, "cleared": cleared })))
}

pub async fn stop_serve(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    transfer_engine::stop_serve(&state, &id)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(serde_json::json!({ "ok": true })))
}
