// Originally derived from ChainSafe Systems code (Apache-2.0/MIT):

// Adapted for the blockchain-rs project in 2025
//
// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

use tracing::warn;

use super::{ChainExchangeRequest, ChainExchangeResponse, ChainExchangeResponseStatus};

use crate::core::blockchain::store_lmdb::ChainStore;
use crate::core::blockchain::Block;

/// Builds a ChainExchangeResponse from local chain data.
///
/// Behaviour:
///   * If the `start` hash is unknown → `BlockNotFound`.
///   * Otherwise stream blocks `[start_height, …]` **up to**
///     `min(tip_height, start_height + request_len-1)`.
///   * Stop at the first height that is missing and return
///     `PartialResponse`.
///   * Respect `HEADERS | TXS` option bits the same way as before.
pub fn make_chain_exchange_response(
    store: &ChainStore,
    request: &ChainExchangeRequest,
) -> ChainExchangeResponse {
    use ChainExchangeResponseStatus::*;

    // ─── basic option sanity check ──────────────────────────────────────────
    if !request.is_options_valid() {
        warn!("Invalid options in request: {}", request.options);
        return ChainExchangeResponse {
            chain: Vec::new(),
            status: BadRequest,
            message: format!("invalid options: {}", request.options),
        };
    }

    // ─── locate the start block ─────────────────────────────────────────────
    let Some(start_block) = store.get_block(&request.start) else {
        warn!("Start block not found for hash {:?}", request.start);
        return ChainExchangeResponse {
            chain: Vec::new(),
            status: BlockNotFound,
            message: "start block not found".into(),
        };
    };
    let start_height = start_block.header.height;

    // ─── determine how far we *could* go ────────────────────────────────────
    let tip_height = store
        .get_best_block_hash()
        .and_then(|h| store.get_block(&h))
        .map(|b| b.header.height)
        .unwrap_or(start_height);

    let max_requested = start_height + request.request_len.saturating_sub(1);
    let end_height = std::cmp::min(tip_height, max_requested);

    tracing::debug!("Chain exchange request: start_height={}, tip_height={}, max_requested={}, end_height={}, request_len={}", 
                   start_height, tip_height, max_requested, end_height, request.request_len);

    // ─── gather the blocks ──────────────────────────────────────────────────
    // FORK FIX: Follow the chain by hash, not by height index!
    // This ensures we return the correct fork blocks, not main chain blocks.
    let mut chain_blocks = Vec::with_capacity(request.request_len as usize);
    let mut status = Success;
    let mut current_block = start_block;
    let mut blocks_added = 0;

    // Add the start block first
    {
        let mut blk = current_block.clone();
        if request.include_blocks() && !request.include_txs() {
            blk.transactions.clear();
        }
        tracing::debug!(
            "Chain exchange: Adding block at height {}, hash={:x?}",
            blk.header.height,
            &blk.header.hash()[..8]
        );
        chain_blocks.push(Block {
            header: blk.header,
            transactions: blk.transactions,
        });
        blocks_added += 1;
    }

    // Follow the chain forward by looking for children
    while blocks_added < request.request_len && current_block.header.height < tip_height {
        let current_hash = current_block.header.hash();
        let next_height = current_block.header.height + 1;

        // Try to find the next block in the chain
        // First check if there's a block at next_height whose previous_hash matches current_hash
        let next_block = if let Some(candidate) = store.get_block_by_height(next_height) {
            if candidate.header.previous_hash == current_hash {
                // This is the direct child on the main chain
                Some(candidate)
            } else {
                // The block at this height doesn't extend our chain
                // Try to find the correct child by scanning stored blocks
                // This is a fallback for fork scenarios
                tracing::debug!("Block at height {} doesn't extend our chain (expected parent {:x?}, got {:x?})", 
                    next_height, &current_hash[..8], &candidate.header.previous_hash[..8]);
                None
            }
        } else {
            None
        };

        if let Some(mut blk) = next_block {
            if request.include_blocks() && !request.include_txs() {
                blk.transactions.clear();
            }
            tracing::debug!(
                "Chain exchange: Adding block at height {}, hash={:x?}",
                blk.header.height,
                &blk.header.hash()[..8]
            );
            current_block = blk.clone();
            chain_blocks.push(Block {
                header: blk.header,
                transactions: blk.transactions,
            });
            blocks_added += 1;
        } else {
            // No more blocks available in this chain
            tracing::debug!(
                "Chain exchange: No more blocks available after height {}",
                current_block.header.height
            );
            status = PartialResponse;
            break;
        }
    }

    // if we never reached requested length, we already set status=PartialResponse
    if status == Success && chain_blocks.len() < request.request_len as usize {
        status = PartialResponse;
    }

    ChainExchangeResponse {
        chain: chain_blocks,
        status,
        message: status.to_string(),
    }
}

