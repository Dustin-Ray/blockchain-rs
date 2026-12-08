use crate::config::ChainConfig;
use crate::mining::ProofOfWork;
use crate::signatures::Signature;
use core::fmt;
use rayon::iter::{IndexedParallelIterator, IntoParallelRefIterator, ParallelIterator};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::core::blockchain::{block::Block, store_lmdb::ChainStore};
use crate::core::lmdb_utils::create_lmdb_env;
use crate::core::transactions::transaction::{Output, Transaction};
use crate::core::utxo_set_lmdb::{UTXOKey, UTXOSet};
use std::path::Path;

use crate::core::blockchain::chain_types::{OrphanBlockMeta, ReorgCheckpoint, ReorgResult};

#[derive(Debug)]
pub struct Blockchain<S: Signature + Sync + Send, P: ProofOfWork> {
    pub utxo_set: Arc<UTXOSet>,
    pub total_supply: u64,
    pub current_difficulty: u64,
    pub tip_height: u64,
    pub tip_hash: Vec<u8>,
    pub chain_store: Option<Arc<ChainStore>>,
    pub retarget_interval: u64,
    // Track spent outputs for reorg support
    pub spent_outputs: HashMap<Vec<u8>, Vec<(UTXOKey, Output)>>,
    // Orphan block handling with timeout support
    pub orphan_blocks: HashMap<Vec<u8>, OrphanBlockMeta>, // hash -> (block, received_at)
    pub orphan_children: HashMap<Vec<u8>, Vec<Vec<u8>>>,  // parent_hash -> [child_hashes]
    pub max_orphans: usize,
    pub orphan_timeout: Duration,
    /// Runtime chain configuration — the single source of truth for all protocol
    /// parameters.
    pub chain_config: Arc<ChainConfig>,
    _phantom: std::marker::PhantomData<(S, P)>,
}

impl<S: Signature + Sync + Send, P: ProofOfWork> Blockchain<S, P> {
    /// Build a `Blockchain` from a [`ChainConfig`], a `ChainStore`, and a `UTXOSet`.
    ///
    /// This is the preferred constructor when using the library generically.
    /// All protocol parameters are read from `config`.
    pub fn new_with_config(
        config: Arc<ChainConfig>,
        store: Arc<ChainStore>,
        utxo_set: Arc<UTXOSet>,
    ) -> Result<Self, String> {
        let genesis_block = config.genesis_block.clone();
        Self::new_inner(config, genesis_block, store, utxo_set)
    }

    fn new_inner(
        config: Arc<ChainConfig>,
        genesis_block: Block,
        store: Arc<ChainStore>,
        utxo_set: Arc<UTXOSet>,
    ) -> Result<Self, String> {
        let retarget = config.retarget_interval;
        let max_orph = config.max_orphan_blocks;
        let orph_timeout = config.orphan_timeout_secs;
        let init_diff = config.initial_difficulty;

        let existing_tip_hash = store.get_best_block_hash();

        if let Some(tip_hash) = existing_tip_hash {
            let tip_block = store
                .get_block(&tip_hash)
                .ok_or("Failed to get tip block")?;
            let tip_height = tip_block.header.height;
            let current_difficulty = tip_block.header.difficulty;

            Ok(Self {
                utxo_set,
                total_supply: 0,
                current_difficulty,
                tip_height,
                tip_hash,
                chain_store: Some(store),
                retarget_interval: retarget,
                spent_outputs: HashMap::new(),
                orphan_blocks: HashMap::new(),
                orphan_children: HashMap::new(),
                max_orphans: max_orph,
                orphan_timeout: Duration::from_secs(orph_timeout),
                chain_config: config,
                _phantom: std::marker::PhantomData,
            })
        } else {
            let store_clone = store.clone();
            let mut blockchain = Self {
                utxo_set: utxo_set.clone(),
                total_supply: 0,
                current_difficulty: init_diff,
                tip_height: 0,
                tip_hash: Vec::new(),
                chain_store: Some(store),
                retarget_interval: retarget,
                spent_outputs: HashMap::new(),
                orphan_blocks: HashMap::new(),
                orphan_children: HashMap::new(),
                max_orphans: max_orph,
                orphan_timeout: Duration::from_secs(orph_timeout),
                chain_config: config,
                _phantom: std::marker::PhantomData,
            };

            // Insert UTXOs from the genesis block into the UTXO set
            blockchain.add_genesis_utxos(&genesis_block)?;

            // Calculate total supply from genesis
            let total_supply: u64 = genesis_block
                .transactions
                .iter()
                .flat_map(|tx| &tx.outputs)
                .map(|o| o.amount)
                .sum();
            blockchain.total_supply = total_supply;

            // Persist the genesis block to both the blockchain DB and the chain store
            blockchain.persist_block(&genesis_block)?;
            let genesis_hash = genesis_block.header.hash();

            store_clone.put_block_indexed(&genesis_block)?;
            store_clone.set_best_block_hash(&genesis_hash)?;

            // Update tip
            blockchain.tip_height = genesis_block.header.height;
            blockchain.tip_hash = genesis_block.header.hash();

            // Persist tip metadata
            blockchain.persist_chain_tip()?;

            Ok(blockchain)
        }
    }

    pub fn new(
        genesis_block: Block,
        utxo_set: Arc<UTXOSet>,
        db_path: &str,
    ) -> Result<Self, String> {
        // Handle directory creation for LMDB
        let path = Path::new(db_path);
        let db_dir = if path.extension().is_some() {
            // If it has an extension, treat it as a file path and use the parent directory
            path.parent().unwrap_or_else(|| Path::new("."))
        } else {
            // If no extension, treat it as a directory path
            path
        };

        // Create directory if it doesn't exist
        if !db_dir.exists() {
            std::fs::create_dir_all(db_dir)
                .map_err(|e| format!("Failed to create blockchain database directory: {}", e))?;
        }

        // Open LMDB environment and create ChainStore
        let env = Arc::new(
            create_lmdb_env(db_dir, 6).map_err(|e| format!("Failed to open LMDB: {}", e))?,
        ); // blocks, height_to_hash, validated_blocks, bad_blocks, undo, tx_index
        let chain_store = Arc::new(ChainStore::new(env.clone())?);

        let genesis_coinbase = genesis_block
            .transactions
            .first()
            .cloned()
            .unwrap_or_else(|| panic!("genesis block must contain at least one transaction"));

        let config = Arc::new(
            crate::config::ChainConfig::builder()
                .genesis_block(genesis_block.clone())
                .genesis_coinbase(genesis_coinbase)
                .build(),
        );

        // Check if there's already a chain tip in the store
        let existing_tip_hash = chain_store.get_best_block_hash();

        if let Some(tip_hash) = existing_tip_hash {
            // The DB already has a chain tip. Load metadata from DB.
            let tip_block = chain_store
                .get_block(&tip_hash)
                .ok_or("Failed to get tip block")?;
            let tip_height = tip_block.header.height;

            // Load the actual difficulty from the tip block instead of genesis
            let current_difficulty = tip_block.header.difficulty;

            Ok(Self {
                utxo_set,
                total_supply: 0,
                current_difficulty,
                tip_height,
                tip_hash,
                chain_store: Some(chain_store),
                retarget_interval: config.retarget_interval,
                spent_outputs: HashMap::new(),
                orphan_blocks: HashMap::new(),
                orphan_children: HashMap::new(),
                max_orphans: config.max_orphan_blocks,
                orphan_timeout: Duration::from_secs(config.orphan_timeout_secs),
                chain_config: config.clone(),
                _phantom: std::marker::PhantomData,
            })
        } else {
            let mut blockchain = Self {
                utxo_set: utxo_set.clone(),
                total_supply: 0,
                current_difficulty: genesis_block.header.difficulty,
                tip_height: 0,
                tip_hash: genesis_block.hash(),
                chain_store: Some(chain_store.clone()),
                retarget_interval: config.retarget_interval,
                spent_outputs: HashMap::new(),
                orphan_blocks: HashMap::new(),
                orphan_children: HashMap::new(),
                max_orphans: config.max_orphan_blocks,
                orphan_timeout: Duration::from_secs(config.orphan_timeout_secs),
                chain_config: config.clone(),
                _phantom: std::marker::PhantomData,
            };

            blockchain.add_genesis_utxos(&genesis_block)?;

            let total_supply: u64 = genesis_block
                .transactions
                .iter()
                .flat_map(|tx| &tx.outputs)
                .map(|o| o.amount)
                .sum();
            blockchain.total_supply = total_supply;

            chain_store.put_block_indexed(&genesis_block)?;
            chain_store.set_best_block_hash(&genesis_block.header.hash())?;

            blockchain.tip_height = genesis_block.header.height;
            blockchain.tip_hash = genesis_block.header.hash();

            Ok(blockchain)
        }
    }

