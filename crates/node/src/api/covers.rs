//! `/api/covers/scan`: find a cover for every game in one go.
//!
//! Each game is looked up on the Steam store (keyless, see
//! [`xandvault_core::metadata::steam_portrait_cover`]) and its portrait
//! cover is downloaded to this node's image directory, as a manual upload
//! would be. Games Steam has no confident match for are listed as missing;
//! the dashboard offers a Google Images search for those, run in the
//! user's own browser. The scan runs in the background and reports progress
//! through `GET /api/covers/scan`.

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use xandvault_core::db;
use xandvault_core::domain::Game;

use super::error::{ApiError, ApiResult};
use super::games::download_and_store_image;
use crate::state::AppState;

/// Longest wait for one Steam lookup or one image download.
const STEP_TIMEOUT: Duration = Duration::from_secs(30);
/// Pause between games, to stay well inside the Steam store's rate limit.
const PAUSE_BETWEEN_GAMES: Duration = Duration::from_millis(700);

#[derive(Debug, Clone, Deserialize, Default)]
pub struct CoverScanRequest {
    /// Also look up games that already have a cover (and replace it when
    /// Steam has one). Off by default so picked covers are never touched.
    #[serde(default)]
    pub replace_existing: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct GameRef {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct FailedGame {
    pub id: String,
    pub title: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct CoverScanStatus {
    pub running: bool,
    pub replace_existing: bool,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    /// Games this scan looks at.
    pub total: usize,
    pub done: usize,
    /// Title being looked up right now.
    pub current: Option<String>,
    /// Games that got a Steam cover.
    pub found: Vec<GameRef>,
    /// Games Steam has no match for: candidates for a Google Images search.
    pub missing: Vec<GameRef>,
    /// Games whose lookup or download failed (network, timeout).
    pub failed: Vec<FailedGame>,
}

fn status_cell() -> &'static Mutex<CoverScanStatus> {
    static STATUS: OnceLock<Mutex<CoverScanStatus>> = OnceLock::new();
    STATUS.get_or_init(|| Mutex::new(CoverScanStatus::default()))
}

fn with_status<R>(f: impl FnOnce(&mut CoverScanStatus) -> R) -> R {
    let mut guard = status_cell().lock().unwrap_or_else(|p| p.into_inner());
    f(&mut guard)
}

/// Which games a scan looks at.
pub(crate) fn games_to_scan(games: Vec<Game>, replace_existing: bool) -> Vec<Game> {
    games
        .into_iter()
        .filter(|g| {
            replace_existing
                || g.cover_image_path
                    .as_deref()
                    .map_or(true, |p| p.trim().is_empty())
        })
        .collect()
}

pub async fn status() -> Json<CoverScanStatus> {
    Json(with_status(|s| s.clone()))
}

pub async fn start(
    State(state): State<AppState>,
    body: Option<Json<CoverScanRequest>>,
) -> ApiResult<(StatusCode, Json<CoverScanStatus>)> {
    let req = body.map(|Json(r)| r).unwrap_or_default();
    let games = games_to_scan(db::list_games(state.pool()).await?, req.replace_existing);

    let started = with_status(|s| {
        if s.running {
            return None;
        }
        *s = CoverScanStatus {
            running: true,
            replace_existing: req.replace_existing,
            started_at: Some(Utc::now()),
            total: games.len(),
            ..Default::default()
        };
        Some(s.clone())
    })
    .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "a cover scan is already running"))?;

    tokio::spawn(run_scan(state, games));
    Ok((StatusCode::ACCEPTED, Json(started)))
}

async fn run_scan(state: AppState, games: Vec<Game>) {
    let image_dir = state.config_snapshot().await.image_dir();
    for (i, game) in games.iter().enumerate() {
        if i > 0 {
            tokio::time::sleep(PAUSE_BETWEEN_GAMES).await;
        }
        with_status(|s| s.current = Some(game.title.clone()));
        let outcome = scan_one(&state, &image_dir, game).await;
        let game_ref = GameRef {
            id: game.id.clone(),
            title: game.title.clone(),
        };
        with_status(|s| {
            match outcome {
                Ok(true) => s.found.push(game_ref),
                Ok(false) => s.missing.push(game_ref),
                Err(error) => s.failed.push(FailedGame {
                    id: game_ref.id,
                    title: game_ref.title,
                    error,
                }),
            }
            s.done += 1;
        });
    }
    with_status(|s| {
        s.running = false;
        s.current = None;
        s.finished_at = Some(Utc::now());
    });
}

/// `Ok(true)`: cover stored. `Ok(false)`: Steam has no match or no portrait
/// cover for it. `Err`: the lookup or the database write failed.
async fn scan_one(
    state: &AppState,
    image_dir: &std::path::Path,
    game: &Game,
) -> Result<bool, String> {
    let lookup = tokio::time::timeout(
        STEP_TIMEOUT,
        xandvault_core::metadata::steam_portrait_cover(&game.title),
    )
    .await
    .map_err(|_| "Steam lookup timed out".to_string())?
    .map_err(|e| format!("Steam lookup failed: {e}"))?;
    let Some(cover) = lookup else {
        return Ok(false);
    };

    for url in &cover.urls {
        let stored = tokio::time::timeout(
            STEP_TIMEOUT,
            download_and_store_image(state.http(), image_dir, &game.id, "cover", url),
        )
        .await
        .ok()
        .flatten();
        if let Some(path) = stored {
            // Re-read: the game may have been edited while the scan ran.
            let mut current = db::get_game(state.pool(), &game.id)
                .await
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "game was removed during the scan".to_string())?;
            current.cover_image_path = Some(path);
            current.updated_at = Utc::now();
            db::upsert_game(state.pool(), &current)
                .await
                .map_err(|e| e.to_string())?;
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(id: &str, cover: Option<&str>) -> Game {
        let mut g: Game = serde_json::from_value(serde_json::json!({
            "id": id, "title": id, "folder_path": "", "size_bytes": 0, "file_count": 0,
            "manifest_hash": null, "location": "local", "remote_peer_id": null,
            "cover_image_path": null, "hero_image_path": null, "description": null,
            "genres": [], "developers": [], "publishers": [], "release_year": null,
            "added_at": "2026-12-06T00:00:00Z", "updated_at": "2026-12-06T00:00:00Z"
        }))
        .expect("valid game json");
        g.cover_image_path = cover.map(String::from);
        g
    }

    fn ids(games: Vec<Game>) -> Vec<String> {
        games.into_iter().map(|g| g.id).collect()
    }

    #[test]
    fn default_scan_takes_only_games_without_a_cover() {
        let games = vec![game("a", None), game("b", Some("/api/games/b/image/cover")), game("c", Some(" "))];
        assert_eq!(ids(games_to_scan(games, false)), ["a", "c"]);
    }

    #[test]
    fn replace_existing_takes_every_game() {
        let games = vec![game("a", None), game("b", Some("/api/games/b/image/cover"))];
        assert_eq!(ids(games_to_scan(games, true)), ["a", "b"]);
    }
}
