// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

use crate::core::blockchain::chain::Blockchain;
use crate::core::blockchain::store_lmdb::ChainStore;
use crate::core::blockchain::Block;
use crate::mining::ProofOfWork;
use crate::signatures::Signature;
use parking_lot::RwLock;
use std::sync::Arc;

pub struct StateManager<S: Signature + Sync + Send + 'static, P: ProofOfWork> {
    blockchain: Arc<RwLock<Blockchain<S, P>>>,
    chain_store: Arc<ChainStore>,
}

impl<S: Signature + Sync + Send + 'static, P: ProofOfWork> StateManager<S, P> {
    pub fn new(blockchain: Arc<RwLock<Blockchain<S, P>>>, chain_store: Arc<ChainStore>) -> Self {
        Self {
            blockchain,
            chain_store,
        }
    }

    pub fn chain_store(&self) -> &Arc<ChainStore> {
        &self.chain_store
    }

    pub fn blockchain(&self) -> &Arc<RwLock<Blockchain<S, P>>> {
        &self.blockchain
    }

    pub fn validate_block(&self, block: &Block) -> anyhow::Result<()> {
        let blockchain = self.blockchain.read();
        blockchain
            .validate_block(block)
            .map_err(|e| anyhow::anyhow!(e))
    }

    pub fn add_block_and_check_reorg(
        &self,
        block: &Block,
    ) -> anyhow::Result<
        Option<(
            Vec<crate::core::transactions::transaction::Transaction>,
            Vec<crate::core::transactions::transaction::Transaction>,
        )>,
    > {
        let mut blockchain = self.blockchain.write();
        blockchain
            .add_block_and_check_reorg(block.clone())
            .map_err(|e| anyhow::anyhow!(e))
    }
}
