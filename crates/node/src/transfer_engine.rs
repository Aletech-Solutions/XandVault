//! The failproof transfer state machine.
//!
//! Core guarantee: **the source folder is never deleted until the destination
//! has verified a full BLAKE3 manifest of the copied files.** A crash at any
//! point leaves either the original untouched or a verified full copy on the
//! destination — never a partial/missing game.
//!
//! Both archive (send local → peer) and restore (pull remote → local) reduce
//! to a single primitive: an *inbound* transfer, where the receiving node
//! pulls a game from a webdav source, verifies it, and atomically commits it.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use base64::Engine;
use chrono::Utc;
use uuid::Uuid;
use xandvault_core::db;
use xandvault_core::domain::{
    Game, GameLocation, Transfer, TransferDirection, TransferStatus,
};
use xandvault_core::manifest::Manifest;
use xandvault_core::rclone;

use crate::api::dto::{
    ServeResponse, StartInboundRequest, TransferGameMeta, TransferImage, WebdavCredential,
};
use crate::api::games::{download_and_store_image, download_image_bytes, find_image_file, remove_image_files};
use crate::state::{ActiveServe, AppState};

/// Free-space safety margin applied on top of the manifest size.
const FREE_SPACE_MARGIN: f64 = 1.05;

// ---------------------------------------------------------------------------
// Cover/hero art: carried alongside a transfer so it isn't lost.
// ---------------------------------------------------------------------------

/// Build the `TransferImage` to send for a game we ourselves hold (used when
/// archiving to a peer). A globally-reachable URL (online-enriched art) is
/// downloaded and embedded as real bytes — not passed along as a bare URL —
/// so the destination's copy of the game keeps its artwork even with no
/// internet access at all; a locally-uploaded custom image is embedded the
/// same way from disk.
async fn build_transfer_image_local(
    http: &reqwest::Client,
    image_dir: &Path,
    game_id: &str,
    kind: &str,
    current_path: Option<&str>,
) -> Option<TransferImage> {
    let current = current_path?;
    if current.starts_with("http://") || current.starts_with("https://") {
        if let Some((bytes, ext)) = download_image_bytes(http, current).await {
            return Some(TransferImage {
                data_base64: Some(base64::engine::general_purpose::STANDARD.encode(bytes)),
                ext: Some(ext),
                ..Default::default()
            });
        }
        // Download failed (we're offline right now, or the link is dead) —
        // fall back to passing the URL along so the destination has a
        // chance of resolving it later if it has connectivity we don't.
        return Some(TransferImage {
            remote_url: Some(current.to_string()),
            ..Default::default()
        });
    }
    let path = find_image_file(image_dir, game_id, kind)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png")
        .to_string();
    let bytes = tokio::fs::read(&path).await.ok()?;
    Some(TransferImage {
        data_base64: Some(base64::engine::general_purpose::STANDARD.encode(bytes)),
        ext: Some(ext),
        ..Default::default()
    })
}

/// Build the `TransferImage` to send for a game a *peer* holds (used when
/// pulling from that peer). Whether the peer reports a peer-relative path
/// (its own node-served image) or a globally-reachable URL (it never got
/// around to downloading its own enrichment art), the bytes are fetched and
/// embedded here rather than copied verbatim — the pulling node ends up with
/// a fully independent, offline-capable copy either way.
async fn build_transfer_image_remote(
    http: &reqwest::Client,
    peer_base_url: &str,
    current_path: Option<&str>,
) -> Option<TransferImage> {
    let current = current_path?;
    let is_absolute = current.starts_with("http://") || current.starts_with("https://");
    let url = if is_absolute {
        current.to_string()
    } else if current.starts_with('/') {
        format!("{}{}", peer_base_url.trim_end_matches('/'), current)
    } else {
        return None;
    };
    if let Some((bytes, ext)) = download_image_bytes(http, &url).await {
        return Some(TransferImage {
            data_base64: Some(base64::engine::general_purpose::STANDARD.encode(bytes)),
            ext: Some(ext),
            ..Default::default()
        });
    }
    // A peer-relative path is meaningless off this node's LAN, so it's only
    // worth forwarding the URL as a last resort when it was already
    // globally reachable and the direct fetch merely failed transiently.
    if is_absolute {
        return Some(TransferImage {
            remote_url: Some(current.to_string()),
            ..Default::default()
        });
    }
    None
}

/// Save an incoming `TransferImage` (if any) into this node's own image
/// directory and return the value to store on `cover_image_path` /
/// `hero_image_path`. Mirrors `games::upload_image`'s storage convention so
/// the same `/api/games/{id}/image/{kind}` route serves it afterward.
///
/// Embedded bytes (the common case now that both send paths above always
/// try to embed) are written straight to disk with no network involved. The
/// rare `remote_url`-only case (sender was offline when archiving) still
/// gets one more download attempt here — this node might have connectivity
/// the sender didn't — before falling back to storing the bare URL.
async fn persist_transfer_image(
    http: &reqwest::Client,
    image_dir: &Path,
    game_id: &str,
    kind: &str,
    image: Option<&TransferImage>,
) -> Option<String> {
    let image = image?;
    if let Some(data) = image.data_base64.as_deref() {
        let bytes = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
        let ext = image.ext.as_deref().unwrap_or("png");
        std::fs::create_dir_all(image_dir).ok()?;
        remove_image_files(image_dir, game_id, kind);
        let dest = image_dir.join(format!("{game_id}_{kind}.{ext}"));
        std::fs::write(&dest, &bytes).ok()?;
        return Some(format!(
            "/api/games/{game_id}/image/{kind}?v={}",
            Utc::now().timestamp()
        ));
    }
    let url = image.remote_url.as_deref()?;
    if let Some(local) = download_and_store_image(http, image_dir, game_id, kind, url).await {
        return Some(local);
    }
    Some(url.to_string())
}

