//! `/api/games` handlers.

use axum::extract::{Multipart, Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Json;
use xandvault_core::db;
use xandvault_core::domain::{Game, GameKind, GameLocation};
use xandvault_core::manifest::Manifest;

use super::dto::{
    ApplyMetadataRequest, ArchiveRequest, CatalogEntry, EnrichRequest, ImportGameRequest,
    SearchMetadataRequest, UpdateGameRequest,
};
use super::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::transfer_engine;

pub(crate) const IMAGE_KINDS: [&str; 2] = ["cover", "hero"];
const ALLOWED_IMAGE_EXTS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];

/// `?kind=` of `GET /api/games`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KindFilter {
    /// Playable games only. The default, because XandStation and older peers
    /// don't know installers and would offer them as ready-to-play games.
    #[default]
    Installed,
    Installer,
    All,
}

impl KindFilter {
    pub(crate) fn matches(self, kind: GameKind) -> bool {
        match self {
            KindFilter::Installed => kind == GameKind::Installed,
            KindFilter::Installer => kind == GameKind::Installer,
            KindFilter::All => true,
        }
    }
}

#[derive(Debug, Default, serde::Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub kind: KindFilter,
}

pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<Vec<Game>>> {
    let games = db::list_games(state.pool())
        .await?
        .into_iter()
        .filter(|g| !xandvault_core::scanner::is_staging_path(&g.folder_path))
        .filter(|g| query.kind.matches(g.kind))
        .collect();
    Ok(Json(games))
}

/// Aggregated marketplace view: this node's local catalog plus every
/// reachable peer's catalog, tagged with peer identity. Playable games only:
/// see [`KindFilter::Installed`].
pub async fn catalog(State(state): State<AppState>) -> ApiResult<Json<Vec<CatalogEntry>>> {
    let entries = transfer_engine::build_network_catalog(&state)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .into_iter()
        .filter(|e| e.game.kind == GameKind::Installed)
        .collect();
    Ok(Json(entries))
}

/// Register (or return the existing) catalog entry for an arbitrary local game
/// folder. Used by XandStation to hand off a game for archiving.
pub async fn import(
    State(state): State<AppState>,
    Json(req): Json<ImportGameRequest>,
) -> ApiResult<Json<Game>> {
    let folder = std::path::PathBuf::from(&req.folder_path);
    if !crate::fs_ready::wait_for_directory(&folder).await {
        let reason = if folder.exists() {
            "path exists but is not a directory"
        } else {
            "path does not exist on this node's filesystem (checked repeatedly for ~7.5s in case an external drive was waking up)"
        };
        return Err(ApiError::bad_request(format!(
            "folder does not exist: '{}' ({reason})",
            req.folder_path
        )));
    }
    if let Some(existing) = db::get_game_by_path(state.pool(), &req.folder_path).await? {
        return Ok(Json(existing));
    }
    let folder_c = folder.clone();
    let (size, count, _) =
        tokio::task::spawn_blocking(move || xandvault_core::scanner::summarize_dir(&folder_c))
            .await
            .map_err(|e| ApiError::internal(format!("summarize task panicked: {e}")))?;
    let title = req
        .title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| xandvault_core::scanner::clean_folder_title(&folder));
    let now = chrono::Utc::now();
    let game = Game {
        id: uuid::Uuid::new_v4().to_string(),
        title,
        folder_path: req.folder_path,
        size_bytes: size as i64,
        file_count: count as i64,
        manifest_hash: None,
        location: GameLocation::Local,
        remote_peer_id: None,
        cover_image_path: req.cover_image_path,
        hero_image_path: None,
        description: req.description,
        genres: req.genres,
        developers: req.developers,
        publishers: req.publishers,
        release_year: req.release_year,
        kind: GameKind::Installed,
        added_at: now,
        updated_at: now,
    };
    db::upsert_game(state.pool(), &game).await?;
    Ok(Json(game))
}

