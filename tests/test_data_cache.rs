use blockchain_rs::{
    core::{
        blockchain::{
            block::{Block, BlockHeader},
            chain::Blockchain,
        },
        transactions::transaction::{Input, Output, QDWScript, Transaction},
        utils::merkle_tree::ParMerkleTree,
        utxo_set_lmdb::{UTXOKey, UTXOSet},
    },
    mining::TestProofOfWork,
    signatures::{
        test_signature::{TestPrivateKey as SecretKey, TestPublicKey as PublicKey},
        Signature, TestSignature,
    },
    test_utils::blockchain::test_chain_config,
    utils::cache_paths::CachePaths,
    wallet::address::Address,
};
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};
use tempfile::TempDir;

// Define the functions locally to avoid import issues

fn create_transaction(
    sender_keypair: &(PublicKey, SecretKey),
    recipient_public_key: &PublicKey,
    amount: u64,
    fee: u64,
    utxo_key: &UTXOKey,
    utxo_set: &UTXOSet,
) -> Result<Transaction, String> {
    let utxo_output = utxo_set
        .get_output(utxo_key)
        .map_err(|e| format!("Failed to retrieve UTXO: {:?}", e))?
        .ok_or_else(|| "UTXO not found".to_string())?;

    if utxo_output.amount < amount + fee {
        return Err("Insufficient UTXO value to cover amount and fee.".to_string());
    }

    let change_amount = utxo_output.amount - amount - fee;

    let recipient_address =
        Address::from_pubkey(&recipient_public_key.0).expect("Failed to create recipient address");
    let recipient_hash_array = recipient_address.pubkey_hash();

    let mut outputs = vec![Output::new(
        amount,
        QDWScript::new(recipient_hash_array),
        0,
        false,
    )];

    if change_amount > 0 {
        let sender_address =
            Address::from_pubkey(&sender_keypair.0 .0).expect("Failed to create sender address");
        let sender_hash_array = sender_address.pubkey_hash();

        outputs.push(Output::new(
            change_amount,
            QDWScript::new(sender_hash_array),
            0,
            false,
        ));
    }

    let mut tx = Transaction::new(
        0,
        vec![Input::new(utxo_key.txid, utxo_key.index, vec![])],
        outputs,
        0,
    );

    let preimage = tx.preimage_hash(0)?;
    let signature = TestSignature::sign(&sender_keypair.1, &sender_keypair.0, &preimage);
    let mut witness_blob = Vec::new();
    witness_blob.extend_from_slice(&signature.0);
    witness_blob.extend_from_slice(&sender_keypair.0 .0);
    tx.inputs[0].witness_blob = witness_blob;

    Ok(tx)
}

/// Cache for pre-generated test data
pub struct TestDataCache {
    cache_dir: PathBuf,
    transactions: HashMap<String, Vec<Transaction>>,
    blocks: HashMap<String, Block>,
    chains: HashMap<String, Vec<Block>>,
    keypairs: HashMap<String, (PublicKey, SecretKey)>,
}

impl TestDataCache {
    /// Initialize the cache with a specific directory
    pub fn new(cache_dir: PathBuf) -> Result<Self, Box<dyn std::error::Error>> {
        if !cache_dir.exists() {
            fs::create_dir_all(&cache_dir)?;
        }

        Ok(Self {
            cache_dir,
            transactions: HashMap::new(),
            blocks: HashMap::new(),
            chains: HashMap::new(),
            keypairs: HashMap::new(),
        })
    }

    /// Get or create a keypair with the given name
    pub fn get_keypair(&mut self, name: &str) -> (PublicKey, SecretKey) {
        if let Some(keypair) = self.keypairs.get(name) {
            return keypair.clone();
        }

        let keypair = TestSignature::keygen();
        self.keypairs.insert(name.to_string(), keypair.clone());
        keypair
    }

