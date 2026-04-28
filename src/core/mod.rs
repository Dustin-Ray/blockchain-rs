//! Core blockchain functionality

pub mod blockchain;
pub mod lmdb_utils;
pub mod mempool_lmdb;
pub mod mempool_metrics;
pub mod node_metrics;
pub mod provider;
pub mod transactions;
pub mod utils;
pub mod utxo_set_lmdb;
pub mod vm;

pub use utils::merkle_tree;

pub use mempool_lmdb::*;
pub use provider::*;
pub use transactions::*;
pub use utxo_set_lmdb::*;
pub use vm::*;

/// Core error type
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("Blockchain error: {0}")]
    Blockchain(String),
    #[error("Mempool error: {0}")]
    Mempool(String),
    #[error("Transaction error: {0}")]
    Transaction(String),
    #[error("VM error: {0}")]
    Vm(String),
    #[error("Storage error: {0}")]
    Storage(String),
    #[error("Protocol error: {0}")]
    Protocol(String),
}