/// `PATCH /api/games/:id` — edit a game's details by hand (title, description,
/// genres, developers, publishers, release year). Fields left out stay as they are.
pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<UpdateGameRequest>,
) -> ApiResult<Json<Game>> {
    let mut game = db::get_game(state.pool(), &id)
        .await?
        .ok_or_else(|| ApiError::not_found("game not found"))?;
    fn clean_list(v: Vec<String>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for s in v.into_iter().map(|s| s.trim().to_string()) {
            if !s.is_empty() && !out.contains(&s) {
                out.push(s);
            }
        }
        out
    }
    if let Some(t) = req.title {
        let t = t.trim().to_string();
        if t.is_empty() {
            return Err(ApiError::bad_request("title must not be empty"));
        }
        game.title = t;
    }
    if let Some(d) = req.description {
        let d = d.trim().to_string();
        game.description = if d.is_empty() { None } else { Some(d) };
    }
    if let Some(v) = req.genres {
        game.genres = clean_list(v);
    }
    if let Some(v) = req.developers {
        game.developers = clean_list(v);
    }
    if let Some(v) = req.publishers {
        game.publishers = clean_list(v);
    }
    if let Some(y) = req.release_year {
        if y != 0 && !(1950..=2100).contains(&y) {
            return Err(ApiError::bad_request("release_year must be between 1950 and 2100 (0 clears it)"));
        }
        game.release_year = if y == 0 { None } else { Some(y) };
    }
    game.updated_at = chrono::Utc::now();
    db::upsert_game(state.pool(), &game).await?;
    Ok(Json(game))
}

pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Game>> {
    let game = db::get_game(state.pool(), &id)
        .await?
        .ok_or_else(|| ApiError::not_found("game not found"))?;
    Ok(Json(game))
}

pub async fn delete_entry(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    db::delete_game(state.pool(), &id).await?;
    let cfg = state.config_snapshot().await;
    cleanup_game_images(&cfg.image_dir(), &id);
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Build and return the BLAKE3 manifest for a local game.
pub async fn manifest(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Manifest>> {
    let game = db::get_game(state.pool(), &id)
        .await?
        .ok_or_else(|| ApiError::not_found("game not found"))?;
    if game.location != GameLocation::Local {
        return Err(ApiError::bad_request("game files are not local"));
    }
    let folder = std::path::PathBuf::from(&game.folder_path);
    let m = tokio::task::spawn_blocking(move || Manifest::build(&folder))
        .await
        .map_err(|e| ApiError::internal(format!("manifest task panicked: {e}")))?
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(m))
}

/// Enrich a game's metadata from Wikipedia + SteamGridDB (+ Steam fallback).
///
/// Art (`cover`/`hero`) is treated specially: if the game already has some
/// (whether custom-uploaded or from a prior enrich) it's left untouched
/// unless `force` is set, so a user-picked image never gets silently
/// clobbered by a routine metadata refresh. Text fields always refresh.
///
/// Cover/hero images are downloaded and stored on this node's own disk
/// (see [`apply_enriched_metadata`]) rather than left as a remote provider
/// URL, so the game's artwork keeps working over LAN with no internet
/// access at all — critical for a fully offline/LAN-only vault setup.
pub async fn enrich(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<EnrichRequest>,
) -> ApiResult<Json<Game>> {
    let cfg = state.config_snapshot().await;
    let mut game = db::get_game(state.pool(), &id)
        .await?
        .ok_or_else(|| ApiError::not_found("game not found"))?;

    let enriched = xandvault_core::metadata::enrich(&game.title, cfg.sgdb_api_key.as_deref())
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;

    apply_enriched_metadata(state.http(), &cfg.image_dir(), &mut game, enriched, req.force).await;
    db::upsert_game(state.pool(), &game).await?;
    Ok(Json(game))
}

/// Search a metadata provider by title and return candidate hits, mirroring
/// XandStation's search → pick → apply flow so the dashboard can let the user
/// choose exactly which result to pull instead of auto-picking a best match.
pub async fn search_metadata(
    State(state): State<AppState>,
    Json(req): Json<SearchMetadataRequest>,
) -> ApiResult<Json<Vec<xandvault_core::metadata::SearchResult>>> {
    let query = req.query.trim();
    if query.is_empty() {
        return Err(ApiError::bad_request("query must not be empty"));
    }
    let cfg = state.config_snapshot().await;
    let results =
        xandvault_core::metadata::search_provider(&req.provider, query, cfg.sgdb_api_key.as_deref())
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(results))
}

