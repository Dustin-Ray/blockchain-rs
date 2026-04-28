// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT
//! Block fetching utilities for chain synchronization

use crate::core::blockchain::store_lmdb::persist_objects;
use crate::core::blockchain::store_lmdb::BlockStore;
use crate::core::blockchain::store_lmdb::ChainStore;
use crate::core::blockchain::Block;
use crate::networking::chain_sync::network_context::SyncNetworkContext;
use libp2p::PeerId;
use std::sync::Arc;
use tracing::debug;

/// Look up a block locally or fetch it from a peer and persist it.
pub async fn get_block<DB>(
    network: SyncNetworkContext<DB>,
    chain_store: Arc<ChainStore>,
    peer_id: Option<PeerId>,
    block_hash: &[u8],
) -> anyhow::Result<Block>
where
    DB: BlockStore + Sync + Send + 'static,
{
    // Try local DB first
    if let Some(b) = chain_store.get_block(block_hash) {
        return Ok(b);
    }

    // Download from the network
    let block = network
        .chain_exchange_full_block(peer_id, block_hash)
        .await
        .map_err(|e| anyhow::anyhow!(e))?;

    // Persist block + txs
    chain_store
        .put_block_indexed(&block)
        .map_err(|e| anyhow::anyhow!("Failed to index block: {}", e))?;

    persist_objects(&chain_store, block.transactions.iter())?;

    Ok(block)
}

/// Fetch a batch of blocks starting from the given hash.
/// Does NOT persist blocks - they go through normal validation flow.
pub async fn get_block_batch<DB>(
    network: SyncNetworkContext<DB>,
    chain_store: Arc<ChainStore>,
    peer_id: Option<PeerId>,
    block_hash: &[u8],
) -> anyhow::Result<Vec<Block>>
where
    DB: BlockStore + Sync + Send + 'static,
{
    // Try local store first
    // Don't return early if we find the block locally - we want to fetch additional blocks
    // from the network to catch up
    let mut local_blocks = Vec::new();
    if let Some(block) = chain_store.get_block(block_hash) {
        local_blocks.push(block);
    }

    // Fetch from network (up to 16 blocks)
    debug!(
        "Making chain exchange request for blocks starting from hash: {:x?}",
        &block_hash[..8]
    );
    let network_blocks = network
        .chain_exchange_full_blocks(peer_id, block_hash)
        .await
        .map_err(|e| {
            debug!("Chain exchange request failed: {}", e);
            anyhow::anyhow!(e)
        })?;
    debug!(
        "Chain exchange request succeeded, received {} blocks",
        network_blocks.len()
    );

    // Don't persist blocks here - let them go through normal validation flow
    // The blocks will be processed through the state machine and validated properly
    // This ensures they go through the normal validation pipeline

    // Combine local and network blocks
    let mut all_blocks = local_blocks;
    all_blocks.extend(network_blocks);
    Ok(all_blocks)
}