    // -- Config accessors --

    pub fn chain_finality(&self) -> u64 {
        self.chain_config.chain_finality()
    }

    pub fn ideal_timespan(&self) -> u64 {
        self.chain_config.ideal_timespan()
    }

    pub fn max_coin_supply(&self) -> u64 {
        self.chain_config.max_coin_supply
    }

    pub fn block_subsidy(&self, height: u64) -> u64 {
        self.chain_config.block_subsidy(height)
    }

    /// Insert outputs from genesis block into the UTXO set.
    fn add_genesis_utxos(&mut self, genesis_block: &Block) -> Result<(), String> {
        for tx in &genesis_block.transactions {
            let tx_hash = tx.hash();
            let mut txid = [0u8; 32];
            txid.copy_from_slice(&tx_hash);
            let indexed_outputs: Vec<(u32, Output)> = tx
                .outputs
                .iter()
                .enumerate()
                .map(|(index, output)| (index as u32, output.clone()))
                .collect();
            self.utxo_set
                .add_outputs(txid, indexed_outputs)
                .map_err(|e| format!("Failed to add genesis outputs to UTXOSet: {:?}", e))?;
        }
        Ok(())
    }

    /// Persist a single block into the DB.
    fn persist_block(&self, block: &Block) -> Result<(), String> {
        if let Some(chain_store) = &self.chain_store {
            chain_store.put_block_indexed(block)?;
            chain_store.set_best_block_hash(&block.header.hash())?;
        }
        Ok(())
    }

    /// Update persistent chain tip metadata: `tip-height`, `tip-hash`, etc.
    fn persist_chain_tip(&self) -> Result<(), String> {
        if let Some(chain_store) = &self.chain_store {
            chain_store.set_best_block_hash(&self.tip_hash)?;
        }
        Ok(())
    }

    /// Helper to fetch a block by hash from the DB
    fn get_block_by_hash(&self, hash: &[u8]) -> Result<Option<Block>, String> {
        if let Some(chain_store) = &self.chain_store {
            let block = chain_store.get_block(hash);
            Ok(block)
        } else {
            Ok(None)
        }
    }

    pub fn tip_total_work(&self) -> Result<u128, String> {
        Ok(self.get_tip_block()?.header.total_work)
    }

    /// Helper to fetch the *latest* block from DB (based on self.tip_hash)
    pub fn get_tip_block(&self) -> Result<Block, String> {
        let maybe_block = self.get_block_by_hash(&self.tip_hash)?;
        maybe_block.ok_or_else(|| "Tip block not found in DB".to_string())
    }

    /// tip height + 1
    pub fn len(&self) -> u64 {
        self.tip_height + 1
    }

    pub fn is_empty(&self) -> bool {
        self.tip_height == 0
    }

    /// Validate only block structure (PoW, difficulty, format) - no UTXO checks
    /// Used for fork blocks that will be validated properly during reorg
    fn validate_block_structure_only(&self, block: &Block) -> Result<(), String> {
        let block_hash = block.header.hash();

        // Check if block is in the bad blocks cache
        if let Some(chain_store) = &self.chain_store {
            if let Some(reason) = chain_store.get_bad_block_reason(&block_hash) {
                tracing::debug!(
                    "Rejecting known bad block: {}. Reason: {}",
                    hex::encode(&block_hash[..8]),
                    reason
                );
                return Err(format!("Block is in bad blocks cache: {}", reason));
            }
        }

        // Check if block already exists and is validated
        if let Some(chain_store) = &self.chain_store {
            if chain_store.get_block(&block_hash).is_some() {
                tracing::debug!(
                    "Block {} already exists in chain store, skipping re-validation",
                    hex::encode(&block_hash[..8])
                );
                return Ok(());
            }
        }

        // CHAIN FINALITY PROTECTION
        if self.tip_height > block.header.height {
            let epoch_diff = self.tip_height - block.header.height;
            if epoch_diff > self.chain_config.chain_finality() {
                tracing::warn!(
                    "Rejecting block {} at height {} - outside finality window ({} blocks behind tip {})",
                    hex::encode(&block.header.hash()[..8]),
                    block.header.height,
                    epoch_diff,
                    self.tip_height
                );
                return Err(format!(
                    "Block too old - {} blocks behind tip (finality window: {})",
                    epoch_diff,
                    self.chain_config.chain_finality()
                ));
            }
        }

        tracing::info!(
            "validate_block_structure_only: height {}, previous_hash {:x?}",
            block.header.height,
            &block.header.previous_hash[..8]
        );

        // Check if this block extends the current tip or if its parent exists
        let tip_block = self.get_tip_block()?;
        let is_genesis_block = block.header.previous_hash.iter().all(|&b| b == 0);

        // Only validate difficulty if parent exists (needed for difficulty calculation)
        // For fork blocks without parents in our store, skip difficulty validation
        // It will be validated when/if the block is applied during a reorg
        let parent_exists = is_genesis_block
            || block.header.previous_hash == tip_block.header.hash()
            || self
                .get_block_by_hash(&block.header.previous_hash)?
                .is_some();

        if parent_exists {
            // Validate difficulty value matches expected
            self.validate_block_difficulty_value(block)?;
        } else {
            tracing::debug!(
                "Skipping difficulty validation for fork block at height {} (parent not in chain yet)",
                block.header.height
            );
        }

        // Always validate PoW (doesn't require parent)
        self.verify_block_difficulty_light(block)?;

        if is_genesis_block {
            if block.header.height != 0 {
                return Err("Genesis block must have height 0".to_string());
            }
            block.validate_structure(&[0; 32], &self.chain_config)?;
        } else if block.header.previous_hash == tip_block.header.hash() {
            block.validate_structure(&tip_block.header.hash(), &self.chain_config)?;
            block.validate_height(tip_block.header.height)?;
        } else {
            // Fork block - check if parent exists
            if let Some(parent_block) = self.get_block_by_hash(&block.header.previous_hash)? {
                block.validate_structure(&block.header.previous_hash, &self.chain_config)?;
                block.validate_height(parent_block.header.height)?;
            } else {
                // Parent doesn't exist - this is an orphan block
                // Just validate basic structure without parent height check
                // The block will be validated properly when its parent arrives
                block.validate_structure(&block.header.previous_hash, &self.chain_config)?;
                tracing::debug!(
                    "Fork block at height {} has no parent in chain yet - will store as orphan",
                    block.header.height
                );
            }
        }

        // Check for duplicate transactions
        block.check_duplicates(&block.transactions)?;

        // NOTE: We skip UTXO validation, fee validation, and script validation here
        // These will be validated when the block is applied during a reorg

        tracing::debug!(
            "Block structure validation passed for height {}",
            block.header.height
        );

        Ok(())
    }

