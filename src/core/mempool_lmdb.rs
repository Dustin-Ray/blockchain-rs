use crate::core::lmdb_utils::with_adaptive_map_size;
use crate::signatures::Signature;
use bincode;
use lmdb::{
    Cursor, Database, DatabaseFlags, Environment, Error as LmdbError,
    Transaction as LmdbTransaction, WriteFlags,
};
use lru::LruCache;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::marker::PhantomData;
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::config::ChainConfig;
use crate::core::transactions::transaction::Transaction;
use crate::utxo_set_lmdb::{UTXOKey, UTXOSet};

/// Structure to store transaction data along with its fee rate for persistence
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct MempoolEntry {
    transaction: Transaction,
    fee_rate: u64,
    /// Unix timestamp (seconds) when this transaction was first seen
    #[serde(default)]
    first_seen: u64,
}

/// Dependency information for a transaction in the mempool
#[derive(Debug, Clone)]
pub struct TxDependencyInfo {
    pub parents: HashSet<Vec<u8>>,  // TXIDs this transaction depends on
    pub children: HashSet<Vec<u8>>, // TXIDs that depend on this transaction
    pub size: usize,                // Transaction size in bytes
    pub fee: u64,                   // Transaction fee
}

pub struct Mempool<P> {
    env: Arc<Environment>,               // LMDB environment for persistence
    db: Database,                        // LMDB database
    max_size: usize,                     // Maximum number of transactions
    priority_map: HashMap<Vec<u8>, u64>, // txid -> fee-per-byte
    fee_priority_queue: BTreeMap<u64, Vec<Vec<u8>>>, // fee-per-byte -> list of txids
    pub sig_val_cache: Mutex<LruCache<Vec<u8>, ()>>, // Signature verification cache

    // Dependency tracking structures
    tx_outputs: HashMap<UTXOKey, Vec<u8>>, // UTXOKey -> txid (tracks which tx creates each output)
    tx_dependencies: HashMap<Vec<u8>, TxDependencyInfo>, // txid -> dependency info

    chain_config: Arc<ChainConfig>,
    _provider: PhantomData<P>,
}

#[derive(Debug)]
pub enum MempoolError {
    TransactionTooLarge,
    MempoolFull,
    DatabaseError(String),
    SerializationError(String),
    TransactionNotFound,
    DuplicateTransaction,
}

impl<P> fmt::Display for Mempool<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Mempool")
    }
}

impl<P> Mempool<P> {
    /// Creates a new mempool instance
    pub fn new(
        path: &str,
        max_size: usize,
        chain_config: Arc<ChainConfig>,
    ) -> Result<Self, String> {
        let env = Arc::new(
            Environment::new()
                .set_max_dbs(1)
                .open(Path::new(path))
                .map_err(|e| format!("Failed to open mempool database: {}", e))?,
        );
        let db = env
            .create_db(None, DatabaseFlags::empty())
            .map_err(|e| format!("Failed to create mempool database: {}", e))?;

        let mut mempool = Self {
            env,
            db,
            max_size,
            priority_map: HashMap::new(),
            fee_priority_queue: BTreeMap::new(),
            sig_val_cache: Mutex::new(LruCache::new(
                NonZeroUsize::new(32000).expect("32000 is non-zero"),
            )), // recommended size
            tx_outputs: HashMap::new(),
            tx_dependencies: HashMap::new(),
            chain_config,
            _provider: PhantomData,
        };

        // Load existing data from disk
        mempool.load_from_disk()?;

        Ok(mempool)
    }

    /// Load mempool from a specific path
    pub fn load(
        path: &str,
        max_size: usize,
        chain_config: Arc<ChainConfig>,
    ) -> Result<Self, String> {
        Self::new(path, max_size, chain_config)
    }

