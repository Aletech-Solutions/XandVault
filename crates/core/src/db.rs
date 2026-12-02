//! SQLite catalog access layer for a XandVault node.
//!
//! Follows the same patterns as XandStation's `db.rs`: a shared `SqlitePool`,
//! plain `sqlx::query` calls, and row-mapping helpers. JSON-encoded string
//! arrays (genres/developers/publishers) match the XandStation convention.

use std::str::FromStr;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};

use crate::domain::{
    FolderKind, Game, GameKind, GameLocation, Peer, Transfer, TransferDirection, TransferStatus,
    WatchedFolder,
};
use crate::manifest::ManifestFile;

/// Open (creating if needed) the vault catalog database at `db_path` and run
/// migrations.
pub async fn open(db_path: &str) -> Result<SqlitePool> {
    let url = format!("sqlite:{db_path}");
    let opts = SqliteConnectOptions::from_str(&url)
        .context("Invalid sqlite URL")?
        .create_if_missing(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(opts)
        .await
        .context("Failed to open vault.db")?;
    run_migrations(&pool).await?;
    Ok(pool)
}

pub async fn run_migrations(pool: &SqlitePool) -> Result<()> {
    sqlx::query(include_str!("../migrations/0001_init.sql"))
        .execute(pool)
        .await
        .context("vault.db migration failed")?;
    // Column additions for databases created before the column existed. The
    // CREATE TABLE above is IF NOT EXISTS, so on an old database these tables
    // predate the new columns; ALTER is not idempotent in SQLite, so a
    // "duplicate column" failure just means the column is already there.
    for stmt in [
        "ALTER TABLE games ADD COLUMN kind TEXT NOT NULL DEFAULT 'installed'",
        "ALTER TABLE watched_folders ADD COLUMN kind TEXT NOT NULL DEFAULT 'games'",
    ] {
        if let Err(e) = sqlx::query(stmt).execute(pool).await {
            let msg = e.to_string();
            if !msg.contains("duplicate column") {
                return Err(anyhow::anyhow!("vault.db column migration failed: {msg}"));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Row mapping
// ---------------------------------------------------------------------------

fn parse_dt(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

fn parse_opt_dt(s: Option<String>) -> Option<DateTime<Utc>> {
    s.as_deref().map(parse_dt)
}

fn json_array(s: &str) -> Vec<String> {
    serde_json::from_str(s).unwrap_or_default()
}

fn row_to_game(row: &sqlx::sqlite::SqliteRow) -> Game {
    Game {
        id: row.get("id"),
        title: row.get("title"),
        folder_path: row.get("folder_path"),
        size_bytes: row.get("size_bytes"),
        file_count: row.get("file_count"),
        manifest_hash: row.get("manifest_hash"),
        location: GameLocation::from_str_lenient(&row.get::<String, _>("location")),
        remote_peer_id: row.get("remote_peer_id"),
        cover_image_path: row.get("cover_image_path"),
        hero_image_path: row.get("hero_image_path"),
        description: row.get("description"),
        genres: json_array(&row.get::<String, _>("genres")),
        developers: json_array(&row.get::<String, _>("developers")),
        publishers: json_array(&row.get::<String, _>("publishers")),
        release_year: row.get("release_year"),
        kind: GameKind::from_str_lenient(&row.get::<String, _>("kind")),
        added_at: parse_dt(&row.get::<String, _>("added_at")),
        updated_at: parse_dt(&row.get::<String, _>("updated_at")),
    }
}

// ---------------------------------------------------------------------------
// Games
// ---------------------------------------------------------------------------

pub async fn list_games(pool: &SqlitePool) -> Result<Vec<Game>> {
    let rows = sqlx::query("SELECT * FROM games ORDER BY title COLLATE NOCASE ASC")
        .fetch_all(pool)
        .await?;
    Ok(rows.iter().map(row_to_game).collect())
}

pub async fn get_game(pool: &SqlitePool, id: &str) -> Result<Option<Game>> {
    let row = sqlx::query("SELECT * FROM games WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row.as_ref().map(row_to_game))
}

pub async fn get_game_by_path(pool: &SqlitePool, folder_path: &str) -> Result<Option<Game>> {
    let row = sqlx::query("SELECT * FROM games WHERE folder_path = ?")
        .bind(folder_path)
        .fetch_optional(pool)
        .await?;
    Ok(row.as_ref().map(row_to_game))
}

#[allow(clippy::too_many_arguments)]
pub async fn upsert_game(pool: &SqlitePool, game: &Game) -> Result<()> {
    sqlx::query(
        "INSERT INTO games (id, title, folder_path, size_bytes, file_count, manifest_hash,
            location, remote_peer_id, cover_image_path, hero_image_path, description,
            genres, developers, publishers, release_year, kind, added_at, updated_at)
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
         ON CONFLICT(id) DO UPDATE SET
            title = excluded.title,
            folder_path = excluded.folder_path,
            size_bytes = excluded.size_bytes,
            file_count = excluded.file_count,
            manifest_hash = excluded.manifest_hash,
            location = excluded.location,
            remote_peer_id = excluded.remote_peer_id,
            cover_image_path = excluded.cover_image_path,
            hero_image_path = excluded.hero_image_path,
            description = excluded.description,
            genres = excluded.genres,
            developers = excluded.developers,
            publishers = excluded.publishers,
            release_year = excluded.release_year,
            kind = excluded.kind,
            updated_at = excluded.updated_at",
    )
    .bind(&game.id)
    .bind(&game.title)
    .bind(&game.folder_path)
    .bind(game.size_bytes)
    .bind(game.file_count)
    .bind(&game.manifest_hash)
    .bind(game.location.as_str())
    .bind(&game.remote_peer_id)
    .bind(&game.cover_image_path)
    .bind(&game.hero_image_path)
    .bind(&game.description)
    .bind(serde_json::to_string(&game.genres).unwrap_or_else(|_| "[]".into()))
    .bind(serde_json::to_string(&game.developers).unwrap_or_else(|_| "[]".into()))
    .bind(serde_json::to_string(&game.publishers).unwrap_or_else(|_| "[]".into()))
    .bind(game.release_year)
    .bind(game.kind.as_str())
    .bind(game.added_at.to_rfc3339())
    .bind(game.updated_at.to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn set_game_location(
    pool: &SqlitePool,
    game_id: &str,
    location: GameLocation,
    remote_peer_id: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "UPDATE games SET location = ?, remote_peer_id = ?, updated_at = ? WHERE id = ?",
    )
    .bind(location.as_str())
    .bind(remote_peer_id)
    .bind(Utc::now().to_rfc3339())
    .bind(game_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_game(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM games WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Peers
// ---------------------------------------------------------------------------

fn row_to_peer(row: &sqlx::sqlite::SqliteRow) -> Peer {
    Peer {
        id: row.get("id"),
        name: row.get("name"),
        base_url: row.get("base_url"),
        api_token: row.get("api_token"),
        last_seen_at: parse_opt_dt(row.get("last_seen_at")),
    }
}

pub async fn list_peers(pool: &SqlitePool) -> Result<Vec<Peer>> {
    let rows = sqlx::query("SELECT * FROM peers ORDER BY name COLLATE NOCASE ASC")
        .fetch_all(pool)
        .await?;
    Ok(rows.iter().map(row_to_peer).collect())
}

pub async fn get_peer(pool: &SqlitePool, id: &str) -> Result<Option<Peer>> {
    let row = sqlx::query("SELECT * FROM peers WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row.as_ref().map(row_to_peer))
}

pub async fn create_peer(pool: &SqlitePool, peer: &Peer) -> Result<()> {
    sqlx::query(
        "INSERT INTO peers (id, name, base_url, api_token, last_seen_at)
         VALUES (?,?,?,?,?)
         ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            base_url = excluded.base_url,
            api_token = excluded.api_token",
    )
    .bind(&peer.id)
    .bind(&peer.name)
    .bind(&peer.base_url)
    .bind(&peer.api_token)
    .bind(peer.last_seen_at.map(|d| d.to_rfc3339()))
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn touch_peer(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("UPDATE peers SET last_seen_at = ? WHERE id = ?")
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn delete_peer(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM peers WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Watched folders
// ---------------------------------------------------------------------------

fn row_to_folder(row: &sqlx::sqlite::SqliteRow) -> WatchedFolder {
    WatchedFolder {
        id: row.get("id"),
        path: row.get("path"),
        enabled: row.get::<i64, _>("enabled") != 0,
        kind: FolderKind::from_str_lenient(&row.get::<String, _>("kind")),
    }
}

pub async fn list_folders(pool: &SqlitePool) -> Result<Vec<WatchedFolder>> {
    let rows = sqlx::query("SELECT * FROM watched_folders ORDER BY path ASC")
        .fetch_all(pool)
        .await?;
    Ok(rows.iter().map(row_to_folder).collect())
}

pub async fn create_folder(pool: &SqlitePool, folder: &WatchedFolder) -> Result<()> {
    sqlx::query(
        "INSERT INTO watched_folders (id, path, enabled, kind) VALUES (?,?,?,?)
         ON CONFLICT(path) DO UPDATE SET enabled = excluded.enabled, kind = excluded.kind",
    )
    .bind(&folder.id)
    .bind(&folder.path)
    .bind(if folder.enabled { 1i64 } else { 0i64 })
    .bind(folder.kind.as_str())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_folder(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM watched_folders WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Transfers
// ---------------------------------------------------------------------------

fn row_to_transfer(row: &sqlx::sqlite::SqliteRow) -> Transfer {
    Transfer {
        id: row.get("id"),
        game_id: row.get("game_id"),
        game_title: row.get("game_title"),
        direction: TransferDirection::from_str_lenient(&row.get::<String, _>("direction")),
        peer_id: row.get("peer_id"),
        status: TransferStatus::from_str_lenient(&row.get::<String, _>("status")),
        bytes_total: row.get("bytes_total"),
        bytes_done: row.get("bytes_done"),
        error_message: row.get("error_message"),
        started_at: parse_dt(&row.get::<String, _>("started_at")),
        completed_at: parse_opt_dt(row.get("completed_at")),
    }
}

pub async fn list_transfers(pool: &SqlitePool) -> Result<Vec<Transfer>> {
    let rows = sqlx::query("SELECT * FROM transfers ORDER BY started_at DESC")
        .fetch_all(pool)
        .await?;
    Ok(rows.iter().map(row_to_transfer).collect())
}

pub async fn list_active_transfers(pool: &SqlitePool) -> Result<Vec<Transfer>> {
    let rows = sqlx::query(
        "SELECT * FROM transfers
         WHERE status NOT IN ('completed','failed','cancelled')
         ORDER BY started_at DESC",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(row_to_transfer).collect())
}

pub async fn get_transfer(pool: &SqlitePool, id: &str) -> Result<Option<Transfer>> {
    let row = sqlx::query("SELECT * FROM transfers WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row.as_ref().map(row_to_transfer))
}

pub async fn create_transfer(pool: &SqlitePool, t: &Transfer) -> Result<()> {
    sqlx::query(
        "INSERT INTO transfers (id, game_id, game_title, direction, peer_id, status,
            bytes_total, bytes_done, error_message, started_at, completed_at)
         VALUES (?,?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(&t.id)
    .bind(&t.game_id)
    .bind(&t.game_title)
    .bind(t.direction.as_str())
    .bind(&t.peer_id)
    .bind(t.status.as_str())
    .bind(t.bytes_total)
    .bind(t.bytes_done)
    .bind(&t.error_message)
    .bind(t.started_at.to_rfc3339())
    .bind(t.completed_at.map(|d| d.to_rfc3339()))
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn update_transfer_status(
    pool: &SqlitePool,
    id: &str,
    status: TransferStatus,
    error_message: Option<&str>,
) -> Result<()> {
    let completed_at = if status.is_terminal() {
        Some(Utc::now().to_rfc3339())
    } else {
        None
    };
    sqlx::query(
        "UPDATE transfers SET status = ?, error_message = ?,
            completed_at = COALESCE(?, completed_at) WHERE id = ?",
    )
    .bind(status.as_str())
    .bind(error_message)
    .bind(completed_at)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn update_transfer_progress(
    pool: &SqlitePool,
    id: &str,
    bytes_done: i64,
) -> Result<()> {
    sqlx::query("UPDATE transfers SET bytes_done = ? WHERE id = ?")
        .bind(bytes_done)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Delete a single transfer's history row (and its per-file manifest rows).
/// Refuses to delete transfers still in progress — cancel first. Returns
/// `false` (no-op) if the transfer doesn't exist or isn't terminal yet, so
/// callers never end up wiping an active transfer's manifest rows.
pub async fn delete_transfer(pool: &SqlitePool, id: &str) -> Result<bool> {
    let mut tx = pool.begin().await?;
    let result = sqlx::query(
        "DELETE FROM transfers WHERE id = ? AND status IN ('completed','failed','cancelled')",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        tx.rollback().await?;
        return Ok(false);
    }
    sqlx::query("DELETE FROM transfer_files WHERE transfer_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}

/// Clear every terminal (completed/failed/cancelled) transfer's history —
/// active transfers are left untouched.
pub async fn clear_terminal_transfers(pool: &SqlitePool) -> Result<u64> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "DELETE FROM transfer_files WHERE transfer_id IN
            (SELECT id FROM transfers WHERE status IN ('completed','failed','cancelled'))",
    )
    .execute(&mut *tx)
    .await?;
    let result = sqlx::query(
        "DELETE FROM transfers WHERE status IN ('completed','failed','cancelled')",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(result.rows_affected())
}

pub async fn save_transfer_files(
    pool: &SqlitePool,
    transfer_id: &str,
    files: &[ManifestFile],
) -> Result<()> {
    let mut tx = pool.begin().await?;
    for f in files {
        sqlx::query(
            "INSERT INTO transfer_files (transfer_id, relative_path, size, hash, verified)
             VALUES (?,?,?,?,0)
             ON CONFLICT(transfer_id, relative_path) DO UPDATE SET
                size = excluded.size, hash = excluded.hash",
        )
        .bind(transfer_id)
        .bind(&f.relative_path)
        .bind(f.size as i64)
        .bind(&f.hash)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

pub async fn get_setting(pool: &SqlitePool, key: &str) -> Result<Option<String>> {
    let row = sqlx::query("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| r.get::<String, _>("value")))
}

pub async fn set_setting(pool: &SqlitePool, key: &str, value: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?,?)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(key)
    .bind(value)
    .execute(pool)
    .await?;
    Ok(())
}
