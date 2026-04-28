// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_with::serde_as;
use std::sync::Arc;
use tracing::log;

use crate::mining::ProofOfWork;
use crate::networking::chain_sync::sync::state_manager::StateManager;
use crate::signatures::Signature;

// Node considered synced if the head is within this threshold.
const SYNCED_EPOCH_THRESHOLD: u64 = 10;

/// Represents the overall synchronization status of the node.
#[derive(
    Serialize,
    Deserialize,
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    JsonSchema,
    strum::Display,
    strum::EnumString,
)]
pub enum NodeSyncStatus {
    /// Node is initializing, status not yet determined.
    #[default]
    #[strum(to_string = "Intializing")]
    Initializing,
    /// Node is significantly behind the network head and actively downloading/validating.
    #[strum(to_string = "Syncing")]
    Syncing,
    /// Node is close to the network head, within the `SYNCED_EPOCH_THRESHOLD`.
    #[strum(to_string = "Synced")]
    Synced,
    /// An error occurred during the sync process.
    #[strum(to_string = "Error")]
    Error,
    /// Node is configured to not sync (offline mode).
    #[strum(to_string = "Offline")]
    Offline,
}

/// Represents the stage of processing for a specific chain fork being tracked.
#[derive(
    Serialize,
    Deserialize,
    Debug,
    Clone,
    PartialEq,
    Eq,
    JsonSchema,
    strum::Display,
    strum::EnumString,
)]
pub enum ForkSyncStage {
    /// Fetching necessary block headers for this fork.
    #[strum(to_string = "Fetching Headers")]
    FetchingHeaders,
    /// Validating blocks and messages for this fork.
    #[strum(to_string = "Validating Blocks")]
    ValidatingBlocks,
    /// This fork sync process is complete (e.g., reached target, merged, or deemed invalid).
    #[strum(to_string = "Complete")]
    Complete,
    /// Progress is stalled, potentially waiting for dependencies.
    #[strum(to_string = "Stalled")]
    Stalled,
    /// An error occurred processing this specific fork.
    #[strum(to_string = "Error")]
    Error,
}

/// Contains information about a specific chain/fork the node is actively tracking or syncing.
#[serde_as]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct ForkSyncInfo {
    /// The target block key for this synchronization task.
    pub(crate) target_block_hash: Vec<u8>,
    /// The target height for this synchronization task.
    pub(crate) target_height: u64,
    /// The lowest height that still needs processing (fetching or validating) for this target.
    /// This helps indicate the start of the current sync range.
    pub(crate) target_sync_height_start: u64,
    /// The current stage of processing for this fork.
    pub(crate) stage: ForkSyncStage,
    /// The height of the heaviest fully validated block on the node's main chain.
    /// This shows overall node progress, distinct from fork-specific progress.
    pub(crate) validated_chain_head_height: u64,
    /// When processing for this fork started.
    pub(crate) start_time: Option<DateTime<Utc>>,
    /// Last time status for this fork was updated.
    pub(crate) last_updated: Option<DateTime<Utc>>,
}

/// Contains information about the current status of the node's synchronization process.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, JsonSchema)]
pub struct SyncStatusReport {
    /// Overall status of the node's synchronization.
    pub(crate) status: NodeSyncStatus,
    /// The height of the heaviest validated block on the node's main chain.
    pub(crate) current_head_height: u64,
    /// The block key of the current heaviest validated block.
    pub(crate) current_head_hash: Option<Vec<u8>>,
    // Current highest height on the network.
    pub(crate) network_head_height: u64,
    /// Estimated number of heights the node is behind the network head.
    /// Can be negative if the node is slightly ahead, due to estimation variance.
    pub(crate) blocks_behind: u64,
    /// List of active fork synchronization tasks the node is currently handling.
    pub(crate) active_forks: Vec<ForkSyncInfo>,
    /// When the node process started.
    pub(crate) node_start_time: DateTime<Utc>,
    /// Last time this status report was generated.
    pub(crate) last_updated: DateTime<Utc>,
}

impl SyncStatusReport {
    pub(crate) fn init() -> Self {
        Self {
            node_start_time: Utc::now(),
            ..Default::default()
        }
    }

    pub(crate) fn update<S: Signature + Send + Sync + 'static, P: ProofOfWork>(
        &mut self,
        state_manager: &Arc<StateManager<S, P>>,
        current_active_forks: Vec<ForkSyncInfo>,
        stateless_mode: bool,
    ) {
        // Get the current heaviest block and its height
        let (current_chain_head_height, current_head_hash) =
            match state_manager.chain_store().get_best_block() {
                Some(heaviest_block) => {
                    let height = heaviest_block.header.height;
                    let hash = Some(heaviest_block.hash().clone());
                    (height, hash)
                }
                None => {
                    // No blocks yet, use genesis block as reference
                    match state_manager.chain_store().genesis_block() {
                        Some(genesis_block) => (
                            genesis_block.header.height,
                            Some(genesis_block.hash().clone()),
                        ),
                        None => {
                            tracing::error!("Failed to get genesis block for sync status");
                            (0, None)
                        }
                    }
                }
            };
        self.current_head_hash = current_head_hash;
        self.current_head_height = current_chain_head_height;

        // Get expected network head height from peer reports
        let reported_network_best = crate::core::node_metrics::NETWORK_BEST_HEIGHT.get() as u64;
        // Use the higher of our current height or the network best height reported by peers
        let expected_network_head_height = reported_network_best.max(current_chain_head_height);

        self.network_head_height = expected_network_head_height;

        // Determine how many blocks behind the node currently is
        self.blocks_behind = expected_network_head_height.saturating_sub(current_chain_head_height);

        log::trace!(
            "Sync status report: current head height: {}, network head height: {}, blocks behind: {}",
            current_chain_head_height,
            expected_network_head_height,
            self.blocks_behind
        );

        // Read target_block_time_ms from the blockchain's chain config
        let target_block_time = {
            let blockchain_guard = state_manager.blockchain().read();
            blockchain_guard.chain_config.target_block_time_ms
        };

        // Determine synchronization status based on the time difference
        let time_diff = if let Some(heaviest_block) = state_manager.chain_store().get_best_block() {
            let now_ts = Utc::now().timestamp() as u64;
            now_ts.saturating_sub(heaviest_block.header.timestamp)
        } else {
            // No blocks yet, use a large time difference to indicate syncing
            (target_block_time / 1000) * SYNCED_EPOCH_THRESHOLD + 1
        };

        let status = match stateless_mode {
            true => NodeSyncStatus::Offline,
            false => {
                if time_diff < (target_block_time / 1000) * SYNCED_EPOCH_THRESHOLD {
                    NodeSyncStatus::Synced
                } else {
                    NodeSyncStatus::Syncing
                }
            }
        };

        self.status = status;
        self.active_forks = current_active_forks;
        self.last_updated = Utc::now();
    }
}
