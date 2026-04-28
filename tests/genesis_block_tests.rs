use blockchain_rs::core::blockchain::chain::Blockchain;
use blockchain_rs::core::blockchain::store_lmdb::ChainStore;
use blockchain_rs::core::utxo_set_lmdb::UTXOSet;
use blockchain_rs::mining::TestProofOfWork;
use blockchain_rs::signatures::TestSignature;
use blockchain_rs::test_utils::blockchain::test_chain_config;
use std::sync::Arc;
use tempfile::TempDir;

type TestBlockchain = Blockchain<TestSignature, TestProofOfWork>;

fn test_genesis_block() -> blockchain_rs::core::blockchain::block::Block {
    test_chain_config().genesis_block
}

/// Test that demonstrates the genesis block orphan issue
#[test]
fn test_genesis_block_orphan_issue() {
    // Create temporary directories for testing
    let temp_dir = TempDir::new().unwrap();
    let chain_db_path = temp_dir.path().join("chain_store");
    let utxo_db_path = temp_dir.path().join("utxo_set");

    // Create the directories
    std::fs::create_dir_all(&chain_db_path).unwrap();
    std::fs::create_dir_all(&utxo_db_path).unwrap();

    // Create the genesis block
    let genesis_block = test_genesis_block();
    println!("Genesis block hash: {:x?}", genesis_block.header.hash());
    println!("Genesis block height: {}", genesis_block.header.height);

    // Create chain store and UTXO set
    let chain_store = Arc::new(ChainStore::open(chain_db_path.to_str().unwrap()).unwrap());
    let utxo_set = Arc::new(UTXOSet::new(utxo_db_path.to_str().unwrap()).unwrap());

    // Create blockchain with genesis block
    let config = Arc::new(test_chain_config());
    let mut blockchain =
        TestBlockchain::new_with_config(config, chain_store.clone(), utxo_set.clone()).unwrap();

    println!("Blockchain initialized successfully");
    println!("Blockchain tip height: {}", blockchain.tip_height);
    println!("Blockchain tip hash: {:x?}", blockchain.tip_hash);
    println!("Orphan blocks count: {}", blockchain.orphan_blocks.len());

    // Verify the genesis block is the current tip
    let tip_block = blockchain.get_tip_block().unwrap();
    assert_eq!(tip_block.header.height, 0);
    assert_eq!(tip_block.header.hash(), genesis_block.header.hash());

    // Now simulate receiving the same genesis block from the network
    println!("\n--- Simulating receiving genesis block from network ---");
    let network_genesis_block = genesis_block.clone();

    println!(
        "Network genesis block hash: {:x?}",
        network_genesis_block.header.hash()
    );
    println!("Current tip hash: {:x?}", blockchain.tip_hash);
    println!(
        "Hashes match: {}",
        network_genesis_block.header.hash() == blockchain.tip_hash
    );

    // This should NOT store the genesis block as an orphan
    let result = blockchain.add_block(network_genesis_block);

    println!("Add block result: {:?}", result);
    println!(
        "Orphan blocks count after: {}",
        blockchain.orphan_blocks.len()
    );

    // Print orphan blocks for debugging
    for (hash, meta) in &blockchain.orphan_blocks {
        println!(
            "Orphan block: height {}, hash {:x?}",
            meta.block.header.height, hash
        );
    }

    // The genesis block should NOT be stored as an orphan
    assert_eq!(
        blockchain.orphan_blocks.len(),
        0,
        "Genesis block should not be stored as orphan"
    );
    assert!(
        result.is_ok(),
        "Adding duplicate genesis block should succeed"
    );
}

/// Test the blockchain's duplicate block detection
#[test]
fn test_duplicate_block_detection() {
    // Create temporary directories for testing
    let temp_dir = TempDir::new().unwrap();
    let chain_db_path = temp_dir.path().join("chain_store");
    let utxo_db_path = temp_dir.path().join("utxo_set");

    // Create the directories
    std::fs::create_dir_all(&chain_db_path).unwrap();
    std::fs::create_dir_all(&utxo_db_path).unwrap();

    // Create the genesis block
    let genesis_block = test_genesis_block();

    // Create chain store and UTXO set
    let chain_store = Arc::new(ChainStore::open(chain_db_path.to_str().unwrap()).unwrap());
    let utxo_set = Arc::new(UTXOSet::new(utxo_db_path.to_str().unwrap()).unwrap());

    // Create blockchain with genesis block
    let config = Arc::new(test_chain_config());
    let mut blockchain =
        TestBlockchain::new_with_config(config, chain_store.clone(), utxo_set.clone()).unwrap();

    // Verify initial state
    assert_eq!(blockchain.tip_height, 0);
    assert_eq!(blockchain.orphan_blocks.len(), 0);

    // Try to add the same genesis block again
    let duplicate_genesis = genesis_block.clone();
    let result = blockchain.add_block(duplicate_genesis);

    // Should succeed without storing as orphan
    assert!(
        result.is_ok(),
        "Adding duplicate genesis block should succeed"
    );
    assert_eq!(
        blockchain.orphan_blocks.len(),
        0,
        "No orphan blocks should be created"
    );
    assert_eq!(blockchain.tip_height, 0, "Tip height should remain 0");
}

/// Test the blockchain validation of genesis block
#[test]
fn test_genesis_block_validation() {
    // Create temporary directories for testing
    let temp_dir = TempDir::new().unwrap();
    let chain_db_path = temp_dir.path().join("chain_store");
    let utxo_db_path = temp_dir.path().join("utxo_set");

    // Create the directories
    std::fs::create_dir_all(&chain_db_path).unwrap();
    std::fs::create_dir_all(&utxo_db_path).unwrap();

    // Create the genesis block
    let genesis_block = test_genesis_block();

    // Create chain store and UTXO set
    let chain_store = Arc::new(ChainStore::open(chain_db_path.to_str().unwrap()).unwrap());
    let utxo_set = Arc::new(UTXOSet::new(utxo_db_path.to_str().unwrap()).unwrap());

    // Create blockchain with genesis block
    let config = Arc::new(test_chain_config());
    let blockchain =
        TestBlockchain::new_with_config(config, chain_store.clone(), utxo_set.clone()).unwrap();

    println!("Blockchain initialized successfully");
    println!("Blockchain tip height: {}", blockchain.tip_height);
    println!("Blockchain tip hash: {:x?}", blockchain.tip_hash);

    // Test validation of the genesis block
    let validation_result = blockchain.validate_block(&genesis_block);
    println!("Genesis block validation result: {:?}", validation_result);

    // Genesis block should validate successfully
    assert!(
        validation_result.is_ok(),
        "Genesis block should validate successfully"
    );
}
