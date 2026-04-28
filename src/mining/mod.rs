pub mod implementations;
pub mod metrics;
pub mod miner;
pub mod resource_pool;

pub use implementations::TestProofOfWork;
pub use metrics::{update_system_metrics, MiningStats};
pub use miner::RpcMiner;
pub use resource_pool::{
    global_resource_registry, PoWResourcePool, PoWResourceRegistry, PoWResourceStats,
};

/// Generic proof-of-work algorithm trait.
///
/// Implement this for your chosen mining algorithm, then pass it as a type
/// parameter to [`NodeLauncher`](crate::NodeLauncher).
pub trait ProofOfWork: Send + Sync + 'static {
    /// Validates the proof of work for a block.
    fn validate_proof_of_work(
        block: &crate::core::blockchain::Block,
        key: &[u8],
    ) -> Result<(), String>;

    /// Mines a block by finding a valid nonce.
    fn mine_block(
        block: crate::core::blockchain::Block,
        key: &[u8],
    ) -> Result<crate::core::blockchain::Block, String>;
}

/// Mining error type
#[derive(Debug, thiserror::Error)]
pub enum MiningError {
    #[error("Mining error: {0}")]
    Mining(String),
    #[error("Other mining error: {0}")]
    Other(String),
}