/// Apply a specific candidate (chosen from a search) to a game. Same
/// art-preservation rules as [`enrich`]: existing cover/hero are kept unless
/// `force` is set.
pub async fn apply_metadata(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<ApplyMetadataRequest>,
) -> ApiResult<Json<Game>> {
    let cfg = state.config_snapshot().await;
    let mut game = db::get_game(state.pool(), &id)
        .await?
        .ok_or_else(|| ApiError::not_found("game not found"))?;

    let enriched = xandvault_core::metadata::fetch_by_id(
        &req.provider,
        &req.external_id,
        cfg.sgdb_api_key.as_deref(),
    )
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?;

    apply_enriched_metadata(state.http(), &cfg.image_dir(), &mut game, enriched, req.force).await;
    db::upsert_game(state.pool(), &game).await?;
    Ok(Json(game))
}

/// Merge fetched metadata into a game record. Text fields always refresh when
/// non-empty; art (`cover`/`hero`) is only overwritten when `force` is set or
/// the slot is currently empty, so a user-picked image is never clobbered.
///
/// Cover/hero URLs are downloaded to this node's own image directory (same
/// convention as `upload_image`) rather than stored as bare remote URLs —
/// otherwise every catalog view (this node's dashboard, a peer resolving it
/// through the marketplace, a future restore) would silently depend on the
/// original provider (Steam/SteamGridDB/Wikipedia CDN) staying reachable,
/// which defeats offline/LAN-only use. If the download itself fails (no
/// internet right now, dead link), we fall back to storing the raw URL so
/// at least *something* renders whenever connectivity does exist, matching
/// the previous behavior.
async fn apply_enriched_metadata(
    http: &reqwest::Client,
    image_dir: &std::path::Path,
    game: &mut Game,
    enriched: xandvault_core::metadata::EnrichedMetadata,
    force: bool,
) {
    if let Some(desc) = enriched.description {
        game.description = Some(desc);
    }
    if let Some(cover_url) = enriched.cover_url {
        if force || game.cover_image_path.is_none() {
            game.cover_image_path = Some(
                match download_and_store_image(http, image_dir, &game.id, "cover", &cover_url).await {
                    Some(local) => local,
                    None => cover_url,
                },
            );
        }
    }
    if let Some(hero_url) = enriched.hero_url {
        if force || game.hero_image_path.is_none() {
            game.hero_image_path = Some(
                match download_and_store_image(http, image_dir, &game.id, "hero", &hero_url).await {
                    Some(local) => local,
                    None => hero_url,
                },
            );
        }
    }
    if !enriched.genres.is_empty() {
        game.genres = enriched.genres;
    }
    if !enriched.developers.is_empty() {
        game.developers = enriched.developers;
    }
    if !enriched.publishers.is_empty() {
        game.publishers = enriched.publishers;
    }
    if enriched.release_year.is_some() {
        game.release_year = enriched.release_year;
    }
    game.updated_at = chrono::Utc::now();
}

pub async fn archive(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<ArchiveRequest>,
) -> ApiResult<Json<xandvault_core::domain::Transfer>> {
    let transfer = transfer_engine::start_archive(&state, &id, &req.peer_id, req.delete_after)
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok(Json(transfer))
}