    /// Full block validation including UTXO checks
    /// Used for direct tip extensions
    pub fn validate_block(&self, block: &Block) -> Result<(), String> {
        let block_hash = block.header.hash();

        // Check if block is in the bad blocks cache (inspired by Forest)
        // Reject it immediately without wasting resources
        if let Some(chain_store) = &self.chain_store {
            if chain_store.is_block_bad(&block_hash) {
                let reason = chain_store
                    .get_bad_block_reason(&block_hash)
                    .unwrap_or_else(|| "unknown".to_string());
                return Err(format!("Block marked as bad: {}", reason));
            }

            // Check if block has already been validated
            if chain_store.is_block_validated(&block_hash) {
                tracing::debug!(
                    "validate_block: Block {} already validated, skipping",
                    block.header.height
                );
                return Ok(());
            }
        }

        // CHAIN FINALITY PROTECTION (inspired by Forest)
        // Reject blocks that are outside the finality window to prevent following old forks
        // This protects against attacks where very old alternative chains are presented
        if self.tip_height > block.header.height {
            let epoch_diff = self.tip_height - block.header.height;
            if epoch_diff > self.chain_config.chain_finality() {
                return Err(format!(
                    "Block too old - {} blocks behind tip (finality window: {})",
                    epoch_diff,
                    self.chain_config.chain_finality()
                ));
            }
        }

        tracing::info!(
            "validate_block: height {}, previous_hash {:x?}, parent_hash_len {}",
            block.header.height,
            &block.header.previous_hash[..8],
            block.header.previous_hash.len()
        );

        // Check if this is the genesis block (previous_hash is all zeros)
        let is_genesis_block = block.header.previous_hash.iter().all(|&b| b == 0);

        // Genesis blocks are hardcoded and exempt from PoW validation
        if !is_genesis_block {
            // CRITICAL: Validate that the block's difficulty value matches expected difficulty
            // This prevents miners from submitting blocks with artificially low difficulty
            self.validate_block_difficulty_value(block)?;

            // Validate block proof-of-work meets the claimed difficulty
            self.verify_block_difficulty_light(block)?;
        }

        // Check if this block extends the current tip or if its parent exists in the chain
        let tip_block = self.get_tip_block()?;

        if is_genesis_block {
            // Genesis block validation - no parent needed
            if block.header.height != 0 {
                return Err("Genesis block must have height 0".to_string());
            }
            // Validate genesis block structure (no parent hash validation needed)
            block.validate_structure(&[0; 32], &self.chain_config)?;
        } else if block.header.previous_hash == tip_block.header.hash() {
            // Direct extension of tip - validate normally
            block.validate_structure(&tip_block.header.hash(), &self.chain_config)?;
            block.validate_height(tip_block.header.height)?;
        } else {
            // This might be a fork block - check if parent exists
            let parent_block = self
                .get_block_by_hash(&block.header.previous_hash)?
                .ok_or_else(|| {
                    format!(
                        "Block's parent not found in chain. Previous hash: {:x?}",
                        &block.header.previous_hash[..8]
                    )
                })?;

            // Validate the block structure against its actual parent
            block.validate_structure(&block.header.previous_hash, &self.chain_config)?;
            block.validate_height(parent_block.header.height)?;
        }

        block.check_duplicates(&block.transactions)?;
        let total_fees = self
            .utxo_set
            .validate_deps_and_get_fees(&block.transactions)?;
        block.validate_coinbase_value(total_fees, &self.chain_config)?;
        self.validate_total_coin_supply(block, block.header.height)?;
        self.verify_block_scripts_parallel(block)?;

        // Mark block as validated
        if let Some(chain_store) = &self.chain_store {
            if let Err(e) = chain_store.mark_block_as_validated(&block.header.hash()) {
                tracing::warn!("Failed to mark block as validated: {}", e);
            }
        }

        Ok(())
    }

    /// Check if a specific block represents a heavier chain than the current tip.
    /// If so, trigger a reorg. This simulates the P2P network behavior where a node
    /// downloads all fork blocks first, then checks if it should switch to the heavier chain.
    ///
    /// # Reorg Detection Strategy
    ///
    /// This blockchain uses **MANUAL** reorg detection:
    /// 1. `add_block()` stores fork blocks WITHOUT automatically triggering reorg
    /// 2. After receiving fork blocks, explicitly call `check_for_better_chain()`
    /// 3. This ensures all fork blocks are available before reorg starts
    /// 4. Enables proper mempool synchronization with transaction data
    ///
    /// # Usage Pattern
    ///
    /// ```ignore
    /// // Receive fork blocks from peers
    /// for block in fork_blocks {
    ///     blockchain.add_block(block)?;  // Just stores, no reorg
    /// }
    ///
    /// // Now check if we should switch to the heavier chain
    /// if let Some((reverted_txs, confirmed_txs)) = blockchain.check_for_better_chain(&fork_tip_hash)? {
    ///     // Reorg happened! Update mempool
    ///     mempool.handle_reorg(reverted_txs, confirmed_txs, &blockchain.utxo_set, blockchain.tip_height)?;
    /// }
    /// ```
    ///
    /// # Returns
    /// - Ok(Some((reverted_txs, confirmed_txs))) if reorg happened
    /// - Ok(None) if no reorg was needed
    ///
    /// # Arguments
    /// * `fork_tip_hash` - Hash of the tip block of the fork chain to evaluate
    pub fn check_for_better_chain(
        &mut self,
        fork_tip_hash: &[u8; 32],
    ) -> Result<ReorgResult, String> {
        tracing::debug!(" check_for_better_chain called");

        let current_tip_work = self.tip_total_work()?;
        let current_tip_height = self.tip_height;

        tracing::debug!(
            " Current chain: height={}, work={}",
            current_tip_height,
            current_tip_work
        );

        // Get the fork tip block
        let fork_tip = self.get_block_by_hash(fork_tip_hash)?.ok_or_else(|| {
            format!(
                "Fork tip block not found in storage: {:x?}",
                &fork_tip_hash[..8]
            )
        })?;

        let fork_work = fork_tip.total_work();
        tracing::debug!(
            " Fork tip: height={}, work={}",
            fork_tip.header.height,
            fork_work
        );

        if fork_work > current_tip_work {
            tracing::debug!(" Fork is heavier! Triggering reorg...");
            let (reverted_txs, confirmed_txs) = self.handle_reorg(&fork_tip)?;
            return Ok(Some((reverted_txs, confirmed_txs))); // Reorg happened
        }

        tracing::debug!(" Current chain is still heavier, no reorg needed");
        Ok(None) // No reorg needed
    }

    /// Add a block and automatically check if it should trigger a reorg.
    ///
    /// This is a convenience method that combines `add_block()` + `check_for_better_chain()`.
    /// Use this when you want to handle fork blocks and immediately check for reorg.
    ///
    /// # Returns
    /// - Ok(None) if block was added but no reorg occurred
    /// - Ok(Some((reverted_txs, confirmed_txs))) if block triggered a reorg
    ///
    /// # Example
    /// ```ignore
    /// // Simpler than manually calling both methods
    /// if let Some((reverted_txs, confirmed_txs)) = blockchain.add_block_and_check_reorg(fork_block)? {
    ///     mempool.handle_reorg(reverted_txs, confirmed_txs, &blockchain.utxo_set, blockchain.tip_height)?;
    /// }
    /// ```
    pub fn add_block_and_check_reorg(&mut self, block: Block) -> Result<ReorgResult, String> {
        let block_hash_vec = block.header.hash();

        // Add the block to storage
        self.add_block(block)?;

        // Check if it should trigger a reorg
        let mut block_hash = [0u8; 32];
        block_hash.copy_from_slice(&block_hash_vec);
        self.check_for_better_chain(&block_hash)
    }

