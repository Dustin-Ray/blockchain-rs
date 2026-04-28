// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT
//! Synchronization task execution

use crate::core::blockchain::store_lmdb::BlockStore;
use crate::core::blockchain::Block;
use crate::mining::ProofOfWork;
use crate::networking::chain_sync::{
    network::block_fetching::get_block_batch,
    network_context::SyncNetworkContext,
    sync::{state_manager::StateManager, sync_event::SyncEvent},
};
use crate::signatures::Signature;
use std::sync::Arc;
use tracing::{info, warn};

#[derive(PartialEq, Eq, Hash, Clone, Debug)]
pub enum SyncTask {
    ValidateBlock(Arc<Block>),
    FetchBlock(Vec<u8>, u64),
}

impl std::fmt::Display for SyncTask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncTask::ValidateBlock(ts) => {
                write!(f, "ValidateBlock(height: {})", ts.header.height)
            }
            SyncTask::FetchBlock(key, height) => {
                write!(
                    f,
                    "FetchBlock({:x?}, height: {})",
                    &key[key.len().saturating_sub(4)..],
                    height
                )
            }
        }
    }
}

impl SyncTask {
    pub async fn execute<
        S: Signature + Sync + Send + 'static,
        P: ProofOfWork,
        DB: BlockStore + Sync + Send + 'static,
    >(
        self,
        network: SyncNetworkContext<DB>,
        state_manager: Arc<StateManager<S, P>>,
        stateless_mode: bool,
        _catch_up_in_progress: Arc<std::sync::atomic::AtomicBool>,
    ) -> Option<SyncEvent> {
        let cs = state_manager.chain_store();
        match self {
            SyncTask::ValidateBlock(block) if stateless_mode => {
                Some(SyncEvent::ValidatedBlock(block))
            }
            SyncTask::ValidateBlock(block) => {
                // Wrap validation in a timeout to prevent deadlocks
                let validation_timeout = std::time::Duration::from_secs(30);

                match tokio::time::timeout(validation_timeout, async {
                    // Run validation in a separate blocking task to make it cancellable
                    let state_manager = state_manager.clone();
                    let block = block.clone();
                    tokio::task::spawn_blocking(move || state_manager.validate_block(&block)).await
                })
                .await
                {
                    Ok(Ok(Ok(()))) => {
                        // Validation completed successfully
                        Some(SyncEvent::ValidatedBlock(block))
                    }
                    Ok(Ok(Err(e))) => {
                        // Validation failed with an error
                        warn!(
                            "Error validating block height {}: {}",
                            block.header.height, e
                        );
                        Some(SyncEvent::BadBlock(block, e.to_string()))
                    }
                    Ok(Err(join_error)) => {
                        // Blocking task panicked or was cancelled
                        let error_msg = format!("Block validation task failed: {}", join_error);
                        warn!(
                            "Block validation task failed for height {}: {}",
                            block.header.height, join_error
                        );
                        Some(SyncEvent::BadBlock(block, error_msg))
                    }
                    Err(_timeout) => {
                        // Validation timed out - this prevents sync deadlocks
                        let error_msg = format!(
                            "Block validation timed out after {} seconds",
                            validation_timeout.as_secs()
                        );
                        warn!(
                            "Block validation timeout for height {}: {}",
                            block.header.height, error_msg
                        );
                        Some(SyncEvent::BadBlock(block, error_msg))
                    }
                }
            }
            SyncTask::FetchBlock(hash, height) => {
                match get_block_batch(network.clone(), cs.clone(), None, &hash).await {
                    Ok(parents) => {
                        info!(
                            "Successfully fetched {} blocks starting from height {}",
                            parents.len(),
                            height
                        );
                        Some(SyncEvent::NewFullBlocks(
                            parents.into_iter().map(Arc::new).collect(),
                        ))
                    }
                    Err(e) => {
                        warn!(
                            "Failed to fetch blocks starting from height {}: {}",
                            height, e
                        );
                        // Return failure event so we can track it
                        Some(SyncEvent::FetchFailed(hash, height))
                    }
                }
            }
        }
    }
}
