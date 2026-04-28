use blockchain_rs::core::blockchain::chain::Blockchain;
use blockchain_rs::core::blockchain::{block::Block, block::BlockHeader};
use blockchain_rs::core::transactions::transaction::{Input, Output, QDWScript, Transaction};
use blockchain_rs::core::utils::merkle_tree::ParMerkleTree;
use blockchain_rs::core::utxo_set_lmdb::{UTXOKey, UTXOSet};
use blockchain_rs::mining::TestProofOfWork;
use blockchain_rs::signatures::TestSignature;
use blockchain_rs::test_utils::blockchain::test_chain_config;
use std::sync::Arc;
use tempfile::TempDir;

/// Test that verifies UTXO set consistency during a simple reorg
#[test]
fn test_utxo_consistency_simple_reorg() {
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let db_path = temp_dir.path().join("chain_db");
    let utxo_path = temp_dir.path().join("utxo_db");
    let db_path_str = db_path.to_str().unwrap();
    let utxo_path_str = utxo_path.to_str().unwrap();

    let utxo_set = Arc::new(UTXOSet::new(utxo_path_str).unwrap());
    let genesis_block = create_genesis_block();

    let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block.clone(),
        utxo_set.clone(),
        db_path_str,
    )
    .expect("Failed to create blockchain");

    // Build initial chain: A -> B -> C
    let block_a = create_block(&genesis_block, 1, 1);
    let block_b = create_block(&block_a, 2, 1);
    let block_c = create_block(&block_b, 3, 1);

    blockchain
        .add_block(block_a.clone())
        .expect("Failed to add block A");
    blockchain
        .add_block(block_b.clone())
        .expect("Failed to add block B");
    blockchain
        .add_block(block_c.clone())
        .expect("Failed to add block C");

    // Verify initial state
    let initial_utxo_count = utxo_set
        .get_all_keys()
        .expect("Failed to get UTXO keys")
        .len();
    let initial_supply = blockchain.total_supply;

    // Verify specific UTXOs exist
    verify_utxo_exists(&utxo_set, &block_c, 0, "Block C coinbase should exist");

    // Create fork: A -> B -> D (more work than C)
    // Get current tip work and create a fork with more work
    let current_tip_work = blockchain.tip_total_work().unwrap();
    let block_d = create_block_with_more_work(&block_b, 3, 1, current_tip_work + 100); // Use different timestamp

    // Add fork block and manually check for better chain
    blockchain
        .add_block(block_d.clone())
        .expect("Failed to add block D");

    // Manually check for better chain (simulates P2P behavior)
    let block_d_hash_vec = block_d.header.hash();
    let mut block_d_hash = [0u8; 32];
    block_d_hash.copy_from_slice(&block_d_hash_vec);
    blockchain
        .check_for_better_chain(&block_d_hash)
        .expect("Failed to check for better chain");

    // Verify final state
    let final_utxo_count = utxo_set
        .get_all_keys()
        .expect("Failed to get UTXO keys")
        .len();
    let final_supply = blockchain.total_supply;

    // Verify specific UTXOs exist
    verify_utxo_exists(&utxo_set, &block_d, 0, "Block D coinbase should exist");
    verify_utxo_not_exists(&utxo_set, &block_c, 0, "Block C coinbase should not exist");

    // Verify UTXO count is the same (same number of blocks)
    assert_eq!(
        initial_utxo_count, final_utxo_count,
        "UTXO count should be the same for same-height reorg"
    );

    // Verify supply is the same (same number of blocks)
    assert_eq!(
        initial_supply, final_supply,
        "Supply should be the same for same-height reorg"
    );
}

