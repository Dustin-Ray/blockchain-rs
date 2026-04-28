use crate::core::blockchain::block::Block;
use crate::core::blockchain::undo::BlockUndo;
use crate::core::lmdb_utils::with_adaptive_map_size;
use bincode;
use itertools::Itertools;
use lmdb::{Database, DatabaseFlags, Environment, Error as LmdbError, Transaction, WriteFlags};
use serde::Serialize;
use std::sync::Arc;

use thiserror::Error;

/// Chain error
#[derive(Debug, Error)]
pub enum Error {
    /// Key was not found
    #[error("Invalid block: {0}")]
    UndefinedKey(String),
    /// Key not found in database
    #[error("{0} not found")]
    NotFound(String),
    /// Error originating constructing blockchain structures
    #[error("Invalid blockchain: {0}")]
    Blockchain(String),
    /// Error originating from encoding arbitrary data
    #[error("{0}")]
    Encoding(String),
    /// Amt error
    #[error("State error: {0}")]
    State(String),
    /// Other chain error
    #[error("{0}")]
    Other(String),
}

impl From<String> for Error {
    fn from(s: String) -> Self {
        Error::Other(s)
    }
}

/// `Enum` for `pubsub` channel that defines message type variant and data
/// contained in message type.
#[derive(Clone, Debug)]
pub enum HeadChange {
    Apply(Arc<Block>),
}

/// Transaction location information stored in the transaction index
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct TxLocation {
    pub block_hash: [u8; 32],
    pub block_height: u64,
    pub tx_index: u32,
}

/// A single coherent store for blocks and their associated indexes.
#[derive(Debug)]
pub struct ChainStore {
    pub env: Arc<Environment>,
    block_db: Database,
    height_db: Database,
    validated_blocks_db: Database,
    bad_blocks_db: Database,
    undo_db: Database,
    tx_index_db: Database, // Maps txid -> TxLocation
}

impl ChainStore {
    /// Borrow the LMDB environment that backs this store.
    pub fn env(&self) -> &Arc<Environment> {
        &self.env
    }

    pub fn blockstore(&self) -> &impl BlockStore {
        self
    }

    /// Stores the best block hash pointer.
    pub fn set_best_block(&self, hash: &[u8]) -> Result<(), String> {
        with_adaptive_map_size(&self.env, || {
            let mut txn = self.env.begin_rw_txn()?;
            let hash_vec = hash.to_vec();
            txn.put(self.block_db, b"best-block", &hash_vec, WriteFlags::empty())?;
            txn.commit()?;
            Ok(())
        })
        .map_err(|e| format!("Failed to set best-block hash: {}", e))
    }

    /// Retrieves the best block from the store.
    pub fn get_best_block(&self) -> Option<Block> {
        self.get_best_block_hash()
            .and_then(|hash| self.get_block(&hash))
    }

    /// Retrieves the best block hash pointer.
    pub fn get_best_block_hash(&self) -> Option<Vec<u8>> {
        let txn = self.env.begin_ro_txn().ok()?;
        match txn.get(self.block_db, b"best-block") {
            Ok(value) => Some(value.to_vec()),
            Err(LmdbError::NotFound) => None,
            Err(_) => None,
        }
    }

    /// Creates a ChainStore from an existing Arc<Environment>.
    pub fn new(env: Arc<Environment>) -> Result<Self, String> {
        let block_db = env
            .create_db(Some("blocks"), DatabaseFlags::empty())
            .map_err(|e| format!("Failed to create blocks database: {}", e))?;
        let height_db = env
            .create_db(Some("height_to_hash"), DatabaseFlags::empty())
            .map_err(|e| format!("Failed to create height_to_hash database: {}", e))?;
        let validated_blocks_db = env
            .create_db(Some("validated_blocks"), DatabaseFlags::empty())
            .map_err(|e| format!("Failed to create validated_blocks database: {}", e))?;
        let bad_blocks_db = env
            .create_db(Some("bad_blocks"), DatabaseFlags::empty())
            .map_err(|e| format!("Failed to create bad_blocks database: {}", e))?;
        let undo_db = env
            .create_db(Some("undo"), DatabaseFlags::empty())
            .map_err(|e| format!("Failed to create undo database: {}", e))?;
        let tx_index_db = env
            .create_db(Some("tx_index"), DatabaseFlags::empty())
            .map_err(|e| format!("Failed to create tx_index database: {}", e))?;

        Ok(Self {
            env,
            block_db,
            height_db,
            validated_blocks_db,
            bad_blocks_db,
            undo_db,
            tx_index_db,
        })
    }