    /// Generate and cache a set of transactions
    pub fn generate_transactions(
        &mut self,
        name: &str,
        count: usize,
        utxo_set: &UTXOSet,
    ) -> Result<Vec<Transaction>, Box<dyn std::error::Error>> {
        // Check if already cached
        if let Some(txs) = self.transactions.get(name) {
            return Ok(txs.clone());
        }

        println!("Generating {} transactions for cache '{}'...", count, name);
        let start = std::time::Instant::now();

        let mut transactions = Vec::with_capacity(count);
        let sender_keypair = self.get_keypair("sender");
        let recipient_keypair = self.get_keypair("recipient");

        // Create some UTXOs to spend from
        let utxo_txid = [
            0xaa, 0xbb, 0xcc, 0xdd, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0,
        ];
        let utxo_amount = 1_000_000_000u64; // 10 coins

        // Add UTXOs to the set
        for i in 0..count {
            let sender_address = Address::from_pubkey(&sender_keypair.0 .0)
                .expect("Failed to create sender address");
            let utxo = Output::new(
                utxo_amount,
                QDWScript::new(sender_address.pubkey_hash()),
                0,
                false,
            );

            utxo_set
                .add_outputs(utxo_txid, vec![(i as u32, utxo)])
                .map_err(|e| format!("Failed to add UTXO: {:?}", e))?;
        }

        // Generate transactions spending these UTXOs
        for i in 0..count {
            let utxo_key = UTXOKey {
                txid: utxo_txid,
                index: i as u32,
            };

            let amount = 500_000_000u64; // 5 coins
            let fee = 10_000u64; // 0.0001 coins

            let tx = create_transaction(
                &sender_keypair,
                &recipient_keypair.0,
                amount,
                fee,
                &utxo_key,
                utxo_set,
            )?;

            transactions.push(tx);
        }

        let duration = start.elapsed();
        println!("Generated {} transactions in {:?}", count, duration);

        // Cache the transactions
        self.transactions
            .insert(name.to_string(), transactions.clone());

        // Save to disk
        self.save_transactions(name, &transactions)?;

        Ok(transactions)
    }

    /// Generate and cache a block with the given parameters
    pub fn generate_block(
        &mut self,
        name: &str,
        height: u64,
        num_transactions: usize,
        utxo_set: &UTXOSet,
        previous_hash: Vec<u8>,
    ) -> Result<Block, Box<dyn std::error::Error>> {
        // Check if already cached
        if let Some(block) = self.blocks.get(name) {
            return Ok(block.clone());
        }

        println!(
            "Generating block '{}' at height {} with {} transactions...",
            name, height, num_transactions
        );
        let start = std::time::Instant::now();

        let miner_keypair = self.get_keypair("miner");
        let timestamp = chrono::Utc::now().timestamp_millis() as u64;
        let block_reward = test_chain_config().block_subsidy(height); // 50 coins

        // Create coinbase transaction
        let miner_address =
            Address::from_pubkey(&miner_keypair.0 .0).expect("Failed to create miner address");
        let coinbase_tx = Transaction::create_coinbase_transaction(
            miner_address,
            height,
            0,
            block_reward,
            b"Test Coinbase",
        );

        // Generate normal transactions if requested
        let mut transactions = vec![coinbase_tx];
        if num_transactions > 1 {
            let normal_txs = self.generate_transactions(
                &format!("{}_txs", name),
                num_transactions - 1,
                utxo_set,
            )?;
            transactions.extend(normal_txs);
        }

        let block = Block {
            header: BlockHeader {
                previous_hash,
                merkle_root: ParMerkleTree::calculate_merkle_root(&transactions),
                timestamp,
                nonce: 0,
                height,
                difficulty: 1, // Easy difficulty for testing
                version: 0,
                total_work: 0,
            },
            transactions,
        };

        let duration = start.elapsed();
        println!("Generated block '{}' in {:?}", name, duration);

        // Cache the block
        self.blocks.insert(name.to_string(), block.clone());

        // Save to disk
        self.save_block(name, &block)?;

        Ok(block)
    }

    /// Generate and cache a chain with the given parameters
    pub fn generate_chain(
        &mut self,
        name: &str,
        num_blocks: usize,
        transactions_per_block: usize,
    ) -> Result<Vec<Block>, Box<dyn std::error::Error>> {
        // Check if already cached
        if let Some(chain) = self.chains.get(name) {
            return Ok(chain.clone());
        }

        println!("Generating chain '{}' with {} blocks...", name, num_blocks);
        let start = std::time::Instant::now();

        // Create temporary UTXO set and blockchain for generation
        let temp_dir = TempDir::new()?;
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = std::sync::Arc::new(UTXOSet::new(utxoset_path).unwrap());

        let temp_dir2 = TempDir::new()?;
        let blockchain_path = temp_dir2.path().to_str().unwrap();
        let genesis_block = test_chain_config().genesis_block;
        let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
            genesis_block.clone(),
            utxo_set.clone(),
            blockchain_path,
        )?;