    /// The main method to add a block to the chain
    ///
    /// # Important: Manual Reorg Detection
    ///
    /// This method does NOT automatically trigger reorgs for fork blocks!
    /// - Direct extensions (block.prev_hash == tip_hash) are applied immediately
    /// - Fork blocks are stored but require explicit reorg check
    ///
    /// After adding fork blocks, you must call one of:
    /// 1. `check_for_better_chain(fork_tip_hash)` - Manual check
    /// 2. `add_block_and_check_reorg(block)` - Automatic check (convenience)
    ///
    /// This design ensures all fork blocks are available before reorg starts.
    pub fn add_block(&mut self, block: Block) -> Result<(), String> {
        tracing::debug!(" ADD_BLOCK called for height {}", block.header.height);
        let tip_block = self.get_tip_block()?;
        let is_direct_extension = block.header.previous_hash == tip_block.header.hash();

        tracing::debug!(
            " ADD_BLOCK is_direct_extension={} for height {}",
            is_direct_extension,
            block.header.height
        );

        // For direct extensions, do full validation (including UTXO checks)
        // For fork blocks, only validate structure (PoW, difficulty, format)
        if is_direct_extension {
            tracing::debug!(" Calling validate_block for height {}", block.header.height);
            self.validate_block(&block)?;
        } else {
            tracing::debug!(
                " Calling validate_block_structure_only for height {}",
                block.header.height
            );
            self.validate_block_structure_only(&block)?;
        }

        tracing::debug!(" Validation passed for height {}", block.header.height);

        tracing::debug!(
            "FORK_DEBUG: add_block called: block_height={}, block_hash={:x?}, block_prev_hash={:x?}, current_tip_height={}, current_tip_hash={:x?}",
            block.header.height,
            &block.header.hash()[..8],
            &block.header.previous_hash[..8],
            tip_block.header.height,
            &tip_block.header.hash()[..8]
        );

        // Special case: if this block is the same as our current tip, ignore it
        if block.header.hash() == tip_block.header.hash() {
            tracing::debug!("Received block that is already our current tip - ignoring");
            return Ok(());
        }

        tracing::debug!(
            " About to check direct extension for height {}",
            block.header.height
        );

        if block.header.previous_hash == tip_block.header.hash() {
            tracing::debug!("FORK_DEBUG: Block extends current tip - applying directly");

            // Finalize: update the UTXO set + persist the block
            self.finalize_block(&block)?;

            // Update current difficulty to match the block's difficulty
            // The block's difficulty has already been validated to be correct
            self.current_difficulty = block.header.difficulty;

            // Update tip metadata
            self.tip_height = block.header.height;
            self.tip_hash = block.header.hash();
            self.persist_chain_tip()?;

            // Try to connect any orphan children of this block
            self.try_connect_orphans(&block.header.hash())?;
        } else {
            tracing::debug!(
                " Block does NOT extend current tip for height {}",
                block.header.height
            );

            // Check if parent exists in our block store
            let parent_exists = self
                .get_block_by_hash(&block.header.previous_hash)?
                .is_some();

            if !parent_exists {
                // Parent not found - store as orphan
                tracing::debug!(" Storing as orphan at height {}", block.header.height);
                self.store_orphan_block(block)?;
                return Ok(());
            }

            // Fork block detected - store it WITHOUT triggering automatic reorg
            // In a real P2P network, you download all fork blocks first, store them,
            // and then call check_for_better_chain() to trigger reorg if needed.
            // This ensures mempool can be properly updated with transaction data.
            tracing::debug!(
                " Storing fork block at height {} (use check_for_better_chain() to trigger reorg)",
                block.header.height
            );
            self.finalize_block_without_supply(&block)?;
            self.try_connect_orphans(&block.header.hash())?;
        }

        // Periodically prune expired orphans to prevent memory exhaustion (inspired by Forest)
        // Check every 10 blocks or when orphan count exceeds 50% of max
        if self.tip_height.is_multiple_of(10) || self.orphan_blocks.len() > self.max_orphans / 2 {
            self.prune_expired_orphans();
        }

        Ok(())
    }

    /// Handle a chain reorganization by rolling back UTXO changes and replaying the new chain
    ///
    /// Returns (reverted_transactions, confirmed_transactions) for mempool handling
    ///
    /// ATOMICITY: This function creates a checkpoint before starting and rolls back on failure.
    /// If any step fails, the chain state is restored to pre-reorg condition.
    fn handle_reorg(
        &mut self,
        new_tip: &Block,
    ) -> Result<(Vec<Transaction>, Vec<Transaction>), String> {
        tracing::debug!(" handle_reorg called for height {}", new_tip.header.height);
        tracing::warn!(
            "REORG: Starting reorg to new tip: height={}, hash={:x?}, work={}",
            new_tip.header.height,
            &new_tip.header.hash()[..8],
            new_tip.total_work()
        );

        // CHECKPOINT: Save critical state for rollback if reorg fails
        let checkpoint = ReorgCheckpoint {
            tip_hash: self.tip_hash.clone(),
            tip_height: self.tip_height,
            current_difficulty: self.current_difficulty,
            total_supply: self.total_supply,
        };

        tracing::debug!(
            "REORG: Created checkpoint - height={}, hash={:x?}",
            checkpoint.tip_height,
            &checkpoint.tip_hash[..8]
        );

        // Save the tip hash and height before any changes
        tracing::debug!(" handle_reorg - getting old tip");
        let old_tip_hash = self.tip_hash.clone();
        let old_tip = self
            .get_block_by_hash(&old_tip_hash)?
            .ok_or_else(|| "Old tip block must exist".to_string())?;
        tracing::debug!(" handle_reorg - old tip height={}", old_tip.header.height);

        // Find the fork point between the current tip and the new tip
        tracing::debug!(" handle_reorg - finding fork point");
        let fork_point = self.find_fork_point(&old_tip, new_tip)?;
        tracing::debug!(
            " handle_reorg - fork point at height={}",
            fork_point.header.height
        );

        // Get blocks to revert (from old tip back to fork point, excluding fork point)
        tracing::debug!(" handle_reorg - getting blocks to revert");
        let blocks_to_revert = self.get_blocks_to_revert(&old_tip, &fork_point)?;
        tracing::debug!(
            " handle_reorg - reverting {} blocks",
            blocks_to_revert.len()
        );

        // Collect transactions from reverted blocks (excluding coinbase) for mempool re-addition
        let mut reverted_transactions = Vec::new();
        for block in &blocks_to_revert {
            for tx in block.transactions.iter().skip(1) {
                // Skip coinbase
                reverted_transactions.push(tx.clone());
            }
        }

        // Get blocks to apply (from fork point to new tip, excluding fork point)
        let blocks_to_apply = self.get_blocks_to_apply(new_tip, &fork_point)?;
        tracing::debug!(
            " Applying {} blocks from fork point {} to new tip {}",
            blocks_to_apply.len(),
            fork_point.header.height,
            new_tip.header.height
        );

        // Collect transactions from new blocks (excluding coinbase) for mempool removal
        let mut confirmed_transactions = Vec::new();
        for block in &blocks_to_apply {
            for tx in block.transactions.iter().skip(1) {
                // Skip coinbase
                confirmed_transactions.push(tx.clone());
            }
        }

        // Execute reorg with automatic rollback on failure
        let reorg_result = self.execute_reorg_atomic(&blocks_to_revert, &blocks_to_apply, new_tip);

        // If reorg failed, restore from checkpoint
        if let Err(ref e) = reorg_result {
            if let Err(rollback_err) = self.rollback_to_checkpoint(&checkpoint) {
                // Critical: Rollback also failed!
                return Err(format!(
                    "Reorg failed: {}. Rollback also failed: {}. CRITICAL: Manual recovery may be required.",
                    e, rollback_err
                ));
            }
            return Err(format!("Reorg failed and was rolled back: {}", e));
        }

        tracing::debug!(" handle_reorg - reorg executed successfully");

        tracing::info!(
            "REORG: Complete - reverted {} blocks, applied {} blocks, {} txs to re-add to mempool, {} txs confirmed",
            blocks_to_revert.len(),
            blocks_to_apply.len(),
            reverted_transactions.len(),
            confirmed_transactions.len()
        );

        Ok((reverted_transactions, confirmed_transactions))
    }

    /// Execute the actual reorg operations atomically
    /// Returns error if any step fails, allowing rollback
    fn execute_reorg_atomic(
        &mut self,
        blocks_to_revert: &[Block],
        blocks_to_apply: &[Block],
        new_tip: &Block,
    ) -> Result<(), String> {
        // Step 1: Revert UTXO changes from old chain
        tracing::debug!("REORG ATOMIC: Reverting {} blocks", blocks_to_revert.len());
        self.revert_utxo_changes(blocks_to_revert)?;

        // Step 2: Apply UTXO changes from new chain
        tracing::debug!("REORG ATOMIC: Applying {} blocks", blocks_to_apply.len());
        self.apply_utxo_changes(blocks_to_apply)?;

        // Step 3: Persist all blocks on the new best chain
        for block in blocks_to_apply {
            // Persist the block to LMDB
            self.persist_block(block).map_err(|e| {
                format!(
                    "Failed to persist block {} during reorg: {}",
                    block.header.height, e
                )
            })?;

            // Store in chain store
            if let Some(store) = &self.chain_store {
                store.put_block_indexed(block).map_err(|e| {
                    format!(
                        "Failed to store block {} indexed during reorg: {}",
                        block.header.height, e
                    )
                })?;
            }

            tracing::debug!("Persisted block height {} to storage", block.header.height);
        }

        // Step 4: Update tip
        self.tip_height = new_tip.header.height;
        self.tip_hash = new_tip.header.hash();
        self.current_difficulty = new_tip.header.difficulty;

        // Step 5: Persist chain tip
        self.persist_chain_tip()
            .map_err(|e| format!("Failed to persist chain tip during reorg: {}", e))?;

        tracing::info!("REORG ATOMIC: All operations completed successfully");
        Ok(())
    }

