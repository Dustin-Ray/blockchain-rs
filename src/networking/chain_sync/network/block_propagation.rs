// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT
//! Block and transaction propagation utilities

use crate::core::blockchain::store_lmdb::BlockStore;
use crate::core::blockchain::Block;
use crate::networking::chain_sync::network_context::SyncNetworkContext;
use tracing::{debug, info, trace};

/// Propagate a block to the network via pubsub
pub async fn propagate_block_to_network<DB: BlockStore + Sync + Send + 'static>(
    network: &SyncNetworkContext<DB>,
    block: &Block,
) -> anyhow::Result<()> {
    // Never propagate genesis blocks (height 0) - they are hardcoded and should not be transmitted
    if block.header.height == 0 {
        trace!("Skipping genesis block propagation (height 0)");
        return Ok(());
    }

    trace!("Propagating block {} to network", block.header.height);

    // Serialize the block
    let block_bytes = bincode::serialize(block)
        .map_err(|e| anyhow::anyhow!("Failed to serialize block: {}", e))?;

    // Create the pubsub topic with the correct network name - must match subscription format
    let topic = format!(
        "{}/{}",
        crate::networking::libp2p::service::PUBSUB_BLOCK_STR,
        "blockchain-rs-devnet"
    );
    trace!("Using pubsub topic: {}", topic);

    // Send the block to the network
    network
        .network_send()
        .send_async(crate::networking::NetworkMessage::PubsubMessage {
            topic: libp2p::gossipsub::IdentTopic::new(topic),
            message: block_bytes,
        })
        .await
        .map_err(|e| anyhow::anyhow!("Failed to send block to network: {}", e))?;

    trace!("Successfully sent block {} to network", block.header.height);
    Ok(())
}

/// Propagate a transaction to the network via pubsub
pub async fn propagate_transaction_to_network<DB: BlockStore + Sync + Send + 'static>(
    network: &SyncNetworkContext<DB>,
    tx: &crate::core::transactions::transaction::Transaction,
) -> anyhow::Result<()> {
    debug!("Propagating transaction {:x?} to network", &tx.hash()[..8]);

    // Serialize the transaction
    let tx_bytes = bincode::serialize(tx)
        .map_err(|e| anyhow::anyhow!("Failed to serialize transaction: {}", e))?;

    // Create the pubsub topic for transactions - must match subscription format
    let topic = format!(
        "{}/{}",
        crate::networking::libp2p::service::PUBSUB_MSG_STR,
        "blockchain-rs-devnet"
    );
    debug!("Using pubsub topic: {}", topic);

    // Send the transaction to the network
    network
        .network_send()
        .send_async(crate::networking::NetworkMessage::PubsubMessage {
            topic: libp2p::gossipsub::IdentTopic::new(topic),
            message: tx_bytes,
        })
        .await
        .map_err(|e| anyhow::anyhow!("Failed to send transaction to network: {}", e))?;

    info!(
        "Successfully broadcasted transaction {:x?} to network",
        &tx.hash()[..8]
    );
    Ok(())
}
