//! Blockchain generation utilities for integration tests.
//!
//! Uses [`TestSignature`] and [`TestProofOfWork`] for test chain generation.

use crate::config::ChainConfig;
use crate::core::blockchain::{
    block::{Block, BlockHeader},
    chain::Blockchain,
    store_lmdb::ChainStore,
};
use crate::core::{
    transactions::transaction::{Output, Transaction},
    utils::merkle_tree::ParMerkleTree,
    utxo_set_lmdb::UTXOSet,
    vm::scripts::hash160,
};
use crate::mining::TestProofOfWork;
use crate::signatures::{Signature, TestSignature};
use crate::utils::cache_paths::CachePaths;
use anyhow::Result;
use std::fs;
use std::sync::Arc;

/// Build a minimal test ChainConfig with a proper genesis block.
pub fn test_chain_config() -> ChainConfig {
    let initial_reward = 50 * 100_000_000u64;
    let genesis_tx = Transaction::new(
        0,
        vec![crate::core::transactions::transaction::Input::new(
            [0; 32],
            0xffffffff,
            b"blockchain-rs test genesis".to_vec(),
        )],
        vec![Output::new(
            initial_reward,
            crate::core::transactions::transaction::QDWScript::new([0; 20]),
            0,
            true,
        )],
        0,
    );
    let genesis_block = Block {
        header: BlockHeader {
            previous_hash: vec![0; 32],
            merkle_root: ParMerkleTree::new(&[genesis_tx.hash()]).root,
            timestamp: 1735689600,
            nonce: 0,
            height: 0,
            difficulty: 1,
            version: 0,
            total_work: 1,
        },
        transactions: vec![genesis_tx.clone()],
    };
    ChainConfig::builder()
        .network_name("blockchain-rs-test")
        .genesis_block(genesis_block)
        .genesis_coinbase(genesis_tx)
        .smallest_unit_per_coin(100_000_000)
        .max_coin_supply(21_000_000 * 100_000_000)
        .initial_block_reward(initial_reward)
        .halving_interval(210_000)
        .coinbase_maturity(100)
        .initial_difficulty(1)
        .build()
}

/// Generate or load mature blocks for integration testing.
///
/// Returns (blocks, chain_store_path, utxo_path)
pub fn get_or_create_mature_blocks(num_blocks: usize) -> Result<(Vec<Block>, String, String)> {
    let cache_name = "integration_test_mature_blocks";
    let cache_file = CachePaths::chain_file(cache_name, num_blocks, 1);
    let cache_base = CachePaths::base_dir();
    let chain_store_path = cache_base.join("integration_chain_store_db");
    let utxo_path = cache_base.join("integration_utxo_db");

    if cache_file.exists() && chain_store_path.exists() && utxo_path.exists() {
        println!("Loading {} mature blocks from cache...", num_blocks);
        let start = std::time::Instant::now();
        let chain_data = fs::read(&cache_file)?;
        let blocks: Vec<Block> = bincode::deserialize(&chain_data)?;
        println!(
            "Loaded {} blocks from cache in {:?}",
            blocks.len(),
            start.elapsed()
        );
        return Ok((
            blocks,
            chain_store_path.to_string_lossy().to_string(),
            utxo_path.to_string_lossy().to_string(),
        ));
    }

    println!(
        "Generating {} mature blocks for integration testing...",
        num_blocks
    );

    let (blocks, _chain_store_path, _utxo_path) =
        generate_mature_blocks_for_integration(num_blocks)?;

    CachePaths::ensure_dirs()?;
    let chain_data = bincode::serialize(&blocks)?;
    fs::write(&cache_file, &chain_data)?;

    let blocks_dir = CachePaths::blocks_subdir(cache_name);
    fs::create_dir_all(&blocks_dir)?;
    for (i, block) in blocks.iter().enumerate() {
        let block_file = CachePaths::block_file(cache_name, i);
        let block_data = bincode::serialize(block)?;
        fs::write(&block_file, &block_data)?;
    }

    println!("Saved {} blocks to cache for future runs", blocks.len());

    let cache_base = CachePaths::base_dir();
    let chain_store_path = cache_base.join("integration_chain_store_db");
    let utxo_path = cache_base.join("integration_utxo_db");

    Ok((
        blocks,
        chain_store_path.to_string_lossy().to_string(),
        utxo_path.to_string_lossy().to_string(),
    ))
}

