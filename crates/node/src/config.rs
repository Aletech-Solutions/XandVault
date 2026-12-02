//! Node configuration: bootstrap settings loaded from `config.json` in the
//! data directory. Secrets (api_token, webdav_pass) are generated on first run.

use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeConfig {
    /// Friendly name shown in dashboards and to peers.
    pub node_name: String,
    /// Host:port the HTTP API binds to.
    pub bind_addr: String,
    /// Hostname/IP other nodes should use to reach this node (for webdav URLs).
    pub advertised_host: String,
    /// Port used for the on-demand `rclone serve webdav` server.
    pub webdav_port: u16,
    /// Directory where inbound games are committed and served from.
    pub storage_root: String,
    /// Path to the rclone binary.
    pub rclone_path: String,
    /// Bearer token peers must present to call this node's API.
    pub api_token: String,
    /// WebDAV basic-auth user this node serves with.
    pub webdav_user: String,
    /// WebDAV basic-auth password this node serves with.
    pub webdav_pass: String,
    /// Optional SteamGridDB API key for metadata image enrichment.
    #[serde(default)]
    pub sgdb_api_key: Option<String>,

    /// Absolute path to the data directory (not serialized; set at load time).
    #[serde(skip)]
    pub data_dir: PathBuf,
}

impl NodeConfig {
    /// Resolve the data directory, honoring `XANDVAULT_DATA_DIR` if set.
    pub fn data_dir() -> PathBuf {
        if let Ok(dir) = std::env::var("XANDVAULT_DATA_DIR") {
            return PathBuf::from(dir);
        }
        let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
        base.join("XandVault")
    }

    pub fn config_path() -> PathBuf {
        Self::data_dir().join("config.json")
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("vault.db")
    }

    pub fn image_dir(&self) -> PathBuf {
        self.data_dir.join("images")
    }

    /// Load config from disk, creating a default config (with fresh secrets)
    /// on first run.
    pub fn load_or_init() -> Result<NodeConfig> {
        let data_dir = Self::data_dir();
        std::fs::create_dir_all(&data_dir)
            .with_context(|| format!("Failed to create data dir {}", data_dir.display()))?;

        let path = Self::config_path();
        if path.exists() {
            let text = std::fs::read_to_string(&path)
                .with_context(|| format!("Failed to read {}", path.display()))?;
            let mut cfg: NodeConfig =
                serde_json::from_str(&text).context("Failed to parse config.json")?;
            cfg.data_dir = data_dir;
            Ok(cfg)
        } else {
            let storage_root = data_dir.join("games");
            std::fs::create_dir_all(&storage_root).ok();
            let cfg = NodeConfig {
                node_name: default_node_name(),
                bind_addr: "0.0.0.0:8787".to_string(),
                advertised_host: default_advertised_host(),
                webdav_port: 8788,
                storage_root: storage_root.to_string_lossy().to_string(),
                rclone_path: default_rclone_path(),
                api_token: Uuid::new_v4().simple().to_string(),
                webdav_user: "vault".to_string(),
                webdav_pass: Uuid::new_v4().simple().to_string(),
                sgdb_api_key: None,
                data_dir,
            };
            cfg.save()?;
            Ok(cfg)
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_path();
        let text = serde_json::to_string_pretty(self).context("Failed to serialize config")?;
        std::fs::write(&path, text).with_context(|| format!("Failed to write {}", path.display()))?;
        Ok(())
    }
}

/// Prefer a copy of `rclone` sitting next to this binary (as shipped in the
/// standalone distribution folder) so a fresh node works out of the box even
/// when rclone isn't on `PATH`; fall back to relying on `PATH` otherwise.
fn default_rclone_path() -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let name = if cfg!(windows) { "rclone.exe" } else { "rclone" };
            let candidate = dir.join(name);
            if candidate.is_file() {
                return candidate.to_string_lossy().to_string();
            }
        }
    }
    "rclone".to_string()
}

fn default_node_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "XandVault Node".to_string())
}

/// `advertised_host` is what this node tells peers to use when building the
/// webdav URL they should pull from — `127.0.0.1` is useless for that (a
/// peer resolving it means *itself*, not us), yet it's the easy default to
/// reach for. Best-effort detect this machine's LAN-facing IP instead by
/// asking the OS which local interface it would route a packet out from;
/// this performs no actual network I/O (UDP `connect` just resolves
/// routing), so it works even without internet access. Falls back to
/// `127.0.0.1` only if detection fails entirely (e.g. no network at all).
fn default_advertised_host() -> String {
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|socket| {
            socket.connect("8.8.8.8:80")?;
            socket.local_addr()
        })
        .map(|addr| addr.ip().to_string())
        .unwrap_or_else(|_| "127.0.0.1".to_string())
}