    /// Load existing transactions from disk into memory structures
    fn load_from_disk(&mut self) -> Result<(), String> {
        let txn = self
            .env
            .begin_ro_txn()
            .map_err(|e| format!("Failed to begin read transaction: {}", e))?;

        let mut cursor = txn
            .open_ro_cursor(self.db)
            .map_err(|e| format!("Failed to open cursor: {}", e))?;

        for result in cursor.iter() {
            match result {
                Ok((key_bytes, value_bytes)) => {
                    if let Ok(txid) = bincode::deserialize::<Vec<u8>>(key_bytes) {
                        if let Ok(entry) = bincode::deserialize::<MempoolEntry>(value_bytes) {
                            // Restore the fee rate from the persisted entry
                            self.priority_map.insert(txid.clone(), entry.fee_rate);
                            self.fee_priority_queue
                                .entry(entry.fee_rate)
                                .or_default()
                                .push(txid);
                        }
                    }
                }
                Err(_) => {
                    // Skip database errors (empty database)
                    break;
                }
            }
        }

        Ok(())
    }

    pub fn priority_map(&self) -> &HashMap<Vec<u8>, u64> {
        &self.priority_map
    }

    /// Calculate ancestor set (all unconfirmed parents) for a transaction
    /// Returns (count, total_size, total_fees)
    pub fn get_ancestors(&self, txid: &[u8]) -> (usize, usize, u64) {
        let mut visited = HashSet::new();
        let mut ancestors = Vec::new();
        let mut queue = vec![txid.to_vec()];

        while let Some(current_txid) = queue.pop() {
            if visited.contains(&current_txid) {
                continue;
            }
            visited.insert(current_txid.clone());

            if let Some(dep_info) = self.tx_dependencies.get(&current_txid) {
                for parent_txid in &dep_info.parents {
                    if !visited.contains(parent_txid) {
                        queue.push(parent_txid.clone());
                        ancestors.push(parent_txid.clone());
                    }
                }
            }
        }

        // Calculate totals
        let mut total_size = 0usize;
        let mut total_fees = 0u64;

        for ancestor_txid in &ancestors {
            if let Some(dep_info) = self.tx_dependencies.get(ancestor_txid) {
                total_size += dep_info.size;
                total_fees += dep_info.fee;
            }
        }

        (ancestors.len(), total_size, total_fees)
    }

    /// Calculate descendant set (all unconfirmed children) for a transaction
    /// Returns (count, total_size, total_fees)
    pub fn get_descendants(&self, txid: &[u8]) -> (usize, usize, u64) {
        let mut visited = HashSet::new();
        let mut descendants = Vec::new();
        let mut queue = vec![txid.to_vec()];

        while let Some(current_txid) = queue.pop() {
            if visited.contains(&current_txid) {
                continue;
            }
            visited.insert(current_txid.clone());

            if let Some(dep_info) = self.tx_dependencies.get(&current_txid) {
                for child_txid in &dep_info.children {
                    if !visited.contains(child_txid) {
                        queue.push(child_txid.clone());
                        descendants.push(child_txid.clone());
                    }
                }
            }
        }

        // Calculate totals
        let mut total_size = 0usize;
        let mut total_fees = 0u64;

        for descendant_txid in &descendants {
            if let Some(dep_info) = self.tx_dependencies.get(descendant_txid) {
                total_size += dep_info.size;
                total_fees += dep_info.fee;
            }
        }

        (descendants.len(), total_size, total_fees)
    }