pub async fn restore(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<xandvault_core::domain::Transfer>> {
    let transfer = transfer_engine::start_restore(&state, &id)
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok(Json(transfer))
}

/// Launch an installer-kind game's setup program on this node's own desktop
/// session, so an install can be kicked off from the dashboard on another
/// device ("remote install"). Only entries scanned as installers qualify, and
/// their files must be local. The process is launched via the shell (`start`
/// on Windows) so installers that need elevation get a proper UAC prompt on
/// the node's screen instead of failing with "requires elevation".
pub async fn install(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let game = db::get_game(state.pool(), &id)
        .await?
        .ok_or_else(|| ApiError::not_found("game not found"))?;
    if game.kind != GameKind::Installer {
        return Err(ApiError::bad_request(
            "this entry is an installed game, not an installer",
        ));
    }
    if game.location != GameLocation::Local {
        return Err(ApiError::bad_request(
            "installer files are not on this node — restore/pull them first",
        ));
    }
    let path = std::path::PathBuf::from(&game.folder_path);
    if !path.exists() {
        return Err(ApiError::bad_request(format!(
            "installer path no longer exists: {}",
            game.folder_path
        )));
    }

    let target = installer_target(&path).map_err(ApiError::bad_request)?;

    let workdir = target
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    launch_detached(&target, &workdir)
        .map_err(|e| ApiError::internal(format!("failed to launch installer: {e}")))?;

    let launched = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("installer")
        .to_string();
    tracing::info!("launched installer '{}' for game {}", launched, game.id);
    Ok(Json(serde_json::json!({ "ok": true, "launched": launched })))
}

/// The program that installs the entry at `path`, or why there is none.
fn installer_target(path: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let target = if path.is_file() {
        path.to_path_buf()
    } else {
        xandvault_core::scanner::find_installer_executable(path).ok_or_else(|| {
            "no setup executable (.exe/.msi) found inside this installer folder".to_string()
        })?
    };
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("installer")
        .to_string();
    let ext = target
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "exe" | "msi" | "bat" | "cmd" => Ok(target),
        "iso" | "zip" | "rar" | "7z" => Err(format!(
            "'{name}' is an archive/disc image: extract or mount it on the vault PC first, \
             then run its setup"
        )),
        _ => Err(format!("'{name}' is not a launchable installer")),
    }
}

/// Whether one installer entry can be started, for the dashboard's button.
#[derive(Debug, serde::Serialize)]
pub struct InstallerState {
    pub id: String,
    /// File name of the setup program, when there is one.
    pub setup: Option<String>,
    /// Why it can't be started, when it can't.
    pub problem: Option<String>,
}

