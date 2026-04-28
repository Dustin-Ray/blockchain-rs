use blockchain_rs::{
    core::blockchain::{block::Block, block::BlockHeader, chain::Blockchain},
    core::transactions::transaction::{Input, Output, QDWScript, Transaction},
    core::utils::merkle_tree::ParMerkleTree,
    core::utxo_set_lmdb::{UTXOKey, UTXOSet},
    mining::TestProofOfWork,
    signatures::test_signature::{TestPrivateKey as SecretKey, TestPublicKey as PublicKey},
    signatures::{Signature, TestSignature},
    test_utils::blockchain::test_chain_config,
    utils::cache_paths::CachePaths,
};
use rand::thread_rng;
use rand_distr::{num_traits::Float, Distribution, LogNormal};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::{error::Error, fs, time::Instant};
use tempfile::TempDir;

// Cache for expensive test data
static CACHE: OnceLock<TestChainCache> = OnceLock::new();

struct TestChainCache {
    chains: Mutex<HashMap<String, (Vec<Block>, String)>>, // (blocks, blocks_dir_path)
}

impl TestChainCache {
    fn new() -> Self {
        Self {
            chains: Mutex::new(HashMap::new()),
        }
    }

    fn get_or_create_chain(
        &self,
        name: &str,
        num_blocks: usize,
        num_outputs: usize,
    ) -> (Vec<Block>, String) {
        // Check in-memory cache first
        if let Some((blocks, blocks_dir_path)) = self.chains.lock().unwrap().get(name) {
            println!(
                "Using in-memory cached chain '{}' ({} blocks)",
                name,
                blocks.len()
            );
            return (blocks.clone(), blocks_dir_path.clone());
        }

        // Check disk cache
        let cache_file = CachePaths::chain_file(name, num_blocks, num_outputs);
        if cache_file.exists() {
            println!("Loading chain '{}' from disk cache...", name);
            let start = Instant::now();
            let chain_data = fs::read(&cache_file).expect("Failed to read cache file");
            let blocks: Vec<Block> =
                bincode::deserialize(&chain_data).expect("Failed to deserialize cached chain");
            let blocks_dir_path = CachePaths::blocks_subdir(name)
                .to_string_lossy()
                .to_string();

            // Store in memory cache for future use
            self.chains
                .lock()
                .unwrap()
                .insert(name.to_string(), (blocks.clone(), blocks_dir_path.clone()));

            let duration = start.elapsed();
            println!("Loaded chain from disk in {:?}", duration);
            return (blocks, blocks_dir_path);
        }

        // Check for partial cache (individual blocks)
        let blocks_dir = CachePaths::blocks_subdir(name);
        if blocks_dir.exists() {
            println!(
                "Found partial cache for '{}', checking available blocks...",
                name
            );
            let mut blocks = Vec::new();
            let mut i = 0;
            while CachePaths::block_file(name, i).exists() {
                let block_file = CachePaths::block_file(name, i);
                let block_data = fs::read(&block_file).expect("Failed to read block file");
                let block: Block =
                    bincode::deserialize(&block_data).expect("Failed to deserialize block");
                blocks.push(block);
                i += 1;
            }
            if !blocks.is_empty() {
                println!("Loaded {} blocks from partial cache", blocks.len());
                let blocks_dir_path = blocks_dir.to_string_lossy().to_string();
                self.chains
                    .lock()
                    .unwrap()
                    .insert(name.to_string(), (blocks.clone(), blocks_dir_path.clone()));
                return (blocks, blocks_dir_path);
            }
        }

        println!(
            "Generating chain '{}' ({} blocks, {} txs/block)...",
            name, num_blocks, num_outputs
        );
        let start = Instant::now();

        // Create a unique directory for this chain
        let blocks_dir_path = CachePaths::blocks_subdir(name);
        let blocks_dir = &blocks_dir_path;

        // Generate the chain using the existing machinery
        let chain_data = generate_n_block_chain(num_blocks, num_outputs, blocks_dir)
            .expect("Failed to generate chain for cache");

        // Deserialize the chain
        let blocks: Vec<Block> =
            bincode::deserialize(&chain_data).expect("Failed to deserialize cached chain");

        let duration = start.elapsed();
        println!("Generated chain in {:?}", duration);

        // Save to disk cache for future runs
        let cache_file = CachePaths::chain_file(name, num_blocks, num_outputs);
        // Ensure cache directories exist before writing
        CachePaths::ensure_dirs().expect("Failed to create cache directories");
        fs::write(&cache_file, &chain_data).expect("Failed to write cache file");
        println!("Saved chain to disk cache: {}", cache_file.display());

        // Also save individual blocks for incremental loading
        let blocks_dir = CachePaths::blocks_subdir(name);
        fs::create_dir_all(&blocks_dir).expect("Failed to create blocks directory");
        for (i, block) in blocks.iter().enumerate() {
            let block_file = CachePaths::block_file(name, i);
            let block_data = bincode::serialize(block).expect("Failed to serialize block");
            fs::write(&block_file, &block_data).expect("Failed to write block file");
        }
        println!(
            "Saved {} individual blocks to {}",
            blocks.len(),
            blocks_dir.display()
        );

        let blocks_dir_path = blocks_dir.to_string_lossy().to_string();
        self.chains
            .lock()
            .unwrap()
            .insert(name.to_string(), (blocks.clone(), blocks_dir_path.clone()));

        (blocks, blocks_dir_path)
    }
}

