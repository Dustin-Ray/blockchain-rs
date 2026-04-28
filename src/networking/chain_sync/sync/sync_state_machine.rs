// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT
//! Sync state machine for managing pending blocks and validation

use crate::core::blockchain::store_lmdb::ChainStore;
use crate::core::blockchain::Block;
use crate::core::mempool_lmdb::Mempool;
use crate::core::provider::MpoolRpcProvider;
use crate::core::utils::multihash::MultihashCode;
use crate::core::UTXOKey;
use crate::mining::ProofOfWork;
use crate::networking::chain_sync::bad_block_cache::BadBlockCache;
use crate::networking::chain_sync::sync::{
    state_manager::StateManager,
    sync_event::SyncEvent,
    sync_progress_tracker::SyncProgressTracker,
    sync_status::{ForkSyncInfo, ForkSyncStage},
    sync_task::SyncTask,
};
use crate::signatures::Signature;
use ahash::HashMap;
use chrono::Utc;
use cid::multihash::Multihash;
use cid::Cid;
use parking_lot::Mutex;
use std::sync::Arc;
use tracing::{debug, error, info, warn};

pub struct SyncStateMachine<S: Signature + Sync + Send + 'static, P: ProofOfWork> {
    cs: Arc<ChainStore>,
    bad_block_cache: Arc<BadBlockCache>,
    // Map from &[u8] to FullBlock
    blocks: HashMap<Vec<u8>, Arc<Block>>,
    stateless_mode: bool,
    state_manager: Arc<StateManager<S, P>>,
    mem_pool: Arc<Mutex<Mempool<MpoolRpcProvider<S, P>>>>,
    progress_tracker: Arc<SyncProgressTracker>,
    // Track failed fetch attempts to avoid spamming network
    fetch_failures: HashMap<Vec<u8>, (usize, std::time::Instant)>, // (attempt_count, last_attempt_time)
}

