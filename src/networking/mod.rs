//! P2P networking functionality

pub mod chain_sync;
pub mod libp2p;

pub use chain_sync::{bad_block_cache, chain_follower, network_context, sync_status};
pub use libp2p::*;

/// Networking error type
#[derive(Debug, thiserror::Error)]
pub enum NetworkingError {
    #[error("Chain sync error: {0}")]
    ChainSync(String),
    #[error("Libp2p error: {0}")]
    Libp2p(String),
    #[error("Other networking error: {0}")]
    Other(String),
}
