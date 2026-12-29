//! `/api/covers/scan`: find a cover for every game in one go.
//!
//! Each game is looked up on the Steam store (keyless, see
//! [`xandvault_core::metadata::steam_portrait_cover`]) and its portrait
//! cover is downloaded to this node's image directory, as a manual upload
//! would be. Games Steam has no confident match for are listed as missing;
//! the dashboard offers a Google Images search for those, run in the
//! user's own browser. The scan runs in the background and reports progress
//! through `GET /api/covers/scan`.
//!
//! With `details: true` the scan also fills in the description, genres,
//! developers, publishers, year and hero (see
//! [`xandvault_core::metadata::find_details`]). The Installers page uses it.

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use xandvault_core::db;
use xandvault_core::domain::{Game, GameKind};
use xandvault_core::metadata::EnrichedMetadata;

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
    /// Only look at entries of this kind. Left out: every entry.
    #[serde(default)]
    pub kind: Option<GameKind>,
    /// Also fill in text and hero art, not just the cover.
    #[serde(default)]
    pub details: bool,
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
    pub kind: Option<GameKind>,
    pub details: bool,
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

fn is_blank(value: &Option<String>) -> bool {
    value.as_deref().map_or(true, |v| v.trim().is_empty())
}

/// Which games a scan looks at.
pub(crate) fn games_to_scan(games: Vec<Game>, req: &CoverScanRequest) -> Vec<Game> {
    games
        .into_iter()
        .filter(|g| req.kind.map_or(true, |k| g.kind == k))
        .filter(|g| {
            req.replace_existing
                || is_blank(&g.cover_image_path)
                || (req.details && is_blank(&g.description))
        })
        .collect()
}

/// Copy scanned text into `game`: only into empty fields, unless `replace`.
fn fill_text(game: &mut Game, meta: EnrichedMetadata, replace: bool) {
    if meta.description.is_some() && (replace || is_blank(&game.description)) {
        game.description = meta.description;
    }
    for (field, found) in [
        (&mut game.genres, meta.genres),
        (&mut game.developers, meta.developers),
        (&mut game.publishers, meta.publishers),
    ] {
        if !found.is_empty() && (replace || field.is_empty()) {
            *field = found;
        }
    }
    if meta.release_year.is_some() && (replace || game.release_year.is_none()) {
        game.release_year = meta.release_year;
    }
}

pub async fn status() -> Json<CoverScanStatus> {
    Json(with_status(|s| s.clone()))
}

pub async fn start(
    State(state): State<AppState>,
    body: Option<Json<CoverScanRequest>>,
) -> ApiResult<(StatusCode, Json<CoverScanStatus>)> {
    let req = body.map(|Json(r)| r).unwrap_or_default();
    let games = games_to_scan(db::list_games(state.pool()).await?, &req);

    let started = with_status(|s| {
        if s.running {
            return None;
        }
        *s = CoverScanStatus {
            running: true,
            replace_existing: req.replace_existing,
            kind: req.kind,
            details: req.details,
            started_at: Some(Utc::now()),
            total: games.len(),
            ..Default::default()
        };
        Some(s.clone())
    })
    .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "a cover scan is already running"))?;

    tokio::spawn(run_scan(state, games, req));
    Ok((StatusCode::ACCEPTED, Json(started)))
}