/// `GET /api/installers/state`: check every local installer on disk.
pub async fn installers_state(
    State(state): State<AppState>,
) -> ApiResult<Json<Vec<InstallerState>>> {
    let games = db::list_games(state.pool()).await?;
    let states = tokio::task::spawn_blocking(move || {
        games
            .into_iter()
            .filter(|g| g.kind == GameKind::Installer)
            .map(|g| {
                let path = std::path::PathBuf::from(&g.folder_path);
                let result = if g.location != GameLocation::Local {
                    Err("the files are on another node: restore them first".to_string())
                } else if !path.exists() {
                    Err(format!("the files are gone: {}", g.folder_path))
                } else {
                    installer_target(&path)
                };
                let (setup, problem) = match result {
                    Ok(t) => (
                        t.file_name().map(|n| n.to_string_lossy().to_string()),
                        None,
                    ),
                    Err(e) => (None, Some(e)),
                };
                InstallerState { id: g.id, setup, problem }
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| ApiError::internal(format!("installer check panicked: {e}")))?;
    Ok(Json(states))
}

/// Spawn `target` detached from the node process, on the node's desktop.
#[cfg(windows)]
fn launch_detached(target: &std::path::Path, workdir: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    // `start` goes through ShellExecute, which handles .msi association and
    // shows a UAC consent prompt for installers that request elevation —
    // spawning such an exe directly would fail with os error 740.
    std::process::Command::new("cmd")
        .args(["/c", "start", ""])
        .arg(target)
        .current_dir(workdir)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW for the cmd wrapper itself
        .spawn()
        .map(|_| ())
}

#[cfg(not(windows))]
fn launch_detached(target: &std::path::Path, workdir: &std::path::Path) -> std::io::Result<()> {
    std::process::Command::new(target)
        .current_dir(workdir)
        .spawn()
        .map(|_| ())
}

pub async fn serve(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<super::dto::ServeResponse>> {
    let resp = transfer_engine::serve_game(&state, &id)
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok(Json(resp))
}

/// Delete a game's files from disk and remove its catalog entry. Used after a
/// peer has verified a restore (move semantics).
pub async fn delete_files(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let game = db::get_game(state.pool(), &id)
        .await?
        .ok_or_else(|| ApiError::not_found("game not found"))?;
    if game.location == GameLocation::Local {
        let folder = std::path::PathBuf::from(&game.folder_path);
        if folder.is_file() {
            tokio::fs::remove_file(&folder)
                .await
                .map_err(|e| ApiError::internal(format!("failed to delete file: {e}")))?;
        } else if folder.is_dir() {
            tokio::task::spawn_blocking(move || {
                xandvault_core::fs_util::remove_dir_all_robust(&folder)
            })
            .await
            .map_err(|e| ApiError::internal(format!("delete task panicked: {e}")))?
            .map_err(|e| ApiError::internal(format!("failed to delete files: {e}")))?;
        }
    }
    db::delete_game(state.pool(), &id).await?;
    let cfg = state.config_snapshot().await;
    cleanup_game_images(&cfg.image_dir(), &id);
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Upload a custom cover or hero image for a game, bypassing online
/// enrichment entirely. Accepts a `multipart/form-data` body with a single
/// `file` field. The image is copied into this node's local image directory
/// (independent of the game's own storage folder, so it survives an archive
/// or restore) and the game's `cover_image_path`/`hero_image_path` is
/// pointed at the node-served URL that returns it.
pub async fn upload_image(
    State(state): State<AppState>,
    Path((id, kind)): Path<(String, String)>,
    mut multipart: Multipart,
) -> ApiResult<Json<Game>> {
    if !IMAGE_KINDS.contains(&kind.as_str()) {
        return Err(ApiError::bad_request("kind must be 'cover' or 'hero'"));
    }
    let mut game = db::get_game(state.pool(), &id)
        .await?
        .ok_or_else(|| ApiError::not_found("game not found"))?;

    let mut bytes: Option<axum::body::Bytes> = None;
    let mut ext = "png".to_string();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("bad multipart body: {e}")))?
    {
        if field.name() != Some("file") {
            continue;
        }
        if let Some(name) = field.file_name() {
            if let Some(candidate) = name.rsplit('.').next() {
                let candidate = candidate.to_ascii_lowercase();
                if ALLOWED_IMAGE_EXTS.contains(&candidate.as_str()) {
                    ext = candidate;
                }
            }
        }
        bytes = Some(
            field
                .bytes()
                .await
                .map_err(|e| ApiError::bad_request(format!("failed reading upload: {e}")))?,
        );
    }
    let bytes = bytes.ok_or_else(|| ApiError::bad_request("missing 'file' field in upload"))?;
    if bytes.is_empty() {
        return Err(ApiError::bad_request("uploaded file is empty"));
    }

    let cfg = state.config_snapshot().await;
    let dir = cfg.image_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| ApiError::internal(format!("failed to create image dir: {e}")))?;
    remove_image_files(&dir, &id, &kind);

    let dest = dir.join(format!("{id}_{kind}.{ext}"));
    std::fs::write(&dest, &bytes)
        .map_err(|e| ApiError::internal(format!("failed to save image: {e}")))?;

    let now = chrono::Utc::now();
    let url = format!("/api/games/{id}/image/{kind}?v={}", now.timestamp());
    if kind == "cover" {
        game.cover_image_path = Some(url);
    } else {
        game.hero_image_path = Some(url);
    }
    game.updated_at = now;
    db::upsert_game(state.pool(), &game).await?;
    Ok(Json(game))
}

/// Serve a previously uploaded custom image. Unauthenticated (unlike the
/// rest of the API) so it can be used directly as an `<img src>` — it only
/// ever discloses box art for a game id, never anything sensitive.
pub async fn serve_image(
    State(state): State<AppState>,
    Path((id, kind)): Path<(String, String)>,
) -> ApiResult<Response> {
    if !IMAGE_KINDS.contains(&kind.as_str()) {
        return Err(ApiError::bad_request("kind must be 'cover' or 'hero'"));
    }
    let cfg = state.config_snapshot().await;
    let dir = cfg.image_dir();
    let path = find_image_file(&dir, &id, &kind)
        .ok_or_else(|| ApiError::not_found("no custom image set for this game"))?;
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| ApiError::internal(format!("failed to read image: {e}")))?;
    let content_type = guess_content_type(&path);
    Ok(([(header::CONTENT_TYPE, content_type)], bytes).into_response())
}

pub(crate) fn find_image_file(dir: &std::path::Path, game_id: &str, kind: &str) -> Option<std::path::PathBuf> {
    let prefix = format!("{game_id}_{kind}.");
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        let matches = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.starts_with(&prefix))
            .unwrap_or(false);
        matches.then_some(path)
    })
}