/// Test that verifies UTXO set changes during a deep reorg
#[test]
fn test_utxo_changes_deep_reorg() {
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let db_path = temp_dir.path().join("chain_db");
    let utxo_path = temp_dir.path().join("utxo_db");
    let db_path_str = db_path.to_str().unwrap();
    let utxo_path_str = utxo_path.to_str().unwrap();

    let utxo_set = Arc::new(UTXOSet::new(utxo_path_str).unwrap());
    let genesis_block = create_genesis_block();

    let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block.clone(),
        utxo_set.clone(),
        db_path_str,
    )
    .expect("Failed to create blockchain");

    // Build main chain: A -> B -> C -> D
    let block_a = create_block(&genesis_block, 1, 1);
    let block_b = create_block(&block_a, 2, 1);
    let block_c = create_block(&block_b, 3, 1);
    let block_d = create_block(&block_c, 4, 1);

    blockchain
        .add_block(block_a.clone())
        .expect("Failed to add block A");
    blockchain
        .add_block(block_b.clone())
        .expect("Failed to add block B");
    blockchain
        .add_block(block_c.clone())
        .expect("Failed to add block C");
    blockchain
        .add_block(block_d.clone())
        .expect("Failed to add block D");

    // Verify initial state
    let initial_utxo_count = utxo_set
        .get_all_keys()
        .expect("Failed to get UTXO keys")
        .len();
    let initial_supply = blockchain.total_supply;

    // Verify specific UTXOs exist
    verify_utxo_exists(&utxo_set, &block_c, 0, "Block C coinbase should exist");
    verify_utxo_exists(&utxo_set, &block_d, 0, "Block D coinbase should exist");

    // Create deep fork: B -> E -> F -> G (more work than C->D)
    // Get current tip work and create a fork with more work
    let current_tip_work = blockchain.tip_total_work().unwrap();
    let block_e = create_block_with_more_work(&block_b, 3, 1, current_tip_work + 50); // Use different timestamp
    let block_f = create_block_with_more_work(&block_e, 4, 1, current_tip_work + 100);
    let block_g = create_block_with_more_work(&block_f, 5, 1, current_tip_work + 150);

    blockchain
        .add_block(block_e.clone())
        .expect("Failed to add block E");
    blockchain
        .add_block(block_f.clone())
        .expect("Failed to add block F");
    blockchain
        .add_block(block_g.clone())
        .expect("Failed to add block G");

    // Manually check for better chain (simulates P2P behavior)
    let block_g_hash_vec = block_g.header.hash();
    let mut block_g_hash = [0u8; 32];
    block_g_hash.copy_from_slice(&block_g_hash_vec);
    blockchain
        .check_for_better_chain(&block_g_hash)
        .expect("Failed to check for better chain");

    // Verify final state
    let final_utxo_count = utxo_set
        .get_all_keys()
        .expect("Failed to get UTXO keys")
        .len();
    let final_supply = blockchain.total_supply;

    // Debug: Print all UTXO keys after reorg

    // Verify specific UTXOs exist
    verify_utxo_exists(&utxo_set, &block_e, 0, "Block E coinbase should exist");
    verify_utxo_exists(&utxo_set, &block_f, 0, "Block F coinbase should exist");
    verify_utxo_exists(&utxo_set, &block_g, 0, "Block G coinbase should exist");

    // Verify old UTXOs don't exist
    verify_utxo_not_exists(&utxo_set, &block_c, 0, "Block C coinbase should not exist");
    verify_utxo_not_exists(&utxo_set, &block_d, 0, "Block D coinbase should not exist");

    // Verify UTXO count increased (more blocks in new chain)
    assert_eq!(
        final_utxo_count,
        initial_utxo_count + 1, // +1 because we went from 4 to 5 blocks
        "UTXO count should increase by 1 for deep reorg"
    );

    // Verify supply increased (more blocks in new chain)
    assert!(
        final_supply > initial_supply,
        "Supply should increase for deep reorg"
    );
}

