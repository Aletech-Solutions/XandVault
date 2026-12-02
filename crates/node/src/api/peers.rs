//! `/api/peers` handlers.

use axum::extract::{Path, State};
use axum::Json;
use uuid::Uuid;
use xandvault_core::db;
use xandvault_core::domain::{Peer, PeerPublic, Transfer};

use super::dto::{CreatePeerRequest, PullRequest};
use super::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::transfer_engine;

pub async fn list(State(state): State<AppState>) -> ApiResult<Json<Vec<PeerPublic>>> {
    let peers = db::list_peers(state.pool()).await?;
    Ok(Json(peers.into_iter().map(PeerPublic::from).collect()))
}

/// Peers are always plain `scheme://host[:port]` with no path — this repairs
/// the two mistakes people actually make when typing one in by hand: leaving
/// off `http://` and, much more commonly, leaving off `:8787`. Without an
/// explicit port the URL silently resolves to port 80, where nothing is
/// listening, so the peer looks paired but every request to it just fails.
fn normalize_base_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return trimmed.to_string();
    }
    let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };
    let authority = with_scheme.splitn(2, "://").nth(1).unwrap_or(&with_scheme);
    let has_explicit_port = authority.contains(':')
        && authority
            .rsplit(':')
            .next()
            .is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    if has_explicit_port {
        with_scheme
    } else {
        format!("{with_scheme}:8787")
    }
}

pub async fn create(
    State(state): State<AppState>,
    Json(req): Json<CreatePeerRequest>,
) -> ApiResult<Json<PeerPublic>> {
    let peer = Peer {
        id: Uuid::new_v4().to_string(),
        name: req.name,
        base_url: normalize_base_url(&req.base_url),
        api_token: req.api_token,
        last_seen_at: None,
    };
    db::create_peer(state.pool(), &peer).await?;
    Ok(Json(PeerPublic::from(peer)))
}

#[cfg(test)]
mod normalize_base_url_tests {
    use super::normalize_base_url;

    #[test]
    fn adds_scheme_and_default_port_when_both_missing() {
        assert_eq!(normalize_base_url("192.168.0.5"), "http://192.168.0.5:8787");
    }

    #[test]
    fn adds_default_port_when_only_scheme_present() {
        assert_eq!(
            normalize_base_url("http://192.168.0.5"),
            "http://192.168.0.5:8787"
        );
    }

    #[test]
    fn leaves_explicit_port_untouched() {
        assert_eq!(
            normalize_base_url("http://192.168.0.5:8787"),
            "http://192.168.0.5:8787"
        );
    }

    #[test]
    fn strips_trailing_slash() {
        assert_eq!(
            normalize_base_url("http://192.168.0.5:8787/"),
            "http://192.168.0.5:8787"
        );
    }

    #[test]
    fn adds_scheme_when_port_present_but_no_scheme() {
        assert_eq!(normalize_base_url("192.168.0.5:8787"), "http://192.168.0.5:8787");
    }
}

pub async fn delete_entry(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    db::delete_peer(state.pool(), &id).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Marketplace "download": pull a copy of a game from this peer's catalog
/// without requiring the peer to give up its own copy.
pub async fn pull(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<PullRequest>,
) -> ApiResult<Json<Transfer>> {
    let transfer = transfer_engine::pull_from_peer_catalog(&state, &id, &req.game_id)
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok(Json(transfer))
}