    /// Opens a ChainStore backed by a single LMDB environment with separate internal databases.
    /// This method opens its own database instance - use ChainStore::new() for shared databases.
    pub fn open(path: &str) -> Result<Self, String> {
        let env = Arc::new(
            Environment::new()
                .set_max_dbs(6) // blocks, height_to_hash, validated_blocks, bad_blocks, undo, tx_index
                .open(std::path::Path::new(path))
                .map_err(|e| format!("Failed to open LMDB: {}", e))?,
        );
        Self::new(env)
    }

    /// Stores a block and indexes it by height.
    pub fn put_block_indexed(&self, block: &Block) -> Result<Vec<u8>, String> {
        let hash_bytes = block.header.hash();
        let serialized_block =
            bincode::serialize(block).map_err(|e| format!("Failed to serialize block: {}", e))?;
        let height_bytes = bincode::serialize(&block.header.height)
            .map_err(|e| format!("Failed to serialize height: {}", e))?;

        with_adaptive_map_size(&self.env, || {
            let mut txn = self.env.begin_rw_txn()?;
            txn.put(
                self.block_db,
                &hash_bytes,
                &serialized_block,
                WriteFlags::empty(),
            )?;
            txn.put(
                self.height_db,
                &height_bytes,
                &hash_bytes,
                WriteFlags::empty(),
            )?;
            txn.commit()?;
            Ok(hash_bytes.clone())
        })
        .map_err(|e| format!("Failed to insert block: {}", e))
    }

    /// Retrieve a block directly by its hash.
    pub fn get_block(&self, hash: &[u8]) -> Option<Block> {
        let txn = self.env.begin_ro_txn().ok()?;
        let hash_vec = hash.to_vec();
        match txn.get(self.block_db, &hash_vec) {
            Ok(bytes) => bincode::deserialize::<Block>(bytes).ok(),
            Err(_) => None,
        }
    }

    /// Checks if a block has already been validated.
    pub fn is_block_validated(&self, hash: &[u8]) -> bool {
        let txn = match self.env.begin_ro_txn() {
            Ok(txn) => txn,
            Err(_) => return false,
        };
        match txn.get(self.validated_blocks_db, &hash) {
            Ok(_) => true,
            Err(LmdbError::NotFound) => false,
            Err(_) => false,
        }
    }

    /// Marks a block as validated.
    pub fn mark_block_as_validated(&self, hash: &[u8]) -> Result<(), String> {
        with_adaptive_map_size(&self.env, || {
            let mut txn = self.env.begin_rw_txn()?;
            txn.put(
                self.validated_blocks_db,
                &hash,
                b"validated",
                WriteFlags::empty(),
            )?;
            txn.commit()?;
            Ok(())
        })
        .map_err(|e| format!("Failed to mark block as validated: {}", e))
    }

    /// Checks if a block has been marked as bad (inspired by Forest's bad_block_cache)
    pub fn is_block_bad(&self, hash: &[u8]) -> bool {
        let txn = match self.env.begin_ro_txn() {
            Ok(txn) => txn,
            Err(_) => return false,
        };
        match txn.get(self.bad_blocks_db, &hash) {
            Ok(_) => true,
            Err(LmdbError::NotFound) => false,
            Err(_) => false,
        }
    }

    /// Marks a block as bad with a reason (inspired by Forest's bad_block_cache)
    pub fn mark_block_as_bad(&self, hash: &[u8], reason: &str) -> Result<(), String> {
        with_adaptive_map_size(&self.env, || {
            let mut txn = self.env.begin_rw_txn()?;
            let reason_bytes = reason.as_bytes();
            txn.put(
                self.bad_blocks_db,
                &hash,
                &reason_bytes,
                WriteFlags::empty(),
            )?;
            txn.commit()?;
            Ok(())
        })
        .map_err(|e| format!("Failed to mark block as bad: {}", e))
    }

    /// Gets the reason why a block was marked as bad
    pub fn get_bad_block_reason(&self, hash: &[u8]) -> Option<String> {
        let txn = self.env.begin_ro_txn().ok()?;
        match txn.get(self.bad_blocks_db, &hash) {
            Ok(bytes) => String::from_utf8(bytes.to_vec()).ok(),
            Err(_) => None,
        }
    }

    /// Retrieve a block by its height using the height index.
    pub fn get_block_by_height(&self, height: u64) -> Option<Block> {
        let height_bytes = bincode::serialize(&height).ok()?;
        let txn = self.env.begin_ro_txn().ok()?;
        let hash_bytes = match txn.get(self.height_db, &height_bytes) {
            Ok(value) => value,
            Err(LmdbError::NotFound) => return None,
            Err(_) => return None,
        };

        // Use the same transaction to get the block data
        match txn.get(self.block_db, &hash_bytes) {
            Ok(bytes) => bincode::deserialize::<Block>(bytes).ok(),
            Err(_) => None,
        }
    }

