use crate::core::blockchain::store_lmdb::BlockStore;
use crate::core::blockchain::Block;
use crate::mining::ProofOfWork;
use crate::rpc::{RPCState, ServerError};
use crate::signatures::Signature;
use jsonrpsee::types::ErrorObjectOwned;
use jsonrpsee::RpcModule;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::time::{sleep, Duration};
use tracing::debug;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct MiningWork {
    pub work_id: String, // Unique work template ID
    pub previous_block_hash: [u8; 32],
    pub difficulty_target: u64,
    pub timestamp: u64,
    pub block_height: u64,
    pub parent_total_work: u128,
    pub key_block_hash: [u8; 32], // PoW key for block hash verification
    pub transactions: Vec<Vec<u8>>, // Serialized transactions from mempool
    pub coinbase_data: Vec<u8>,
    pub total_fees: u64, // Total transaction fees for coinbase
}

#[derive(Debug, Serialize, Deserialize)]
pub struct GetWorkParams {
    #[serde(default)]
    pub long_poll: bool, // Enable long polling
    #[serde(default)]
    pub long_poll_timeout: u64, // Timeout in seconds (default 30)
    #[serde(default)]
    pub work_id: Option<String>, // Current work ID for staleness check
}

// ChainTip struct moved to chain.rs where it belongs

