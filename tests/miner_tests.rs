use blockchain_rs::core::blockchain::chain::Blockchain;
use blockchain_rs::core::blockchain::{Block, BlockHeader};
use blockchain_rs::core::mempool_lmdb::Mempool;
use blockchain_rs::core::transactions::transaction::Transaction;
use blockchain_rs::core::utils::merkle_tree::ParMerkleTree;
use blockchain_rs::core::utxo_set_lmdb::UTXOSet;
use blockchain_rs::mining::{ProofOfWork, TestProofOfWork};
use blockchain_rs::signatures::{Signature, TestSignature};
use blockchain_rs::test_utils::blockchain::test_chain_config;
use blockchain_rs::wallet::address::Address;
use std::sync::Arc;
use tempfile::TempDir;

#[test]
fn test_proof_of_work_validation() {
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let utxoset_path = temp_dir.path().to_str().unwrap();
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let mempool_path = temp_dir.path().to_str().unwrap();
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let blockchain_path = temp_dir.path().to_str().unwrap();

    // Create mempool with proper provider type
    let _mempool: Mempool<TestSignature> =
        Mempool::new(mempool_path, 100, Arc::new(test_chain_config())).unwrap();
    let utxo_set = Arc::new(UTXOSet::new(utxoset_path).unwrap());
    let mut genesis_block = test_chain_config().genesis_block;
    genesis_block.header.difficulty = 1;
    let blockchain =
        Blockchain::<TestSignature, TestProofOfWork>::new(genesis_block, utxo_set, blockchain_path)
            .unwrap();

    // Test that we can mine a block using the ProofOfWork algorithm directly
    let key = blockchain
        .get_key_block_hash(1)
        .unwrap_or_else(|| vec![0; 32]);

    // Create a proper block for testing (not reusing genesis)
    let miner_keypair = TestSignature::keygen();
    let block_height = 1;
    let subsidy = test_chain_config().block_subsidy(block_height);
    let coinbase_tx = Transaction::create_coinbase_transaction(
        Address::from_pubkey(&TestSignature::public_key_to_bytes(&miner_keypair.0))
            .expect("Failed to create miner address"),
        block_height,
        0, // no fees
        subsidy,
        b"test mining",
    );

    let transactions = vec![coinbase_tx];
    let merkle_root = ParMerkleTree::calculate_merkle_root(&transactions);

    let test_block = Block {
        header: BlockHeader {
            previous_hash: blockchain.tip_hash.clone(),
            merkle_root,
            timestamp: chrono::Utc::now().timestamp_millis() as u64,
            nonce: 0,
            height: block_height,
            difficulty: 1,
            version: 0,
            total_work: 0,
        },
        transactions,
    };

    // Mine the block using TestProofOfWork
    let mined_block = TestProofOfWork::mine_block(test_block, &key).unwrap();

    // Validate the block using TestProofOfWork
    let validation_result = TestProofOfWork::validate_proof_of_work(&mined_block, &key);
    assert!(
        validation_result.is_ok(),
        "Block should validate with TestProofOfWork"
    );

    // Also verify the block can be added to the blockchain
    let mut test_blockchain = blockchain;
    let add_result = test_blockchain.add_block(mined_block);
    if let Err(e) = &add_result {
        println!("Failed to add block to blockchain: {:?}", e);
    }
    assert!(
        add_result.is_ok(),
        "Block should be added to blockchain successfully"
    );
}