    /// Retrieves the genesis block (block at height 0).
    pub fn genesis_block(&self) -> Option<Block> {
        self.get_block_by_height(0)
    }

    /// Stores the best block hash pointer.
    pub fn set_best_block_hash(&self, hash: &[u8]) -> Result<(), String> {
        self.set_best_block(hash)
    }

    /// Get recent blocks starting from the best block and going backwards.
    pub fn get_recent_blocks(&self, count: usize) -> Vec<Block> {
        let mut blocks = Vec::new();
        let mut current_block = self.get_best_block();

        while let Some(block) = current_block {
            blocks.push(block.clone());
            if blocks.len() >= count || block.header.height == 0 {
                break;
            }
            current_block = self.get_block(&block.header.previous_hash);
        }

        blocks
    }

    /// Store undo data for a block
    pub fn put_block_undo(&self, block_hash: &[u8], undo: &BlockUndo) -> Result<(), String> {
        let serialized_undo = bincode::serialize(undo)
            .map_err(|e| format!("Failed to serialize undo data: {}", e))?;

        with_adaptive_map_size(&self.env, || {
            let mut txn = self.env.begin_rw_txn()?;
            txn.put(
                self.undo_db,
                &block_hash,
                &serialized_undo,
                WriteFlags::empty(),
            )?;
            txn.commit()?;
            Ok(())
        })
        .map_err(|e| format!("Failed to store undo data: {}", e))
    }

    /// Retrieve undo data for a block
    pub fn get_block_undo(&self, block_hash: &[u8]) -> Option<BlockUndo> {
        let txn = self.env.begin_ro_txn().ok()?;
        match txn.get(self.undo_db, &block_hash) {
            Ok(bytes) => bincode::deserialize::<BlockUndo>(bytes).ok(),
            Err(_) => None,
        }
    }

    /// Delete undo data for a block (used during pruning)
    pub fn delete_block_undo(&self, block_hash: &[u8]) -> Result<(), String> {
        with_adaptive_map_size(&self.env, || {
            let mut txn = self.env.begin_rw_txn()?;
            match txn.del(self.undo_db, &block_hash, None) {
                Ok(_) => {}
                Err(LmdbError::NotFound) => {} // Not an error if already deleted
                Err(e) => return Err(e),
            }
            txn.commit()?;
            Ok(())
        })
        .map_err(|e| format!("Failed to delete undo data: {}", e))
    }

    /// Index all transactions in a block
    /// This should be called when a block is confirmed/added to the main chain
    pub fn index_block_transactions(&self, block: &Block) -> Result<(), String> {
        let block_hash_vec = block.header.hash();
        let mut block_hash = [0u8; 32];
        block_hash.copy_from_slice(&block_hash_vec);

        // Serialize all locations first to avoid error type conversion issues inside closure
        let mut serialized_txs = Vec::new();
        for (tx_index, tx) in block.transactions.iter().enumerate() {
            let tx_hash = tx.hash();
            let location = TxLocation {
                block_hash,
                block_height: block.header.height,
                tx_index: tx_index as u32,
            };
            let location_bytes = bincode::serialize(&location)
                .map_err(|e| format!("Failed to serialize tx location: {}", e))?;
            serialized_txs.push((tx_hash, location_bytes));
        }

        with_adaptive_map_size(&self.env, || {
            let mut txn = self.env.begin_rw_txn()?;

            for (tx_hash, location_bytes) in &serialized_txs {
                txn.put(
                    self.tx_index_db,
                    tx_hash,
                    location_bytes,
                    WriteFlags::empty(),
                )?;
            }

            txn.commit()?;
            Ok(())
        })
        .map_err(|e| format!("Failed to index block transactions: {}", e))
    }

    /// Remove all transaction indexes for a block
    /// This should be called during chain reorganizations when a block is removed from the main chain
    pub fn unindex_block_transactions(&self, block: &Block) -> Result<(), String> {
        with_adaptive_map_size(&self.env, || {
            let mut txn = self.env.begin_rw_txn()?;

            for tx in &block.transactions {
                let tx_hash = tx.hash();
                match txn.del(self.tx_index_db, &tx_hash, None) {
                    Ok(_) => {}
                    Err(LmdbError::NotFound) => {} // Not an error if already deleted
                    Err(e) => return Err(e),
                }
            }

            txn.commit()?;
            Ok(())
        })
        .map_err(|e| format!("Failed to unindex block transactions: {}", e))
    }