    /// Rollback chain state to checkpoint after failed reorg
    /// Attempts to restore UTXO set and chain state to pre-reorg condition
    fn rollback_to_checkpoint(&mut self, checkpoint: &ReorgCheckpoint) -> Result<(), String> {
        tracing::warn!(
            "ROLLBACK: Restoring chain to checkpoint - height={}, hash={:x?}",
            checkpoint.tip_height,
            &checkpoint.tip_hash[..8]
        );

        // Restore chain state
        self.tip_hash = checkpoint.tip_hash.clone();
        self.tip_height = checkpoint.tip_height;
        self.current_difficulty = checkpoint.current_difficulty;
        self.total_supply = checkpoint.total_supply;

        // Persist restored tip
        self.persist_chain_tip()
            .map_err(|e| format!("Failed to persist tip during rollback: {}", e))?;

        // NOTE: UTXO set rollback is complex because we'd need to:
        // 1. Re-revert the blocks we just applied
        // 2. Re-apply the blocks we just reverted
        // This is why proper checkpointing or UTXO snapshots would be better.
        // For now, we log the issue and rely on the chain being able to
        // rebuild UTXO state from blocks on restart.

        tracing::warn!(
            "ROLLBACK: Chain state restored. UTXO set may need reconstruction from blocks."
        );
        tracing::warn!(
            "ROLLBACK: Complete - restored to height={}, difficulty={}",
            checkpoint.tip_height,
            checkpoint.current_difficulty
        );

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
                    tracing::debug!("Walking back b1 from height {}", b1.header.height);
                    // Check if we're at the genesis block (height 0)
                    if b1.header.height == 0 {
                        // Genesis block has no parent, so this is the fork point
                        tracing::debug!("Reached genesis block (height 0), this is the fork point");
                        break;
                    }
                    b1 = self
                        .get_block_by_hash(&b1.header.previous_hash)?
                        .ok_or_else(|| {
                            format!(
                                "Could not find parent of block at height {}",
                                b1.header.height
                            )
                        })?;
                }
                std::cmp::Ordering::Less => {
                    tracing::debug!("Walking back b2 from height {}", b2.header.height);
                    // Check if we're at the genesis block (height 0)
                    if b2.header.height == 0 {
                        // Genesis block has no parent, so this is the fork point
                        tracing::debug!("Reached genesis block (height 0), this is the fork point");
                        break;
                    }
                    b2 = self
                        .get_block_by_hash(&b2.header.previous_hash)?
                        .ok_or_else(|| {
                            format!(
                                "Could not find parent of block at height {}",
                                b2.header.height
                            )
                        })?;
                }
                std::cmp::Ordering::Equal => {
                    // Same height, walk back both
                    // Check if either is at the genesis block
                    if b1.header.height == 0 || b2.header.height == 0 {
                        tracing::debug!("Reached genesis block (height 0), this is the fork point");
                        break;
                    }
                    b1 = self
                        .get_block_by_hash(&b1.header.previous_hash)?
                        .ok_or_else(|| {
                            format!(
                                "Could not find parent of block at height {}",
                                b1.header.height
                            )
                        })?;
                    b2 = self
                        .get_block_by_hash(&b2.header.previous_hash)?
                        .ok_or_else(|| {
                            format!(
                                "Could not find parent of block at height {}",
                                b2.header.height
                            )
                        })?;
                }
            }
        }

        tracing::debug!(
            "Found fork point: height {}, hash: {:x?}",
            b1.header.height,
            b1.header.hash()
        );
        Ok(b1)
    }

    /// Get blocks to revert (from tip back to fork point, excluding fork point)
    fn get_blocks_to_revert(&self, tip: &Block, fork_point: &Block) -> Result<Vec<Block>, String> {
        let mut blocks = Vec::new();
        let mut current = tip.clone();

        while current.header.hash() != fork_point.header.hash() {
            blocks.push(current.clone());
            current = self
                .get_block_by_hash(&current.header.previous_hash)?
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
                .get_block_by_hash(&current.header.previous_hash)?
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

    /// Apply UTXO changes by adding outputs and removing inputs
    fn apply_utxo_changes(&mut self, blocks: &[Block]) -> Result<(), String> {
        tracing::debug!("Applying UTXO changes for {} blocks", blocks.len());
        for block in blocks {
            tracing::debug!(
                "Processing block height: {}, hash: {:x?}",
                block.header.height,
                block.header.hash()
            );

            // Apply total supply by adding block reward
            if let Some(_coinbase_tx) = block.transactions.first() {
                let block_reward = self.chain_config.block_subsidy(block.header.height);
                self.total_supply = self.total_supply.saturating_add(block_reward);
                tracing::debug!(
                    "Added {} to total supply, new total: {}",
                    block_reward,
                    self.total_supply
                );
            }

            let mut spent = Vec::new();

            for tx in &block.transactions {
                // Add outputs (they now exist)
                let tx_hash = tx.hash();
                let indexed_outputs: Vec<(u32, Output)> = tx
                    .outputs
                    .iter()
                    .enumerate()
                    .map(|(index, output)| (index as u32, output.clone()))
                    .collect();

                tracing::debug!(
                    "Adding {} outputs for tx {:x?}",
                    indexed_outputs.len(),
                    tx_hash
                );
                let mut txid = [0u8; 32];
                txid.copy_from_slice(&tx_hash);
                self.utxo_set
                    .add_outputs(txid, indexed_outputs)
                    .map_err(|e| {
                        format!(
                            "Failed to add outputs for transaction {:?} to UTXO set: {:?}",
                            tx_hash, e
                        )
                    })?;

                // Remove spent inputs and track them for potential reversion
                for input in &tx.inputs {
                    // Skip coinbase inputs
                    if input.prev_txid == [0; 32] && input.vout_index == 0xffffffff {
                        continue;
                    }

                    // Save the spent output before removing it
                    if let Ok(Some(output)) = self.utxo_set.get_output(&input.to_utxo_key()) {
                        spent.push((input.to_utxo_key(), output));
                    }

                    self.utxo_set
                        .remove_inputs(&[input.to_utxo_key()])
                        .map_err(|e| {
                            format!(
                                "Failed to remove spent input {:?} from UTXO set: {:?}",
                                input.to_utxo_key(),
                                e
                            )
                        })?;
                }
            }

            // Save spent outputs for this block (for potential reversion)
            let block_hash = block.header.hash();

            // NEW: Persist undo data to database
            if let Some(ref chain_store) = self.chain_store {
                use crate::core::blockchain::undo::BlockUndo;
                let undo = BlockUndo::new(block_hash.clone(), spent.clone());
                chain_store.put_block_undo(&block_hash, &undo)?;
                tracing::debug!(
                    "Persisted undo data for block height {}: {} spent outputs",
                    block.header.height,
                    undo.spent_count()
                );
            }

            // Keep in memory for backwards compatibility
            self.spent_outputs.insert(block_hash.clone(), spent);

            // Index all transactions in this block for O(1) lookups
            if let Some(ref chain_store) = self.chain_store {
                chain_store.index_block_transactions(block).map_err(|e| {
                    format!("Failed to index block transactions during reorg: {}", e)
                })?;
                tracing::debug!(
                    "Indexed {} transactions for block height {} during reorg",
                    block.transactions.len(),
                    block.header.height
                );
            }
        }

        Ok(())
    }

    /// Revert UTXO changes by removing outputs and restoring inputs
    fn revert_utxo_changes(&mut self, blocks: &[Block]) -> Result<(), String> {
        tracing::debug!(" revert_utxo_changes called for {} blocks", blocks.len());
        // Process blocks in the order they're provided (already in reverse order from get_blocks_to_revert)
        // get_blocks_to_revert returns blocks from tip to fork_point, which is newest-first
        for block in blocks.iter() {
            let block_hash = block.header.hash();
            tracing::debug!(
                " Reverting block height {} (hash: {:x?})",
                block.header.height,
                &block_hash[..8]
            );

            // Revert total supply by subtracting block reward
            if let Some(_coinbase_tx) = block.transactions.first() {
                let block_reward = self.chain_config.block_subsidy(block.header.height);
                self.total_supply = self.total_supply.saturating_sub(block_reward);
                tracing::debug!(
                    "Subtracted {} from total supply, new total: {}",
                    block_reward,
                    self.total_supply
                );
            }

            // NEW: Load undo data from persistent storage
            let undo_data = if let Some(ref chain_store) = self.chain_store {
                chain_store.get_block_undo(&block_hash)
            } else {
                None
            };

            // Fall back to in-memory if undo data not in database
            let spent_outputs = if let Some(undo) = undo_data {
                undo.spent_outputs
            } else if let Some(spent) = self.spent_outputs.get(&block_hash) {
                spent.clone()
            } else {
                Vec::new()
            };

            for (tx_idx, tx) in block.transactions.iter().rev().enumerate() {
                tracing::debug!(" Processing tx {} in block {}", tx_idx, block.header.height);
                // Remove outputs (they no longer exist)
                for (index, _) in tx.outputs.iter().enumerate() {
                    let tx_hash = tx.hash();
                    let mut txid = [0u8; 32];
                    txid.copy_from_slice(&tx_hash);
                    let utxo_key = UTXOKey {
                        txid,
                        index: index as u32,
                    };
                    // Try to remove the output
                    match self.utxo_set.remove_outputs(std::slice::from_ref(&utxo_key)) {
                        Ok(_) => {}
                        Err(_e) => {
                            // Output doesn't exist - it was already spent
                        }
                    }
                }

                // Restore inputs that were spent by this transaction
                for input in &tx.inputs {
                    // Skip coinbase inputs
                    if input.prev_txid == [0; 32] && input.vout_index == 0xffffffff {
                        continue;
                    }

                    // Find the spent output in undo data
                    for (spent_key, spent_output) in &spent_outputs {
                        if spent_key == &input.to_utxo_key() {
                            // Restore the spent output
                            let tx_hash = spent_key.txid;
                            let indexed_outputs = vec![(spent_key.index, spent_output.clone())];
                            match self.utxo_set.add_outputs(tx_hash, indexed_outputs) {
                                Ok(_) => {}
                                Err(e) => {
                                    return Err(format!(
                                        "Failed to restore spent output {:?} to UTXO set: {:?}",
                                        spent_key, e
                                    ));
                                }
                            }
                            break;
                        }
                    }
                }
            }

            tracing::debug!(
                "Block height: {}, hash: {:x?}, restored {} spent outputs",
                block.header.height,
                &block_hash[..8],
                spent_outputs.len()
            );

            // Remove transaction indexes for this reverted block
            if let Some(ref chain_store) = self.chain_store {
                chain_store
                    .unindex_block_transactions(block)
                    .map_err(|e| format!("Failed to unindex block transactions: {}", e))?;
                tracing::debug!(
                    "Unindexed {} transactions from block height {}",
                    block.transactions.len(),
                    block.header.height
                );
            }
        }

        Ok(())
    }

    fn verify_block_difficulty_light(&self, block: &Block) -> Result<(), String> {
        // Get the key block hash for the proof-of-work algorithm
        let key = self
            .get_key_block_hash(block.header.height)
            .unwrap_or_else(|| vec![0; 32]);

        // Use the proof-of-work algorithm to validate
        P::validate_proof_of_work(block, &key)
    }

    /// Calculate the expected difficulty for a block at the given height
    /// based on its parent block
    fn get_expected_difficulty_for_block(&self, block: &Block) -> Result<u64, String> {
        // Genesis block has its own difficulty
        let is_genesis_block = block.header.previous_hash.iter().all(|&b| b == 0);
        if is_genesis_block {
            // For genesis block, accept the difficulty in the block
            // (it establishes the initial difficulty)
            return Ok(block.header.difficulty);
        }

        // Get the parent block
        let parent_block = self
            .get_block_by_hash(&block.header.previous_hash)?
            .ok_or_else(|| {
                format!(
                    "Cannot calculate expected difficulty: parent block not found at height {}. Previous hash: {:x?}. \
                    Note: This usually means blocks are being validated out of order, or cached test data is stale.",
                    block.header.height - 1,
                    &block.header.previous_hash[..8]
                )
            })?;

        // If we're not at a retarget interval, use parent's difficulty
        if !block.header.height.is_multiple_of(self.retarget_interval) {
            return Ok(parent_block.header.difficulty);
        }

        // We're at a retarget interval - need to recalculate
        let retarget = self.retarget_interval;

        // For blocks before the first retarget interval, use parent's difficulty
        if block.header.height < retarget {
            return Ok(parent_block.header.difficulty);
        }

        // Calculate the start height for this retarget period
        // We look at blocks [start_height, start_height+1, ..., parent_height]
        let start_height = block.header.height.saturating_sub(retarget);

        // Load start_block from DB
        let start_block = self.get_block_by_height(start_height)?;

        // Calculate timespan using parent block (the block before this one)
        let actual_timespan = parent_block
            .header
            .timestamp
            .saturating_sub(start_block.header.timestamp);

        let ideal_timespan = self.chain_config.ideal_timespan();
        let mut timespan = actual_timespan;

        // Clamp to prevent extreme difficulty changes
        if timespan < ideal_timespan / 4 {
            timespan = ideal_timespan / 4;
        } else if timespan > ideal_timespan * 4 {
            timespan = ideal_timespan * 4;
        }

        let old_difficulty = start_block.header.difficulty;
        let new_difficulty = (old_difficulty as u128)
            .saturating_mul(ideal_timespan as u128)
            .saturating_div(timespan as u128) as u64;

        // Ensure difficulty is never 0 (which would allow any hash to pass)
        let final_difficulty = new_difficulty.max(1);

        tracing::debug!(
            "Difficulty adjustment at height {}: start_height={}, start_diff={}, actual_timespan={}, clamped_timespan={}, ideal={}, new_diff={}",
            block.header.height,
            start_height,
            old_difficulty,
            actual_timespan,
            timespan,
            ideal_timespan,
            final_difficulty
        );

        Ok(final_difficulty)
    }

    /// Validate that the block's difficulty matches the expected difficulty
    fn validate_block_difficulty_value(&self, block: &Block) -> Result<(), String> {
        let expected_difficulty = self.get_expected_difficulty_for_block(block)?;

        if block.header.difficulty != expected_difficulty {
            let is_retarget = block.header.height.is_multiple_of(self.retarget_interval);
            return Err(format!(
                "Invalid block difficulty at height {}. Expected {}, got {}. Is retarget: {}. Retarget interval: {}. This is a critical consensus failure!",
                block.header.height,
                expected_difficulty,
                block.header.difficulty,
                is_retarget,
                self.retarget_interval
            ));
        }

        tracing::debug!(
            "Block {} difficulty validation passed: {}",
            block.header.height,
            block.header.difficulty
        );

        Ok(())
    }

    pub fn verify_block_scripts_parallel(&self, block: &Block) -> Result<(), String> {
        block
            .transactions
            .par_iter()
            .skip(1) // Skip coinbase
            .try_for_each(|tx| self.verify_transaction_scripts(tx))
    }

    fn verify_transaction_scripts(&self, tx: &Transaction) -> Result<(), String> {
        // Collect all non-coinbase inputs for batch verification
        let mut public_keys = Vec::new();
        let mut messages = Vec::new();
        let mut signatures = Vec::new();
        let mut utxo_outputs = Vec::new();
        let mut input_indices = Vec::new();

        for (idx, input) in tx.inputs.iter().enumerate() {
            // If coinbase, skip
            let is_coinbase =
                input.prev_txid.iter().all(|&b| b == 0) && input.vout_index == 0xffff_ffff;
            if is_coinbase {
                continue;
            }

            // Get the UTXO
            let utxo = self
                .utxo_set
                .get_output(&input.to_utxo_key())
                .map_err(|e| format!("Failed to retrieve UTXO: {:?}", e))?
                .ok_or_else(|| format!("UTXO not found for input {}", idx))?;

            // Check if this is a multi-signature transaction by looking at the witness size
            // QDWPKH witnesses are exactly SIGNATURE_SIZE + PUBLIC_KEY_SIZE bytes
            // Multi-signature witnesses are larger and contain the script + signatures + pubkeys
            let expected_qdwpkh_size = S::SIGNATURE_SIZE + S::PUBLIC_KEY_SIZE;
            let is_multisig = input.witness_blob.len() > expected_qdwpkh_size;

            if is_multisig {
                // Multi-signature script validation - use the transaction validation logic
                // This will handle the multi-signature script execution
                Transaction::validate_input::<S>(&utxo, tx, idx, &self.chain_config)?;
            } else {
                // Standard QDWPKH validation
                // Parse the witness
                if input.witness_blob.len() < 2 {
                    return Err(format!(
                        "Invalid witness for input {}: too few elements",
                        idx
                    ));
                }

                // Extract signature and pubkey from witness blob
                let (sig_bytes, pubkey_bytes) = input
                    .extract_witness::<S>()
                    .map_err(|e| format!("Failed to extract witness for input {}: {}", idx, e))?;

                // Parse the signature
                let signature = S::signature_from_slice(&sig_bytes)?;

                // Parse the public key
                let public_key = S::public_key_from_slice(&pubkey_bytes)?;

                // Create the message to verify (transaction preimage hash for this input)
                let message = tx.preimage_hash(idx)?;

                // Store for batch verification
                public_keys.push(public_key);
                messages.push(message);
                signatures.push(signature);
                utxo_outputs.push(utxo);
                input_indices.push(idx);
            }
        }

        // Batch verify all signatures
        if !public_keys.is_empty() {
            // Convert Vec<T> to Vec<&T> for batch verification
            let public_key_refs: Vec<&S::PublicKey> = public_keys.iter().collect();
            let message_refs: Vec<&[u8]> = messages.iter().map(|m| m.as_slice()).collect();
            let signature_refs: Vec<&S::Signature> = signatures.iter().collect();

            if !S::batch_verify(&public_key_refs, &message_refs, &signature_refs) {
                return Err("Batch signature verification failed".to_string());
            }
        }

        Ok(())
    }

    fn finalize_block(&mut self, block: &Block) -> Result<(), String> {
        // Process each transaction in the block
        let mut spent = Vec::new();

        for tx in &block.transactions {
            // Remove spent outputs and track them for potential reversion
            for input in &tx.inputs {
                // Skip coinbase inputs
                if input.prev_txid == [0; 32] && input.vout_index == 0xffffffff {
                    continue;
                }

                // Save the spent output before removing it
                if let Ok(Some(output)) = self.utxo_set.get_output(&input.to_utxo_key()) {
                    spent.push((input.to_utxo_key(), output));
                }

                self.utxo_set
                    .remove_inputs(&[input.to_utxo_key()])
                    .map_err(|e| {
                        format!(
                            "Failed to remove spent input {:?} from UTXO set: {:?}",
                            input.to_utxo_key(),
                            e
                        )
                    })?;
            }

            // Add new outputs
            let tx_hash = tx.hash();
            let mut txid = [0u8; 32];
            txid.copy_from_slice(&tx_hash);
            let indexed_outputs: Vec<(u32, Output)> = tx
                .outputs
                .iter()
                .enumerate()
                .map(|(index, output)| (index as u32, output.clone()))
                .collect();

            self.utxo_set
                .add_outputs(txid, indexed_outputs)
                .map_err(|e| {
                    format!(
                        "Failed to add outputs for transaction {:?} to UTXO set: {:?}",
                        tx_hash, e
                    )
                })?;
        }

        // Save spent outputs for this block (for potential reversion)
        let block_hash = block.header.hash();

        // Persist undo data to database
        if let Some(ref chain_store) = self.chain_store {
            use crate::core::blockchain::undo::BlockUndo;
            let undo = BlockUndo::new(block_hash.clone(), spent.clone());
            chain_store.put_block_undo(&block_hash, &undo)?;
            tracing::debug!(
                "Persisted undo data for block height {}: {} spent outputs",
                block.header.height,
                undo.spent_count()
            );
        }

        // Keep in memory for backwards compatibility
        self.spent_outputs.insert(block_hash.clone(), spent);

        // Update total supply with block reward (only for normal block additions, not during reorgs)
        if let Some(coinbase_tx) = block.transactions.first() {
            let coinbase_output_total: u64 =
                coinbase_tx.outputs.iter().map(|output| output.amount).sum();

            let block_reward = self.chain_config.block_subsidy(block.header.height);
            if coinbase_output_total < block_reward {
                return Err(
                    "Coinbase transaction outputs do not include enough reward.".to_string()
                );
            }

            // Only update total supply if this is not part of a reorg
            // During reorgs, total supply is managed separately in revert_utxo_changes and apply_utxo_changes
            self.total_supply += block_reward;
        } else {
            return Err("Block must have a coinbase transaction".to_string());
        }

        // Persist the block to LMDB
        let persist_result = self.persist_block(block);
        persist_result?;

        if let Some(store) = &self.chain_store {
            store
                .put_block_indexed(block)
                .map_err(|e| format!("Failed to store block in chain store: {}", e))?;

            // Index all transactions in this block for O(1) lookups
            store
                .index_block_transactions(block)
                .map_err(|e| format!("Failed to index block transactions: {}", e))?;
        }

        Ok(())
    }

    /// Finalize a block without updating total supply (for side branches)
    /// Store a fork block without modifying the UTXO set or total supply
    /// Fork blocks are only persisted to disk; their UTXOs will be applied during reorg if needed
    fn finalize_block_without_supply(&mut self, block: &Block) -> Result<(), String> {
        tracing::debug!(
            "Storing fork block at height {} without UTXO modifications",
            block.header.height
        );

        // Simply persist the block to LMDB without touching the UTXO set
        // The UTXO set will be modified during handle_reorg if this fork becomes the main chain
        if let Some(store) = &self.chain_store {
            store
                .put_block_indexed(block)
                .map_err(|e| format!("Failed to store fork block in chain store: {}", e))?;
        }

        tracing::debug!(
            "Fork block at height {} stored successfully",
            block.header.height
        );

        Ok(())
    }

    fn validate_total_coin_supply(&self, block: &Block, current_height: u64) -> Result<(), String> {
        let block_subsidy = self.chain_config.block_subsidy(current_height);
        let total_fees: u64 = block
            .transactions
            .iter()
            .skip(1)
            .map(|tx| tx.calculate_fee(&self.utxo_set).unwrap_or(0))
            .sum();

        let max_new_coins = block_subsidy + total_fees;
        let coinbase_output_total: u64 = block
            .transactions
            .first()
            .ok_or_else(|| "Block has no transactions".to_string())?
            .outputs
            .iter()
            .map(|output| output.amount)
            .sum();

        if coinbase_output_total > max_new_coins {
            return Err(format!(
                "Coinbase outputs exceed maximum allowable reward. Coinbase outputs: {}, Reward + Fees: {}",
                coinbase_output_total, max_new_coins
            ));
        }

        if self.total_supply + coinbase_output_total > self.chain_config.max_coin_supply {
            return Err(format!(
                "Total coin supply exceeded. Current supply: {}, Coinbase outputs: {}, Max supply: {}",
                self.total_supply, coinbase_output_total, self.chain_config.max_coin_supply
            ));
        }

        Ok(())
    }

    pub fn get_key_block_hash(&self, current_height: u64) -> Option<Vec<u8>> {
        // Example usage: if we need to read an older block from the DB
        // "current_height - 64" might be needed, etc.
        if current_height < self.chain_config.retarget_interval + 64 {
            return None;
        }

        let key_block_height = current_height - 64;
        if !key_block_height.is_multiple_of(self.chain_config.retarget_interval) {
            return None;
        }

        // read block hash by height using chain store
        if let Some(chain_store) = &self.chain_store {
            chain_store
                .get_block_by_height(key_block_height)
                .map(|block| block.header.hash())
        } else {
            None
        }
    }

    pub fn calculate_median_time_past(&self, window_size: usize) -> Option<u64> {
        // We need to gather up to `window_size` timestamps from the chain tip backward.
        // This means repeated DB lookups from tip_height down to tip_height - window_size + 1.
        if self.tip_height as usize + 1 < window_size {
            return None;
        }

        let mut timestamps = Vec::new();

        if let Some(chain_store) = &self.chain_store {
            let mut height = self.tip_height;
            for _ in 0..window_size {
                if let Some(block) = chain_store.get_block_by_height(height) {
                    timestamps.push(block.header.timestamp);
                }

                if height == 0 {
                    break;
                }
                height -= 1;
            }
        }

        if timestamps.is_empty() {
            return None;
        }

        timestamps.sort_unstable();
        Some(timestamps[timestamps.len() / 2])
    }

    pub fn get_block_by_height(&self, height: u64) -> Result<Block, String> {
        if let Some(chain_store) = &self.chain_store {
            chain_store
                .get_block_by_height(height)
                .ok_or_else(|| format!("No block found at height {}", height))
        } else {
            Err("No chain store available".to_string())
        }
    }

    pub fn get_current_difficulty(&self) -> u64 {
        self.current_difficulty
    }

    /// Get the difficulty that should be used for the NEXT block
    /// This accounts for retarget intervals
    pub fn get_next_block_difficulty(&self) -> Result<u64, String> {
        let next_height = self.tip_height + 1;

        // If not at retarget interval, use current difficulty
        if !next_height.is_multiple_of(self.retarget_interval) {
            return Ok(self.current_difficulty);
        }

        // At retarget - calculate new difficulty
        let retarget = self.retarget_interval;
        if next_height < retarget {
            return Ok(self.current_difficulty);
        }

        let start_height = next_height.saturating_sub(retarget);
        let start_block = self.get_block_by_height(start_height)?;
        let tip_block = self.get_tip_block()?;

        let actual_timespan = tip_block
            .header
            .timestamp
            .saturating_sub(start_block.header.timestamp);

        let ideal_timespan = self.chain_config.ideal_timespan();
        let mut timespan = actual_timespan;

        if timespan < ideal_timespan / 4 {
            timespan = ideal_timespan / 4;
        } else if timespan > ideal_timespan * 4 {
            timespan = ideal_timespan * 4;
        }

        let old_difficulty = start_block.header.difficulty;
        let new_difficulty = (old_difficulty as u128)
            .saturating_mul(ideal_timespan as u128)
            .saturating_div(timespan as u128) as u64;

        Ok(new_difficulty.max(1))
    }

    pub fn new_with_retarget(
        genesis_block: Block,
        utxo_set: Arc<UTXOSet>,
        db_path: &str,
        retarget_interval: u64,
    ) -> Result<Self, String> {
        let mut chain = Blockchain::new(genesis_block, utxo_set, db_path)?;
        chain.retarget_interval = retarget_interval;
        Ok(chain)
    }

    /// Store a block as an orphan (parent not found)
    fn store_orphan_block(&mut self, block: Block) -> Result<(), String> {
        let block_hash = block.header.hash();
        let parent_hash = block.header.previous_hash.clone();

        // Check if we're at the orphan limit
        if self.orphan_blocks.len() >= self.max_orphans {
            // Remove the oldest orphan (simple FIFO - could be improved with LRU)
            if let Some((oldest_hash, _)) = self.orphan_blocks.iter().next() {
                let oldest_hash = oldest_hash.clone();
                self.remove_orphan_block(&oldest_hash);
            }
        }

        // Store the orphan block with metadata
        let block_height = block.header.height;
        let meta = OrphanBlockMeta {
            block,
            received_at: SystemTime::now(),
        };
        self.orphan_blocks.insert(block_hash.clone(), meta);

        // Track this block as a child of its parent
        self.orphan_children
            .entry(parent_hash)
            .or_default()
            .push(block_hash.clone());

        tracing::debug!(
            "Stored orphan block height: {}, hash: {:x?}",
            block_height,
            block_hash
        );

        Ok(())
    }

    /// Try to connect orphan blocks when their parent arrives
    fn try_connect_orphans(&mut self, parent_hash: &[u8]) -> Result<(), String> {
        if let Some(children) = self.orphan_children.get(parent_hash).cloned() {
            tracing::debug!(
                "Found {} orphan children for parent {:x?}",
                children.len(),
                parent_hash
            );

            for child_hash in children {
                if let Some(orphan_meta) = self.orphan_blocks.remove(&child_hash) {
                    tracing::debug!(
                        "Attempting to connect orphan block height: {}, hash: {:x?}",
                        orphan_meta.block.header.height,
                        child_hash
                    );

                    // Recursively try to add this block (it might trigger more orphan connections)
                    self.add_block(orphan_meta.block)?;
                }
            }

            // Remove the parent from orphan_children since all its children have been processed
            self.orphan_children.remove(parent_hash);
        }

        Ok(())
    }

    /// Remove an orphan block and its children recursively
    fn remove_orphan_block(&mut self, block_hash: &[u8]) {
        if let Some(meta) = self.orphan_blocks.remove(block_hash) {
            let parent_hash = meta.block.header.previous_hash;

            // Remove this block from its parent's children list
            if let Some(children) = self.orphan_children.get_mut(&parent_hash) {
                children.retain(|h| h != block_hash);
                if children.is_empty() {
                    self.orphan_children.remove(&parent_hash);
                }
            }

            tracing::debug!(
                "Removed orphan block height: {}, hash: {:x?}",
                meta.block.header.height,
                block_hash
            );
        }
    }

    /// Prune orphan blocks that have exceeded the timeout (inspired by Forest)
    /// This prevents memory exhaustion from accumulating old orphan blocks
    pub fn prune_expired_orphans(&mut self) -> usize {
        let now = SystemTime::now();
        let timeout = self.orphan_timeout;

        let mut expired_hashes = Vec::new();

        // Find all expired orphans
        for (hash, meta) in &self.orphan_blocks {
            if let Ok(elapsed) = now.duration_since(meta.received_at) {
                if elapsed > timeout {
                    expired_hashes.push(hash.clone());
                    tracing::debug!(
                        "Orphan block {:x?} expired (age: {}s, timeout: {}s)",
                        &hash[..8],
                        elapsed.as_secs(),
                        timeout.as_secs()
                    );
                }
            }
        }

        let expired_count = expired_hashes.len();

        // Remove expired orphans
        for hash in expired_hashes {
            self.remove_orphan_block(&hash);
        }

        if expired_count > 0 {
            tracing::info!(
                "Pruned {} expired orphan blocks (timeout: {}s)",
                expired_count,
                timeout.as_secs()
            );
        }

        expired_count
    }

    /// Mark a block and all its descendants as bad (inspired by Forest's mark_bad_tipset)
    /// This prevents the chain from wasting resources validating children of invalid blocks
    pub fn mark_bad_block_and_descendants(
        &mut self,
        block_hash: &[u8],
        reason: String,
    ) -> Result<(), String> {
        let Some(store) = &self.chain_store else {
            return Err("No chain store available".to_string());
        };

        tracing::warn!(
            "Marking block {:x?} as bad (reason: {}) and all descendants",
            &block_hash[..8],
            reason
        );

        // Use a stack for iterative (not recursive) traversal to avoid stack overflow
        let mut stack = vec![block_hash.to_vec()];
        let mut marked_count = 0;

        while let Some(current_hash) = stack.pop() {
            // Mark this block as bad
            if let Err(e) = store.mark_block_as_bad(&current_hash, &reason) {
                tracing::error!(
                    "Failed to mark block {:x?} as bad: {}",
                    &current_hash[..8],
                    e
                );
                continue;
            }

            marked_count += 1;

            // Find all children of this block by scanning orphan_children
            if let Some(orphan_children) = self.orphan_children.get(&current_hash) {
                for child_hash in orphan_children {
                    stack.push(child_hash.clone());
                }
            }

            // Also look for children in the main chain
            // We need to find blocks whose previous_hash points to this block
            // This requires iterating through blocks at height+1, height+2, etc.
            if let Some(block) = store.get_block(&current_hash) {
                let child_height = block.header.height + 1;

                // Check a reasonable number of heights forward (e.g., 100 blocks)
                // In practice, we won't have many validated descendants of a bad block
                for height in child_height..child_height + 100 {
                    if let Some(potential_child) = store.get_block_by_height(height) {
                        if potential_child.header.previous_hash == current_hash {
                            stack.push(potential_child.header.hash());
                        }
                    } else {
                        // No more blocks at this height and beyond
                        break;
                    }
                }
            }
        }

        tracing::info!(
            "Marked {} blocks as bad starting from {:x?}",
            marked_count,
            &block_hash[..8]
        );

        // Clean up orphans that are now marked bad
        let bad_orphans: Vec<_> = self
            .orphan_blocks
            .keys()
            .filter(|hash| store.is_block_bad(hash))
            .cloned()
            .collect();

        for bad_hash in bad_orphans {
            self.remove_orphan_block(&bad_hash);
        }

        Ok(())
    }
}

impl<S: Signature + Sync + Send, P: ProofOfWork> fmt::Display for Blockchain<S, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let num_blocks = self.len();
        let current_diff = self.get_current_difficulty();
        let coin_supply = self.total_supply;

        writeln!(f, "Blockchain Summary:")?;
        writeln!(f, "  Number of Blocks: {}", num_blocks)?;
        writeln!(f, "  Total Coin Supply: {}", coin_supply)?;
        writeln!(f, "  Current Difficulty: {}", current_diff)?;

        Ok(())
    }
}
