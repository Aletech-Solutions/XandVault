//! Pure data types shared across the XandVault core and node crates.
//!
//! These mirror the SQLite catalog schema and the JSON payloads exchanged
//! between peer nodes over the REST API.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Where a game's files currently live, from this node's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameLocation {
    /// Files are present on this node's storage root.
    Local,
    /// Files have been archived to a peer; only the catalog entry remains here.
    Remote,
    /// An outbound transfer is in progress (files still local until verified).
    TransferringOut,
    /// An inbound transfer is in progress (files staged, not yet committed).
    TransferringIn,
}

impl GameLocation {
    pub fn as_str(&self) -> &'static str {
        match self {
            GameLocation::Local => "local",
            GameLocation::Remote => "remote",
            GameLocation::TransferringOut => "transferring_out",
            GameLocation::TransferringIn => "transferring_in",
        }
    }

    pub fn from_str_lenient(s: &str) -> GameLocation {
        match s {
            "remote" => GameLocation::Remote,
            "transferring_out" => GameLocation::TransferringOut,
            "transferring_in" => GameLocation::TransferringIn,
            _ => GameLocation::Local,
        }
    }
}

/// What the catalog entry's files *are*: a ready-to-play installed game
/// folder, or an installer (a setup executable / disc image / installer
/// folder) that still has to be run to produce a playable game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameKind {
    Installed,
    Installer,
}

impl GameKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            GameKind::Installed => "installed",
            GameKind::Installer => "installer",
        }
    }

    pub fn from_str_lenient(s: &str) -> GameKind {
        match s {
            "installer" => GameKind::Installer,
            _ => GameKind::Installed,
        }
    }
}

impl Default for GameKind {
    fn default() -> Self {
        GameKind::Installed
    }
}

/// A game folder tracked in the local catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Game {
    pub id: String,
    pub title: String,
    /// Absolute path to the game's root folder on this node (when local).
    pub folder_path: String,
    pub size_bytes: i64,
    pub file_count: i64,
    /// Whole-folder BLAKE3 hash (hex), computed from the manifest.
    pub manifest_hash: Option<String>,
    pub location: GameLocation,
    /// Name of the peer holding the files when `location == Remote`.
    pub remote_peer_id: Option<String>,
    pub cover_image_path: Option<String>,
    pub hero_image_path: Option<String>,
    pub description: Option<String>,
    pub genres: Vec<String>,
    pub developers: Vec<String>,
    pub publishers: Vec<String>,
    pub release_year: Option<i64>,
    /// Installed game folder vs. installer (setup exe / disc image / repack).
    #[serde(default)]
    pub kind: GameKind,
    pub added_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A paired remote node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Peer {
    pub id: String,
    pub name: String,
    /// Base URL, e.g. `http://192.168.1.50:8787`.
    pub base_url: String,
    /// Bearer token used to authenticate requests to this peer.
    pub api_token: String,
    pub last_seen_at: Option<DateTime<Utc>>,
}

/// A public (token-free) view of a peer for API responses.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerPublic {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub last_seen_at: Option<DateTime<Utc>>,
}

impl From<Peer> for PeerPublic {
    fn from(p: Peer) -> Self {
        PeerPublic {
            id: p.id,
            name: p.name,
            base_url: p.base_url,
            last_seen_at: p.last_seen_at,
        }
    }
}

/// What a watched folder contains, which decides how a scan interprets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderKind {
    /// Installed game folders — a subfolder counts only if it holds a
    /// launchable executable.
    Games,
    /// Installers — non-empty subfolders (repacks) and loose installer
    /// files (setup exes, disc images, archives) all count.
    Installers,
}

impl FolderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            FolderKind::Games => "games",
            FolderKind::Installers => "installers",
        }
    }

    pub fn from_str_lenient(s: &str) -> FolderKind {
        match s {
            "installers" => FolderKind::Installers,
            _ => FolderKind::Games,
        }
    }
}

impl Default for FolderKind {
    fn default() -> Self {
        FolderKind::Games
    }
}

/// A folder that the node scans for game folders.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchedFolder {
    pub id: String,
    pub path: String,
    pub enabled: bool,
    #[serde(default)]
    pub kind: FolderKind,
}

/// Direction of a transfer relative to *this* node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferDirection {
    /// This node is sending files to a peer (archiving away).
    Outbound,
    /// This node is receiving files from a peer (restoring/storing here).
    Inbound,
}

impl TransferDirection {
    pub fn as_str(&self) -> &'static str {
        match self {
            TransferDirection::Outbound => "outbound",
            TransferDirection::Inbound => "inbound",
        }
    }
    pub fn from_str_lenient(s: &str) -> TransferDirection {
        match s {
            "inbound" => TransferDirection::Inbound,
            _ => TransferDirection::Outbound,
        }
    }
}

/// Lifecycle status of a transfer. The ordering encodes the happy-path
/// progression; `Failed`/`Cancelled` are terminal off-path states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferStatus {
    Pending,
    BuildingManifest,
    Copying,
    Verifying,
    Committing,
    Completed,
    Failed,
    Cancelled,
}

impl TransferStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            TransferStatus::Pending => "pending",
            TransferStatus::BuildingManifest => "building_manifest",
            TransferStatus::Copying => "copying",
            TransferStatus::Verifying => "verifying",
            TransferStatus::Committing => "committing",
            TransferStatus::Completed => "completed",
            TransferStatus::Failed => "failed",
            TransferStatus::Cancelled => "cancelled",
        }
    }
    pub fn from_str_lenient(s: &str) -> TransferStatus {
        match s {
            "building_manifest" => TransferStatus::BuildingManifest,
            "copying" => TransferStatus::Copying,
            "verifying" => TransferStatus::Verifying,
            "committing" => TransferStatus::Committing,
            "completed" => TransferStatus::Completed,
            "failed" => TransferStatus::Failed,
            "cancelled" => TransferStatus::Cancelled,
            _ => TransferStatus::Pending,
        }
    }
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            TransferStatus::Completed | TransferStatus::Failed | TransferStatus::Cancelled
        )
    }
}

/// A transfer record tracked in the catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Transfer {
    pub id: String,
    pub game_id: String,
    pub game_title: String,
    pub direction: TransferDirection,
    pub peer_id: String,
    pub status: TransferStatus,
    pub bytes_total: i64,
    pub bytes_done: i64,
    pub error_message: Option<String>,
    pub started_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}
