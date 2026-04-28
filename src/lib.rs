//! # blockchain-rs
//!
//! A generic, configurable blockchain framework. Plug in your own signature
//! scheme and proof-of-work algorithm, define your protocol constants via
//! [`ChainConfig`], and launch a fully operational node with [`NodeLauncher`].
//!
//! ## Quick start
//!
//! ```rust,ignore
//! use blockchain_rs::{ChainConfig, NodeConfig, NodeLauncher, NodeRole};
//! use std::sync::Arc;
//!
//! // 1. Define your chain parameters
//! let (genesis_tx, genesis_block) = make_genesis();
//! let chain = Arc::new(
//!     ChainConfig::builder()
//!         .network_name("my-chain")
//!         .genesis_block(genesis_block)
//!         .genesis_coinbase(genesis_tx)
//!         .target_block_time_ms(30_000)
//!         .build(),
//! );
//!
//! // 2. Create a node config
//! let config = NodeConfig::bootstrap(chain, "/ip4/0.0.0.0/tcp/6009");
//!
//! // 3. Launch
//! NodeLauncher::<MySignature, MyPoW>::new(config)
//!     .run()
//!     .await
//!     .expect("node crashed");
//! ```

// -- Public API surface --
pub mod config;
pub mod launcher;

// -- Core modules --
pub mod core;
pub mod metrics;
pub mod mining;
pub mod networking;
pub mod rpc;
pub mod signatures;
pub mod utils;
pub mod wallet;

// Test utilities (available during tests and when feature-gated)
#[cfg(any(test, feature = "test-utils"))]
pub mod test_utils;

// -- Primary re-exports (the "front door" of the library) --
pub use config::{ChainConfig, ChainConfigBuilder, NodeConfig, NodeRole};
pub use launcher::NodeLauncher;
pub use mining::ProofOfWork;
pub use signatures::Signature;

// -- Secondary re-exports for convenience --
pub use core::{mempool_lmdb, provider, transactions, utxo_set_lmdb, vm, CoreError};
pub use metrics::MetricsError;
pub use mining::{MiningError, TestProofOfWork};
pub use networking::{chain_sync, libp2p, NetworkingError};
pub use rpc::{MiningWork, RpcError};
pub use signatures::{SignatureError, TestSignature};
pub use wallet::WalletError;

/// Main error type for the blockchain framework.
#[derive(Debug, thiserror::Error)]
pub enum BlockchainError {
    #[error("Core error: {0}")]
    Core(#[from] core::CoreError),
    #[error("Signature error: {0}")]
    Signature(#[from] signatures::SignatureError),
    #[error("Mining error: {0}")]
    Mining(#[from] mining::MiningError),
    #[error("Networking error: {0}")]
    Networking(#[from] networking::NetworkingError),
    #[error("Wallet error: {0}")]
    Wallet(#[from] wallet::WalletError),
    #[error("RPC error: {0}")]
    Rpc(#[from] rpc::RpcError),
    #[error("Metrics error: {0}")]
    Metrics(#[from] metrics::MetricsError),
}

pub type BlockchainResult<T> = Result<T, BlockchainError>;