/// Test that verifies UTXO set consistency during reorg with multiple blocks
#[test]
fn test_utxo_multiple_blocks_reorg() {
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let db_path = temp_dir.path().join("chain_db");
    let utxo_path = temp_dir.path().join("utxo_db");
    let db_path_str = db_path.to_str().unwrap();
    let utxo_path_str = utxo_path.to_str().unwrap();

    let utxo_set = Arc::new(UTXOSet::new(utxo_path_str).unwrap());
    let genesis_block = create_genesis_block();

    let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block.clone(),
        utxo_set.clone(),
        db_path_str,
    )
    .expect("Failed to create blockchain");

    // Build main chain: A -> B -> C -> D
    let block_a = create_block(&genesis_block, 1, 1);
    let block_b = create_block(&block_a, 2, 1);
    let block_c = create_block(&block_b, 3, 1);
    let block_d = create_block(&block_c, 4, 1);

    blockchain
        .add_block(block_a.clone())
        .expect("Failed to add block A");
    blockchain
        .add_block(block_b.clone())
        .expect("Failed to add block B");
    blockchain
        .add_block(block_c.clone())
        .expect("Failed to add block C");
    blockchain
        .add_block(block_d.clone())
        .expect("Failed to add block D");

    // Verify initial state
    let initial_utxo_count = utxo_set
        .get_all_keys()
        .expect("Failed to get UTXO keys")
        .len();
    let initial_supply = blockchain.total_supply;

    // Verify specific UTXOs exist
    verify_utxo_exists(&utxo_set, &block_c, 0, "Block C coinbase should exist");
    verify_utxo_exists(&utxo_set, &block_d, 0, "Block D coinbase should exist");

    // Create fork: B -> E -> F (replaces C->D)
    // Give fork blocks more work to trigger reorg
    let current_tip_work = blockchain.tip_total_work().unwrap();
    let block_e = create_block_with_more_work(&block_b, 3, 1, current_tip_work + 50);
    let block_f = create_block_with_more_work(&block_e, 4, 1, current_tip_work + 100);

    blockchain
        .add_block(block_e.clone())
        .expect("Failed to add block E");
    blockchain
        .add_block(block_f.clone())
        .expect("Failed to add block F");

    // Manually check for better chain (simulates P2P behavior)
    let block_f_hash_vec = block_f.header.hash();
    let mut block_f_hash = [0u8; 32];
    block_f_hash.copy_from_slice(&block_f_hash_vec);
    blockchain
        .check_for_better_chain(&block_f_hash)
        .expect("Failed to check for better chain");

    // Verify final state
    let final_utxo_count = utxo_set
        .get_all_keys()
        .expect("Failed to get UTXO keys")
        .len();
    let final_supply = blockchain.total_supply;

    // Verify specific UTXOs exist
    verify_utxo_exists(&utxo_set, &block_e, 0, "Block E coinbase should exist");
    verify_utxo_exists(&utxo_set, &block_f, 0, "Block F coinbase should exist");

    // Verify old UTXOs don't exist
    verify_utxo_not_exists(&utxo_set, &block_c, 0, "Block C coinbase should not exist");
    verify_utxo_not_exists(&utxo_set, &block_d, 0, "Block D coinbase should not exist");

    // Verify UTXO count is the same (same number of blocks)
    assert_eq!(
        initial_utxo_count, final_utxo_count,
        "UTXO count should be the same for same-height reorg"
    );

    // Verify supply is the same (same number of blocks)
    assert_eq!(
        initial_supply, final_supply,
        "Supply should be the same for same-height reorg"
    );
}

// Helper functions

fn create_genesis_block() -> Block {
    let coinbase_tx = Transaction::new(
        1,
        vec![Input::new([0; 32], 0xffffffff, vec![])],
        vec![Output::new(
            test_chain_config().block_subsidy(0),
            QDWScript::new([0x01u8; 20]), // Use a unique script for genesis
            0,
            true,
        )],
        0,
    );
    let txs = vec![coinbase_tx];
    let header = BlockHeader {
        version: 1,
        previous_hash: vec![0; 32],
        merkle_root: ParMerkleTree::calculate_merkle_root(&txs),
        timestamp: 1234567890,
        difficulty: 1,
        nonce: 0,
        height: 0,
        total_work: 1,
    };
    Block {
        header,
        transactions: txs,
    }
}

