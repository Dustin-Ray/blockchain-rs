use serde::{Deserialize, Serialize};

use crate::core::transactions::transaction::Transaction;
use crate::core::utils::merkle_tree::ParMerkleTree;

#[derive(Clone, Debug, Default, Hash, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlockHeader {
    pub version: u64,           // Block version
    pub previous_hash: Vec<u8>, // Hash of the previous block
    pub merkle_root: Vec<u8>,   // Merkle root of the block's transactions
    pub timestamp: u64,         // Block creation timestamp
    pub nonce: u64,             // PoW nonce
    pub height: u64,            // Block height
    pub difficulty: u64,        // Difficulty target
    pub total_work: u128,
}

impl BlockHeader {
    /// Computes the hash of the block header using Blake3.
    pub fn hash(&self) -> Vec<u8> {
        let serialized_header = bincode::serialize(self).unwrap_or_else(|e| {
            tracing::error!("Failed to serialize BlockHeader for hashing: {}", e);
            panic!("Critical error: failed to serialize BlockHeader")
        });
        blake3::hash(&serialized_header).as_bytes().to_vec()
    }
}

#[derive(Clone, Debug, Hash, Serialize, Deserialize, PartialEq, Eq)]
pub struct Block {
    pub header: BlockHeader,
    pub transactions: Vec<Transaction>, // Transactions in the block
}

#[derive(Default)]
pub struct BlockBuilder {
    previous_hash: Option<Vec<u8>>,
    transactions: Option<Vec<Transaction>>,
    timestamp: Option<u64>,
    nonce: Option<u64>,
    height: Option<u64>,
    difficulty: Option<u64>,
    version: Option<u64>,
    total_work: Option<u128>,
}

impl BlockBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn previous_hash(mut self, previous_hash: Vec<u8>) -> Self {
        self.previous_hash = Some(previous_hash);
        self
    }

    pub fn transactions(mut self, transactions: Vec<Transaction>) -> Self {
        self.transactions = Some(transactions);
        self
    }

    pub fn timestamp(mut self, timestamp: u64) -> Self {
        self.timestamp = Some(timestamp);
        self
    }

    pub fn nonce(mut self, nonce: u64) -> Self {
        self.nonce = Some(nonce);
        self
    }

    pub fn height(mut self, height: u64) -> Self {
        self.height = Some(height);
        self
    }

    pub fn difficulty(mut self, difficulty: u64) -> Self {
        self.difficulty = Some(difficulty);
        self
    }

    pub fn version(mut self, version: u64) -> Self {
        self.version = Some(version);
        self
    }

    pub fn total_work(mut self, total_work: u128) -> Self {
        self.total_work = Some(total_work);
        self
    }

    pub fn build(self) -> Result<Block, String> {
        let previous_hash = self.previous_hash.ok_or("previous_hash is required")?;
        let transactions = self.transactions.ok_or("transactions is required")?;
        let timestamp = self.timestamp.ok_or("timestamp is required")?;
        let nonce = self.nonce.ok_or("nonce is required")?;
        let height = self.height.ok_or("height is required")?;
        let difficulty = self.difficulty.ok_or("difficulty is required")?;
        let version = self.version.ok_or("version is required")?;
        let total_work = self.total_work.ok_or("total_work is required")?;

        let merkle_root =
            ParMerkleTree::new(&transactions.iter().map(|tx| tx.hash()).collect::<Vec<_>>()).root;

        Ok(Block {
            header: BlockHeader {
                previous_hash,
                merkle_root,
                timestamp,
                nonce,
                height,
                difficulty,
                version,
                total_work,
            },
            transactions,
        })
    }
}

impl Block {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        previous_hash: Vec<u8>,
        transactions: Vec<Transaction>,
        timestamp: u64,
        nonce: u64,
        height: u64,
        difficulty: u64,
        version: u64,
        total_work: u128,
    ) -> Self {
        BlockBuilder::new()
            .previous_hash(previous_hash)
            .transactions(transactions)
            .timestamp(timestamp)
            .nonce(nonce)
            .height(height)
            .difficulty(difficulty)
            .version(version)
            .total_work(total_work)
            .build()
            .unwrap_or_else(|e| {
                tracing::error!("Failed to build block: {}", e);
                panic!("Critical error: failed to build block")
            })
    }

    /// Hash of *this* block.
    pub fn hash(&self) -> Vec<u8> {
        self.header.hash()
    }

    /// Parent hash slice (empty for genesis).
    pub fn parent_hash(&self) -> &[u8] {
        &self.header.previous_hash
    }

    /// Cumulative work up to and including this block.
    pub fn total_work(&self) -> u128 {
        self.header.total_work
    }
}

/// Convert `difficulty` → units of work (u256 → truncated to u128).
pub fn block_work(difficulty: u64) -> Result<u128, String> {
    // target = difficulty; work = 2^256 / (target+1)
    // Using 2^256 as (1u128 << 128) squared is overkill;
    // a 128-bit approximation is fine for fork choice.
    const TWO_128: u128 = u128::MAX; // ~2¹²⁸

    // Difficulty 0 is invalid - it would represent infinite difficulty
    // and therefore zero work, which breaks the chain
    if difficulty == 0 {
        return Err("Invalid difficulty: difficulty cannot be 0".to_string());
    }

    Ok(TWO_128 / (difficulty as u128 + 1))
}
