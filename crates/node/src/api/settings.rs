//! `/api/settings` handlers.

use axum::extract::State;
use axum::Json;
use xandvault_core::rclone;

use super::dto::{SettingsView, UpdateSettingsRequest};
use super::error::ApiResult;
use crate::state::AppState;

pub async fn get(State(state): State<AppState>) -> ApiResult<Json<SettingsView>> {
    let cfg = state.config_snapshot().await;
    let (rclone_ok, rclone_version) = match rclone::version(&cfg.rclone_path).await {
        Ok(v) => (true, Some(v)),
        Err(_) => (false, None),
    };
    Ok(Json(SettingsView {
        node_name: cfg.node_name,
        bind_addr: cfg.bind_addr,
        advertised_host: cfg.advertised_host,
        webdav_port: cfg.webdav_port,
        storage_root: cfg.storage_root,
        rclone_path: cfg.rclone_path,
        api_token: cfg.api_token,
        sgdb_api_key: cfg.sgdb_api_key,
        rclone_ok,
        rclone_version,
    }))
}

pub async fn update(
    State(state): State<AppState>,
    Json(req): Json<UpdateSettingsRequest>,
) -> ApiResult<Json<SettingsView>> {
    {
        let mut cfg = state.inner().config.write().await;
        if let Some(v) = req.node_name {
            cfg.node_name = v;
        }
        if let Some(v) = req.advertised_host {
            cfg.advertised_host = v;
        }
        if let Some(v) = req.webdav_port {
            cfg.webdav_port = v;
        }
        if let Some(v) = req.storage_root {
            std::fs::create_dir_all(&v).ok();
            cfg.storage_root = v;
        }
        if let Some(v) = req.rclone_path {
            cfg.rclone_path = v;
        }
        if req.sgdb_api_key.is_some() {
            cfg.sgdb_api_key = req.sgdb_api_key.filter(|s| !s.trim().is_empty());
        }
        cfg.save()
            .map_err(|e| super::error::ApiError::internal(e.to_string()))?;
    }
    get(State(state)).await
}