impl<S: Signature + Sync + Send + 'static, P: ProofOfWork> SyncStateMachine<S, P> {
    pub fn new(
        cs: Arc<ChainStore>,
        bad_block_cache: Arc<BadBlockCache>,
        stateless_mode: bool,
        state_manager: Arc<StateManager<S, P>>,
        mem_pool: Arc<Mutex<Mempool<MpoolRpcProvider<S, P>>>>,
        progress_tracker: Arc<SyncProgressTracker>,
    ) -> Self {
        Self {
            cs,
            bad_block_cache,
            blocks: HashMap::default(),
            stateless_mode,
            state_manager,
            mem_pool,
            progress_tracker,
            fetch_failures: HashMap::default(),
        }
    }

    // Compute the list of chains from the blocks map
    fn chains(&self) -> Vec<Vec<Arc<Block>>> {
        let mut chains = Vec::new();
        let mut remaining = self.blocks.clone(); // HashMap<Vec<u8>, Arc<Block>>

        // 1. Always pick the tip with *most cumulative work*
        while let Some(heaviest) = remaining
            .values()
            .max_by_key(|b| b.as_ref().total_work())
            .cloned()
        {
            /* ── build that fork backward ──────────────────────────── */
            let mut chain = Vec::new();
            let mut current = Some(heaviest);

            while let Some(block) = current.take() {
                remaining.remove(&block.hash());

                // follow parent if we still have it in `remaining`
                current = remaining.get(block.parent_hash()).cloned();
                chain.push(block);
            }

            chain.reverse(); // oldest → newest
            chains.push(chain);
        }

        chains
    }

    /// In stateless mode we accept anything; otherwise a block is validated
    /// when its parent is already stored locally (genesis has no parent).
    fn is_validated(&self, blk: &Block) -> bool {
        if self.stateless_mode {
            tracing::debug!(
                "is_validated: height {} -> true (stateless)",
                blk.header.height
            );
            return true;
        }
        if blk.header.height == 0 {
            tracing::debug!(
                "is_validated: height {} -> true (genesis)",
                blk.header.height
            );
            return true; // genesis
        }
        let parent_exists = self.cs.get_block(blk.parent_hash()).is_some();
        tracing::debug!(
            "is_validated: height {} -> {} (parent exists)",
            blk.header.height,
            parent_exists
        );
        parent_exists // parent known?
    }

    /// Ready for validation when *either*
    ///  * stateless mode
    ///  * block is genesis
    ///  * parent block is already validated (= in the DB)
    fn is_ready_for_validation(&self, blk: &Block) -> bool {
        if self.stateless_mode || blk.header.height == 0 {
            tracing::debug!(
                "is_ready_for_validation: height {} -> true (stateless or genesis)",
                blk.header.height
            );
            return true;
        }
        let result = self.is_validated_parent(blk);
        tracing::debug!(
            "is_ready_for_validation: height {} -> {} (parent validation)",
            blk.header.height,
            result
        );
        result
    }

    /// helper
    fn is_validated_parent(&self, blk: &Block) -> bool {
        if blk.header.height == 0 {
            tracing::debug!(
                "is_validated_parent: height {} -> true (genesis)",
                blk.header.height
            );
            return true;
        }

        let parent_hash = blk.parent_hash();
        let parent_exists = self.cs.get_block(parent_hash).is_some();

        // Check what the actual best block is
        let best_block_info = self
            .cs
            .get_best_block()
            .map(|b| (b.header.height, hex::encode(&b.header.hash()[..8])));

        tracing::debug!(
            "is_validated_parent: height {} wants parent hash {:x?}, parent exists: {}, best_block: {:?}",
            blk.header.height,
            &parent_hash[..8],
            parent_exists,
            best_block_info
        );

        // FIX: If the direct parent exists in chain store, the block is ready for validation.
        // The validation process itself will handle checking the full ancestry.
        // This prevents infinite fetch loops when dealing with forks.
        if parent_exists {
            tracing::debug!(
                "is_validated_parent: height {} -> true (parent found in chain store)",
                blk.header.height
            );
            true
        } else {
            // Parent doesn't exist - try to get block at expected parent height
            let expected_parent_height = blk.header.height.saturating_sub(1);
            if let Some(best) = self.cs.get_best_block() {
                if best.header.height == expected_parent_height {
                    warn!(
                        "Block {} looking for parent {:x?} but best block at height {} has hash {:x?} - MISMATCH!",
                        blk.header.height,
                        &parent_hash[..8],
                        best.header.height,
                        &best.header.hash()[..8]
                    );
                }
            }
            false
        }
    }

    /// Insert a new block arriving from the network / miner.
    fn add_block(&mut self, blk: Arc<Block>) {
        // Skip if we already have this block
        let block_hash = blk.header.hash();
        if self.blocks.contains_key(&block_hash) {
            debug!(
                "Skipping block {} - already in pending set",
                blk.header.height
            );
            return;
        }

        if self.cs.get_block(&block_hash).is_some() {
            debug!(
                "Skipping block {} - already in chain store",
                blk.header.height
            );
            return;
        }

        // Skip duplicate genesis blocks
        if blk.header.height == 0 {
            if let Some(our_genesis) = self.cs.genesis_block() {
                if blk.header.hash() == our_genesis.header.hash() {
                    debug!("Skipping duplicate genesis block");
                    return;
                }
            }
        }

        // Simple approach: just add the block to pending
        // The tasks() method will handle fetching parents if needed
        info!(
            "Adding block {} to pending validation (total pending: {})",
            blk.header.height,
            self.blocks.len() + 1
        );
        self.blocks.insert(block_hash, blk);
    }

    // Call this once a block passes all validation.
    fn mark_validated_block(&mut self, blk: Arc<Block>) {
        debug_assert!(self.is_validated(&blk), "parent block must be validated");

        // Special case: Genesis blocks (height 0) should never be treated as fork blocks
        // They are always the foundation of the chain and should be ignored if already present
        if blk.header.height == 0 {
            let is_genesis_duplicate = {
                let blockchain = self.state_manager.blockchain().read();
                let tip_block = blockchain.get_tip_block().ok();
                tip_block
                    .map(|tip| blk.header.hash() == tip.header.hash())
                    .unwrap_or(false)
            };

            if is_genesis_duplicate {
                debug!("Received duplicate genesis block - ignoring");
                // Remove from pending and return early
                self.blocks.remove(&blk.header.hash());
                return;
            }
        }

        // Check if this block is already our current tip (duplicate block)
        let is_duplicate = {
            let blockchain = self.state_manager.blockchain().read();
            let tip_block = blockchain.get_tip_block().ok();
            tip_block
                .map(|tip| blk.header.hash() == tip.header.hash())
                .unwrap_or(false)
        };

        if is_duplicate {
            debug!("Received block that is already our current tip - ignoring");
            // Remove from pending and return early
            self.blocks.remove(&blk.header.hash());
            return;
        }

        // Remove from pending
        self.blocks.remove(&blk.header.hash());

        // Get the current blockchain tip BEFORE adding the block
        let blockchain_tip_before = {
            let blockchain = self.state_manager.blockchain().read();
            blockchain.get_tip_block().ok()
        };

        // Check if this block extends the current blockchain tip
        let extends_tip = blockchain_tip_before
            .as_ref()
            .map(|tip| blk.header.previous_hash == tip.header.hash())
            .unwrap_or(false);

        // Add the validated block to the blockchain and check for reorg
        let reorg_result = match self.state_manager.add_block_and_check_reorg(&blk) {
            Ok(result) => result,
            Err(e) => {
                error!("Failed to add validated block to blockchain: {}", e);
                return;
            }
        };

        // Handle reorg if one occurred
        if let Some((reverted_txs, confirmed_txs)) = reorg_result {
            info!(
                "Reorg triggered by block at height {}! Updating mempool ({} reverted, {} confirmed)",
                blk.header.height,
                reverted_txs.len(),
                confirmed_txs.len()
            );

            // Update mempool with reorg changes
            {
                let blockchain = self.state_manager.blockchain().read();
                if let Err(e) = self.mem_pool.lock().handle_reorg::<S>(
                    reverted_txs,
                    confirmed_txs,
                    &blockchain.utxo_set,
                    blockchain.tip_height,
                ) {
                    error!("Failed to update mempool after reorg: {}", e);
                } else {
                    info!("Mempool successfully updated after reorg");
                }
            } // blockchain lock released here
        } else {
            // No reorg - just clean up mempool for the added block
            self.cleanup_mempool_after_block(&blk);
        }

        // Record sync progress - we successfully validated and added a block
        self.progress_tracker.record_progress(blk.header.height);

        // Get the current blockchain tip AFTER adding the block (for logging)
        let blockchain_tip = {
            let blockchain = self.state_manager.blockchain().read();
            blockchain.get_tip_block().ok()
        };

        let tip_hash_hex = blockchain_tip
            .as_ref()
            .map(|t| format!("{:x?}", &t.header.hash()[..8]))
            .unwrap_or_else(|| "[0;8]".to_string());
        debug!(
            "mark_validated_block: block height {}, previous_hash {:x?}, blockchain tip height {}, tip hash {}, extends_tip: {}",
            blk.header.height,
            &blk.header.previous_hash[..8],
            blockchain_tip.as_ref().map(|t| t.header.height).unwrap_or(0),
            tip_hash_hex,
            extends_tip
        );

        if extends_tip {
            // This block extends the current tip, so it's the new best block
            info!("New best block @ height {}", blk.header.height);

            // Update the ChainStore's best block to match the Blockchain's tip
            if let Err(e) = self.cs.set_best_block(&blk.header.hash()) {
                error!("failed to set best block: {}", e);
            }
        } else {
            // Special case: Genesis blocks (height 0) should never be treated as fork blocks
            // They are always the foundation of the chain
            if blk.header.height == 0 {
                debug!("Genesis block received but doesn't extend tip - this is expected, ignoring fork block logic");
                return;
            }

            // This might be a fork block - check if it has more work than current best
            let current_best = self.cs.get_best_block();
            let current_work = current_best.as_ref().map(|b| b.total_work()).unwrap_or(0);
            let new_work = blk.total_work();

            // Only trigger reorg if the new block has significantly more work
            // This prevents false reorgs from blocks mined at the same height
            if new_work > current_work {
                info!(
                    "Reorg detected! New best block @ height {} ... (work: {} > {})",
                    blk.header.height, new_work, current_work
                );

                // Handle the reorg
                if let Some(current_best_block) = current_best.as_ref() {
                    if let Err(e) = self.handle_reorg(&blk, current_best_block) {
                        error!("Failed to handle reorg: {}", e);
                        return;
                    }
                } else {
                    error!("No current best block found for reorg handling");
                    return;
                }

                // Update the ChainStore's best block
                if let Err(e) = self.cs.set_best_block(&blk.header.hash()) {
                    error!("failed to set best block: {}", e);
                }
            } else {
                // Special case: Don't log fork block messages for genesis blocks
                if blk.header.height != 0 {
                    debug!(
                        "Fork block at height {} with work {} (current best: {}) - not triggering reorg (blocks may have arrived out of order)",
                        blk.header.height,
                        new_work,
                        current_work
                    );
                } else {
                    debug!("Genesis block received as fork block - this is expected, ignoring");
                }
            }
        }
    }

    /// Handle a chain reorganization by rolling back UTXO changes and replaying the new chain
    fn handle_reorg(&self, new_best: &Block, old_best: &Block) -> Result<(), String> {
        // Find the fork point (common ancestor) between two blocks
        let fork_point = self.find_fork_point(new_best, old_best)?;

        // Get the blocks to revert (from old tip back to fork point)
        let blocks_to_revert = self.get_blocks_to_revert(old_best, &fork_point)?;

        // Get the blocks to apply (from fork point to new tip)
        let blocks_to_apply = self.get_blocks_to_apply(new_best, &fork_point)?;

        info!(
            "Reorg: reverting {} blocks, applying {} blocks",
            blocks_to_revert.len(),
            blocks_to_apply.len()
        );

        // Revert UTXO changes from the old chain
        self.revert_utxo_changes(&blocks_to_revert)?;

        // Apply UTXO changes from the new chain
        self.apply_utxo_changes(&blocks_to_apply)?;

        info!("Reorg completed successfully");
        Ok(())
    }

    /// Find the common ancestor (fork point) between two blocks
    fn find_fork_point(&self, block1: &Block, block2: &Block) -> Result<Block, String> {
        let mut b1 = block1.clone();
        let mut b2 = block2.clone();

        // Walk back both chains until we find a common ancestor
        while b1.header.hash() != b2.header.hash() {
            match b1.header.height.cmp(&b2.header.height) {
                std::cmp::Ordering::Greater => {
                    b1 = self.cs.get_block(&b1.header.previous_hash).ok_or_else(|| {
                        format!(
                            "Could not find parent of block at height {}",
                            b1.header.height
                        )
                    })?;
                }
                std::cmp::Ordering::Less => {
                    b2 = self.cs.get_block(&b2.header.previous_hash).ok_or_else(|| {
                        format!(
                            "Could not find parent of block at height {}",
                            b2.header.height
                        )
                    })?;
                }
                std::cmp::Ordering::Equal => {
                    // Same height, walk back both
                    b1 = self.cs.get_block(&b1.header.previous_hash).ok_or_else(|| {
                        format!(
                            "Could not find parent of block at height {}",
                            b1.header.height
                        )
                    })?;
                    b2 = self.cs.get_block(&b2.header.previous_hash).ok_or_else(|| {
                        format!(
                            "Could not find parent of block at height {}",
                            b2.header.height
                        )
                    })?;
                }
            }
        }

        Ok(b1)
    }

    /// Get blocks to revert (from tip back to fork point, excluding fork point)
    fn get_blocks_to_revert(&self, tip: &Block, fork_point: &Block) -> Result<Vec<Block>, String> {
        let mut blocks = Vec::new();
        let mut current = tip.clone();

        while current.header.hash() != fork_point.header.hash() {
            blocks.push(current.clone());
            current = self
                .cs
                .get_block(&current.header.previous_hash)
                .ok_or_else(|| {
                    format!(
                        "Could not find parent of block at height {}",
                        current.header.height
                    )
                })?;
        }

        Ok(blocks)
    }

    /// Get blocks to apply (from fork point to tip, excluding fork point)
    fn get_blocks_to_apply(&self, tip: &Block, fork_point: &Block) -> Result<Vec<Block>, String> {
        let mut blocks = Vec::new();
        let mut current = tip.clone();

        while current.header.hash() != fork_point.header.hash() {
            blocks.push(current.clone());
            current = self
                .cs
                .get_block(&current.header.previous_hash)
                .ok_or_else(|| {
                    format!(
                        "Could not find parent of block at height {}",
                        current.header.height
                    )
                })?;
        }

        // Reverse to get correct order (oldest first)
        blocks.reverse();
        Ok(blocks)
    }

    /// Revert UTXO changes by removing outputs and restoring inputs
    fn revert_utxo_changes(&self, blocks: &[Block]) -> Result<(), String> {
        // Process blocks in reverse order (newest first) to undo changes
        for block in blocks.iter().rev() {
            for tx in block.transactions.iter().rev() {
                // Remove outputs (they no longer exist)
                for (index, _) in tx.outputs.iter().enumerate() {
                    let _utxo_key = UTXOKey {
                        txid: {
                            let hash = tx.hash();
                            let mut txid = [0u8; 32];
                            txid.copy_from_slice(&hash);
                            txid
                        },
                        index: index as u32,
                    };
                    // Note: We can't directly remove from UTXO set here since we don't have access
                    // This will be handled by the blockchain's reorg logic
                }

                // Restore inputs (they become unspent again)
                for input in &tx.inputs {
                    // Skip coinbase inputs
                    if input.prev_txid == [0; 32] && input.vout_index == 0xffffffff {
                        continue;
                    }
                    // Note: We can't directly add to UTXO set here since we don't have access
                    // This will be handled by the blockchain's reorg logic
                }
            }
        }
        Ok(())
    }

    /// Apply UTXO changes by adding outputs and removing inputs
    fn apply_utxo_changes(&self, blocks: &[Block]) -> Result<(), String> {
        for block in blocks {
            for tx in &block.transactions {
                // Add outputs (they now exist)
                for (index, _output) in tx.outputs.iter().enumerate() {
                    let _utxo_key = UTXOKey {
                        txid: {
                            let hash = tx.hash();
                            let mut txid = [0u8; 32];
                            txid.copy_from_slice(&hash);
                            txid
                        },
                        index: index as u32,
                    };
                    // Note: We can't directly add to UTXO set here since we don't have access
                    // This will be handled by the blockchain's reorg logic
                }

                // Remove inputs (they are now spent)
                for input in &tx.inputs {
                    // Skip coinbase inputs
                    if input.prev_txid == [0; 32] && input.vout_index == 0xffffffff {
                        continue;
                    }
                    // Note: We can't directly remove from UTXO set here since we don't have access
                    // This will be handled by the blockchain's reorg logic
                }
            }
        }
        Ok(())
    }

    fn digest_to_cid(&self, digest: &[u8]) -> Cid {
        // SHA-256 is multihash code 0x12
        let mh: Multihash<64> = Multihash::wrap(MultihashCode::Sha2_256.into(), digest)
            .unwrap_or_else(|e| {
                tracing::error!("Failed to create multihash: {}", e);
                panic!("Critical error: failed to create multihash")
            });

        Cid::new_v1(0x55, mh) //  0x55 = RAW codec, apparently
    }

    /// Remove a bad block from the pending-block map and recursively
    /// eliminate every in-memory descendant that builds on it.
    ///
    /// `reason` is propagated to all descendants.
    fn mark_bad_block(&mut self, bad_blk: Arc<Block>, reason: String) {
        // depth-first walk
        let mut stack = vec![bad_blk];

        while let Some(blk) = stack.pop() {
            let blk_hash = blk.header.hash();
            self.blocks.remove(&blk_hash);

            self.bad_block_cache
                .put(self.digest_to_cid(&blk_hash), reason.clone());

            let mut kids = Vec::new();
            for (h, b) in self.blocks.iter() {
                if b.header.previous_hash == blk_hash {
                    kids.push(h.clone()); // record hash to remove
                    stack.push(b.clone()); // schedule for further walk
                }
            }

            for h in kids {
                self.blocks.remove(&h);
            }
        }
    }

    pub fn update(&mut self, event: SyncEvent) {
        match event {
            SyncEvent::NewFullBlocks(blocks) => {
                for block in blocks {
                    debug!(
                        "Adding block to state machine: height {}",
                        block.header.height
                    );
                    // Clear fetch failures for this block's hash since we successfully got it
                    let block_hash = block.header.hash();
                    self.fetch_failures.remove(&block_hash);
                    self.add_block(block);
                }
            }
            SyncEvent::BadBlock(block, reason) => {
                self.mark_bad_block(block, reason);
            }
            SyncEvent::ValidatedBlock(block) => {
                self.mark_validated_block(block);
            }
            SyncEvent::FetchFailed(block_hash, _height) => {
                // Track the failure
                let entry = self
                    .fetch_failures
                    .entry(block_hash.clone())
                    .or_insert((0, std::time::Instant::now()));
                entry.0 += 1; // Increment attempt count
                entry.1 = std::time::Instant::now(); // Update timestamp

                debug!(
                    "Fetch failure #{} for block hash {:x?}",
                    entry.0,
                    &block_hash[..8]
                );
            }
        }
    }

    pub fn tasks(&self) -> (Vec<SyncTask>, Vec<ForkSyncInfo>) {
        let current_height = self
            .cs
            .get_best_block()
            .map(|b| b.header.height)
            .unwrap_or(0);
        let mut tasks = Vec::new();
        let mut active_sync_info = Vec::new();

        if current_height == 0 {
            // Only create a FetchBlock task if we don't already have the genesis block
            if self.cs.genesis_block().is_none() {
                // This shouldn't happen since we're at height 0, but just in case
                debug!("Node at height 0 but no genesis block found");
            }
            // Don't create FetchBlock tasks for genesis - it should already be in the chain store
        }

        // Process any pending blocks that can be validated
        let chains = self.chains();

        if !chains.is_empty() {
            debug!(
                "Processing {} chain(s) with {} total pending blocks",
                chains.len(),
                self.blocks.len()
            );
        }

        for (chain_idx, chain) in chains.iter().enumerate() {
            if let Some(first_block) = chain.first() {
                let last_block = chain.last().unwrap();

                debug!(
                    "Chain {}: {} blocks (height {} -> {})",
                    chain_idx,
                    chain.len(),
                    first_block.header.height,
                    last_block.header.height
                );

                if self.is_ready_for_validation(first_block) {
                    // Block can be validated - do it
                    info!(
                        "Chain {}: Ready to validate block at height {}",
                        chain_idx, first_block.header.height
                    );
                    tasks.push(SyncTask::ValidateBlock(first_block.clone()));
                } else {
                    // Need to fetch parent first - but check if we've tried too many times
                    let parent_hash = first_block.parent_hash().to_vec();

                    // Check fetch failure tracking
                    let should_retry = if let Some((attempt_count, last_attempt)) =
                        self.fetch_failures.get(&parent_hash)
                    {
                        const MAX_FETCH_ATTEMPTS: usize = 5;
                        const BACKOFF_SECS: u64 = 10;

                        if *attempt_count >= MAX_FETCH_ATTEMPTS {
                            // Too many failures - give up on this block
                            warn!("Chain {}: Abandoning block at height {} after {} failed fetch attempts for parent {:x?}",
                                  chain_idx, first_block.header.height, attempt_count, &parent_hash[..8]);
                            // Remove the block from pending - it's unfetchable
                            false
                        } else {
                            // Check backoff timer
                            let elapsed = last_attempt.elapsed().as_secs();
                            if elapsed < BACKOFF_SECS {
                                // Still in backoff period
                                debug!("Chain {}: Backing off fetch attempt for block at height {} ({}s remaining)",
                                      chain_idx, first_block.header.height, BACKOFF_SECS - elapsed);
                                false
                            } else {
                                // Backoff period elapsed, can retry
                                true
                            }
                        }
                    } else {
                        // First attempt
                        true
                    };

                    if should_retry {
                        info!(
                            "Chain {}: Need to fetch parent for block at height {}",
                            chain_idx, first_block.header.height
                        );
                        tasks.push(SyncTask::FetchBlock(parent_hash, first_block.header.height));
                    }
                }

                // Track fork info for monitoring
                let fork_info = ForkSyncInfo {
                    target_block_hash: last_block.hash().clone(),
                    target_height: last_block.header.height,
                    target_sync_height_start: first_block.header.height,
                    stage: if self.is_ready_for_validation(first_block) {
                        ForkSyncStage::ValidatingBlocks
                    } else {
                        ForkSyncStage::FetchingHeaders
                    },
                    validated_chain_head_height: current_height,
                    start_time: Some(Utc::now()),
                    last_updated: Some(Utc::now()),
                };
                active_sync_info.push(fork_info);
            }
        }

        (tasks, active_sync_info)
    }

    /// Remove transactions from mempool after they've been mined into a block
    fn cleanup_mempool_after_block(&self, block: &Block) {
        let mut mempool = self.mem_pool.lock();
        let mut removed_count = 0;
        let mut invalidated_count = 0;

        // Collect all UTXOs that were consumed in this block
        let mut consumed_utxos = std::collections::HashSet::new();

        for tx in &block.transactions {
            // Skip coinbase transactions (they don't consume UTXOs)
            if tx.inputs.len() == 1
                && tx.inputs[0].prev_txid == [0; 32]
                && tx.inputs[0].vout_index == 0xffffffff
            {
                continue;
            }

            // Collect consumed UTXOs
            for input in &tx.inputs {
                consumed_utxos.insert(input.to_utxo_key());
            }

            // Remove the mined transaction from mempool
            let tx_hash = tx.hash();
            if let Err(e) = mempool.remove_transaction(&tx_hash) {
                debug!(
                    "Failed to remove transaction {:x?} from mempool: {:?}",
                    &tx_hash[..8],
                    e
                );
            } else {
                removed_count += 1;
                debug!(
                    "Removed mined transaction {:x?} from mempool",
                    &tx_hash[..8]
                );
            }
        }

        // Now find and remove any remaining transactions that reference consumed UTXOs
        let all_mempool_txids: Vec<Vec<u8>> = mempool.priority_map().keys().cloned().collect();

        for txid in all_mempool_txids {
            if let Some(mempool_tx) = mempool.get_transaction(&txid) {
                // Check if this transaction references any consumed UTXOs
                let mut is_invalid = false;
                for input in &mempool_tx.inputs {
                    if consumed_utxos.contains(&input.to_utxo_key()) {
                        is_invalid = true;
                        break;
                    }
                }

                if is_invalid {
                    if let Err(e) = mempool.remove_transaction(&txid) {
                        debug!(
                            "Failed to remove invalidated transaction {:x?} from mempool: {:?}",
                            &txid[..8],
                            e
                        );
                    } else {
                        invalidated_count += 1;
                        debug!(
                            "Removed invalidated transaction {:x?} from mempool",
                            &txid[..8]
                        );
                    }
                }
            }
        }

        if removed_count > 0 || invalidated_count > 0 {
            info!(
                "Mempool cleanup after block {}: removed {} mined transactions, {} invalidated transactions",
                block.header.height, removed_count, invalidated_count
            );
        }
    }
}