    /// Get the list of parent transaction IDs (unconfirmed dependencies)
    pub fn get_depends(&self, txid: &[u8]) -> Vec<Vec<u8>> {
        self.tx_dependencies
            .get(txid)
            .map(|info| info.parents.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Get the list of child transaction IDs (spending this tx's outputs)
    pub fn get_spentby(&self, txid: &[u8]) -> Vec<Vec<u8>> {
        self.tx_dependencies
            .get(txid)
            .map(|info| info.children.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Adds a transaction to the mempool, evicting lower-fee transactions if needed
    pub fn add_transaction<S: Signature>(
        &mut self,
        tx: Transaction,
        utxo_set: &UTXOSet,
        current_height: u64,
        fee_rate: u64,
    ) -> Result<(), MempoolError> {
        let start_time = std::time::Instant::now();
        let txid = tx.hash();
        let tx_size = tx.size();

        // Check cache first
        let is_cached = self
            .sig_val_cache
            .lock()
            .map_err(|e| MempoolError::DatabaseError(format!("Mutex poisoned: {}", e)))?
            .contains(&txid);

        if !is_cached {
            // Full transaction validation (including signatures)
            tx.is_valid::<S>(utxo_set, current_height, &self.chain_config)
                .map_err(MempoolError::SerializationError)?;

            // Cache after successful validation
            self.sig_val_cache
                .lock()
                .map_err(|e| MempoolError::DatabaseError(format!("Mutex poisoned: {}", e)))?
                .put(txid.clone(), ());
        }

        // Proceed as normal
        if self.priority_map.contains_key(&txid) {
            return Err(MempoolError::DuplicateTransaction);
        }

        // Check for double-spends and handle replacement by fee
        let tx_utxos: HashSet<crate::core::utxo_set_lmdb::UTXOKey> =
            tx.inputs.iter().map(|input| input.to_utxo_key()).collect();

        let mut conflicting_txids = Vec::new();

        // Find transactions that conflict with this one
        for (existing_txid, existing_fee_rate) in &self.priority_map {
            if let Some(existing_tx) = self.get_transaction(existing_txid) {
                let existing_utxos: HashSet<crate::core::utxo_set_lmdb::UTXOKey> = existing_tx
                    .inputs
                    .iter()
                    .map(|input| input.to_utxo_key())
                    .collect();

                // Check if there's any overlap in UTXOs
                if !tx_utxos.is_disjoint(&existing_utxos) {
                    // There's a conflict - check fee rates
                    if fee_rate > *existing_fee_rate {
                        // New transaction has higher fee, mark existing for removal
                        conflicting_txids.push(existing_txid.clone());
                    } else if fee_rate <= *existing_fee_rate {
                        // Existing transaction has higher or equal fee, reject new transaction
                        return Ok(()); // Silently ignore lower-fee double-spend
                    }
                }
            }
        }

        // Remove conflicting transactions with lower fees
        for conflicting_txid in conflicting_txids {
            self.remove_transaction(&conflicting_txid)?;
        }

        if self.priority_map.len() >= self.max_size {
            self.evict_lowest_fee_transaction()?;
        }

        // Create a MempoolEntry with transaction, fee rate, and timestamp
        let first_seen = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let entry = MempoolEntry {
            transaction: tx.clone(),
            fee_rate,
            first_seen,
        };

        let serialized_entry = bincode::serialize(&entry)
            .map_err(|e| MempoolError::SerializationError(e.to_string()))?;
        let serialized_key = bincode::serialize(&txid)
            .map_err(|e| MempoolError::SerializationError(e.to_string()))?;

        with_adaptive_map_size(&self.env, || {
            let mut txn = self.env.begin_rw_txn()?;
            txn.put(
                self.db,
                &serialized_key,
                &serialized_entry,
                WriteFlags::empty(),
            )?;
            txn.commit()?;
            Ok(())
        })
        .map_err(|e| MempoolError::DatabaseError(e.to_string()))?;

        self.priority_map.insert(txid.clone(), fee_rate);
        self.fee_priority_queue
            .entry(fee_rate)
            .or_default()
            .push(txid.clone());

        // Build dependency graph
        let mut parents = HashSet::new();

        // Check which inputs spend outputs from mempool transactions
        for input in &tx.inputs {
            let utxo_key = input.to_utxo_key();
            if let Some(parent_txid) = self.tx_outputs.get(&utxo_key) {
                parents.insert(parent_txid.clone());

                // Update parent's children list
                if let Some(parent_info) = self.tx_dependencies.get_mut(parent_txid) {
                    parent_info.children.insert(txid.clone());
                }
            }
        }

        // Track outputs created by this transaction
        let mut txid_array = [0u8; 32];
        txid_array.copy_from_slice(&txid);
        for (vout, _output) in tx.outputs.iter().enumerate() {
            let utxo_key = UTXOKey {
                txid: txid_array,
                index: vout as u32,
            };
            self.tx_outputs.insert(utxo_key, txid.clone());
        }

        // Calculate transaction fee (inputs - outputs)
        let output_sum: u64 = tx.outputs.iter().map(|o| o.amount).sum();
        let mut input_sum = 0u64;
        for input in &tx.inputs {
            // Skip coinbase inputs
            if input.prev_txid == [0; 32] && input.vout_index == 0xffffffff {
                continue;
            }
            if let Ok(Some(output)) = utxo_set.get_output(&input.to_utxo_key()) {
                input_sum += output.amount;
            }
        }
        let fee = input_sum.saturating_sub(output_sum);

        // Store dependency info
        self.tx_dependencies.insert(
            txid.clone(),
            TxDependencyInfo {
                parents,
                children: HashSet::new(),
                size: tx_size,
                fee,
            },
        );

        // Record metrics
        let duration = start_time.elapsed().as_secs_f64();
        crate::core::mempool_metrics::MEMPOOL_OPERATION_DURATION.observe(duration);
        crate::core::mempool_metrics::MEMPOOL_TRANSACTIONS_ADDED.inc();
        crate::core::mempool_metrics::MEMPOOL_TRANSACTION_SIZE_BYTES.observe(tx_size as f64);
        crate::core::mempool_metrics::MEMPOOL_FEE_RATE_SAT_PER_BYTE.observe(fee_rate as f64);

        Ok(())
    }

    pub fn add_transactions_batch<S: Signature>(
        &mut self,
        transactions: Vec<(Transaction, u64)>, // transaction + fee_rate
        utxo_set: &UTXOSet,
        current_height: u64,
    ) -> Result<(), MempoolError> {
        let start_time = std::time::Instant::now();
        // Extract just the transactions for parallel validation
        let txs: Vec<Transaction> = transactions.iter().map(|(tx, _)| tx.clone()).collect();

        // Perform parallel validation
        Transaction::parallel_validate::<S>(&txs, utxo_set, current_height, &self.chain_config)
            .map_err(MempoolError::SerializationError)?;

        // Pre-serialize all MempoolEntries to avoid doing it inside the closure
        let first_seen = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let mut serialized_data = Vec::new();
        for (tx, fee_rate) in &transactions {
            let txid = tx.hash();
            let entry = MempoolEntry {
                transaction: tx.clone(),
                fee_rate: *fee_rate,
                first_seen,
            };
            let serialized_entry = bincode::serialize(&entry)
                .map_err(|e| MempoolError::SerializationError(e.to_string()))?;
            let serialized_key = bincode::serialize(&txid)
                .map_err(|e| MempoolError::SerializationError(e.to_string()))?;
            serialized_data.push((txid, serialized_key, serialized_entry, *fee_rate));
        }

        // Cache all validated transactions before the database operation
        for (txid, _, _, _) in &serialized_data {
            self.sig_val_cache
                .lock()
                .map_err(|e| MempoolError::DatabaseError(format!("Mutex poisoned: {}", e)))?
                .put(txid.clone(), ());
        }

        with_adaptive_map_size(&self.env, || {
            let mut txn = self.env.begin_rw_txn()?;
            for (txid, serialized_key, serialized_entry, fee_rate) in &serialized_data {
                if self.priority_map.contains_key(txid) {
                    continue;
                }
                txn.put(
                    self.db,
                    serialized_key,
                    serialized_entry,
                    WriteFlags::empty(),
                )?;
                self.priority_map.insert(txid.clone(), *fee_rate);
                self.fee_priority_queue
                    .entry(*fee_rate)
                    .or_default()
                    .push(txid.clone());
            }
            txn.commit()?;
            Ok(())
        })
        .map_err(|e| MempoolError::DatabaseError(e.to_string()))?;

        // Now handle any necessary evictions after the transaction is committed
        while self.priority_map.len() > self.max_size {
            self.evict_lowest_fee_transaction()?;
        }

        // Record metrics
        let duration = start_time.elapsed().as_secs_f64();
        crate::core::mempool_metrics::MEMPOOL_OPERATION_DURATION.observe(duration);
        crate::core::mempool_metrics::MEMPOOL_BATCH_OPERATIONS.inc();
        crate::core::mempool_metrics::MEMPOOL_BATCH_SIZE.observe(transactions.len() as f64);

        Ok(())
    }

    /// Retrieves a transaction by its txid
    pub fn get_transaction(&self, txid: &[u8]) -> Option<Transaction> {
        let txn = self.env.begin_ro_txn().ok()?;
        let serialized_key = bincode::serialize(txid).ok()?;
        match txn.get(self.db, &serialized_key) {
            Ok(bytes) => {
                // Deserialize the MempoolEntry and extract the transaction
                bincode::deserialize::<MempoolEntry>(bytes)
                    .ok()
                    .map(|entry| entry.transaction)
            }
            Err(LmdbError::NotFound) => None,
            Err(_) => None,
        }
    }

    /// Retrieves a transaction with its first_seen timestamp by txid
    pub fn get_transaction_with_time(&self, txid: &[u8]) -> Option<(Transaction, u64)> {
        let txn = self.env.begin_ro_txn().ok()?;
        let serialized_key = bincode::serialize(txid).ok()?;
        match txn.get(self.db, &serialized_key) {
            Ok(bytes) => {
                // Deserialize the MempoolEntry and extract transaction + timestamp
                bincode::deserialize::<MempoolEntry>(bytes)
                    .ok()
                    .map(|entry| (entry.transaction, entry.first_seen))
            }
            Err(LmdbError::NotFound) => None,
            Err(_) => None,
        }
    }

    /// Gets the first_seen timestamp for a transaction
    pub fn get_first_seen(&self, txid: &[u8]) -> Option<u64> {
        let txn = self.env.begin_ro_txn().ok()?;
        let serialized_key = bincode::serialize(txid).ok()?;
        match txn.get(self.db, &serialized_key) {
            Ok(bytes) => bincode::deserialize::<MempoolEntry>(bytes)
                .ok()
                .map(|entry| entry.first_seen),
            Err(LmdbError::NotFound) => None,
            Err(_) => None,
        }
    }

    /// Removes a transaction by its txid
    pub fn remove_transaction(&mut self, txid: &[u8]) -> Result<(), MempoolError> {
        let start_time = std::time::Instant::now();

        // Get transaction and dependency info before removing
        let tx = self.get_transaction(txid);
        let dep_info = self.tx_dependencies.get(txid).cloned();

        let mut txn = self
            .env
            .begin_rw_txn()
            .map_err(|e| MempoolError::DatabaseError(e.to_string()))?;

        let serialized_key = bincode::serialize(txid)
            .map_err(|e| MempoolError::SerializationError(e.to_string()))?;

        txn.del(self.db, &serialized_key, None)
            .map_err(|e| MempoolError::DatabaseError(e.to_string()))?;

        txn.commit()
            .map_err(|e| MempoolError::DatabaseError(e.to_string()))?;

        self.priority_map.remove(txid);

        // Clean up dependency graph
        if let Some(tx) = tx {
            // Remove outputs created by this transaction
            let mut txid_array = [0u8; 32];
            txid_array.copy_from_slice(txid);
            for (vout, _output) in tx.outputs.iter().enumerate() {
                let utxo_key = UTXOKey {
                    txid: txid_array,
                    index: vout as u32,
                };
                self.tx_outputs.remove(&utxo_key);
            }
        }

        if let Some(dep_info) = dep_info {
            // Remove this tx from parents' children lists
            for parent_txid in &dep_info.parents {
                if let Some(parent_info) = self.tx_dependencies.get_mut(parent_txid) {
                    parent_info.children.remove(txid);
                }
            }

            // Remove this tx from children's parents lists
            for child_txid in &dep_info.children {
                if let Some(child_info) = self.tx_dependencies.get_mut(child_txid) {
                    child_info.parents.remove(txid);
                }
            }
        }

        // Remove dependency info
        self.tx_dependencies.remove(txid);

        // Record metrics
        let duration = start_time.elapsed().as_secs_f64();
        crate::core::mempool_metrics::MEMPOOL_OPERATION_DURATION.observe(duration);
        crate::core::mempool_metrics::MEMPOOL_TRANSACTIONS_REMOVED.inc();

        Ok(())
    }

    /// Gets transactions sorted by fee rate (highest to lowest)
    pub fn get_highest_priority_transactions(&self, limit: usize) -> Vec<Transaction> {
        let mut transactions: Vec<_> = self.priority_map.iter().collect::<Vec<_>>();

        // Sort by fee rate (highest to lowest)
        transactions.sort_by_key(|&(_, fee_rate)| std::cmp::Reverse(*fee_rate));

        // Retrieve the corresponding transactions from the database
        transactions
            .into_iter()
            .take(limit)
            .filter_map(|(txid, _)| self.get_transaction(txid))
            .collect()
    }

    pub fn get_block_transactions(&self) -> Vec<Transaction> {
        use crate::core::utxo_set_lmdb::UTXOKey;

        // First, get *all* transactions in priority order (highest fee first)
        let all_txs = self.get_highest_priority_transactions(usize::MAX);

        let mut selected_transactions = Vec::new();
        let mut current_block_size: usize = 0;
        let mut used_utxos: HashSet<UTXOKey> = HashSet::new();

        for tx in all_txs {
            let tx_size = tx.size();

            // Check for double-spends
            let mut has_conflict = false;
            for input in &tx.inputs {
                let utxo_key = input.to_utxo_key();
                if used_utxos.contains(&utxo_key) {
                    has_conflict = true;
                    break;
                }
            }

            // Skip transactions that would double-spend
            if has_conflict {
                continue;
            }

            // Check block size limit
            match current_block_size.checked_add(tx_size) {
                Some(new_size) if new_size <= self.chain_config.max_block_size => {
                    current_block_size = new_size;

                    // Mark all UTXOs as used
                    for input in &tx.inputs {
                        used_utxos.insert(input.to_utxo_key());
                    }

                    selected_transactions.push(tx);
                }
                _ => break, // Either overflow occurred or block would be too large
            }
        }

        selected_transactions
    }

    /// Returns the current number of transactions in the mempool
    pub fn size(&self) -> usize {
        self.priority_map.len()
    }

    /// Removes multiple transactions from the mempool
    pub fn remove_transactions(&mut self, txids: &[Vec<u8>]) {
        for txid in txids {
            let _ = self.remove_transaction(txid);
        }
    }

    /// Clears all transactions from the mempool
    pub fn clear(&mut self) -> Result<(), MempoolError> {
        let mut txn = self
            .env
            .begin_rw_txn()
            .map_err(|e| MempoolError::DatabaseError(e.to_string()))?;

        let mut cursor = txn
            .open_rw_cursor(self.db)
            .map_err(|e| MempoolError::DatabaseError(e.to_string()))?;

        for (_, _) in cursor.iter().flatten() {
            cursor
                .del(WriteFlags::empty())
                .map_err(|e| MempoolError::DatabaseError(e.to_string()))?;
        }

        drop(cursor);
        txn.commit()
            .map_err(|e| MempoolError::DatabaseError(e.to_string()))?;

        self.priority_map.clear();
        self.fee_priority_queue.clear();
        Ok(())
    }

    /// Evicts the lowest-fee transaction(s) to make room for new transactions
    pub fn evict_lowest_fee_transaction(&mut self) -> Result<(), MempoolError> {
        let start_time = std::time::Instant::now();
        if let Some((&lowest_fee, txids)) = self.fee_priority_queue.iter_mut().next() {
            if let Some(txid) = txids.pop() {
                // Remove from database and priority structures
                let mut txn = self
                    .env
                    .begin_rw_txn()
                    .map_err(|e| MempoolError::DatabaseError(e.to_string()))?;

                let serialized_key = bincode::serialize(&txid)
                    .map_err(|e| MempoolError::SerializationError(e.to_string()))?;

                txn.del(self.db, &serialized_key, None)
                    .map_err(|e| MempoolError::DatabaseError(e.to_string()))?;

                txn.commit()
                    .map_err(|e| MempoolError::DatabaseError(e.to_string()))?;

                self.priority_map.remove(&txid);

                // Clean up the fee priority queue if no more txids are left for this fee
                if txids.is_empty() {
                    self.fee_priority_queue.remove(&lowest_fee);
                }

                // Record metrics
                let duration = start_time.elapsed().as_secs_f64();
                crate::core::mempool_metrics::MEMPOOL_OPERATION_DURATION.observe(duration);
                crate::core::mempool_metrics::MEMPOOL_TRANSACTIONS_EVICTED.inc();
            }
        }
        Ok(())
    }

    /// Returns all transactions in the mempool
    pub fn get_all_transactions(&self) -> Vec<Transaction> {
        let txn_result = self.env.begin_ro_txn();
        if txn_result.is_err() {
            return Vec::new();
        }
        let txn = txn_result.unwrap();
        let cursor_result = txn.open_ro_cursor(self.db);
        if cursor_result.is_err() {
            return Vec::new();
        }
        let mut cursor = cursor_result.unwrap();

        let mut transactions = Vec::new();
        for (_, value) in cursor.iter().flatten() {
            if let Ok(tx) = bincode::deserialize::<Transaction>(value) {
                transactions.push(tx);
            }
        }
        transactions
    }

    /// Returns all transaction IDs in the mempool
    pub fn get_all_transaction_ids(&self) -> Vec<Vec<u8>> {
        self.priority_map.keys().cloned().collect()
    }

    /// Returns the total size of all transactions in the mempool
    pub fn get_total_size(&self) -> usize {
        self.get_all_transactions().iter().map(|tx| tx.size()).sum()
    }

    /// Returns the lowest fee rate in the mempool
    pub fn get_lowest_fee_rate(&self) -> Option<u64> {
        self.fee_priority_queue.keys().next().copied()
    }

    /// Returns the highest fee rate in the mempool
    pub fn get_highest_fee_rate(&self) -> Option<u64> {
        self.fee_priority_queue.keys().next_back().copied()
    }

    /// Checks if a transaction exists in the mempool
    pub fn has_transaction(&self, txid: &[u8]) -> bool {
        self.priority_map.contains_key(txid)
    }

    /// Returns the fee rate for a specific transaction
    pub fn get_fee_rate(&self, txid: &[u8]) -> Option<u64> {
        self.priority_map.get(txid).copied()
    }

    /// Returns mempool statistics: (size, total_size, highest_fee_rate)
    pub fn get_stats(&self) -> (usize, usize, u64) {
        let size = self.size();
        let total_size = self.get_total_size();
        let highest_fee_rate = self.get_highest_fee_rate().unwrap_or(0);
        (size, total_size, highest_fee_rate)
    }

    /// Returns the maximum size of the mempool
    pub fn max_size(&self) -> usize {
        self.max_size
    }

    /// Updates mempool metrics
    pub fn update_metrics(&self) {
        let size = self.size();
        let max_size = self.max_size();
        let total_size_bytes = self.get_total_size();

        // Update basic metrics
        crate::core::mempool_metrics::MEMPOOL_SIZE.set(size as i64);
        crate::core::mempool_metrics::MEMPOOL_MAX_SIZE.set(max_size as i64);
        crate::core::mempool_metrics::MEMPOOL_TOTAL_SIZE_BYTES.set(total_size_bytes as i64);

        // Update usage percentage
        if max_size > 0 {
            let usage_percent = (size as f64 / max_size as f64) * 100.0;
            crate::core::mempool_metrics::MEMPOOL_USAGE_PERCENT.set(usage_percent as i64);
        }

        // Update fee metrics
        if let Some(lowest_fee) = self.get_lowest_fee_rate() {
            crate::core::mempool_metrics::MEMPOOL_LOWEST_FEE_RATE.set(lowest_fee as i64);
        }

        if let Some(highest_fee) = self.get_highest_fee_rate() {
            crate::core::mempool_metrics::MEMPOOL_HIGHEST_FEE_RATE.set(highest_fee as i64);
        }

        // Update cache metrics
        let cache_size = match self.sig_val_cache.lock() {
            Ok(cache) => cache.len(),
            Err(_) => {
                tracing::warn!("Failed to lock signature validation cache");
                0
            }
        };
        crate::core::mempool_metrics::MEMPOOL_CACHE_SIZE.set(cache_size as i64);
    }

    /// Handle a blockchain reorganization by updating the mempool
    ///
    /// This method:
    /// 1. Removes transactions that are now confirmed in the new chain
    /// 2. Re-adds transactions from reverted blocks (if still valid)
    /// 3. Removes transactions that are now invalid due to UTXO changes
    ///
    /// # Arguments
    /// * `reverted_txs` - Transactions from blocks that were reverted (old chain)
    /// * `confirmed_txs` - Transactions from blocks in the new chain (to remove from mempool)
    /// * `utxo_set` - The updated UTXO set after the reorg
    /// * `current_height` - The new chain height after reorg
    ///
    /// Returns the number of transactions successfully re-added and the number removed
    pub fn handle_reorg<S: Signature>(
        &mut self,
        reverted_txs: Vec<Transaction>,
        confirmed_txs: Vec<Transaction>,
        utxo_set: &UTXOSet,
        current_height: u64,
    ) -> Result<(usize, usize), String> {
        tracing::info!(
            "Mempool: Handling reorg - {} reverted txs, {} confirmed txs",
            reverted_txs.len(),
            confirmed_txs.len()
        );

        // Step 1: Remove transactions that are now confirmed in the new chain
        let confirmed_txids: Vec<Vec<u8>> = confirmed_txs.iter().map(|tx| tx.hash()).collect();
        self.remove_transactions(&confirmed_txids);
        let removed_count = confirmed_txids.len();

        tracing::debug!(
            "Mempool: Removed {} confirmed transactions from mempool",
            removed_count
        );

        // Step 2: Re-validate all existing mempool transactions against the new UTXO set
        // Some transactions may now be invalid if they were spending UTXOs that no longer exist
        let all_txs = self.get_all_transactions();
        let mut invalid_txids = Vec::new();

        for tx in &all_txs {
            // Check if transaction inputs are still valid
            let mut is_valid = true;
            for input in &tx.inputs {
                // Skip coinbase inputs
                if input.prev_txid == [0; 32] && input.vout_index == 0xffffffff {
                    continue;
                }

                // Check if the UTXO still exists
                if utxo_set.get_output(&input.to_utxo_key()).is_err() {
                    is_valid = false;
                    tracing::debug!(
                        "Mempool: Transaction {:x?} is now invalid (UTXO not found)",
                        &tx.hash()[..8]
                    );
                    break;
                }
            }

            if !is_valid {
                invalid_txids.push(tx.hash());
            }
        }

        // Remove invalid transactions
        if !invalid_txids.is_empty() {
            tracing::info!(
                "Mempool: Removing {} transactions that are now invalid after reorg",
                invalid_txids.len()
            );
            self.remove_transactions(&invalid_txids);
        }

        // Step 3: Try to re-add transactions from reverted blocks
        // These are transactions that were confirmed in the old chain but not in the new chain
        let mut readded_count = 0;
        let reverted_txids: HashSet<Vec<u8>> = reverted_txs.iter().map(|tx| tx.hash()).collect();
        let confirmed_txids_set: HashSet<Vec<u8>> =
            confirmed_txs.iter().map(|tx| tx.hash()).collect();

        for tx in reverted_txs {
            let txid = tx.hash();

            // Skip if this transaction is also in the new chain (shouldn't happen, but safety check)
            if confirmed_txids_set.contains(&txid) {
                tracing::debug!(
                    "Mempool: Transaction {:x?} is in both chains, skipping re-add",
                    &txid[..8]
                );
                continue;
            }

            // Skip coinbase transactions (can't be re-added to mempool)
            if tx.inputs.is_empty()
                || (tx.inputs[0].prev_txid == [0; 32] && tx.inputs[0].vout_index == 0xffffffff)
            {
                tracing::debug!("Mempool: Skipping coinbase transaction {:x?}", &txid[..8]);
                continue;
            }

            // Calculate fee rate (use a default minimum if calculation fails)
            let fee_rate = tx.calculate_fee(utxo_set).unwrap_or(1);

            // Try to add the transaction back to the mempool
            match self.add_transaction::<S>(tx.clone(), utxo_set, current_height, fee_rate) {
                Ok(_) => {
                    readded_count += 1;
                    tracing::debug!(
                        "Mempool: Successfully re-added transaction {:x?} from reverted block",
                        &txid[..8]
                    );
                }
                Err(e) => {
                    // Transaction is no longer valid (could be spending non-existent UTXOs,
                    // or conflicting with a transaction in the new chain)
                    tracing::debug!(
                        "Mempool: Could not re-add transaction {:x?}: {:?}",
                        &txid[..8],
                        e
                    );
                }
            }
        }

        tracing::info!(
            "Mempool: Reorg complete - re-added {}/{} transactions, removed {} confirmed + {} invalid",
            readded_count,
            reverted_txids.len(),
            removed_count,
            invalid_txids.len()
        );

        // Update metrics after reorg
        self.update_metrics();

        Ok((readded_count, removed_count + invalid_txids.len()))
    }
}