fn create_block(parent: &Block, height: u64, difficulty: u64) -> Block {
    let mut height_bytes = [0u8; 8];
    height_bytes.copy_from_slice(&height.to_le_bytes());
    // Include parent hash and a unique nonce to make coinbase unique
    // Use a combination of factors to ensure uniqueness
    let unique_id = (parent.header.timestamp + height + parent.header.hash()[0] as u64) as u8;
    let mut unique_script = [0u8; 20];
    unique_script[0] = unique_id;
    unique_script[1..5].copy_from_slice(&height.to_le_bytes()[0..4]);
    unique_script[5..9].copy_from_slice(&parent.header.timestamp.to_le_bytes()[0..4]);

    let coinbase_tx = Transaction::new(
        1,
        vec![Input::new([0; 32], 0xffffffff, vec![])],
        vec![Output::new(
            test_chain_config().block_subsidy(height),
            QDWScript::new(unique_script),
            height,
            true,
        )],
        0,
    );
    let txs = vec![coinbase_tx];
    let header = BlockHeader {
        version: 1,
        previous_hash: parent.header.hash(),
        merkle_root: ParMerkleTree::calculate_merkle_root(&txs),
        timestamp: parent.header.timestamp + 600,
        difficulty,
        nonce: 0,
        height,
        total_work: parent.header.total_work
            + if difficulty == 0 {
                10
            } else {
                difficulty as u128
            },
    };
    Block {
        header,
        transactions: txs,
    }
}

fn create_block_with_more_work(
    parent: &Block,
    height: u64,
    difficulty: u64,
    total_work: u128,
) -> Block {
    let mut height_bytes = [0u8; 8];
    height_bytes.copy_from_slice(&height.to_le_bytes());
    // Use a different timestamp to ensure uniqueness
    let unique_id =
        (parent.header.timestamp + height + 2000 + parent.header.hash()[0] as u64) as u8; // Add 2000 to make it different
    let mut unique_script = [0u8; 20];
    unique_script[0] = unique_id;
    unique_script[1..5].copy_from_slice(&height.to_le_bytes()[0..4]);
    unique_script[5..9].copy_from_slice(&(parent.header.timestamp + 2000).to_le_bytes()[0..4]); // Different timestamp

    let coinbase_tx = Transaction::new(
        1,
        vec![Input::new([0; 32], 0xffffffff, vec![])],
        vec![Output::new(
            test_chain_config().block_subsidy(height),
            QDWScript::new(unique_script),
            height,
            true,
        )],
        0,
    );
    let txs = vec![coinbase_tx];
    let header = BlockHeader {
        version: 1,
        previous_hash: parent.header.hash(),
        merkle_root: ParMerkleTree::calculate_merkle_root(&txs),
        timestamp: parent.header.timestamp + 1800, // Different timestamp (1800 instead of 600)
        difficulty,
        nonce: 0,
        height,
        total_work, // Use the provided total work
    };
    Block {
        header,
        transactions: txs,
    }
}

fn verify_utxo_exists(utxo_set: &UTXOSet, block: &Block, output_index: u32, message: &str) {
    let tx_hash = block.transactions[0].hash();
    let mut txid_array = [0u8; 32];
    txid_array.copy_from_slice(&tx_hash);
    let utxo_key = UTXOKey {
        txid: txid_array,
        index: output_index,
    };

    match utxo_set.get_output(&utxo_key) {
        Ok(Some(_)) => println!("{}", message),
        Ok(None) => panic!("{} - UTXO not found", message),
        Err(e) => panic!("{} - Error: {:?}", message, e),
    }
}

fn verify_utxo_not_exists(utxo_set: &UTXOSet, block: &Block, output_index: u32, message: &str) {
    let tx_hash = block.transactions[0].hash();
    let mut txid_array = [0u8; 32];
    txid_array.copy_from_slice(&tx_hash);
    let utxo_key = UTXOKey {
        txid: txid_array,
        index: output_index,
    };

    match utxo_set.get_output(&utxo_key) {
        Ok(None) => println!("{}", message),
        Ok(Some(_)) => panic!("{} - UTXO should not exist", message),
        Err(e) => panic!("{} - Error: {:?}", message, e),
    }
}