#[test]
fn test_mining_chain_of_blocks_with_pow() {
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let utxoset_path = temp_dir.path().to_str().unwrap();
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let mempool_path = temp_dir.path().to_str().unwrap();
    let _mempool: Mempool<TestSignature> =
        Mempool::new(mempool_path, 100, Arc::new(test_chain_config())).unwrap();
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let blockchain_path = temp_dir.path().to_str().unwrap();
    let utxo_set = Arc::new(UTXOSet::new(utxoset_path).unwrap());
    let mut genesis_block = test_chain_config().genesis_block;
    genesis_block.header.difficulty = 3;
    let mut blockchain =
        Blockchain::<TestSignature, TestProofOfWork>::new(genesis_block, utxo_set, blockchain_path)
            .unwrap();

    const NUM_BLOCKS: usize = 3;
    let miner_keypair = TestSignature::keygen();

    for i in 1..=NUM_BLOCKS {
        // Create a proper block for this height
        let block_height = i as u64;
        let subsidy = test_chain_config().block_subsidy(block_height);
        let coinbase_tx = Transaction::create_coinbase_transaction(
            Address::from_pubkey(&TestSignature::public_key_to_bytes(&miner_keypair.0))
                .expect("Failed to create miner address"),
            block_height,
            0, // no fees
            subsidy,
            b"test mining",
        );

        let transactions = vec![coinbase_tx];
        let merkle_root = ParMerkleTree::calculate_merkle_root(&transactions);

        let test_block = Block {
            header: BlockHeader {
                previous_hash: blockchain.tip_hash.clone(),
                merkle_root,
                timestamp: chrono::Utc::now().timestamp_millis() as u64,
                nonce: 0,
                height: block_height,
                difficulty: 3,
                version: 0,
                total_work: 0,
            },
            transactions,
        };

        // Mine the block using TestProofOfWork
        let key = blockchain
            .get_key_block_hash(test_block.header.height)
            .unwrap_or_else(|| vec![0; 32]);

        let mined_block = TestProofOfWork::mine_block(test_block, &key).unwrap();

        // Validate the block using TestProofOfWork
        let validation_result = TestProofOfWork::validate_proof_of_work(&mined_block, &key);
        assert!(
            validation_result.is_ok(),
            "Block should validate with TestProofOfWork"
        );

        // Add block to blockchain
        let add_result = blockchain.add_block(mined_block.clone());
        if let Err(e) = &add_result {
            println!("Failed to add block {} to blockchain: {:?}", i, e);
        }
        add_result.unwrap();
    }
    assert_eq!(
        blockchain.len(),
        (NUM_BLOCKS + 1) as u64,
        "Incorrect number of blocks in the chain"
    );
}

#[test]
fn test_proof_of_work() {
    // Test that TestProofOfWork can validate blocks
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let utxoset_path = temp_dir.path().to_str().unwrap();
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let mempool_path = temp_dir.path().to_str().unwrap();
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let blockchain_path = temp_dir.path().to_str().unwrap();

    let _mempool: Mempool<TestSignature> =
        Mempool::new(mempool_path, 100, Arc::new(test_chain_config())).unwrap();
    let utxo_set = Arc::new(UTXOSet::new(utxoset_path).unwrap());
    let mut genesis_block = test_chain_config().genesis_block;
    genesis_block.header.difficulty = 1;
    let blockchain =
        Blockchain::<TestSignature, TestProofOfWork>::new(genesis_block, utxo_set, blockchain_path)
            .unwrap();

    let key = blockchain
        .get_key_block_hash(1)
        .unwrap_or_else(|| vec![0; 32]);

    // Create a proper block for testing
    let miner_keypair = TestSignature::keygen();
    let block_height = 1;
    let subsidy = test_chain_config().block_subsidy(block_height);
    let coinbase_tx = Transaction::create_coinbase_transaction(
        Address::from_pubkey(&TestSignature::public_key_to_bytes(&miner_keypair.0))
            .expect("Failed to create miner address"),
        block_height,
        0, // no fees
        subsidy,
        b"test mining",
    );

    let transactions = vec![coinbase_tx];
    let merkle_root = ParMerkleTree::calculate_merkle_root(&transactions);

    let test_block = Block {
        header: BlockHeader {
            previous_hash: blockchain.tip_hash.clone(),
            merkle_root,
            timestamp: chrono::Utc::now().timestamp_millis() as u64,
            nonce: 0,
            height: block_height,
            difficulty: 1,
            version: 0,
            total_work: 0,
        },
        transactions,
    };

    // Mine the block using TestProofOfWork
    let mined_block = TestProofOfWork::mine_block(test_block, &key).unwrap();

    // Validate the block using TestProofOfWork
    let validation_result = TestProofOfWork::validate_proof_of_work(&mined_block, &key);
    assert!(
        validation_result.is_ok(),
        "Block should validate with TestProofOfWork"
    );
}

