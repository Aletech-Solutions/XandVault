//! XandVault core: shared domain types, catalog storage, content manifests,
//! folder scanning, metadata enrichment, and the rclone wrapper.
//!
//! This crate is UI- and transport-agnostic; the `xandvault-node` binary
//! composes these pieces into an HTTP service.

pub mod db;
pub mod domain;
pub mod fs_util;
pub mod manifest;
pub mod metadata;
pub mod rclone;
pub mod scanner;

pub use domain::{
    Game, GameLocation, Peer, PeerPublic, Transfer, TransferDirection, TransferStatus,
    WatchedFolder,
};
