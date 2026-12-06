//! Data-transfer objects exchanged over the REST API between nodes and with
//! the dashboard / XandStation client.

use serde::{Deserialize, Serialize};
use xandvault_core::manifest::Manifest;

/// WebDAV basic-auth credential for pulling a game from a source node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebdavCredential {
    pub url: String,
    pub user: String,
    pub pass: String,
}

/// Cover/hero art carried alongside a transfer so the destination node ends
/// up with a working image instead of losing it. Online-enriched art is
/// already a globally-reachable URL, so it travels as-is (`remote_url`); a
/// locally-uploaded custom image only exists as a file on the source node,
/// so its raw bytes are embedded (`data_base64`) and the destination saves
/// its own copy, served the same way the source served it.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TransferImage {
    #[serde(default)]
    pub remote_url: Option<String>,
    #[serde(default)]
    pub data_base64: Option<String>,
    #[serde(default)]
    pub ext: Option<String>,
}

/// Portable game metadata carried alongside a transfer so the receiver can
/// create an identical catalog entry (shared id across nodes).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferGameMeta {
    pub id: String,
    pub title: String,
    pub size_bytes: i64,
    pub file_count: i64,
    pub manifest_hash: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub developers: Vec<String>,
    #[serde(default)]
    pub publishers: Vec<String>,
    #[serde(default)]
    pub release_year: Option<i64>,
    #[serde(default)]
    pub cover: Option<TransferImage>,
    #[serde(default)]
    pub hero: Option<TransferImage>,
    /// Installed game vs. installer (defaults keep old peers compatible).
    #[serde(default)]
    pub kind: xandvault_core::domain::GameKind,
    /// True when the game is a single loose file (e.g. a setup exe or an
    /// archive) rather than a folder — the receiver then commits it as a
    /// file under `folder_name` instead of renaming the staging directory.
    #[serde(default)]
    pub is_single_file: bool,
}

/// Body of `POST /api/transfers` — asks *this* node to pull a game from the
/// given webdav source into local storage (an inbound transfer).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartInboundRequest {
    pub game: TransferGameMeta,
    pub manifest: Manifest,
    /// Folder name to commit the game under in the storage root.
    pub folder_name: String,
    pub source: WebdavCredential,
    /// Path of the game folder relative to the webdav root.
    pub source_relative_path: String,
    /// Peer id of the source node, from this node's perspective (optional).
    #[serde(default)]
    pub source_peer_id: Option<String>,
}

/// Body of `POST /api/games/import` — register an arbitrary local game folder
/// (e.g. from XandStation) into this node's catalog without requiring it to be
/// under a watched folder. Returns the catalog `Game`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportGameRequest {
    pub folder_path: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub cover_image_path: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub developers: Vec<String>,
    #[serde(default)]
    pub publishers: Vec<String>,
    #[serde(default)]
    pub release_year: Option<i64>,
}

/// Body of `PATCH /api/games/:id` — set a game's details by hand (for games no
/// metadata provider knows, e.g. your own builds). Every field is optional:
/// a field left out is kept as it is; an empty string / empty list clears it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateGameRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub genres: Option<Vec<String>>,
    #[serde(default)]
    pub developers: Option<Vec<String>>,
    #[serde(default)]
    pub publishers: Option<Vec<String>>,
    /// `0` clears the year.
    #[serde(default)]
    pub release_year: Option<i64>,
}

/// Body of `POST /api/games/:id/enrich` — fetch metadata (text + art) from
/// online providers. By default, art the user already set (custom-uploaded
/// or previously enriched) is left alone and only missing fields are filled
/// in; pass `force: true` to overwrite everything, including existing art.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EnrichRequest {
    #[serde(default)]
    pub force: bool,
}

/// Body of `POST /api/metadata/search` — search a metadata provider by title
/// and return candidate hits for a picker UI (no game is modified).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchMetadataRequest {
    pub query: String,
    #[serde(default = "default_metadata_provider")]
    pub provider: String,
}

fn default_metadata_provider() -> String {
    "steam".to_string()
}

/// Body of `POST /api/games/:id/apply-metadata` — apply a specific candidate
/// (chosen from a search) to a game. Same art-preservation rules as enrich:
/// existing cover/hero are kept unless `force` is set.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyMetadataRequest {
    pub provider: String,
    pub external_id: String,
    #[serde(default)]
    pub force: bool,
}

/// Body of `POST /api/games/:id/archive` — orchestrate sending a local game
/// to a paired peer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveRequest {
    pub peer_id: String,
    /// When true, delete the local copy after the peer verifies (move
    /// semantics). Defaults to true.
    #[serde(default = "default_true")]
    pub delete_after: bool,
}

fn default_true() -> bool {
    true
}

/// Response from `POST /api/games/:id/serve` — the source node has started an
/// on-demand webdav server exposing the requested game.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServeResponse {
    pub serve_id: String,
    pub credential: WebdavCredential,
    pub relative_path: String,
}

/// One row in the aggregated network catalog (`GET /api/catalog`): either a
/// locally-held game (`peer_id: None`) or a game discovered on a paired peer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub peer_id: Option<String>,
    pub peer_name: Option<String>,
    pub game: xandvault_core::domain::Game,
}

/// Body of `POST /api/peers/:id/pull` — ask this node to download a copy of
/// a game currently held by the given peer, without requiring the peer to
/// delete its own copy (duplication, not a move).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PullRequest {
    pub game_id: String,
}

/// Body of `POST /api/peers`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatePeerRequest {
    pub name: String,
    pub base_url: String,
    pub api_token: String,
}

/// Body of `POST /api/folders`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateFolderRequest {
    pub path: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub kind: xandvault_core::domain::FolderKind,
}

/// Body of `PUT /api/settings`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateSettingsRequest {
    #[serde(default)]
    pub node_name: Option<String>,
    #[serde(default)]
    pub advertised_host: Option<String>,
    #[serde(default)]
    pub webdav_port: Option<u16>,
    #[serde(default)]
    pub storage_root: Option<String>,
    #[serde(default)]
    pub rclone_path: Option<String>,
    #[serde(default)]
    pub sgdb_api_key: Option<String>,
}

/// Public settings view (secrets included so a peer operator can copy the
/// token during pairing; the API itself is bearer-protected).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsView {
    pub node_name: String,
    pub bind_addr: String,
    pub advertised_host: String,
    pub webdav_port: u16,
    pub storage_root: String,
    pub rclone_path: String,
    pub api_token: String,
    pub sgdb_api_key: Option<String>,
    pub rclone_ok: bool,
    pub rclone_version: Option<String>,
}

/// Capacity/usage for a single local fixed drive, for the dashboard's
/// storage widget.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskUsageInfo {
    /// Drive root, e.g. `C:\` on Windows.
    pub path: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub used_bytes: u64,
    pub used_percent: f32,
}