        let mut chain = vec![genesis_block.clone()];
        let mut prev_hash = genesis_block.hash();

        for block_height in 1..=num_blocks {
            let block_name = format!("{}_block_{}", name, block_height);
            let block = self.generate_block(
                &block_name,
                block_height as u64,
                transactions_per_block,
                &utxo_set,
                prev_hash.clone(),
            )?;

            // Add block to blockchain to maintain state
            blockchain.add_block(block.clone())?;
            prev_hash = block.hash();
            chain.push(block);
        }

        let duration = start.elapsed();
        println!("Generated chain '{}' in {:?}", name, duration);

        // Cache the chain
        self.chains.insert(name.to_string(), chain.clone());

        // Save to disk
        self.save_chain(name, &chain)?;

        Ok(chain)
    }

    /// Load cached data from disk
    pub fn load_cached_data(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        // Load transactions
        let tx_dir = self.cache_dir.join("transactions");
        if tx_dir.exists() {
            for entry in fs::read_dir(&tx_dir)? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().to_string();
                let data = fs::read(entry.path())?;
                let transactions: Vec<Transaction> = bincode::deserialize(&data)?;
                self.transactions.insert(name, transactions);
            }
        }

        // Load blocks
        let block_dir = self.cache_dir.join("blocks");
        if block_dir.exists() {
            for entry in fs::read_dir(&block_dir)? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().to_string();
                let data = fs::read(entry.path())?;
                let block: Block = bincode::deserialize(&data)?;
                self.blocks.insert(name, block);
            }
        }

        // Load chains
        let chain_dir = self.cache_dir.join("chains");
        if chain_dir.exists() {
            for entry in fs::read_dir(&chain_dir)? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().to_string();
                let data = fs::read(entry.path())?;
                let chain: Vec<Block> = bincode::deserialize(&data)?;
                self.chains.insert(name, chain);
            }
        }

        Ok(())
    }

    // Private helper methods for saving to disk
    fn save_transactions(
        &self,
        name: &str,
        transactions: &[Transaction],
    ) -> Result<(), Box<dyn std::error::Error>> {
        let tx_dir = CachePaths::transactions_dir();
        fs::create_dir_all(&tx_dir)?;

        let data = bincode::serialize(transactions)?;
        fs::write(
            CachePaths::transactions_file(name, transactions.len()),
            data,
        )?;
        Ok(())
    }

    fn save_block(&self, name: &str, block: &Block) -> Result<(), Box<dyn std::error::Error>> {
        let block_dir = CachePaths::blocks_dir();
        fs::create_dir_all(&block_dir)?;

        let data = bincode::serialize(block)?;
        fs::write(
            CachePaths::block_cache_file(name, block.header.height, block.transactions.len()),
            data,
        )?;
        Ok(())
    }

    fn save_chain(&self, name: &str, chain: &[Block]) -> Result<(), Box<dyn std::error::Error>> {
        let chain_dir = CachePaths::chains_dir();
        fs::create_dir_all(&chain_dir)?;

        let data = bincode::serialize(chain)?;
        fs::write(CachePaths::chain_file(name, chain.len(), 0), data)?;
        Ok(())
    }

    /// Get cached transactions
    pub fn get_transactions(&self, name: &str) -> Option<Vec<Transaction>> {
        self.transactions.get(name).cloned()
    }

    /// Get cached block
    pub fn get_block(&self, name: &str) -> Option<Block> {
        self.blocks.get(name).cloned()
    }

    /// Get cached chain
    pub fn get_chain(&self, name: &str) -> Option<Vec<Block>> {
        self.chains.get(name).cloned()
    }

    /// Clear all cached data
    pub fn clear_cache(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        self.transactions.clear();
        self.blocks.clear();
        self.chains.clear();
        self.keypairs.clear();

        if self.cache_dir.exists() {
            fs::remove_dir_all(&self.cache_dir)?;
            fs::create_dir_all(&self.cache_dir)?;
        }

        Ok(())
    }

    /// Get cache statistics
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            transactions: self.transactions.len(),
            blocks: self.blocks.len(),
            chains: self.chains.len(),
            keypairs: self.keypairs.len(),
        }
    }
}