fn get_cache() -> &'static TestChainCache {
    CACHE.get_or_init(TestChainCache::new)
}

/// Fast version that uses cached chain data and focuses on verification performance
#[test]
fn test_verify_cached_chain_fast() {
    let start = Instant::now();

    let cache = get_cache();
    let num_blocks = 10;
    let num_outputs = 1000;

    // Get or create the expensive chain data
    let (blocks, blocks_dir_path) =
        cache.get_or_create_chain("large_chain", num_blocks, num_outputs);

    println!("Verifying {} blocks...", num_blocks);
    let verify_start = Instant::now();

    // Now test verification performance using the cached blocks
    read_and_verify_blocks_cached(&blocks_dir_path, num_blocks, &blocks)
        .expect("Failed to verify cached blocks");

    let verify_duration = verify_start.elapsed();
    let total_duration = start.elapsed();

    println!("=== CACHED CHAIN VERIFICATION RESULTS ===");
    println!("Total test time: {:?}", total_duration);
    println!("Pure verification time: {:?}", verify_duration);
    println!("Blocks verified: {}", num_blocks);
    println!(
        "Total transactions: {}",
        blocks.iter().map(|b| b.transactions.len()).sum::<usize>()
    );
    println!(
        "Average verification time per block: {:?}",
        verify_duration / num_blocks as u32
    );

    // The verification should be much faster than generation
    assert!(
        verify_duration.as_secs() < 60,
        "Verification should complete in under 60 seconds"
    );
}

/// Cached version of read_and_verify_blocks that works with pre-generated blocks
fn read_and_verify_blocks_cached(
    _blocks_dir: &str,
    _num_blocks: usize,
    pre_generated_blocks: &[Block],
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use tempfile::TempDir;

    // Create a temporary DB for UTXOs and chain
    let temp_dir = TempDir::new()?;
    let utxoset_path = temp_dir.path().to_str().unwrap();
    let temp_dir2 = TempDir::new()?;
    let blockchain_path = temp_dir2.path().to_str().unwrap();

    // Initialize chain with the same genesis block
    let genesis_block = test_chain_config().genesis_block;
    let utxo_set =
        std::sync::Arc::new(blockchain_rs::utxo_set_lmdb::UTXOSet::new(utxoset_path).unwrap());
    let mut chain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block.clone(),
        utxo_set,
        blockchain_path,
    )?;

    // Use pre-generated blocks instead of reading from disk
    for (block_height, block) in pre_generated_blocks.iter().skip(1).enumerate() {
        let block_height = block_height + 1;
        let verify_start = Instant::now();

        // Let the chain's `add_block` handle script checks, difficulty, UTXO updates, etc.
        chain.add_block(block.clone())?;

        let verify_time = verify_start.elapsed();
        println!("Verified block {} ({:?})", block_height, verify_time);
    }

    Ok(())
}