fn generate_mature_blocks_for_integration(
    num_blocks: usize,
) -> Result<(Vec<Block>, String, String)> {
    let (miner_pk, _miner_sk) = TestSignature::keygen();
    let miner_pk_bytes = TestSignature::public_key_to_bytes(&miner_pk);

    let cache_base = CachePaths::base_dir();
    let chain_store_path = cache_base.join("integration_chain_store_db");
    let utxo_path = cache_base.join("integration_utxo_db");

    if chain_store_path.exists() {
        fs::remove_dir_all(&chain_store_path)?;
    }
    if utxo_path.exists() {
        fs::remove_dir_all(&utxo_path)?;
    }

    fs::create_dir_all(&chain_store_path)?;
    fs::create_dir_all(&utxo_path)?;

    let config = Arc::new(test_chain_config());
    let genesis_block = config.genesis_block.clone();

    let chain_store = Arc::new(
        ChainStore::open(chain_store_path.to_str().unwrap())
            .map_err(|e| anyhow::anyhow!("Failed to create chain store: {}", e))?,
    );
    let utxo_set = Arc::new(
        UTXOSet::load(utxo_path.to_str().unwrap())
            .map_err(|e| anyhow::anyhow!("Failed to create UTXO set: {:?}", e))?,
    );
    let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new_with_config(
        config.clone(),
        chain_store,
        utxo_set,
    )
    .map_err(|e| anyhow::anyhow!("Failed to create blockchain: {}", e))?;

    let mut all_blocks = vec![genesis_block];
    let mut timestamp = 1640995200;

    for block_height in 1..=num_blocks {
        let reward = config.block_subsidy(block_height as u64);

        let pubkey_hash = hash160(&miner_pk_bytes);
        let mut hash_array = [0u8; 20];
        hash_array.copy_from_slice(&pubkey_hash);

        let coinbase_output = Output::new(
            reward,
            crate::core::transactions::transaction::QDWScript::new(hash_array),
            block_height as u64,
            true,
        );

        let coinbase_tx = Transaction::create_coinbase_transaction_with_outputs(
            block_height as u64,
            &[coinbase_output],
        );

        let block = Block {
            header: BlockHeader {
                previous_hash: blockchain.tip_hash.clone(),
                merkle_root: ParMerkleTree::calculate_merkle_root(std::slice::from_ref(&coinbase_tx)),
                timestamp,
                nonce: 0,
                height: block_height as u64,
                difficulty: 1,
                version: 0,
                total_work: 0,
            },
            transactions: vec![coinbase_tx],
        };

        blockchain
            .add_block(block.clone())
            .map_err(|e| anyhow::anyhow!("Failed to add block {}: {}", block_height, e))?;
        all_blocks.push(block);
        timestamp += 60;

        if block_height % 10 == 0 {
            println!("Generated {} blocks...", block_height);
        }
    }

    println!(
        "Generated {} blocks for integration testing",
        all_blocks.len()
    );

    Ok((
        all_blocks,
        chain_store_path.to_string_lossy().to_string(),
        utxo_path.to_string_lossy().to_string(),
    ))
}