pub(crate) fn remove_image_files(dir: &std::path::Path, game_id: &str, kind: &str) {
    let prefix = format!("{game_id}_{kind}.");
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with(&prefix))
                .unwrap_or(false)
            {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

/// Download the bytes at `url`, returning them together with a best-guess
/// file extension (from the `Content-Type` header, falling back to the
/// URL's own extension, then `jpg`). Used to turn any remote image
/// reference — an enrichment provider's CDN URL, or another vault node's
/// served image — into real bytes we can keep, so a game's artwork never
/// silently depends on that remote source staying online (offline/LAN-only
/// use is a hard requirement).
pub(crate) async fn download_image_bytes(http: &reqwest::Client, url: &str) -> Option<(Vec<u8>, String)> {
    let resp = http.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let ext = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(ext_from_content_type)
        .or_else(|| ext_from_url_path(url))
        .unwrap_or("jpg")
        .to_string();
    let bytes = resp.bytes().await.ok()?.to_vec();
    if bytes.is_empty() {
        return None;
    }
    Some((bytes, ext))
}

/// Download `url` and write it into this node's local image directory using
/// the same `{game_id}_{kind}.{ext}` convention as a manual upload, returning
/// the served path (`/api/games/{id}/image/{kind}?v=...`) to store on the
/// game. Returns `None` on any failure (offline, dead link, empty body) —
/// callers decide their own fallback.
pub(crate) async fn download_and_store_image(
    http: &reqwest::Client,
    image_dir: &std::path::Path,
    game_id: &str,
    kind: &str,
    url: &str,
) -> Option<String> {
    let (bytes, ext) = download_image_bytes(http, url).await?;
    std::fs::create_dir_all(image_dir).ok()?;
    remove_image_files(image_dir, game_id, kind);
    let dest = image_dir.join(format!("{game_id}_{kind}.{ext}"));
    std::fs::write(&dest, &bytes).ok()?;
    Some(format!(
        "/api/games/{game_id}/image/{kind}?v={}",
        chrono::Utc::now().timestamp()
    ))
}

pub(crate) fn ext_from_content_type(ct: &str) -> Option<&'static str> {
    match ct.split(';').next().unwrap_or("").trim() {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        "image/bmp" => Some("bmp"),
        _ => None,
    }
}

fn ext_from_url_path(url: &str) -> Option<&'static str> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    match path.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "png" => Some("png"),
        "jpg" | "jpeg" => Some("jpg"),
        "webp" => Some("webp"),
        "gif" => Some("gif"),
        "bmp" => Some("bmp"),
        _ => None,
    }
}

fn cleanup_game_images(dir: &std::path::Path, game_id: &str) {
    for kind in IMAGE_KINDS {
        remove_image_files(dir, game_id, kind);
    }
}

fn guess_content_type(path: &std::path::Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clients_that_ask_for_no_kind_never_see_installers() {
        let query: ListQuery = serde_json::from_str("{}").unwrap();
        assert!(query.kind.matches(GameKind::Installed));
        assert!(!query.kind.matches(GameKind::Installer));
        let query: ListQuery = serde_json::from_str(r#"{"kind":"installer"}"#).unwrap();
        assert!(!query.kind.matches(GameKind::Installed));
        assert!(query.kind.matches(GameKind::Installer));
    }

    #[test]
    fn archives_are_not_startable_but_setups_are() {
        let dir = std::env::temp_dir().join(format!("xv-target-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["Outlast-SteamRIP.com.rar", "setup.exe"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let problem = installer_target(&dir.join("Outlast-SteamRIP.com.rar")).unwrap_err();
        assert!(problem.contains("extract or mount"), "{problem}");
        assert_eq!(installer_target(&dir.join("setup.exe")), Ok(dir.join("setup.exe")));
        assert_eq!(installer_target(&dir), Ok(dir.join("setup.exe")));
        std::fs::remove_dir_all(&dir).ok();
    }
}