// Copy the helper functions from the original file
/// Generate a chain with `num_blocks` beyond the Genesis.
/// Each block:
///   - coinbase tx with `num_outputs` outputs
///   - normal txs spending the previous block's coinbase outputs
///
/// Logs block size, witness size, signing time, etc.
///
/// Additionally, it writes each block to a separate `.bin` file in `blocks_dir`.
/// Returns (serialized_chain, blocks_dir_path).
fn generate_n_block_chain(
    num_blocks: usize,
    num_outputs: usize,
    blocks_dir: &std::path::Path,
) -> Result<Vec<u8>, Box<dyn Error>> {
    // Create the blocks_dir if it doesn't exist.
    if !blocks_dir.exists() {
        fs::create_dir_all(blocks_dir)?;
    }

    let temp_dir = TempDir::new()?;
    let utxoset_path = temp_dir.path().to_str().unwrap();

    let temp_dir = TempDir::new()?;
    let blockchain_path = temp_dir.path().to_str().unwrap();

    // Genesis block
    let genesis_block = test_chain_config().genesis_block;
    let utxo_set =
        std::sync::Arc::new(blockchain_rs::utxo_set_lmdb::UTXOSet::new(utxoset_path).unwrap());
    let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block.clone(),
        utxo_set,
        blockchain_path,
    )?;

    // Single keypair "owns" the coinbase
    let miner_keypair = TestSignature::keygen();

    // Keep track of the coinbase outputs from each new block
    let mut prev_coinbase_utxos: Vec<UTXOKey> = Vec::new();

    // We'll gather all blocks for final serialization
    let mut all_blocks = vec![genesis_block];

    for block_height in 1..=num_blocks {
        let timestamp = chrono::Utc::now().timestamp_millis() as u64;
        let block_reward = test_chain_config().block_subsidy(block_height as u64); // e.g. 50 coins
        let fee_placeholder = 0u64;

        let total_payout = block_reward + fee_placeholder;
        let share = total_payout / num_outputs as u64;
        let remainder = total_payout % num_outputs as u64;

        // Prepare outputs for multi-output coinbase
        let mut coinbase_outputs = Vec::with_capacity(num_outputs);
        for i in 0..num_outputs {
            let mut amount = share;
            if i == num_outputs - 1 {
                amount += remainder;
            }
            coinbase_outputs.push(Output::new(
                amount,
                get_locking_script(&miner_keypair.0),
                0,
                false,
            ));
        }

        // Coinbase with multiple outputs
        let mut coinbase_tx = Transaction::create_coinbase_transaction_with_outputs(
            block_height as u64,
            &coinbase_outputs,
        );

        // Create normal transactions spending the previous block's coinbase outputs
        // We'll generate random fees following a log-normal distribution.
        // Fees are clamped to [1, 50_000].
        let mut normal_txs = Vec::new();

        let sign_start = Instant::now();

        // For example, pick a log-normal with these parameters (tweak them as needed):
        let mean = 4.0; // ~ e^4 => typical scale near 54.6
        let std_dev = 1.5; // adjust spread
        let fee_dist = LogNormal::new(mean, std_dev)
            .map_err(|e| format!("Failed to create LogNormal distribution: {:?}", e))?;

        let mut rng = thread_rng();

        for utxo_key in &prev_coinbase_utxos {
            let recipient_keypair = TestSignature::keygen();
            let utxo_output = blockchain
                .utxo_set
                .get_output(utxo_key)
                .map_err(|e| format!("Failed retrieving UTXO: {:?}", e))?
                .ok_or_else(|| format!("UTXO not found: {:?}", utxo_key))?;

            // Sample a float from the log-normal distribution
            let raw_fee = fee_dist.sample(&mut rng);

            // Convert to u64, clamp to [1, 50_000]
            let mut tx_fee_each = raw_fee.round() as u64;
            tx_fee_each = tx_fee_each.clamp(1, 50_000);

            let spend_amount = utxo_output.amount.saturating_sub(tx_fee_each);
            let tx = create_transaction(
                &miner_keypair,
                &recipient_keypair.0,
                spend_amount,
                tx_fee_each,
                utxo_key,
                &blockchain.utxo_set,
            )?;
            normal_txs.push(tx);
        }

        let sign_time = sign_start.elapsed();

        // Calculate total fees from normal txs
        let real_fees: u64 = normal_txs
            .iter()
            .map(|tx| tx.calculate_fee(&blockchain.utxo_set).unwrap_or(0))
            .sum();
        let total_coinbase_amount = block_reward + real_fees;

        // Update coinbase outputs to reflect actual fees + reward
        let share_after_fees = total_coinbase_amount / num_outputs as u64;
        let remainder_after_fees = total_coinbase_amount % num_outputs as u64;
        for (i, out) in coinbase_tx.outputs.iter_mut().enumerate() {
            out.amount = share_after_fees;
            if i == num_outputs - 1 {
                out.amount += remainder_after_fees;
            }
            out.is_coinbase = true;
            out.created_height = block_height as u64;
        }

        // Final set of transactions = coinbase + normal
        let mut all_txs = Vec::with_capacity(1 + normal_txs.len());
        all_txs.push(coinbase_tx.clone());
        all_txs.extend(normal_txs);

        // Build the block
        let new_block = Block {
            header: BlockHeader {
                previous_hash: blockchain.tip_hash.clone(),
                merkle_root: ParMerkleTree::calculate_merkle_root(&all_txs),
                timestamp,
                nonce: 0,
                height: block_height as u64,
                difficulty: 1, // Use difficulty 1 for tests (easiest valid difficulty)
                version: 0,
                total_work: 0,
            },
            transactions: all_txs,
        };

        // Serialize the block to measure its size
        let block_size = bincode::serialized_size(&new_block)? as usize;

        // Calculate total witness size
        let _total_witness_size: usize = new_block
            .transactions
            .iter()
            .flat_map(|tx| tx.inputs.iter())
            .map(|inp| inp.witness_blob.len())
            .sum();

        // Count total outputs in this block
        let total_block_outputs: usize = new_block
            .transactions
            .iter()
            .map(|tx| tx.outputs.len())
            .sum();

        // Print summary (minimal)
        println!(
            "Block {}: {} txs, {} bytes, signed in {:.2?}",
            block_height, total_block_outputs, block_size, sign_time
        );

        // Add block to chain, push to local Vec
        blockchain.add_block(new_block.clone())?;
        all_blocks.push(new_block.clone());

        // ------------- WRITE BLOCK TO DISK -------------
        let filename = blocks_dir.join(format!("block_{}.bin", block_height));
        let block_bytes = bincode::serialize(&new_block)?;
        fs::write(&filename, &block_bytes)?;

        // Grab new coinbase UTXOs for next iteration
        let new_coinbase_txid = coinbase_tx.hash();
        let mut new_coinbase_utxos = Vec::with_capacity(num_outputs);
        for i in 0..num_outputs {
            let mut txid_array = [0u8; 32];
            txid_array.copy_from_slice(&new_coinbase_txid);
            new_coinbase_utxos.push(UTXOKey {
                txid: txid_array,
                index: i as u32,
            });
        }
        prev_coinbase_utxos = new_coinbase_utxos;
    }

    // Finally, serialize the entire chain for return
    let serialized_chain = bincode::serialize(&all_blocks)?;
    Ok(serialized_chain)
}