async fn run_scan(state: AppState, games: Vec<Game>, req: CoverScanRequest) {
    let cfg = state.config_snapshot().await;
    let image_dir = cfg.image_dir();
    for (i, game) in games.iter().enumerate() {
        if i > 0 {
            tokio::time::sleep(PAUSE_BETWEEN_GAMES).await;
        }
        with_status(|s| s.current = Some(game.title.clone()));
        let outcome = if req.details {
            let key = cfg.sgdb_api_key.as_deref();
            scan_details(&state, &image_dir, game, key, req.replace_existing).await
        } else {
            scan_one(&state, &image_dir, game).await
        };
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

    let Some(path) = store_first(state, image_dir, &game.id, "cover", &cover.urls).await else {
        return Ok(false);
    };
    let mut current = reload(state, &game.id).await?;
    current.cover_image_path = Some(path);
    save(state, current).await?;
    Ok(true)
}

/// Longest wait for one full lookup (several requests to two providers).
const DETAILS_TIMEOUT: Duration = Duration::from_secs(90);

/// Like [`scan_one`], but fills in text and hero art as well. `Ok(false)`
/// when no provider knows the game.
async fn scan_details(
    state: &AppState,
    image_dir: &std::path::Path,
    game: &Game,
    sgdb_key: Option<&str>,
    replace: bool,
) -> Result<bool, String> {
    let details = tokio::time::timeout(
        DETAILS_TIMEOUT,
        xandvault_core::metadata::find_details(&game.title, sgdb_key),
    )
    .await
    .map_err(|_| "metadata lookup timed out".to_string())?
    .map_err(|e| format!("metadata lookup failed: {e}"))?;
    let Some(details) = details else {
        return Ok(false);
    };

    let mut cover = None;
    if replace || is_blank(&game.cover_image_path) {
        cover = store_first(state, image_dir, &game.id, "cover", &details.covers).await;
    }
    let mut hero = None;
    if replace || is_blank(&game.hero_image_path) {
        hero = store_first(state, image_dir, &game.id, "hero", &details.heroes).await;
    }

    let mut current = reload(state, &game.id).await?;
    fill_text(&mut current, details.meta, replace);
    if cover.is_some() {
        current.cover_image_path = cover;
    }
    if hero.is_some() {
        current.hero_image_path = hero;
    }
    save(state, current).await?;
    Ok(true)
}

/// Download the first of `urls` that works; returns the served image path.
async fn store_first(
    state: &AppState,
    image_dir: &std::path::Path,
    game_id: &str,
    kind: &str,
    urls: &[String],
) -> Option<String> {
    for url in urls {
        let stored = tokio::time::timeout(
            STEP_TIMEOUT,
            download_and_store_image(state.http(), image_dir, game_id, kind, url),
        )
        .await
        .ok()
        .flatten();
        if stored.is_some() {
            return stored;
        }
    }
    None
}

/// Read the game again: it may have been edited while the scan ran.
async fn reload(state: &AppState, id: &str) -> Result<Game, String> {
    db::get_game(state.pool(), id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "game was removed during the scan".to_string())
}

async fn save(state: &AppState, mut game: Game) -> Result<(), String> {
    game.updated_at = Utc::now();
    db::upsert_game(state.pool(), &game)
        .await
        .map_err(|e| e.to_string())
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
        assert_eq!(ids(games_to_scan(games, &CoverScanRequest::default())), ["a", "c"]);
    }

    #[test]
    fn replace_existing_takes_every_game() {
        let games = vec![game("a", None), game("b", Some("/api/games/b/image/cover"))];
        let replace = CoverScanRequest { replace_existing: true, ..Default::default() };
        assert_eq!(ids(games_to_scan(games, &replace)), ["a", "b"]);
    }

    #[test]
    fn details_scan_of_installers_takes_those_missing_a_cover_or_text() {
        let installer = |id: &str, cover: Option<&str>, text: Option<&str>| {
            let mut g = game(id, cover);
            g.kind = GameKind::Installer;
            g.description = text.map(String::from);
            g
        };
        let games = vec![
            game("installed", None),
            installer("bare", None, None),
            installer("no-text", Some("/x"), None),
            installer("complete", Some("/x"), Some("text")),
        ];
        let req = CoverScanRequest {
            kind: Some(GameKind::Installer),
            details: true,
            ..Default::default()
        };
        assert_eq!(ids(games_to_scan(games, &req)), ["bare", "no-text"]);
    }

    #[test]
    fn scanned_text_never_overwrites_hand_edits_unless_asked() {
        let meta = EnrichedMetadata {
            description: Some("from Steam".into()),
            genres: vec!["Action".into()],
            release_year: Some(2014),
            ..Default::default()
        };
        let mut g = game("a", None);
        g.description = Some("mine".into());
        fill_text(&mut g, meta.clone(), false);
        assert_eq!(g.description.as_deref(), Some("mine"));
        assert_eq!((g.genres.clone(), g.release_year), (vec!["Action".to_string()], Some(2014)));
        fill_text(&mut g, meta, true);
        assert_eq!(g.description.as_deref(), Some("from Steam"));
    }
}