/// Verify LMDB chain databases contain correct state
pub fn verify_chain_databases(
    expected_bootstrap_height: u64,
    expected_node2_height: u64,
    expected_node3_height: u64,
) -> Result<()> {
    println!("Verifying LMDB database integrity...");

    let bootstrap_store = ChainStore::open("./tests/cached_data/chain_db_node/chain_store_db")
        .map_err(|e| anyhow::anyhow!("Failed to open bootstrap chain DB: {}", e))?;
    let node2_store = ChainStore::open("./tests/cached_data/chain_db_node2/chain_store_db")
        .map_err(|e| anyhow::anyhow!("Failed to open node2 chain DB: {}", e))?;
    let node3_store = ChainStore::open("./tests/cached_data/chain_db_node3/chain_store_db")
        .map_err(|e| anyhow::anyhow!("Failed to open node3 chain DB: {}", e))?;

    let bootstrap_snapshot =
        verify_single_database(&bootstrap_store, "bootstrap", expected_bootstrap_height)?;
    let node2_snapshot = verify_single_database(&node2_store, "node2", expected_node2_height)?;
    let node3_snapshot = verify_single_database(&node3_store, "node3", expected_node3_height)?;

    println!("Verifying cross-node consistency...");

    if node2_snapshot.tip_height != node3_snapshot.tip_height {
        anyhow::bail!(
            "Node2 and Node3 have different tip heights: {} vs {}",
            node2_snapshot.tip_height,
            node3_snapshot.tip_height
        );
    }

    for height in 0..=node2_snapshot.tip_height {
        if node2_snapshot.block_hashes[height as usize]
            != node3_snapshot.block_hashes[height as usize]
        {
            anyhow::bail!(
                "Node2 and Node3 have different block hashes at height {}",
                height
            );
        }
    }

    if expected_bootstrap_height != 0 {
        anyhow::bail!(
            "Test expected bootstrap to remain at height 0, got {}",
            expected_bootstrap_height
        );
    }

    println!("LMDB database verification completed successfully");
    println!("  - Bootstrap: height {}", bootstrap_snapshot.tip_height);
    println!("  - Node2: {} blocks", node2_snapshot.tip_height + 1);
    println!("  - Node3: {} blocks", node3_snapshot.tip_height + 1);

    Ok(())
}

#[derive(Debug)]
struct ChainSnapshot {
    tip_height: u64,
    block_hashes: Vec<Vec<u8>>,
}

fn verify_single_database(
    store: &ChainStore,
    node_name: &str,
    expected_height: u64,
) -> Result<ChainSnapshot> {
    let tip_height = expected_height;

    let mut block_hashes = Vec::with_capacity((tip_height + 1) as usize);
    if tip_height == 0 {
        if let Some(block) = store.get_block_by_height(0) {
            if block.header.height != 0 {
                anyhow::bail!(
                    "{} block at height 0 has incorrect header height {}",
                    node_name,
                    block.header.height
                );
            }
            let block_hash = block.header.hash();
            let block_by_hash = store.get_block(&block_hash).ok_or_else(|| {
                anyhow::anyhow!("{} cannot retrieve block by hash at height 0", node_name)
            })?;
            if block_by_hash.header.height != 0 {
                anyhow::bail!(
                    "{} block retrieved by hash has wrong height: expected 0, got {}",
                    node_name,
                    block_by_hash.header.height
                );
            }
            block_hashes.push(block_hash);
        }
    } else {
        for height in 0..=tip_height {
            let block = store.get_block_by_height(height).ok_or_else(|| {
                anyhow::anyhow!("{} missing block at height {}", node_name, height)
            })?;

            if block.header.height != height {
                anyhow::bail!(
                    "{} block at height {} has incorrect header height {}",
                    node_name,
                    height,
                    block.header.height
                );
            }

            let block_hash = block.header.hash();
            let block_by_hash = store.get_block(&block_hash).ok_or_else(|| {
                anyhow::anyhow!(
                    "{} cannot retrieve block by hash at height {}",
                    node_name,
                    height
                )
            })?;

            if block_by_hash.header.height != height {
                anyhow::bail!(
                    "{} block retrieved by hash has wrong height: expected {}, got {}",
                    node_name,
                    height,
                    block_by_hash.header.height
                );
            }

            block_hashes.push(block_hash);
        }
    }

    println!(
        "{} database verified: {} blocks, tip height {}",
        node_name,
        block_hashes.len(),
        tip_height
    );

    Ok(ChainSnapshot {
        tip_height,
        block_hashes,
    })
}
