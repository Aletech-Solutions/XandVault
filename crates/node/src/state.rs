//! Shared application state passed to every axum handler.

use std::collections::HashMap;
use std::sync::Arc;

use reqwest::Client;
use sqlx::SqlitePool;
use tokio::process::Child;
use tokio::sync::{Mutex, RwLock};

use crate::config::NodeConfig;

/// A running on-demand `rclone serve webdav` process exposing one game folder.
pub struct ActiveServe {
    pub child: Child,
}

#[derive(Clone)]
pub struct AppState {
    inner: Arc<AppStateInner>,
}

pub struct AppStateInner {
    pub config: RwLock<NodeConfig>,
    pub pool: SqlitePool,
    pub http: Client,
    /// Active webdav serves keyed by serve id.
    pub serves: Mutex<HashMap<String, ActiveServe>>,
    /// Serializes transfers so only one webdav serve + copy runs at a time.
    pub transfer_lock: Mutex<()>,
}

impl AppState {
    pub fn new(config: NodeConfig, pool: SqlitePool) -> Self {
        let http = Client::builder()
            .user_agent("XandVault-node/0.1")
            .build()
            .unwrap_or_default();
        Self {
            inner: Arc::new(AppStateInner {
                config: RwLock::new(config),
                pool,
                http,
                serves: Mutex::new(HashMap::new()),
                transfer_lock: Mutex::new(()),
            }),
        }
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.inner.pool
    }

    pub fn http(&self) -> &Client {
        &self.inner.http
    }

    pub async fn config_snapshot(&self) -> NodeConfig {
        self.inner.config.read().await.clone()
    }

    pub fn inner(&self) -> &AppStateInner {
        &self.inner
    }
}