    /// Look up a transaction by its hash
    /// Returns the transaction location (block hash, height, and index) if found
    pub fn get_transaction_location(&self, tx_hash: &[u8]) -> Option<TxLocation> {
        let txn = self.env.begin_ro_txn().ok()?;
        match txn.get(self.tx_index_db, &tx_hash) {
            Ok(bytes) => bincode::deserialize::<TxLocation>(bytes).ok(),
            Err(_) => None,
        }
    }

    /// Get a transaction by its hash using the transaction index
    /// This is O(1) lookup thanks to the index, compared to O(n) block scanning
    pub fn get_transaction_by_hash(&self, tx_hash: &[u8]) -> Option<(Block, u32)> {
        let location = self.get_transaction_location(tx_hash)?;
        let block = self.get_block(&location.block_hash)?;
        Some((block, location.tx_index))
    }
}

/// Minimal interface for storing and fetching blocks by raw hash.
pub trait BlockStore {
    fn put_block(&self, block: &Block) -> Result<Vec<u8>, String>;
    fn get_block(&self, hash: &[u8]) -> Option<Block>;
}

/// Implements BlockStore directly for ChainStore
impl BlockStore for ChainStore {
    fn put_block(&self, block: &Block) -> Result<Vec<u8>, String> {
        let hash_bytes = block.header.hash();
        let serialized_block =
            bincode::serialize(block).map_err(|e| format!("Serialization error: {}", e))?;

        let mut txn = self
            .env
            .begin_rw_txn()
            .map_err(|e| format!("Failed to begin transaction: {}", e))?;

        txn.put(
            self.block_db,
            &hash_bytes,
            &serialized_block,
            WriteFlags::empty(),
        )
        .map_err(|e| format!("Failed to insert block: {}", e))?;

        txn.commit().map_err(|e| format!("Commit error: {}", e))?;
        Ok(hash_bytes)
    }

    fn get_block(&self, hash: &[u8]) -> Option<Block> {
        ChainStore::get_block(self, hash)
    }
}

/// Persists slice of `serializable` objects to `blockstore`.
pub fn persist_objects<'a, DB, C>(
    db: &DB,
    headers: impl Iterator<Item = &'a C>,
) -> Result<(), Error>
where
    DB: BlockStore + BatchPut,
    C: 'a + Serialize,
{
    for chunk in &headers.chunks(256) {
        db.bulk_put(chunk)?;
    }
    Ok(())
}

pub trait BatchPut: BlockStore {
    /// Return the LMDB database that stores raw blocks/objects.
    fn block_db(&self) -> Database;
    /// Return the LMDB environment.
    fn env(&self) -> &Arc<Environment>;
    /// Batch-insert serialisable objects; returns their raw Blake3 hashes.
    fn bulk_put<T, I>(&self, items: I) -> Result<Vec<Vec<u8>>, String>
    where
        T: serde::Serialize,
        I: IntoIterator<Item = T>,
    {
        // Pre-serialize all items to avoid doing it inside the closure
        let serialized_items: Result<Vec<_>, String> = items
            .into_iter()
            .map(|obj| {
                let bytes =
                    bincode::serialize(&obj).map_err(|e| format!("serialize error: {e}"))?;
                let hash = blake3::hash(&bytes).as_bytes().to_vec();
                Ok((hash, bytes))
            })
            .collect();
        let serialized_items = serialized_items?;

        with_adaptive_map_size(self.env(), || {
            let mut txn = self.env().begin_rw_txn()?;
            let mut hashes = Vec::new();
            for (hash, bytes) in &serialized_items {
                txn.put(self.block_db(), hash, bytes, WriteFlags::empty())?;
                hashes.push(hash.clone());
            }
            txn.commit()?;
            Ok(hashes)
        })
        .map_err(|e| format!("Bulk put failed: {}", e))
    }
}

impl BlockStore for Arc<ChainStore> {
    fn put_block(&self, block: &Block) -> Result<Vec<u8>, String> {
        self.as_ref().put_block(block)
    }

    fn get_block(&self, hash: &[u8]) -> Option<Block> {
        self.as_ref().get_block(hash)
    }
}

impl BatchPut for Arc<ChainStore> {
    fn block_db(&self) -> Database {
        self.block_db
    }
    fn env(&self) -> &Arc<Environment> {
        &self.env
    }
}

impl BatchPut for ChainStore {
    fn block_db(&self) -> Database {
        self.block_db
    }
    fn env(&self) -> &Arc<Environment> {
        &self.env
    }
}
