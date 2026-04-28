use crate::core::blockchain::block::Block;
use crate::core::transactions::transaction::Transaction;
use std::time::SystemTime;

/// Result of a reorg operation: (reverted_transactions, confirmed_transactions)
pub type ReorgResult = Option<(Vec<Transaction>, Vec<Transaction>)>;

/// Metadata for orphan blocks including when they were received (inspired by Forest)
#[derive(Debug, Clone)]
pub struct OrphanBlockMeta {
    pub block: Block,
    pub received_at: SystemTime,
}

/// Checkpoint for reorg rollback - stores critical chain state
#[derive(Debug, Clone)]
pub struct ReorgCheckpoint {
    pub tip_hash: Vec<u8>,
    pub tip_height: u64,
    pub current_difficulty: u64,
    pub total_supply: u64,
}
