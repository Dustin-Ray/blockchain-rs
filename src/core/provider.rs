use crate::core::blockchain::{
    chain::Blockchain,
    store_lmdb::{BlockStore, HeadChange},
    Block,
};
use crate::core::transactions::transaction::Transaction;
use crate::mining::ProofOfWork;
use crate::signatures::Signature;
use async_trait::async_trait;
use parking_lot::RwLock;
use std::sync::Arc;
use tokio::sync::broadcast::{Receiver as Subscriber, Sender as Publisher};

/// This is the default Provider implementation that will be used for the
/// `mpool` RPC.
pub struct MpoolRpcProvider<S: Signature + Sync + Send, P: ProofOfWork> {
    subscriber: Publisher<HeadChange>,
    blockchain: Arc<RwLock<Blockchain<S, P>>>,
}

impl<S: Signature + Sync + Send, P: ProofOfWork> MpoolRpcProvider<S, P> {
    pub fn new(
        subscriber: Publisher<HeadChange>,
        blockchain: Arc<RwLock<Blockchain<S, P>>>,
    ) -> Self {
        MpoolRpcProvider {
            subscriber,
            blockchain,
        }
    }
}

#[derive(Debug)]
pub enum ProviderError {
    NotFound(String),
    StoreError(String),
    Other(String),
}

#[async_trait]
pub trait Provider<S: Signature + Sync + Send, P: ProofOfWork> {
    /// Subscribe to changes in the blockchain head (new blocks)
    fn subscribe_head_changes(&self) -> Subscriber<HeadChange>;

    /// Get the current best block (heaviest block)
    fn get_heaviest_block(&self) -> Arc<Block>;

    /// Retrieve transactions associated with a given block
    fn transactions_for_block(&self, block: &Block) -> Result<Vec<Transaction>, ProviderError>;

    /// Load a block given its hash
    fn load_block(&self, hash: &[u8]) -> Result<Arc<Block>, ProviderError>;

    /// Compute the current required base fee or fee rate for transactions
    fn compute_base_fee(&self) -> u64;

    /// Maximum number of transactions allowed per sender in mempool
    fn max_pending_transactions_per_sender(&self) -> usize {
        1000
    }
}

#[async_trait]
impl<S: Signature + Sync + Send, P: ProofOfWork> Provider<S, P> for MpoolRpcProvider<S, P> {
    fn subscribe_head_changes(&self) -> Subscriber<HeadChange> {
        self.subscriber.subscribe()
    }

    fn get_heaviest_block(&self) -> Arc<Block> {
        let blockchain = self.blockchain.read();
        let tip_hash = &blockchain.tip_hash;
        blockchain
            .chain_store
            .as_ref()
            .ok_or_else(|| ProviderError::Other("Chain store not initialized".into()))
            .and_then(|store| {
                store
                    .get_block(tip_hash)
                    .map(Arc::new)
                    .ok_or_else(|| ProviderError::NotFound("Tip block not found".into()))
            })
            .unwrap_or_else(|_| {
                // Fallback to genesis block if tip block is not available
                Arc::new(Block::new(vec![], vec![], 0, 0, 0, 1, 1, 0))
            })
    }

    fn transactions_for_block(&self, block: &Block) -> Result<Vec<Transaction>, ProviderError> {
        Ok(block.transactions.clone())
    }

    fn load_block(&self, hash: &[u8]) -> Result<Arc<Block>, ProviderError> {
        let blockchain = self.blockchain.read();
        blockchain
            .chain_store
            .as_ref()
            .ok_or_else(|| ProviderError::Other("Chain store not initialized".into()))?
            .get_block(hash)
            .map(Arc::new)
            .ok_or_else(|| ProviderError::NotFound("Block not found".into()))
    }

    fn compute_base_fee(&self) -> u64 {
        const MIN_FEE: u64 = 1000;
        let blockchain = self.blockchain.read();
        let recent_blocks = blockchain
            .chain_store
            .as_ref()
            .map(|store| store.get_recent_blocks(10))
            .unwrap_or_default();
        let mut fees: Vec<u64> = recent_blocks
            .iter()
            .flat_map(|blk| {
                blk.transactions
                    .iter()
                    .map(|tx| tx.calculate_fee(&blockchain.utxo_set).unwrap_or(MIN_FEE))
            })
            .collect();

        if fees.is_empty() {
            return MIN_FEE;
        }

        fees.sort_unstable();
        fees[fees.len() / 2] // Median fee
    }
}