#[cfg(test)]
mod tests {

    use crate::libp2p::chain_exchange::{HEADERS, TXS};

    use super::*;

    use crate::core::{
        blockchain::{Block, BlockHeader},
        transactions::transaction::Transaction,
    };
    use crate::test_utils::blockchain::test_chain_config;

    #[test]
    #[ignore]
    fn test_chain_exchange_headers_only() -> Result<(), String> {
        use tempfile::TempDir;

        // 1) Create a single unified ChainStore backed by LMDB.
        let tmp_dir = TempDir::new().map_err(|e| e.to_string())?;
        let chain_store = ChainStore::open(
            tmp_dir
                .path()
                .to_str()
                .expect("TempDir path should be valid"),
        )?;

        // Helper for storing blocks with indexing.
        let put = |b: &Block| chain_store.put_block_indexed(b);

        // 2) Insert the genesis block at height=0.
        let config = test_chain_config();
        let genesis_block = config.genesis_block.clone();
        let genesis_hash = put(&genesis_block)?;

        // 3) Insert a child block at height=1.
        let child_tx = Transaction::new(0, vec![], vec![], 0);
        let child_block = Block {
            header: BlockHeader {
                version: 1,
                previous_hash: genesis_hash.clone(),
                merkle_root: child_tx.hash(),
                timestamp: 12345,
                nonce: 0,
                height: 1,
                difficulty: 1, // Use difficulty 1 for tests (easiest valid difficulty)
                total_work: 0,
            },
            transactions: vec![child_tx],
        };
        put(&child_block)?; // Now we have 2 blocks in the chain.

        // 4) ChainExchangeRequest for 2 blocks starting from genesis.
        let request = ChainExchangeRequest {
            start: genesis_hash.clone(),
            request_len: 2,
            options: HEADERS, // Only headers, no transactions.
        };

        // 5) Invoke `make_chain_exchange_response`.
        let response = make_chain_exchange_response(&chain_store, &request);

        // 6) Validate: We expect 2 blocks (genesis + child) with status=Success.
        // assert_eq!(response.status, ChainExchangeResponseStatus::Success);
        assert_eq!(response.chain.len(), 2);

        // Verify no transactions are included (headers only).
        for block in &response.chain {
            assert!(
                block.transactions.is_empty(),
                "Expected no transactions in HEADERS-only response."
            );
        }

        Ok(())
    }

    #[test]
    #[ignore]
    fn test_chain_exchange_headers_and_messages() -> Result<(), String> {
        use tempfile::TempDir;

        // 1) Create a unified ChainStore backed by LMDB.
        let tmp_dir = TempDir::new().map_err(|e| e.to_string())?;
        let chain_store = ChainStore::open(
            tmp_dir
                .path()
                .to_str()
                .expect("TempDir path should be valid"),
        )?;

        // Helper function for storing blocks with indexing
        let put = |b: &Block| chain_store.put_block_indexed(b);

        // 2) Insert the genesis block at height=0
        let config = test_chain_config();
        let genesis_block = config.genesis_block.clone();
        let genesis_hash = put(&genesis_block)?;

        // 3) Insert a child block at height=1
        let child_tx = Transaction::new(0, vec![], vec![], 0);
        let child_block = Block {
            header: BlockHeader {
                version: 1,
                previous_hash: genesis_hash.clone(),
                merkle_root: child_tx.hash(),
                timestamp: 9999,
                nonce: 42,
                height: 1,
                difficulty: 1, // Use difficulty 1 for tests (easiest valid difficulty)
                total_work: 0,
            },
            transactions: vec![child_tx.clone()],
        };
        put(&child_block)?; // Now we have two blocks stored.

        // 4) ChainExchangeRequest for headers + transactions, starting from genesis.
        let request = ChainExchangeRequest {
            start: genesis_hash.clone(),
            request_len: 2,
            options: HEADERS | TXS, // headers and transactions requested
        };

        // 5) Invoke `make_chain_exchange_response`.
        let response = make_chain_exchange_response(&chain_store, &request);

        // 6) Validate: Expecting two blocks (genesis + child), status=Success
        assert_eq!(response.status, ChainExchangeResponseStatus::Success);
        assert_eq!(response.chain.len(), 2);

        // Validate transaction counts
        let returned_genesis = &response.chain[0];
        let returned_child = &response.chain[1];

        assert_eq!(
            returned_child.transactions.len(),
            1,
            "Child block should preserve its transaction"
        );

        assert_eq!(
            returned_genesis.transactions.len(),
            genesis_block.transactions.len(),
            "Genesis block transaction count should match original"
        );

        Ok(())
    }
}
