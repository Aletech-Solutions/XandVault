//! `/api/folders` handlers + `/api/scan`.

use std::path::PathBuf;

use axum::extract::{Path, State};
use axum::Json;
use chrono::Utc;
use uuid::Uuid;
use xandvault_core::db;
use xandvault_core::domain::{FolderKind, Game, GameLocation, WatchedFolder};
use xandvault_core::scanner;

use super::dto::CreateFolderRequest;
use super::error::ApiResult;
use crate::state::AppState;

pub async fn list(State(state): State<AppState>) -> ApiResult<Json<Vec<WatchedFolder>>> {
    Ok(Json(db::list_folders(state.pool()).await?))
}

pub async fn create(
    State(state): State<AppState>,
    Json(req): Json<CreateFolderRequest>,
) -> ApiResult<Json<WatchedFolder>> {
    let folder = WatchedFolder {
        id: Uuid::new_v4().to_string(),
        path: req.path,
        enabled: req.enabled,
        kind: req.kind,
    };
    db::create_folder(state.pool(), &folder).await?;
    Ok(Json(folder))
}

pub async fn delete_entry(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    db::delete_folder(state.pool(), &id).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Scan all enabled watched folders and upsert new entries into the catalog.
/// A `games` folder yields one entry per subdirectory with a launchable
/// executable; an `installers` folder yields non-empty subdirectories plus
/// loose installer files. Returns the number of newly added games.
pub async fn scan(State(state): State<AppState>) -> ApiResult<Json<serde_json::Value>> {
    let folders = db::list_folders(state.pool()).await?;
    let roots: Vec<(PathBuf, FolderKind)> = folders
        .iter()
        .filter(|f| f.enabled)
        .map(|f| (PathBuf::from(&f.path), f.kind))
        .collect();

    // Run the (blocking) filesystem walk off the async runtime.
    let scanned = tokio::task::spawn_blocking(move || {
        let mut all = Vec::new();
        for (root, kind) in &roots {
            match kind {
                FolderKind::Games => all.extend(scanner::scan_folder(root, true)),
                FolderKind::Installers => all.extend(scanner::scan_installers_folder(root)),
            }
        }
        all
    })
    .await
    .map_err(|e| super::error::ApiError::internal(format!("scan task panicked: {e}")))?;

    let mut added = 0usize;
    let now = Utc::now();
    for s in scanned {
        if db::get_game_by_path(state.pool(), &s.folder_path)
            .await?
            .is_some()
        {
            continue;
        }
        let game = Game {
            id: Uuid::new_v4().to_string(),
            title: s.title,
            folder_path: s.folder_path,
            size_bytes: s.size_bytes as i64,
            file_count: s.file_count as i64,
            manifest_hash: None,
            location: GameLocation::Local,
            remote_peer_id: None,
            cover_image_path: None,
            hero_image_path: None,
            description: None,
            genres: Vec::new(),
            developers: Vec::new(),
            publishers: Vec::new(),
            release_year: None,
            kind: s.kind,
            added_at: now,
            updated_at: now,
        };
        db::upsert_game(state.pool(), &game).await?;
        added += 1;
    }

    Ok(Json(serde_json::json!({ "added": added })))
}