/// Returns a QDWScript that pays to the HASH160 of the given `public_key`.
fn get_locking_script(public_key: &PublicKey) -> QDWScript {
    // Use type-safe Address for pubkey hash calculation
    let address = blockchain_rs::wallet::address::Address::from_pubkey(&public_key.0)
        .expect("Failed to create address from pubkey");
    QDWScript::new(address.pubkey_hash())
}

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

    let mut outputs = vec![Output::new(
        amount,
        get_locking_script(recipient_public_key),
        0,
        false,
    )];

    if change_amount > 0 {
        outputs.push(Output::new(
            change_amount,
            get_locking_script(&sender_keypair.0),
            0,
            false,
        ));
    }

    let mut tx = Transaction::new(
        0,
        vec![Input::new(
            utxo_key.txid,
            utxo_key.index,
            vec![], // Will fill in after signing
        )],
        outputs,
        0,
    );

    let preimage = tx.preimage_hash(0).unwrap();
    let signature = TestSignature::sign(&sender_keypair.1, &sender_keypair.0, &preimage);

    // Put the signature and public key into the witness blob
    let mut witness_blob = Vec::new();
    witness_blob.extend_from_slice(&signature.0);
    witness_blob.extend_from_slice(&sender_keypair.0 .0);
    tx.inputs[0].witness_blob = witness_blob;

    Ok(tx)
}