#[test]
fn test_difficulty_oscillation_scenarios() {
    // This test checks for classic difficulty oscillation problems that can occur in PoW chains
    // We use TestProofOfWork to make it fast, but the difficulty adjustment logic is the same

    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let utxoset_path = temp_dir.path().to_str().unwrap();
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let mempool_path = temp_dir.path().to_str().unwrap();
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let blockchain_path = temp_dir.path().to_str().unwrap();

    let _mempool: Mempool<TestSignature> =
        Mempool::new(mempool_path, 100, Arc::new(test_chain_config())).unwrap();
    let utxo_set = Arc::new(UTXOSet::new(utxoset_path).unwrap());
    let mut genesis_block = test_chain_config().genesis_block;
    genesis_block.header.difficulty = 100; // Start with reasonable difficulty
    let mut blockchain =
        Blockchain::<TestSignature, TestProofOfWork>::new(genesis_block, utxo_set, blockchain_path)
            .unwrap();

    let miner_keypair = TestSignature::keygen();

    // Test 1: Rapid mining causing difficulty spike
    println!("Test 1: Rapid mining (every 1 second) - should increase difficulty");
    // Start from genesis timestamp and increment from there
    let genesis_timestamp = blockchain.get_tip_block().unwrap().header.timestamp;
    let mut current_timestamp = genesis_timestamp + 1000; // Start 1 second after genesis

    // Mine blocks rapidly (every 1 second) for one retarget interval
    for i in 1..=720 {
        let block_height = i as u64;
        let subsidy = test_chain_config().block_subsidy(block_height);
        let coinbase_tx = Transaction::create_coinbase_transaction(
            Address::from_pubkey(&TestSignature::public_key_to_bytes(&miner_keypair.0))
                .expect("Failed to create miner address"),
            block_height,
            0,
            subsidy,
            b"rapid mining test",
        );

        let transactions = vec![coinbase_tx];
        let merkle_root = ParMerkleTree::calculate_merkle_root(&transactions);

        let test_block = Block {
            header: BlockHeader {
                previous_hash: blockchain.tip_hash.clone(),
                merkle_root,
                timestamp: current_timestamp,
                nonce: 0,
                height: block_height,
                difficulty: blockchain.get_next_block_difficulty().unwrap(),
                version: 0,
                total_work: 0,
            },
            transactions,
        };

        let key = blockchain
            .get_key_block_hash(test_block.header.height)
            .unwrap_or_else(|| vec![0; 32]);

        let mined_block = TestProofOfWork::mine_block(test_block, &key).unwrap();
        blockchain.add_block(mined_block).unwrap();

        // Increment timestamp by 1 second (very fast mining)
        current_timestamp += 1000;
    }

    let difficulty_after_rapid = blockchain.get_current_difficulty();
    println!("Difficulty after rapid mining: {}", difficulty_after_rapid);
    assert!(
        difficulty_after_rapid > 100,
        "Difficulty should increase after rapid mining"
    );

    // Test 2: Slow mining causing difficulty drop
    println!("Test 2: Slow mining (every 20 minutes) - should decrease difficulty");

    // Mine blocks slowly (every 20 minutes) for another retarget interval
    for i in 721..=1440 {
        let block_height = i as u64;
        let subsidy = test_chain_config().block_subsidy(block_height);
        let coinbase_tx = Transaction::create_coinbase_transaction(
            Address::from_pubkey(&TestSignature::public_key_to_bytes(&miner_keypair.0))
                .expect("Failed to create miner address"),
            block_height,
            0,
            subsidy,
            b"slow mining test",
        );

        let transactions = vec![coinbase_tx];
        let merkle_root = ParMerkleTree::calculate_merkle_root(&transactions);

        let test_block = Block {
            header: BlockHeader {
                previous_hash: blockchain.tip_hash.clone(),
                merkle_root,
                timestamp: current_timestamp,
                nonce: 0,
                height: block_height,
                difficulty: blockchain.get_next_block_difficulty().unwrap(),
                version: 0,
                total_work: 0,
            },
            transactions,
        };

        let key = blockchain
            .get_key_block_hash(test_block.header.height)
            .unwrap_or_else(|| vec![0; 32]);

        let mined_block = TestProofOfWork::mine_block(test_block, &key).unwrap();
        blockchain.add_block(mined_block).unwrap();

        // Increment timestamp by 20 minutes (very slow mining)
        current_timestamp += 20 * 60 * 1000;
    }

    let difficulty_after_slow = blockchain.get_current_difficulty();
    println!("Difficulty after slow mining: {}", difficulty_after_slow);
    assert!(
        difficulty_after_slow < difficulty_after_rapid,
        "Difficulty should decrease after slow mining"
    );

    // Test 3: Oscillation between fast and slow mining
    println!("Test 3: Oscillation between fast and slow mining - check for stability");

    let mut difficulties = Vec::new();

    // Mine alternating fast and slow blocks for several retarget intervals
    for retarget_cycle in 0..3 {
        let start_height = 1441 + (retarget_cycle * 720);
        let end_height = start_height + 719;

        // First half: fast mining
        for i in start_height..start_height + 360 {
            let block_height = i as u64;
            let subsidy = test_chain_config().block_subsidy(block_height);
            let coinbase_tx = Transaction::create_coinbase_transaction(
                Address::from_pubkey(&TestSignature::public_key_to_bytes(&miner_keypair.0))
                    .expect("Failed to create miner address"),
                block_height,
                0,
                subsidy,
                b"oscillation test fast",
            );

            let transactions = vec![coinbase_tx];
            let merkle_root = ParMerkleTree::calculate_merkle_root(&transactions);

            let test_block = Block {
                header: BlockHeader {
                    previous_hash: blockchain.tip_hash.clone(),
                    merkle_root,
                    timestamp: current_timestamp,
                    nonce: 0,
                    height: block_height,
                    difficulty: blockchain.get_next_block_difficulty().unwrap(),
                    version: 0,
                    total_work: 0,
                },
                transactions,
            };

            let key = blockchain
                .get_key_block_hash(test_block.header.height)
                .unwrap_or_else(|| vec![0; 32]);

            let mined_block = TestProofOfWork::mine_block(test_block, &key).unwrap();
            blockchain.add_block(mined_block).unwrap();

            // Fast mining: 30 seconds
            current_timestamp += 30 * 1000;
        }

        // Second half: slow mining
        for i in start_height + 360..=end_height {
            let block_height = i as u64;
            let subsidy = test_chain_config().block_subsidy(block_height);
            let coinbase_tx = Transaction::create_coinbase_transaction(
                Address::from_pubkey(&TestSignature::public_key_to_bytes(&miner_keypair.0))
                    .expect("Failed to create miner address"),
                block_height,
                0,
                subsidy,
                b"oscillation test slow",
            );

            let transactions = vec![coinbase_tx];
            let merkle_root = ParMerkleTree::calculate_merkle_root(&transactions);

            let test_block = Block {
                header: BlockHeader {
                    previous_hash: blockchain.tip_hash.clone(),
                    merkle_root,
                    timestamp: current_timestamp,
                    nonce: 0,
                    height: block_height,
                    difficulty: blockchain.get_next_block_difficulty().unwrap(),
                    version: 0,
                    total_work: 0,
                },
                transactions,
            };

            let key = blockchain
                .get_key_block_hash(test_block.header.height)
                .unwrap_or_else(|| vec![0; 32]);

            let mined_block = TestProofOfWork::mine_block(test_block, &key).unwrap();
            blockchain.add_block(mined_block).unwrap();

            // Slow mining: 30 minutes
            current_timestamp += 30 * 60 * 1000;
        }

        difficulties.push(blockchain.get_current_difficulty());
        println!(
            "Difficulty after oscillation cycle {}: {}",
            retarget_cycle + 1,
            difficulties.last().unwrap()
        );
    }

    // Test 4: Extreme difficulty oscillation (attack scenario)
    println!("Test 4: Extreme oscillation attack scenario");

    // Mine blocks extremely fast for one retarget interval
    let current_height = blockchain.len() as u64;
    for i in current_height..current_height + 720 {
        let block_height = i;
        let subsidy = test_chain_config().block_subsidy(block_height);
        let coinbase_tx = Transaction::create_coinbase_transaction(
            Address::from_pubkey(&TestSignature::public_key_to_bytes(&miner_keypair.0))
                .expect("Failed to create miner address"),
            block_height,
            0,
            subsidy,
            b"extreme oscillation test",
        );

        let transactions = vec![coinbase_tx];
        let merkle_root = ParMerkleTree::calculate_merkle_root(&transactions);

        let test_block = Block {
            header: BlockHeader {
                previous_hash: blockchain.tip_hash.clone(),
                merkle_root,
                timestamp: current_timestamp,
                nonce: 0,
                height: block_height,
                difficulty: blockchain.get_next_block_difficulty().unwrap(),
                version: 0,
                total_work: 0,
            },
            transactions,
        };

        let key = blockchain
            .get_key_block_hash(test_block.header.height)
            .unwrap_or_else(|| vec![0; 32]);

        let mined_block = TestProofOfWork::mine_block(test_block, &key).unwrap();
        blockchain.add_block(mined_block).unwrap();

        // Extremely fast mining: 100ms
        current_timestamp += 100;
    }

    let extreme_difficulty = blockchain.get_current_difficulty();
    println!(
        "Difficulty after extreme oscillation: {}",
        extreme_difficulty
    );

    // Test 5: Check for reasonable difficulty bounds
    println!("Test 5: Checking difficulty bounds");

    // Difficulty should never be 0 (which would allow any hash)
    assert!(extreme_difficulty > 0, "Difficulty should never be 0");

    // Difficulty should not be unreasonably high (prevent overflow attacks)
    assert!(
        extreme_difficulty < u64::MAX / 1000,
        "Difficulty should not be unreasonably high"
    );

    // Test 6: Verify difficulty adjustment timing and oscillation
    println!("Test 6: Verifying difficulty adjustment timing and oscillation");

    // Check that difficulty changes at retarget intervals and can go both up and down
    let mut last_difficulty = blockchain.get_current_difficulty();
    let mut difficulty_changes = 0;
    let mut difficulty_increases = 0;
    let mut difficulty_decreases = 0;

    println!("Starting timing test at height: {}", blockchain.len());
    println!("Current difficulty: {}", last_difficulty);

    let current_height = blockchain.len();
    // Mine blocks to hit multiple retarget intervals to test oscillation
    let blocks_needed = 1440; // Mine 2 full retarget intervals to see oscillation
    println!(
        "Mining {} blocks to test difficulty oscillation",
        blocks_needed
    );

    // First phase: Mine blocks very fast to increase difficulty
    println!("Phase 1: Mining blocks very fast (100ms intervals) to increase difficulty");
    // Continue from the last block's timestamp to maintain continuity
    let mut block_timestamp = blockchain.get_tip_block().unwrap().header.timestamp + 100;

    for i in current_height..current_height + 720 {
        let block_height = i;
        let subsidy = test_chain_config().block_subsidy(block_height);
        let coinbase_tx = Transaction::create_coinbase_transaction(
            Address::from_pubkey(&TestSignature::public_key_to_bytes(&miner_keypair.0))
                .expect("Failed to create miner address"),
            block_height,
            0,
            subsidy,
            b"timing test",
        );

        let transactions = vec![coinbase_tx];
        let merkle_root = ParMerkleTree::calculate_merkle_root(&transactions);

        let test_block = Block {
            header: BlockHeader {
                previous_hash: blockchain.tip_hash.clone(),
                merkle_root,
                timestamp: block_timestamp,
                nonce: 0,
                height: block_height,
                difficulty: blockchain.get_next_block_difficulty().unwrap(),
                version: 0,
                total_work: 0,
            },
            transactions,
        };

        let key = blockchain
            .get_key_block_hash(test_block.header.height)
            .unwrap_or_else(|| vec![0; 32]);

        let mined_block = TestProofOfWork::mine_block(test_block, &key).unwrap();
        blockchain.add_block(mined_block).unwrap();

        // Extremely fast mining: only 100ms between blocks (instead of 10 minutes)
        // This should create a much larger timespan difference
        block_timestamp += 100; // 100ms between blocks

        let current_difficulty = blockchain.get_current_difficulty();
        if current_difficulty != last_difficulty {
            difficulty_changes += 1;
            if current_difficulty > last_difficulty {
                difficulty_increases += 1;
                println!(
                    "Difficulty INCREASED at height {}: {} -> {}",
                    block_height, last_difficulty, current_difficulty
                );
            } else {
                difficulty_decreases += 1;
                println!(
                    "Difficulty DECREASED at height {}: {} -> {}",
                    block_height, last_difficulty, current_difficulty
                );
            }
            last_difficulty = current_difficulty;
        }

        // Log every 100th block to see progress
        if i % 100 == 0 {
            println!(
                "Block {}: height={}, difficulty={}",
                i, block_height, current_difficulty
            );
        }

        // Check if this should be a retarget block and log difficulty changes
        if block_height % 720 == 0 {
            let difficulty_after = blockchain.get_current_difficulty();
            if difficulty_after != last_difficulty {
                difficulty_changes += 1;
                if difficulty_after > last_difficulty {
                    difficulty_increases += 1;
                    println!(
                        "RETARGET: Block {} - difficulty INCREASED from {} to {}",
                        block_height, last_difficulty, difficulty_after
                    );
                } else {
                    difficulty_decreases += 1;
                    println!(
                        "RETARGET: Block {} - difficulty DECREASED from {} to {}",
                        block_height, last_difficulty, difficulty_after
                    );
                }
                last_difficulty = difficulty_after;
            } else {
                println!(
                    "RETARGET: Block {} - difficulty unchanged at {}",
                    block_height, difficulty_after
                );
            }
        }
    }

    // Second phase: Mine blocks very slowly to decrease difficulty
    println!("Phase 2: Mining blocks very slowly (20 minute intervals) to decrease difficulty");
    for i in current_height + 720..current_height + blocks_needed {
        let block_height = i;
        let subsidy = test_chain_config().block_subsidy(block_height);
        let coinbase_tx = Transaction::create_coinbase_transaction(
            Address::from_pubkey(&TestSignature::public_key_to_bytes(&miner_keypair.0))
                .expect("Failed to create miner address"),
            block_height,
            0,
            subsidy,
            b"timing test slow",
        );

        let transactions = vec![coinbase_tx];
        let merkle_root = ParMerkleTree::calculate_merkle_root(&transactions);

        let test_block = Block {
            header: BlockHeader {
                previous_hash: blockchain.tip_hash.clone(),
                merkle_root,
                timestamp: block_timestamp,
                nonce: 0,
                height: block_height,
                difficulty: blockchain.get_next_block_difficulty().unwrap(),
                version: 0,
                total_work: 0,
            },
            transactions,
        };

        let key = blockchain
            .get_key_block_hash(test_block.header.height)
            .unwrap_or_else(|| vec![0; 32]);

        let mined_block = TestProofOfWork::mine_block(test_block, &key).unwrap();
        blockchain.add_block(mined_block).unwrap();

        // Very slow mining: 20 minutes between blocks (instead of 10 minutes)
        // This should create a large timespan difference to decrease difficulty
        block_timestamp += 20 * 60 * 1000; // 20 minutes

        let current_difficulty = blockchain.get_current_difficulty();
        if current_difficulty != last_difficulty {
            difficulty_changes += 1;
            if current_difficulty > last_difficulty {
                difficulty_increases += 1;
                println!(
                    "Difficulty INCREASED at height {}: {} -> {}",
                    block_height, last_difficulty, current_difficulty
                );
            } else {
                difficulty_decreases += 1;
                println!(
                    "Difficulty DECREASED at height {}: {} -> {}",
                    block_height, last_difficulty, current_difficulty
                );
            }
            last_difficulty = current_difficulty;
        }

        // Log every 100th block to see progress
        if i % 100 == 0 {
            println!(
                "Block {}: height={}, difficulty={}",
                i, block_height, current_difficulty
            );
        }

        // Check if this should be a retarget block and log difficulty changes
        if block_height % 720 == 0 {
            let difficulty_after = blockchain.get_current_difficulty();
            if difficulty_after != last_difficulty {
                difficulty_changes += 1;
                if difficulty_after > last_difficulty {
                    difficulty_increases += 1;
                    println!(
                        "RETARGET: Block {} - difficulty INCREASED from {} to {}",
                        block_height, last_difficulty, difficulty_after
                    );
                } else {
                    difficulty_decreases += 1;
                    println!(
                        "RETARGET: Block {} - difficulty DECREASED from {} to {}",
                        block_height, last_difficulty, difficulty_after
                    );
                }
                last_difficulty = difficulty_after;
            } else {
                println!(
                    "RETARGET: Block {} - difficulty unchanged at {}",
                    block_height, difficulty_after
                );
            }
        }
    }

    // Verify we have both difficulty increases and decreases
    println!("Difficulty changes summary:");
    println!("  Total changes: {}", difficulty_changes);
    println!("  Increases: {}", difficulty_increases);
    println!("  Decreases: {}", difficulty_decreases);

    // Should have at least 2 difficulty changes (one increase, one decrease)
    assert!(
        difficulty_changes >= 2,
        "Should have at least 2 difficulty changes to test oscillation"
    );
    assert!(
        difficulty_increases >= 1,
        "Should have at least 1 difficulty increase"
    );
    assert!(
        difficulty_decreases >= 1,
        "Should have at least 1 difficulty decrease"
    );

    println!("All difficulty oscillation tests passed!");
    println!("Final difficulty: {}", blockchain.get_current_difficulty());
    println!("Total blocks mined: {}", blockchain.len());
}