#[derive(Debug)]
pub struct CacheStats {
    pub transactions: usize,
    pub blocks: usize,
    pub chains: usize,
    pub keypairs: usize,
}

// Global cache instance
static CACHE: OnceLock<Mutex<TestDataCache>> = OnceLock::new();

/// Get the global test data cache instance
pub fn get_test_cache() -> &'static Mutex<TestDataCache> {
    CACHE.get_or_init(|| {
        // Ensure cache directories exist
        CachePaths::ensure_dirs().expect("Failed to create cache directories");

        let cache_dir = CachePaths::base_dir();
        let mut cache = TestDataCache::new(cache_dir).expect("Failed to create test cache");

        // Load existing cached data
        if let Err(e) = cache.load_cached_data() {
            eprintln!("Warning: Failed to load cached data: {}", e);
        }

        Mutex::new(cache)
    })
}

/// Convenience function to get cached transactions
pub fn get_cached_transactions(name: &str, count: usize) -> Vec<Transaction> {
    let cache = get_test_cache();

    // Create temporary UTXO set for generation if needed
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let utxoset_path = temp_dir.path().to_str().unwrap();
    let utxo_set = UTXOSet::new(utxoset_path).unwrap();

    cache
        .lock()
        .unwrap()
        .generate_transactions(name, count, &utxo_set)
        .expect("Failed to generate cached transactions")
}

/// Convenience function to get cached block
pub fn get_cached_block(name: &str, height: u64, num_transactions: usize) -> Block {
    let cache = get_test_cache();

    // Create temporary UTXO set for generation if needed
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let utxoset_path = temp_dir.path().to_str().unwrap();
    let utxo_set = UTXOSet::new(utxoset_path).unwrap();
    let previous_hash = if height == 1 {
        test_chain_config().genesis_block.hash()
    } else {
        vec![0; 32]
    };
    cache
        .lock()
        .unwrap()
        .generate_block(name, height, num_transactions, &utxo_set, previous_hash)
        .expect("Failed to generate cached block")
}

/// Convenience function to get cached chain
pub fn get_cached_chain(
    name: &str,
    num_blocks: usize,
    transactions_per_block: usize,
) -> Vec<Block> {
    let cache = get_test_cache();

    cache
        .lock()
        .unwrap()
        .generate_chain(name, num_blocks, transactions_per_block)
        .expect("Failed to generate cached chain")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cache_creation() {
        let temp_dir = TempDir::new().unwrap();
        let cache = TestDataCache::new(temp_dir.path().to_path_buf()).unwrap();
        assert_eq!(cache.stats().transactions, 0);
        assert_eq!(cache.stats().blocks, 0);
        assert_eq!(cache.stats().chains, 0);
    }

    #[test]
    fn test_transaction_caching() {
        let cache_temp_dir = TempDir::new().unwrap();
        let mut cache = TestDataCache::new(cache_temp_dir.path().to_path_buf()).unwrap();

        // Create temporary UTXO set
        let temp_dir = TempDir::new().unwrap();
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        // Generate transactions
        let txs1 = cache
            .generate_transactions("test_txs", 5, &utxo_set)
            .unwrap();
        assert_eq!(txs1.len(), 5);

        // Generate again - should use cache
        let txs2 = cache
            .generate_transactions("test_txs", 5, &utxo_set)
            .unwrap();
        assert_eq!(txs2.len(), 5);

        // Should be the same transactions
        assert_eq!(txs1[0].hash(), txs2[0].hash());
    }

    #[test]
    fn test_global_cache() {
        let txs = get_cached_transactions("global_test", 3);
        assert_eq!(txs.len(), 3);

        let block = get_cached_block("global_test_block", 1, 2);
        assert_eq!(block.transactions.len(), 2);

        let chain = get_cached_chain("global_test_chain", 2, 1);
        assert_eq!(chain.len(), 3); // genesis + 2 blocks
    }
}