/// Registers the mining RPC methods.
pub fn register_miner_methods<S, P, DB>(module: &mut RpcModule<Arc<RPCState<S, P, DB>>>)
where
    S: Signature + Send + Sync + 'static,
    P: ProofOfWork,
    DB: BlockStore + Send + Sync + 'static,
{
    // Note: chain_get_tip method moved to chain.rs where it belongs

    // Register enhanced mining_getWork method with long polling support
    module
        .register_async_method("mining_getWork", |params, ctx, _extensions| {
            let ctx = ctx.clone();
            async move {
                // Parse parameters safely
                let params: GetWorkParams = match serde_json::from_value(params.one()?) {
                    Ok(p) => p,
                    Err(_) => GetWorkParams {
                        long_poll: false,
                        long_poll_timeout: 30,
                        work_id: None,
                    },
                };

                // Update miner metrics
                crate::core::node_metrics::MINER_WORK_REQUESTS.inc();

                // Get current work state
                let (current_work_id, current_block_height) = {
                    let blockchain = ctx.blockchain.read();
                    let tip_block = blockchain.get_tip_block().map_err(|e| {
                        ServerError::internal_error(format!("Failed to get tip block: {}", e), None)
                    })?;
                    let previous_block_hash = tip_block.hash();
                    let block_height = blockchain.len();
                    let current_timestamp = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_err(|e| {
                            ServerError::internal_error(format!("Failed to get current timestamp: {}", e), None)
                        })?
                        .as_secs();

                    let work_id = format!(
                        "{}_{:x?}_{}",
                        block_height,
                        &previous_block_hash[..8],
                        current_timestamp
                    );

                    (work_id, block_height)
                };

                // Check if the miner is requesting the same work (staleness check)
                // Parse the requested work ID to extract height and previous block hash
                if let Some(requested_work_id) = &params.work_id {
                    // Extract height and previous block hash from requested work ID
                    let requested_parts: Vec<&str> = requested_work_id.split('_').collect();
                    let current_parts: Vec<&str> = current_work_id.split('_').collect();

                    // Check if height and previous block hash are the same (ignore timestamp)
                    let is_same_work = requested_parts.len() >= 2 && current_parts.len() >= 2 &&
                        requested_parts[0] == current_parts[0] && // height
                        requested_parts[1] == current_parts[1]; // previous block hash

                    if is_same_work {
                        // Same work template, check if long polling is enabled
                        if params.long_poll {
                            // Long poll: wait for a new block or timeout
                            let timeout = Duration::from_secs(params.long_poll_timeout);

                            // Create a receiver for tip update notifications
                            let mut notify_rx = ctx.tip_update_notifications.subscribe();

                            // Wait for either a tip update notification or timeout
                            let notification = tokio::select! {
                                _ = sleep(timeout) => {
                                    // Timeout reached, return current work
                                    debug!("Long polling timeout reached");
                                    None
                                }
                                result = notify_rx.recv() => {
                                    match result {
                                        Ok(notification) => {
                                            // New tip found, check if it's different from current
                                            debug!("Received tip update notification: height {} -> {}", current_block_height, notification.new_tip_height);
                                            if notification.new_tip_height > current_block_height {
                                                debug!("Tip update notification accepted - height increased");
                                                Some(notification)
                                            } else {
                                                debug!("Tip update notification ignored - height not increased");
                                                None
                                            }
                                        }
                                        Err(e) => {
                                            debug!("Error receiving tip update notification: {}", e);
                                            None
                                        }
                                    }
                                }
                            };

                            // If we got a new block notification, get fresh work
                            if notification.is_some() {
                                // Get fresh work data
                                let blockchain = ctx.blockchain.read();
                                let mempool = ctx.mempool.lock();

                                let tip_block = blockchain.get_tip_block().map_err(|e| {
                                    ErrorObjectOwned::owned(500, "Failed to get tip block", Some(e))
                                })?;

                                // Check if node is synced
                                let network_best_height = crate::core::node_metrics::NETWORK_BEST_HEIGHT.get() as u64;
                                let current_height = tip_block.header.height;
                                let blocks_behind = network_best_height.saturating_sub(current_height);
                                const SYNC_THRESHOLD: u64 = 10;
                                if blocks_behind > SYNC_THRESHOLD {
                                    return Err(ErrorObjectOwned::owned(
                                        -28,
                                        format!("Node is syncing. {} blocks behind.", blocks_behind),
                                        None::<()>,
                                    ));
                                }

                                let previous_block_hash = tip_block.hash();
                                let block_height = blockchain.len();
                                let parent_total_work = blockchain.tip_total_work().map_err(|e| {
                                    ErrorObjectOwned::owned(500, "Failed to get tip total work", Some(e))
                                })?;

                                let difficulty_target = blockchain.get_next_block_difficulty().map_err(|e| {
                    ErrorObjectOwned::owned(500, "Failed to calculate next block difficulty", Some(e))
                })?;
                                let timestamp = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map_err(|e| {
                                        ErrorObjectOwned::owned(500, "Failed to get current timestamp", Some(e.to_string()))
                                    })?
                                    .as_secs();

                                let work_id = format!(
                                    "{}_{:x?}_{}",
                                    block_height,
                                    &previous_block_hash[..8],
                                    timestamp
                                );

                                let key_block_hash = blockchain
                                    .get_key_block_hash(block_height)
                                    .unwrap_or_else(|| vec![0; 32])
                                    .try_into()
                                    .unwrap_or([0; 32]);

                                let block_transactions = mempool.get_block_transactions();
                                let total_fees: u64 = block_transactions
                                    .iter()
                                    .map(|tx| tx.calculate_fee(&blockchain.utxo_set).unwrap_or(0))
                                    .sum();

                                let transactions = block_transactions
                                    .into_iter()
                                    .map(|tx| bincode::serialize(&tx).unwrap_or_default())
                                    .collect();

                                let coinbase_data = b"Mining Reward".to_vec();

                                let work = MiningWork {
                                    work_id,
                                    previous_block_hash: previous_block_hash
                                        .try_into()
                                        .unwrap_or([0; 32]),
                                    difficulty_target,
                                    timestamp,
                                    block_height,
                                    parent_total_work,
                                    key_block_hash,
                                    transactions,
                                    coinbase_data,
                                    total_fees,
                                };

                                return Ok::<MiningWork, ErrorObjectOwned>(work);
                            }
                        }
                    }
                }

                // Get current work data
                let blockchain = ctx.blockchain.read();
                let mempool = ctx.mempool.lock();

                let tip_block = blockchain.get_tip_block().map_err(|e| {
                    ErrorObjectOwned::owned(500, "Failed to get tip block", Some(e))
                })?;

                // Check if node is synced before providing mining work
                // Get network's best known height from peer reports
                let network_best_height = crate::core::node_metrics::NETWORK_BEST_HEIGHT.get() as u64;
                let current_height = tip_block.header.height;
                let blocks_behind = network_best_height.saturating_sub(current_height);

                // If we're more than 10 blocks behind, we're likely syncing
                // Don't provide work to miners until we're caught up
                const SYNC_THRESHOLD: u64 = 10;
                if blocks_behind > SYNC_THRESHOLD {
                    return Err(ErrorObjectOwned::owned(
                        -28, // Bitcoin RPC code for "Client is still syncing"
                        format!(
                            "Node is syncing. Current height: {}, Network height: {}, {} blocks behind. Please wait for sync to complete.",
                            current_height, network_best_height, blocks_behind
                        ),
                        None::<()>,
                    ));
                }

                let previous_block_hash = tip_block.hash();
                let block_height = blockchain.len();
                let parent_total_work = blockchain.tip_total_work().map_err(|e| {
                    ErrorObjectOwned::owned(500, "Failed to get tip total work", Some(e))
                })?;

                let difficulty_target = blockchain.get_next_block_difficulty().map_err(|e| {
                    ErrorObjectOwned::owned(500, "Failed to calculate next block difficulty", Some(e))
                })?;
                let timestamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|e| {
                        ErrorObjectOwned::owned(500, "Failed to get current timestamp", Some(e.to_string()))
                    })?
                    .as_secs();

                let key_block_hash = blockchain
                    .get_key_block_hash(block_height)
                    .unwrap_or_else(|| vec![0; 32])
                    .try_into()
                    .unwrap_or([0; 32]);

                let block_transactions = mempool.get_block_transactions();
                let total_fees: u64 = block_transactions
                    .iter()
                    .map(|tx| tx.calculate_fee(&blockchain.utxo_set).unwrap_or(0))
                    .sum();

                let transactions = block_transactions
                    .into_iter()
                    .map(|tx| bincode::serialize(&tx).unwrap_or_default())
                    .collect();

                let coinbase_data = b"Mining Reward".to_vec();

                // Recalculate work_id using current blockchain state
                let work_id = format!(
                    "{}_{:x?}_{}",
                    block_height,
                    &previous_block_hash[..8],
                    timestamp
                );

                let work = MiningWork {
                    work_id: work_id.clone(),
                    previous_block_hash: previous_block_hash.try_into().unwrap_or([0; 32]),
                    difficulty_target,
                    timestamp,
                    block_height,
                    parent_total_work,
                    key_block_hash,
                    transactions,
                    coinbase_data,
                    total_fees,
                };

                Ok::<MiningWork, ErrorObjectOwned>(work)
            }
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register mining_getWork method: {}", e);
            panic!("Critical error: failed to register mining_getWork method")
        });

    // Register mining_submitBlock method with notification
    module
        .register_async_method("mining_submitBlock", |params, ctx, _extensions| {
            let ctx = ctx.clone();
            async move {
                // Expect a single param: the block as base64 or hex string
                let block_bytes: Vec<u8> = match params.one() {
                    Ok(val) => val,
                    Err(_) => {
                        return Err(ErrorObjectOwned::owned(
                            -32000,
                            "Invalid params: expected block bytes",
                            None::<()>,
                        ))
                    }
                };

                // Update miner metrics
                crate::core::node_metrics::MINER_BLOCKS_SUBMITTED.inc();
                // Try to deserialize the block
                let block: Block = match bincode::deserialize(&block_bytes) {
                    Ok(b) => b,
                    Err(e) => {
                        return Err(ErrorObjectOwned::owned(
                            -32000,
                            format!("Block rejected: {e}"),
                            None::<()>,
                        ))
                    }
                };

                // --- Staleness checks (hold lock only as needed) ---
                let (tip_hash, expected_height) = {
                    let blockchain = ctx.blockchain.read();
                    let tip_block = blockchain.get_tip_block().map_err(|e| {
                        ServerError::internal_error(format!("Failed to get tip block: {}", e), None)
                    })?;
                    (tip_block.hash(), blockchain.len())
                }; // lock released here

                if block.header.previous_hash != tip_hash {
                    return Err(ErrorObjectOwned::owned(
                        -32000,
                        "Block rejected: stale work (previous hash doesn't match current tip)",
                        None::<()>,
                    ));
                }

                if block.header.height != expected_height {
                    return Err(ErrorObjectOwned::owned(
                        -32000,
                        format!(
                            "Block rejected: stale work (expected height {}, got {})",
                            expected_height, block.header.height
                        ),
                        None::<()>,
                    ));
                }

                // Send block for validation and wait for feedback
                let (feedback_tx, feedback_rx) = tokio::sync::oneshot::channel();
                if let Err(e) = ctx
                    .block_feedback_sender
                    .try_send((std::sync::Arc::new(block.clone()), feedback_tx))
                {
                    return Err(ErrorObjectOwned::owned(
                        -32000,
                        format!("Block rejected: failed to send for validation: {e}"),
                        None::<()>,
                    ));
                }

                // Wait for validation result
                match feedback_rx.await {
                    Ok(Ok(())) => {
                        // Block was accepted - notification will be sent by chain follower after tip update
                        crate::core::node_metrics::MINER_BLOCKS_ACCEPTED.inc();
                        Ok("Block accepted".to_string())
                    }
                    Ok(Err(e)) => {
                        crate::core::node_metrics::MINER_BLOCKS_REJECTED.inc();
                        Err(ErrorObjectOwned::owned(
                            -32000,
                            format!("Block rejected: {}", e),
                            None::<()>,
                        ))
                    }
                    Err(_) => {
                        crate::core::node_metrics::MINER_BLOCKS_REJECTED.inc();
                        Err(ErrorObjectOwned::owned(
                            -32000,
                            "Block rejected: validation feedback channel closed",
                            None::<()>,
                        ))
                    }
                }
            }
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register mining_submitBlock method: {}", e);
            panic!("Critical error: failed to register mining_submitBlock method")
        });

    // Register mining_getBlockTemplate method (Monero-style)
    module
        .register_async_method("mining_getBlockTemplate", |params, ctx, _extensions| {
            let ctx = ctx.clone();
            async move {
                let params: GetWorkParams = match serde_json::from_value(params.one()?) {
                    Ok(p) => p,
                    Err(_) => GetWorkParams {
                        long_poll: false,
                        long_poll_timeout: 30,
                        work_id: None,
                    },
                };

                // This is essentially the same as mining_getWork but with Monero-style naming
                // We'll reuse the same logic
                let blockchain = ctx.blockchain.read();
                let mempool = ctx.mempool.lock();

                let tip_block = blockchain.get_tip_block().map_err(|e| {
                    ErrorObjectOwned::owned(500, "Failed to get tip block", Some(e))
                })?;
                let previous_block_hash = tip_block.hash();
                let block_height = blockchain.len();
                let parent_total_work = blockchain.tip_total_work().map_err(|e| {
                    ErrorObjectOwned::owned(500, "Failed to get tip total work", Some(e))
                })?;

                let work_id = format!(
                    "{}_{:x?}_{}",
                    block_height,
                    &previous_block_hash[..8],
                    tip_block.header.timestamp
                );

                // Check staleness and handle long polling
                if let Some(current_work_id) = &params.work_id {
                    if current_work_id == &work_id && params.long_poll {
                        // Long poll implementation would go here
                        // For now, just return current work
                    }
                }

                let difficulty_target = blockchain.get_next_block_difficulty().map_err(|e| {
                    ErrorObjectOwned::owned(
                        500,
                        "Failed to calculate next block difficulty",
                        Some(e),
                    )
                })?;
                let timestamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|e| {
                        ErrorObjectOwned::owned(
                            500,
                            "Failed to get current timestamp",
                            Some(e.to_string()),
                        )
                    })?
                    .as_secs();

                let key_block_hash = blockchain
                    .get_key_block_hash(block_height)
                    .unwrap_or_else(|| vec![0; 32])
                    .try_into()
                    .unwrap_or([0; 32]);

                let block_transactions = mempool.get_block_transactions();
                let total_fees: u64 = block_transactions
                    .iter()
                    .map(|tx| tx.calculate_fee(&blockchain.utxo_set).unwrap_or(0))
                    .sum();

                let transactions = block_transactions
                    .into_iter()
                    .map(|tx| bincode::serialize(&tx).unwrap_or_default())
                    .collect();

                let coinbase_data = b"Mining Reward".to_vec();

                let work = MiningWork {
                    work_id,
                    previous_block_hash: previous_block_hash.try_into().unwrap_or([0; 32]),
                    difficulty_target,
                    timestamp,
                    block_height,
                    parent_total_work,
                    key_block_hash,
                    transactions,
                    coinbase_data,
                    total_fees,
                };

                Ok::<MiningWork, ErrorObjectOwned>(work)
            }
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register mining_getBlockTemplate method: {}", e);
            panic!("Critical error: failed to register mining_getBlockTemplate method")
        });

    // NOTE: WebSocket subscription support for real-time work updates
    //
    // A WebSocket subscription would provide real-time notifications when:
    // 1. New blocks are mined (new work available)
    // 2. Network difficulty changes
    // 3. Mempool transactions are ready for inclusion
    //
    // Implementation would require:
    // 1. Using jsonrpsee's subscription system:
    //    module.register_subscription("mining_subscribeWork", "mining_work", "mining_unsubscribe", ...)
    // 2. Listening to tip_update_notifications from RPCState
    // 3. Generating new MiningWork on each tip change
    // 4. Streaming updates to subscribed clients
    //
    // Benefits over long polling:
    // - Lower latency for new work (sub-second vs polling interval)
    // - Reduced server load (no repeated polling requests)
    // - Better miner efficiency (start new work immediately)
    //
    // Example implementation sketch:
    // ```
    // module.register_subscription(
    //     "mining_subscribeWork",
    //     "mining_work",
    //     "mining_unsubscribe",
    //     |_params, pending, ctx, _extensions| async move {
    //         let mut tip_rx = ctx.tip_update_notifications.subscribe();
    //         let sink = pending.accept().await?;
    //
    //         loop {
    //             let tip_update = tip_rx.recv().await?;
    //             let work = generate_mining_work(&ctx, &tip_update).await?;
    //             sink.send(&work).await?;
    //         }
    //     }
    // )
    // ```
    //
    // For now, miners can use long polling with mining_getWork (typically with 5-10 second intervals)
}
