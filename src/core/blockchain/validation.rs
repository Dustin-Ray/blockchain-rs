use std::collections::HashSet;

use crate::config::ChainConfig;
use crate::core::blockchain::block::Block;
use crate::core::transactions::transaction::Transaction;
use crate::core::utils::merkle_tree::ParMerkleTree;
use chrono::Utc;

impl Block {
    /// Validate the structure of a block (weight, hash, Merkle root, size).
    pub fn validate_structure(
        &self,
        previous_block_hash: &[u8],
        config: &ChainConfig,
    ) -> Result<(), String> {
        if self.header.previous_hash != previous_block_hash {
            return Err("Invalid previous block hash.".to_string());
        }

        let calculated_merkle_root = ParMerkleTree::new(
            &self
                .transactions
                .iter()
                .map(|tx| tx.hash())
                .collect::<Vec<_>>(),
        )
        .root;

        if self.header.merkle_root != calculated_merkle_root {
            return Err("Invalid Merkle root.".to_string());
        }

        let block_size = bincode::serialize(&self)
            .map_err(|e| format!("Failed to serialize block: {}", e))?
            .len();

        if block_size > config.max_block_size {
            return Err(format!(
                "Block size exceeds limit of {} bytes (actual: {} bytes).",
                config.max_block_size, block_size
            ));
        }

        Ok(())
    }

    /// Validate that a block has the correct height relative to its parent
    pub fn validate_height(&self, parent_height: u64) -> Result<(), String> {
        if self.header.height != parent_height + 1 {
            return Err(format!(
                "Invalid block height. Expected {}, got {}.",
                parent_height + 1,
                self.header.height
            ));
        }
        Ok(())
    }

    /// Validate the timestamp of a block.
    pub fn validate_timestamp(
        &self,
        previous_timestamp: u64,
        median_time_past: Option<u64>,
    ) -> Result<(), String> {
        let current_time_ms = Utc::now().timestamp_millis() as u64;

        if self.header.timestamp > current_time_ms + 2 * 60 * 60 * 1000 {
            return Err("Block timestamp is too far in the future.".to_string());
        }

        if self.header.timestamp <= previous_timestamp {
            return Err("Block timestamp is not greater than the previous block's.".to_string());
        }

        if let Some(median_time) = median_time_past {
            if self.header.timestamp <= median_time {
                return Err(
                    "Block timestamp is not greater than the median of recent blocks.".to_string(),
                );
            }
        }

        Ok(())
    }

    pub fn validate_coinbase_value(
        &self,
        total_fees: u64,
        config: &ChainConfig,
    ) -> Result<(), String> {
        let coinbase_tx = &self.transactions[0];
        let coinbase_value: u64 = coinbase_tx.outputs.iter().map(|output| output.amount).sum();

        let block_reward = config.block_subsidy(self.header.height);

        if coinbase_value != block_reward + total_fees {
            return Err(format!(
                "Invalid coinbase value. Expected {}, got {}.",
                block_reward + total_fees,
                coinbase_value
            ));
        }

        Ok(())
    }

    pub fn check_duplicates(&self, transactions: &[Transaction]) -> Result<(), String> {
        let mut seen = HashSet::new();
        for tx in transactions {
            let tx_hash = tx.hash();
            if !seen.insert(tx_hash.clone()) {
                return Err(format!("Duplicate transaction detected: {:?}", tx_hash));
            }
        }
        Ok(())
    }
}