// ---------------------------------------------------------------------------
// Crash recovery: reconcile interrupted transfers on startup.
// ---------------------------------------------------------------------------

/// Run once at boot. Any transfer left mid-flight by a crash cannot be safely
/// *resumed* automatically (we lost the in-memory webdav credentials / child
/// processes), so we fail it and restore a safe catalog state. Because the
/// source is never deleted until verified, the original game is always
/// intact on the source side.
///
/// Deliberately does NOT delete staging directories: an interrupted inbound
/// copy sitting in `.xandvault-staging/<transfer_id>` may already be fully
/// complete (interrupted right at the Verifying/Committing step, with every
/// byte already on disk) — blind deletion would destroy hours of already-
/// transferred data for no reason. Leftover staging directories are cheap to
/// leave in place; losing a real, complete copy is not. If a stale staging
/// directory truly is garbage (e.g. a genuinely partial copy), it will simply
/// be ignored by everything else and can be cleaned up manually.
pub async fn reconcile_on_startup(state: &AppState) -> Result<()> {
    let pool = state.pool();

    // Purge any catalog rows that a previous (buggy) scan created for the
    // internal `.xandvault-staging` scratch directory — it is never a game
    // and must not appear in the library or marketplace.
    for game in db::list_games(pool).await? {
        if xandvault_core::scanner::is_staging_path(&game.folder_path) {
            tracing::warn!(
                "removing stale staging catalog entry {} ({})",
                game.id,
                game.folder_path
            );
            let _ = db::delete_game(pool, &game.id).await;
        }
    }

    let active = db::list_active_transfers(pool).await?;
    for t in active {
        tracing::warn!(
            "reconciling interrupted transfer {} ({:?}) — its staging directory \
             (if any) is left on disk in case the copy already completed",
            t.id,
            t.status
        );
        db::update_transfer_status(
            pool,
            &t.id,
            TransferStatus::Failed,
            Some("interrupted by node restart — check .xandvault-staging before retrying; \
                  the copy may already be complete and just needs re-verification"),
        )
        .await?;
        // An outbound transfer may have flipped the game to TransferringOut;
        // the files were never deleted, so it is safe to reset to Local.
        if t.direction == TransferDirection::Outbound {
            let _ = db::set_game_location(pool, &t.game_id, GameLocation::Local, None).await;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Inbound: pull a game from a webdav source, verify, and commit.
// ---------------------------------------------------------------------------

/// Create the inbound transfer row and spawn the worker. Returns the created
/// transfer so the caller (or a remote initiator) can poll its progress.
pub async fn start_inbound(state: &AppState, req: StartInboundRequest) -> Result<Transfer> {
    let transfer = Transfer {
        id: Uuid::new_v4().to_string(),
        game_id: req.game.id.clone(),
        game_title: req.game.title.clone(),
        direction: TransferDirection::Inbound,
        peer_id: req.source_peer_id.clone().unwrap_or_default(),
        status: TransferStatus::Pending,
        bytes_total: req.game.size_bytes,
        bytes_done: 0,
        error_message: None,
        started_at: Utc::now(),
        completed_at: None,
    };
    db::create_transfer(state.pool(), &transfer).await?;
    db::save_transfer_files(state.pool(), &transfer.id, &req.manifest.files).await?;

    let state2 = state.clone();
    let transfer_id = transfer.id.clone();
    tokio::spawn(async move {
        if let Err(e) = run_inbound(&state2, &transfer_id, req).await {
            tracing::error!("inbound transfer {transfer_id} failed: {e:#}");
            let _ = db::update_transfer_status(
                state2.pool(),
                &transfer_id,
                TransferStatus::Failed,
                Some(&e.to_string()),
            )
            .await;
        }
    });

    Ok(transfer)
}

async fn run_inbound(state: &AppState, transfer_id: &str, req: StartInboundRequest) -> Result<()> {
    // Serialize with other transfers (single webdav port / disk pressure).
    let _guard = state.inner().transfer_lock.lock().await;

    let cfg = state.config_snapshot().await;
    let pool = state.pool();

    // Staging must be on the same volume as the storage root so the final
    // commit is an atomic rename.
    //
    // Keyed by the game's *shared* id (stable across nodes and retries) rather
    // than the per-attempt transfer id: a crash, a manual retry, or a fresh
    // pull of the same game all land in the same on-disk folder, so rclone's
    // default skip-existing behaviour naturally resumes from wherever the last
    // attempt stopped instead of re-copying gigabytes from zero. The whole
    // node serializes transfers via `transfer_lock` (held above), so two
    // attempts can never write into this folder concurrently, and the BLAKE3
    // `manifest.verify()` below still guards every commit.
    let storage_root = PathBuf::from(&cfg.storage_root);
    std::fs::create_dir_all(&storage_root).ok();
    let staging_root = storage_root.join(".xandvault-staging");
    std::fs::create_dir_all(&staging_root).ok();
    let staging = staging_root.join(&req.game.id);
    std::fs::create_dir_all(&staging).context("Failed to create staging dir")?;

    // Free-space pre-check. Bytes already sitting in this game's staging
    // folder from a previous interrupted attempt will be reused (skipped) by
    // the copy, so only the *remaining* bytes actually need free space —
    // otherwise a nearly-complete resume could be wrongly rejected as "out of
    // space" on a disk that's tight but has room for what's left.
    let already_staged = staged_bytes(&staging);
    let remaining = (req.game.size_bytes.max(0) as u64).saturating_sub(already_staged);
    check_free_space(&storage_root, remaining as i64)?;

    // ---- Copy phase ----
    db::update_transfer_status(pool, transfer_id, TransferStatus::Copying, None).await?;

    let obscured = rclone::obscure(&cfg.rclone_path, &req.source.pass)
        .await
        .context("Failed to obscure webdav password (is rclone installed?)")?;
    let source_spec = rclone::webdav_source(
        &req.source.url,
        &req.source.user,
        &obscured,
        &req.source_relative_path,
    );

    let pool_copy = pool.clone();
    let tid = transfer_id.to_string();
    rclone::copy_with_progress(&cfg.rclone_path, &source_spec, &staging, &[], move |p| {
        let pool = pool_copy.clone();
        let tid = tid.clone();
        // Fire-and-forget progress persistence.
        tokio::spawn(async move {
            let _ = db::update_transfer_progress(&pool, &tid, p.bytes_done).await;
        });
    })
    .await
    .context("rclone copy failed")?;

    // ---- Verify phase ----
    db::update_transfer_status(pool, transfer_id, TransferStatus::Verifying, None).await?;
    let manifest = req.manifest.clone();
    let staging_v = staging.clone();
    let mismatches = tokio::task::spawn_blocking(move || manifest.verify(&staging_v))
        .await
        .context("verify task panicked")??;
    if !mismatches.is_empty() {
        // Keep staging for inspection; leave transfer failed.
        return Err(anyhow!(
            "manifest verification failed for {} file(s), e.g. {}",
            mismatches.len(),
            mismatches.first().cloned().unwrap_or_default()
        ));
    }

    // ---- Commit phase (atomic rename) ----
    db::update_transfer_status(pool, transfer_id, TransferStatus::Committing, None).await?;
    let dest = if req.game.is_single_file {
        // A loose installer file: it sits in staging under its own name.
        // Commit it as a plain file, keeping the original name so the
        // extension (and any multi-part naming convention) survives.
        let staged_file = staging.join(&req.folder_name);
        let dest = unique_file_dest(&storage_root, &req.folder_name);
        atomic_commit_file(&staged_file, &dest)?;
        std::fs::remove_dir(&staging).ok();
        dest
    } else {
        // Land the folder under the game's clean title rather than whatever
        // messy name it arrived under (repack tags, dots-for-spaces, version
        // numbers, ...) — makes the storage folder immediately recognizable
        // and much easier to enrich metadata against afterwards.
        let dest_folder_name = xandvault_core::scanner::sanitize_folder_name(&req.game.title);
        let dest = unique_dest(&storage_root, &dest_folder_name);
        atomic_commit(&staging, &dest)?;
        dest
    };

    // Upsert the game with the SHARED id so both nodes reference it the same.
    // Cover/hero: an embedded custom image gets saved into our own image
    // directory here; a carried-over remote URL (online-enriched art) is
    // reused verbatim.
    let image_dir = cfg.image_dir();
    let cover_image_path =
        persist_transfer_image(state.http(), &image_dir, &req.game.id, "cover", req.game.cover.as_ref()).await;
    let hero_image_path =
        persist_transfer_image(state.http(), &image_dir, &req.game.id, "hero", req.game.hero.as_ref()).await;

    let now = Utc::now();
    let game = Game {
        id: req.game.id.clone(),
        title: req.game.title.clone(),
        folder_path: dest.to_string_lossy().to_string(),
        size_bytes: req.game.size_bytes,
        file_count: req.game.file_count,
        manifest_hash: Some(req.manifest.folder_hash.clone()),
        location: GameLocation::Local,
        remote_peer_id: None,
        cover_image_path,
        hero_image_path,
        description: req.game.description.clone(),
        genres: req.game.genres.clone(),
        developers: req.game.developers.clone(),
        publishers: req.game.publishers.clone(),
        release_year: req.game.release_year,
        kind: req.game.kind,
        added_at: now,
        updated_at: now,
    };
    db::upsert_game(pool, &game).await?;

    db::update_transfer_progress(pool, transfer_id, req.game.size_bytes).await?;
    db::update_transfer_status(pool, transfer_id, TransferStatus::Completed, None).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Outbound: orchestrate archiving a local game to a peer.
// ---------------------------------------------------------------------------

/// Kick off an archive. Creates an outbound transfer row, spawns the worker,
/// and returns immediately with the transfer for progress polling.
pub async fn start_archive(
    state: &AppState,
    game_id: &str,
    peer_id: &str,
    delete_after: bool,
) -> Result<Transfer> {
    let pool = state.pool();
    let game = db::get_game(pool, game_id)
        .await?
        .ok_or_else(|| anyhow!("game not found"))?;
    if game.location != GameLocation::Local {
        return Err(anyhow!("game is not local; cannot archive"));
    }
    let peer = db::get_peer(pool, peer_id)
        .await?
        .ok_or_else(|| anyhow!("peer not found"))?;

    let transfer = Transfer {
        id: Uuid::new_v4().to_string(),
        game_id: game.id.clone(),
        game_title: game.title.clone(),
        direction: TransferDirection::Outbound,
        peer_id: peer.id.clone(),
        status: TransferStatus::Pending,
        bytes_total: game.size_bytes,
        bytes_done: 0,
        error_message: None,
        started_at: Utc::now(),
        completed_at: None,
    };
    db::create_transfer(pool, &transfer).await?;

    let state2 = state.clone();
    let transfer_id = transfer.id.clone();
    tokio::spawn(async move {
        if let Err(e) = run_archive(&state2, &transfer_id, &game, &peer, delete_after).await {
            tracing::error!("archive transfer {transfer_id} failed: {e:#}");
            let _ = db::update_transfer_status(
                state2.pool(),
                &transfer_id,
                TransferStatus::Failed,
                Some(&e.to_string()),
            )
            .await;
            let _ = db::set_game_location(
                state2.pool(),
                &game.id,
                GameLocation::Local,
                None,
            )
            .await;
        }
    });

    Ok(transfer)
}

async fn run_archive(
    state: &AppState,
    transfer_id: &str,
    game: &Game,
    peer: &xandvault_core::domain::Peer,
    delete_after: bool,
) -> Result<()> {
    let _guard = state.inner().transfer_lock.lock().await;
    let cfg = state.config_snapshot().await;
    let pool = state.pool();

    db::set_game_location(pool, &game.id, GameLocation::TransferringOut, Some(&peer.id)).await?;

    // ---- Build manifest ----
    db::update_transfer_status(pool, transfer_id, TransferStatus::BuildingManifest, None).await?;
    let folder = PathBuf::from(&game.folder_path);
    if !crate::fs_ready::wait_for_path(&folder).await {
        return Err(anyhow!(
            "game folder missing: {} (checked repeatedly for ~7.5s in case an external drive was waking up)",
            game.folder_path
        ));
    }
    let folder_c = folder.clone();
    let manifest = tokio::task::spawn_blocking(move || Manifest::build(&folder_c))
        .await
        .context("manifest task panicked")??;
    db::save_transfer_files(pool, transfer_id, &manifest.files).await?;

    // ---- Start on-demand webdav serve rooted at the game's parent ----
    let parent = folder
        .parent()
        .ok_or_else(|| anyhow!("game folder has no parent"))?
        .to_path_buf();
    let folder_name = folder
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow!("invalid folder name"))?
        .to_string();
    let addr = format!("0.0.0.0:{}", cfg.webdav_port);
    let mut serve_child = rclone::spawn_serve_webdav(
        &cfg.rclone_path,
        &parent,
        &addr,
        &cfg.webdav_user,
        &cfg.webdav_pass,
    )
    .context("Failed to start webdav serve (is rclone installed?)")?;
    // Give rclone a moment to bind, then confirm it actually started. A common
    // failure is a leftover/orphaned `rclone serve webdav` still holding the
    // port from a previous transfer: the fresh serve exits immediately on the
    // bind conflict, and the receiver would otherwise pull from the stale serve
    // (wrong root) and fail with an opaque "rclone copy failed".
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    if let Ok(Some(status)) = serve_child.try_wait() {
        let _ = serve_child.kill().await;
        return Err(anyhow!(
            "webdav serve failed to start on {addr} (rclone exited {status}); \
             port {} is likely held by a leftover rclone serve from a previous \
             transfer — kill stray rclone.exe on this node and retry",
            cfg.webdav_port
        ));
    }

    let result = run_archive_inner(
        state, transfer_id, game, peer, &cfg, &manifest, &folder_name,
    )
    .await;

    // Always stop the serve.
    let _ = serve_child.kill().await;

    let remote_transfer_done = result?;

    if remote_transfer_done {
        db::update_transfer_status(pool, transfer_id, TransferStatus::Committing, None).await?;
        if delete_after {
            // The peer has verified its copy against the manifest we built at
            // the *start* of this transfer — but that snapshot could now be
            // stale if anything wrote to the source folder while the (often
            // long) copy was running: a game patching itself, new save data,
            // etc. Re-verify the live source against that same manifest one
            // more time, right before deleting it. If it no longer matches,
            // abort the deletion and keep both copies rather than silently
            // discarding local changes the peer never received.
            let folder_v = folder.clone();
            let manifest_v = manifest.clone();
            let mismatches = tokio::task::spawn_blocking(move || manifest_v.verify(&folder_v))
                .await
                .context("post-transfer re-verify task panicked")??;
            if !mismatches.is_empty() {
                db::set_game_location(pool, &game.id, GameLocation::Local, None).await?;
                db::update_transfer_status(
                    pool,
                    transfer_id,
                    TransferStatus::Failed,
                    Some(&format!(
                        "archived to peer successfully, but the local copy changed during \
                         the transfer ({} file(s) differ from what was archived, e.g. '{}') — \
                         kept both copies instead of deleting a local folder that no longer \
                         matches; re-run Archive to sync the newer local changes",
                        mismatches.len(),
                        mismatches.first().cloned().unwrap_or_default()
                    )),
                )
                .await?;
                return Ok(());
            }
            let folder_d = folder.clone();
            tokio::task::spawn_blocking(move || {
                if folder_d.is_file() {
                    std::fs::remove_file(&folder_d).map_err(anyhow::Error::from)
                } else {
                    xandvault_core::fs_util::remove_dir_all_robust(&folder_d)
                }
            })
            .await
            .context("delete task panicked")?
            .with_context(|| format!("Failed to delete {}", folder.display()))?;
        }
        db::set_game_location(pool, &game.id, GameLocation::Remote, Some(&peer.id)).await?;
        db::update_transfer_progress(pool, transfer_id, game.size_bytes).await?;
        db::update_transfer_status(pool, transfer_id, TransferStatus::Completed, None).await?;
        db::touch_peer(pool, &peer.id).await?;
    }
    Ok(())
}

/// Drives the remote inbound transfer to completion, mirroring its progress
/// into our outbound transfer row. Returns Ok(true) when the peer verified.
async fn run_archive_inner(
    state: &AppState,
    transfer_id: &str,
    game: &Game,
    peer: &xandvault_core::domain::Peer,
    cfg: &crate::config::NodeConfig,
    manifest: &Manifest,
    folder_name: &str,
) -> Result<bool> {
    let pool = state.pool();
    db::update_transfer_status(pool, transfer_id, TransferStatus::Copying, None).await?;

    let credential = WebdavCredential {
        url: format!("http://{}:{}", cfg.advertised_host, cfg.webdav_port),
        user: cfg.webdav_user.clone(),
        pass: cfg.webdav_pass.clone(),
    };
    let image_dir = cfg.image_dir();
    let cover =
        build_transfer_image_local(state.http(), &image_dir, &game.id, "cover", game.cover_image_path.as_deref())
            .await;
    let hero =
        build_transfer_image_local(state.http(), &image_dir, &game.id, "hero", game.hero_image_path.as_deref())
            .await;
    let req = StartInboundRequest {
        game: TransferGameMeta {
            id: game.id.clone(),
            title: game.title.clone(),
            size_bytes: game.size_bytes,
            file_count: game.file_count,
            manifest_hash: Some(manifest.folder_hash.clone()),
            description: game.description.clone(),
            genres: game.genres.clone(),
            developers: game.developers.clone(),
            publishers: game.publishers.clone(),
            release_year: game.release_year,
            cover,
            hero,
            kind: game.kind,
            is_single_file: PathBuf::from(&game.folder_path).is_file(),
        },
        manifest: manifest.clone(),
        folder_name: folder_name.to_string(),
        source: credential,
        source_relative_path: folder_name.to_string(),
        source_peer_id: None,
    };

    // Ask the peer to start pulling.
    let url = format!("{}/api/transfers", peer.base_url.trim_end_matches('/'));
    let resp = state
        .http()
        .post(&url)
        .bearer_auth(&peer.api_token)
        .json(&req)
        .send()
        .await
        .context("Failed to reach peer to start transfer")?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(anyhow!("peer rejected transfer ({status}): {text}"));
    }
    let remote: Transfer = resp.json().await.context("bad transfer response from peer")?;

    // Poll until the peer's transfer reaches a terminal state.
    let status_url = format!(
        "{}/api/transfers/{}",
        peer.base_url.trim_end_matches('/'),
        remote.id
    );
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let r = state
            .http()
            .get(&status_url)
            .bearer_auth(&peer.api_token)
            .send()
            .await;
        let remote: Transfer = match r {
            Ok(resp) if resp.status().is_success() => match resp.json().await {
                Ok(t) => t,
                Err(_) => continue,
            },
            _ => continue,
        };
        // Mirror progress locally.
        let _ = db::update_transfer_progress(pool, transfer_id, remote.bytes_done).await;
        match remote.status {
            TransferStatus::Completed => return Ok(true),
            TransferStatus::Failed => {
                return Err(anyhow!(
                    "peer transfer failed: {}",
                    remote.error_message.unwrap_or_default()
                ))
            }
            TransferStatus::Cancelled => return Err(anyhow!("peer transfer cancelled")),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Restore: pull an archived game back from the peer that holds it.
// ---------------------------------------------------------------------------

pub async fn start_restore(state: &AppState, game_id: &str) -> Result<Transfer> {
    let pool = state.pool();
    let game = db::get_game(pool, game_id)
        .await?
        .ok_or_else(|| anyhow!("game not found"))?;
    if game.location != GameLocation::Remote {
        return Err(anyhow!("game is not archived; nothing to restore"));
    }
    let peer_id = game
        .remote_peer_id
        .clone()
        .ok_or_else(|| anyhow!("game has no holding peer"))?;
    let peer = db::get_peer(pool, &peer_id)
        .await?
        .ok_or_else(|| anyhow!("holding peer not found"))?;

    // Restore is a *move*: this node reclaims exclusive custody, so the
    // holder's copy is freed once we've verified our own.
    pull_from_peer(state, &peer, &game, true).await
}

/// Marketplace-style "download": pull a copy of a game currently sitting on
/// `peer_id`'s catalog, identified by `remote_game_id`, without requiring the
/// peer to give up its own copy. Used to duplicate a game onto this node
/// from anywhere in the vault network, not just games this node previously
/// archived away.
pub async fn pull_from_peer_catalog(
    state: &AppState,
    peer_id: &str,
    remote_game_id: &str,
) -> Result<Transfer> {
    let pool = state.pool();
    let peer = db::get_peer(pool, peer_id)
        .await?
        .ok_or_else(|| anyhow!("peer not found"))?;

    let game_url = format!(
        "{}/api/games/{}",
        peer.base_url.trim_end_matches('/'),
        remote_game_id
    );
    let resp = state
        .http()
        .get(&game_url)
        .bearer_auth(&peer.api_token)
        .send()
        .await
        .context("Failed to fetch game metadata from peer")?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(anyhow!("peer rejected metadata request ({status}): {text}"));
    }
    let remote_game: Game = resp.json().await.context("bad game response from peer")?;

    pull_from_peer(state, &peer, &remote_game, false).await
}

/// Shared pull primitive: create an inbound transfer for `remote_game` and
/// return it immediately, running the actual work in the background. When
/// `delete_source_after` is true (restore/move semantics), the peer's copy is
/// deleted once our copy is verified; otherwise the peer keeps its copy
/// (marketplace/duplicate semantics).
///
/// Returning before doing any network work is deliberate and important:
/// fetching the holder's authoritative manifest is a full BLAKE3 hash of the
/// entire game on the holder's disk, which takes *minutes* for a large title
/// (roughly 7.5 min for a ~40 GB game). Doing that inline — as this used to —
/// blocked the caller's HTTP request far past its client timeout, so the
/// download appeared to fail with a bogus "vault node unreachable" even though
/// the transfer was perfectly healthy and still running. Creating the row and
/// returning first lets the UI start polling progress right away.
async fn pull_from_peer(
    state: &AppState,
    peer: &xandvault_core::domain::Peer,
    remote_game: &Game,
    delete_source_after: bool,
) -> Result<Transfer> {
    let transfer = Transfer {
        id: Uuid::new_v4().to_string(),
        game_id: remote_game.id.clone(),
        game_title: remote_game.title.clone(),
        direction: TransferDirection::Inbound,
        peer_id: peer.id.clone(),
        status: TransferStatus::Pending,
        bytes_total: remote_game.size_bytes,
        bytes_done: 0,
        error_message: None,
        started_at: Utc::now(),
        completed_at: None,
    };
    db::create_transfer(state.pool(), &transfer).await?;

    let state2 = state.clone();
    let peer2 = peer.clone();
    let remote_game2 = remote_game.clone();
    let transfer_id = transfer.id.clone();
    tokio::spawn(async move {
        if let Err(e) =
            run_pull(&state2, &transfer_id, &peer2, &remote_game2, delete_source_after).await
        {
            tracing::error!("pull transfer {transfer_id} failed: {e:#}");
            let _ = db::update_transfer_status(
                state2.pool(),
                &transfer_id,
                TransferStatus::Failed,
                Some(&e.to_string()),
            )
            .await;
        }
    });

    Ok(transfer)
}

/// Background worker for an initiated pull/restore against a pre-created
/// `transfer_id`: asks the holder to serve the game, fetches its authoritative
/// manifest (the expensive full-folder hash), runs the inbound
/// copy/verify/commit, then cleans up the holder (always stop the serve; on a
/// move/restore, delete its now-redundant copy once our copy verified).
async fn run_pull(
    state: &AppState,
    transfer_id: &str,
    peer: &xandvault_core::domain::Peer,
    remote_game: &Game,
    delete_source_after: bool,
) -> Result<()> {
    // Ask the holder to expose the game via webdav.
    let serve_url = format!(
        "{}/api/games/{}/serve",
        peer.base_url.trim_end_matches('/'),
        remote_game.id
    );
    let resp = state
        .http()
        .post(&serve_url)
        .bearer_auth(&peer.api_token)
        .send()
        .await
        .context("Failed to ask holder to serve game")?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(anyhow!("holder refused to serve ({status}): {text}"));
    }
    let serve: ServeResponse = resp.json().await.context("bad serve response")?;

    // Fetch the authoritative manifest from the holder (slow: hashes the whole
    // game on the holder's side — fine here since we're already backgrounded).
    let manifest_url = format!(
        "{}/api/games/{}/manifest",
        peer.base_url.trim_end_matches('/'),
        remote_game.id
    );
    let manifest: Manifest = state
        .http()
        .get(&manifest_url)
        .bearer_auth(&peer.api_token)
        .send()
        .await
        .context("Failed to fetch manifest from holder")?
        .json()
        .await
        .context("bad manifest from holder")?;

    let folder_name = serve.relative_path.clone();
    // The holder's files aren't on this node's disk, so a single-file game is
    // recognized by its manifest signature: exactly one entry whose relative
    // path is the served name itself (a folder game's entries live *under*
    // the served name instead).
    let is_single_file =
        manifest.file_count == 1 && manifest.files[0].relative_path == serve.relative_path;
    let cover = build_transfer_image_remote(state.http(), &peer.base_url, remote_game.cover_image_path.as_deref()).await;
    let hero = build_transfer_image_remote(state.http(), &peer.base_url, remote_game.hero_image_path.as_deref()).await;
    let req = StartInboundRequest {
        game: TransferGameMeta {
            id: remote_game.id.clone(),
            title: remote_game.title.clone(),
            size_bytes: remote_game.size_bytes,
            file_count: remote_game.file_count,
            manifest_hash: Some(manifest.folder_hash.clone()),
            description: remote_game.description.clone(),
            genres: remote_game.genres.clone(),
            developers: remote_game.developers.clone(),
            publishers: remote_game.publishers.clone(),
            release_year: remote_game.release_year,
            cover,
            hero,
            kind: remote_game.kind,
            is_single_file,
        },
        manifest,
        folder_name,
        source: serve.credential,
        source_relative_path: serve.relative_path,
        source_peer_id: Some(peer.id.clone()),
    };

    // Persist the manifest's file list against the pre-created transfer row,
    // then run the inbound state machine on this same id.
    db::save_transfer_files(state.pool(), transfer_id, &req.manifest.files).await?;
    let result = run_inbound(state, transfer_id, req).await;

    // Always stop the holder's webdav serve, whatever the outcome.
    let stop_url = format!(
        "{}/api/serve/{}/stop",
        peer.base_url.trim_end_matches('/'),
        serve.serve_id
    );
    let _ = state
        .http()
        .post(&stop_url)
        .bearer_auth(&peer.api_token)
        .send()
        .await;

    // Propagate a failed copy/verify so the outer task marks the transfer
    // failed (and the holder keeps its copy).
    result?;

    if delete_source_after {
        // Move semantics: free the holder's copy now that we verified ours.
        let del_url = format!(
            "{}/api/games/{}/files",
            peer.base_url.trim_end_matches('/'),
            remote_game.id
        );
        let _ = state
            .http()
            .delete(&del_url)
            .bearer_auth(&peer.api_token)
            .send()
            .await;
        let _ = db::touch_peer(state.pool(), &peer.id).await;
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Network catalog: local games + best-effort peers' catalogs.
// ---------------------------------------------------------------------------

/// Aggregate this node's local catalog with every paired peer's catalog
/// (fetched live over REST). Unreachable peers are skipped rather than
/// failing the whole request, since the marketplace view should degrade
/// gracefully when a cold node is offline.
pub async fn build_network_catalog(
    state: &AppState,
) -> Result<Vec<crate::api::dto::CatalogEntry>> {
    let pool = state.pool();
    let mut entries: Vec<crate::api::dto::CatalogEntry> = db::list_games(pool)
        .await?
        .into_iter()
        .filter(|game| !xandvault_core::scanner::is_staging_path(&game.folder_path))
        .map(|game| crate::api::dto::CatalogEntry {
            peer_id: None,
            peer_name: None,
            game,
        })
        .collect();

    let peers = db::list_peers(pool).await?;
    for peer in peers {
        let url = format!("{}/api/games", peer.base_url.trim_end_matches('/'));
        let resp = state
            .http()
            .get(&url)
            .bearer_auth(&peer.api_token)
            .timeout(std::time::Duration::from_secs(6))
            .send()
            .await;
        let games: Vec<Game> = match resp {
            Ok(r) if r.status().is_success() => r.json().await.unwrap_or_default(),
            _ => {
                tracing::warn!("catalog: peer '{}' unreachable, skipping", peer.name);
                continue;
            }
        };
        let _ = db::touch_peer(pool, &peer.id).await;
        for game in games {
            if xandvault_core::scanner::is_staging_path(&game.folder_path) {
                continue;
            }
            entries.push(crate::api::dto::CatalogEntry {
                peer_id: Some(peer.id.clone()),
                peer_name: Some(peer.name.clone()),
                game,
            });
        }
    }

    Ok(entries)
}

// ---------------------------------------------------------------------------
// On-demand serve management (holder side of restore).
// ---------------------------------------------------------------------------

pub async fn serve_game(state: &AppState, game_id: &str) -> Result<ServeResponse> {
    let cfg = state.config_snapshot().await;
    let game = db::get_game(state.pool(), game_id)
        .await?
        .ok_or_else(|| anyhow!("game not found"))?;
    if game.location != GameLocation::Local {
        return Err(anyhow!("game files are not local; cannot serve"));
    }
    let folder = PathBuf::from(&game.folder_path);
    let parent = folder
        .parent()
        .ok_or_else(|| anyhow!("game folder has no parent"))?
        .to_path_buf();
    let relative_path = folder
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow!("invalid folder name"))?
        .to_string();

    let addr = format!("0.0.0.0:{}", cfg.webdav_port);
    let child = rclone::spawn_serve_webdav(
        &cfg.rclone_path,
        &parent,
        &addr,
        &cfg.webdav_user,
        &cfg.webdav_pass,
    )
    .context("Failed to start webdav serve")?;
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;

    let serve_id = Uuid::new_v4().to_string();
    state
        .inner()
        .serves
        .lock()
        .await
        .insert(serve_id.clone(), ActiveServe { child });

    Ok(ServeResponse {
        serve_id,
        credential: WebdavCredential {
            url: format!("http://{}:{}", cfg.advertised_host, cfg.webdav_port),
            user: cfg.webdav_user.clone(),
            pass: cfg.webdav_pass.clone(),
        },
        relative_path,
    })
}

pub async fn stop_serve(state: &AppState, serve_id: &str) -> Result<()> {
    if let Some(mut serve) = state.inner().serves.lock().await.remove(serve_id) {
        let _ = serve.child.kill().await;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn check_free_space(root: &Path, need_bytes: i64) -> Result<()> {
    let available = fs2::available_space(root)
        .with_context(|| format!("Failed to read free space for {}", root.display()))?;
    let need = (need_bytes.max(0) as f64 * FREE_SPACE_MARGIN) as u64;
    if available < need {
        return Err(anyhow!(
            "insufficient free space: need ~{} bytes, have {} bytes",
            need,
            available
        ));
    }
    Ok(())
}

/// Total size in bytes of everything already sitting under `path` (a game's
/// staging directory left behind by a previous, interrupted transfer). Used to
/// discount already-copied bytes from the free-space pre-check so a resume
/// isn't rejected for space the partial copy already occupies. Missing/empty
/// directories return 0.
fn staged_bytes(path: &Path) -> u64 {
    if !path.exists() {
        return 0;
    }
    xandvault_core::scanner::summarize_dir(path).0
}

/// Best-effort removal of a game's leftover staging directory
/// (`.xandvault-staging/<game_id>`) once nothing needs it any more. Called when
/// a user clears or deletes a failed/cancelled transfer from history, so an
/// abandoned partial copy stops silently occupying disk space with no in-app
/// way to reclaim it.
///
/// Deliberately a no-op if any transfer for the same game is still active: that
/// in-flight transfer resumes *into* this exact folder, so wiping it would
/// throw away the very bytes the resume depends on. If we can't determine the
/// active set, we keep the directory (losing real data is worse than leaving a
/// reclaimable folder behind).
pub async fn cleanup_staging_for_game(state: &AppState, game_id: &str) {
    if game_id.is_empty() {
        return;
    }
    match db::list_active_transfers(state.pool()).await {
        Ok(active) if active.iter().any(|t| t.game_id == game_id) => return,
        Ok(_) => {}
        Err(_) => return,
    }
    let cfg = state.config_snapshot().await;
    let staging = PathBuf::from(&cfg.storage_root)
        .join(".xandvault-staging")
        .join(game_id);
    if !staging.exists() {
        return;
    }
    let _ = tokio::task::spawn_blocking(move || {
        if let Err(e) = xandvault_core::fs_util::remove_dir_all_robust(&staging) {
            tracing::warn!("failed to reclaim staging dir {}: {e:#}", staging.display());
        }
    })
    .await;
}

/// Pick a destination path that does not collide with an existing folder.
fn unique_dest(root: &Path, folder_name: &str) -> PathBuf {
    let base = root.join(folder_name);
    if !base.exists() {
        return base;
    }
    for i in 2..1000 {
        let candidate = root.join(format!("{folder_name} ({i})"));
        if !candidate.exists() {
            return candidate;
        }
    }
    root.join(format!("{folder_name} {}", Uuid::new_v4().simple()))
}

/// Like [`unique_dest`] for a single file: the ` (2)` suffix goes before the
/// extension so `setup.exe` collides into `setup (2).exe`, not `setup.exe (2)`.
fn unique_file_dest(root: &Path, file_name: &str) -> PathBuf {
    let base = root.join(file_name);
    if !base.exists() {
        return base;
    }
    let (stem, ext) = match file_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (file_name.to_string(), String::new()),
    };
    for i in 2..1000 {
        let candidate = root.join(format!("{stem} ({i}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    root.join(format!("{stem} {}{ext}", Uuid::new_v4().simple()))
}

/// Move a staged single file into its final location: atomic same-volume
/// rename, with a copy+remove fallback mirroring [`atomic_commit`].
fn atomic_commit_file(staged_file: &Path, dest: &Path) -> Result<()> {
    match std::fs::rename(staged_file, dest) {
        Ok(()) => Ok(()),
        Err(_) => {
            std::fs::copy(staged_file, dest)
                .with_context(|| format!("Failed to commit {}", staged_file.display()))?;
            std::fs::remove_file(staged_file).ok();
            Ok(())
        }
    }
}

/// Move a staged folder into its final location. Uses an atomic same-volume
/// rename; falls back to a recursive copy+remove if rename is unsupported.
fn atomic_commit(staging: &Path, dest: &Path) -> Result<()> {
    match std::fs::rename(staging, dest) {
        Ok(()) => Ok(()),
        Err(_) => {
            copy_dir_recursive(staging, dest)?;
            std::fs::remove_dir_all(staging).ok();
            Ok(())
        }
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target)?;
        } else {
            std::fs::copy(&path, &target)?;
        }
    }
    Ok(())
}
