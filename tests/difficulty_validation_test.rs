use blockchain_rs::core::blockchain::block::{Block, BlockHeader};
use blockchain_rs::core::blockchain::chain::Blockchain;
use blockchain_rs::core::transactions::transaction::{Input, Output, QDWScript, Transaction};
use blockchain_rs::core::utils::merkle_tree::ParMerkleTree;
use blockchain_rs::core::utxo_set_lmdb::UTXOSet;
use blockchain_rs::mining::TestProofOfWork;
use blockchain_rs::signatures::TestSignature;
use blockchain_rs::test_utils::blockchain::test_chain_config;
use std::sync::Arc;
use tempfile::TempDir;

#[test]
fn test_reject_block_with_wrong_difficulty() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join("test_db");
    let db_path_str = db_path.to_str().unwrap();

    // Create genesis block with difficulty 100
    let genesis_difficulty = 100u64;
    let genesis_coinbase = Transaction::new(
        1,
        vec![Input::new([0; 32], 0xffffffff, vec![])],
        vec![Output::new(
            test_chain_config().block_subsidy(0),
            QDWScript::new([1u8; 20]),
            0,
            true,
        )],
        0,
    );

    let genesis_header = BlockHeader {
        version: 1,
        previous_hash: vec![0; 32],
        merkle_root: ParMerkleTree::calculate_merkle_root(std::slice::from_ref(&genesis_coinbase)),
        timestamp: 1000,
        difficulty: genesis_difficulty,
        nonce: 0,
        height: 0,
        total_work: 0,
    };

    let genesis_block = Block {
        header: genesis_header,
        transactions: vec![genesis_coinbase],
    };

    let utxo_set = Arc::new(UTXOSet::new(db_path_str).unwrap());
    let mut blockchain: Blockchain<TestSignature, TestProofOfWork> =
        Blockchain::new(genesis_block.clone(), utxo_set.clone(), db_path_str).unwrap();

    // Create a block with the CORRECT difficulty
    let correct_coinbase = Transaction::new(
        1,
        vec![Input::new([0; 32], 0xffffffff, vec![])],
        vec![Output::new(
            test_chain_config().block_subsidy(1),
            QDWScript::new([2u8; 20]),
            1,
            true,
        )],
        0,
    );

    let correct_block_header = BlockHeader {
        version: 1,
        previous_hash: genesis_block.header.hash(),
        merkle_root: ParMerkleTree::calculate_merkle_root(std::slice::from_ref(&correct_coinbase)),
        timestamp: 2000,
        difficulty: genesis_difficulty, // Correct: same as parent since not at retarget interval
        nonce: 0,
        height: 1,
        total_work: genesis_block.header.total_work + (genesis_difficulty as u128),
    };

    let correct_block = Block {
        header: correct_block_header,
        transactions: vec![correct_coinbase],
    };

    // This should succeed
    let result = blockchain.add_block(correct_block);
    assert!(
        result.is_ok(),
        "Block with correct difficulty should be accepted: {:?}",
        result
    );

    // Now create a block with INCORRECT difficulty (too low)
    let wrong_difficulty = 1u64; // Trying to cheat with easy difficulty
    let wrong_coinbase = Transaction::new(
        1,
        vec![Input::new([0; 32], 0xffffffff, vec![])],
        vec![Output::new(
            test_chain_config().block_subsidy(2),
            QDWScript::new([3u8; 20]),
            2,
            true,
        )],
        0,
    );

    let tip_block = blockchain.get_tip_block().unwrap();
    let wrong_block_header = BlockHeader {
        version: 1,
        previous_hash: tip_block.header.hash(),
        merkle_root: ParMerkleTree::calculate_merkle_root(std::slice::from_ref(&wrong_coinbase)),
        timestamp: 3000,
        difficulty: wrong_difficulty, // WRONG: should be 100, not 1
        nonce: 0,
        height: 2,
        total_work: tip_block.header.total_work + (wrong_difficulty as u128),
    };

    let wrong_block = Block {
        header: wrong_block_header,
        transactions: vec![wrong_coinbase],
    };

    // This should FAIL - the critical security fix
    let result = blockchain.add_block(wrong_block);
    assert!(
        result.is_err(),
        "Block with incorrect difficulty should be REJECTED"
    );

    let error_msg = result.unwrap_err();
    assert!(
        error_msg.contains("Invalid block difficulty"),
        "Error message should mention invalid difficulty. Got: {}",
        error_msg
    );
    assert!(
        error_msg.contains("Expected 100"),
        "Error message should mention expected difficulty of 100. Got: {}",
        error_msg
    );
    assert!(
        error_msg.contains("got 1"),
        "Error message should mention received difficulty of 1. Got: {}",
        error_msg
    );

    println!(
        "Test passed! Block with wrong difficulty was correctly rejected: {}",
        error_msg
    );
}

#[test]
fn test_reject_block_with_high_difficulty_when_low_expected() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join("test_db2");
    let db_path_str = db_path.to_str().unwrap();

    // Create genesis block with difficulty 1 (easy)
    let genesis_difficulty = 1u64;
    let genesis_coinbase = Transaction::new(
        1,
        vec![Input::new([0; 32], 0xffffffff, vec![])],
        vec![Output::new(
            test_chain_config().block_subsidy(0),
            QDWScript::new([1u8; 20]),
            0,
            true,
        )],
        0,
    );

    let genesis_header = BlockHeader {
        version: 1,
        previous_hash: vec![0; 32],
        merkle_root: ParMerkleTree::calculate_merkle_root(std::slice::from_ref(&genesis_coinbase)),
        timestamp: 1000,
        difficulty: genesis_difficulty,
        nonce: 0,
        height: 0,
        total_work: 0,
    };

    let genesis_block = Block {
        header: genesis_header,
        transactions: vec![genesis_coinbase],
    };

    let utxo_set = Arc::new(UTXOSet::new(db_path_str).unwrap());
    let mut blockchain: Blockchain<TestSignature, TestProofOfWork> =
        Blockchain::new(genesis_block.clone(), utxo_set.clone(), db_path_str).unwrap();

    // Try to create a block with difficulty 1000 when it should be 1
    let high_difficulty = 1000u64;
    let wrong_coinbase = Transaction::new(
        1,
        vec![Input::new([0; 32], 0xffffffff, vec![])],
        vec![Output::new(
            test_chain_config().block_subsidy(1),
            QDWScript::new([2u8; 20]),
            1,
            true,
        )],
        0,
    );

    let wrong_block_header = BlockHeader {
        version: 1,
        previous_hash: genesis_block.header.hash(),
        merkle_root: ParMerkleTree::calculate_merkle_root(std::slice::from_ref(&wrong_coinbase)),
        timestamp: 2000,
        difficulty: high_difficulty, // WRONG: should be 1, not 1000
        nonce: 0,
        height: 1,
        total_work: genesis_block.header.total_work + (high_difficulty as u128),
    };

    let wrong_block = Block {
        header: wrong_block_header,
        transactions: vec![wrong_coinbase],
    };

    // This should FAIL
    let result = blockchain.add_block(wrong_block);
    assert!(
        result.is_err(),
        "Block with artificially high difficulty should be REJECTED"
    );

    let error_msg = result.unwrap_err();
    assert!(
        error_msg.contains("Invalid block difficulty"),
        "Error message should mention invalid difficulty. Got: {}",
        error_msg
    );

    println!(
        "Test passed! Block with artificially high difficulty was correctly rejected: {}",
        error_msg
    );
}

#[test]
fn test_difficulty_adjustment_at_retarget_interval() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join("test_db3");
    let db_path_str = db_path.to_str().unwrap();

    let genesis_difficulty = 100u64;
    let retarget_interval = 5u64;

    // Create genesis block
    let genesis_coinbase = Transaction::new(
        1,
        vec![Input::new([0; 32], 0xffffffff, vec![])],
        vec![Output::new(
            test_chain_config().block_subsidy(0),
            QDWScript::new([1u8; 20]),
            0,
            true,
        )],
        0,
    );

    let genesis_header = BlockHeader {
        version: 1,
        previous_hash: vec![0; 32],
        merkle_root: ParMerkleTree::calculate_merkle_root(std::slice::from_ref(&genesis_coinbase)),
        timestamp: 1000,
        difficulty: genesis_difficulty,
        nonce: 0,
        height: 0,
        total_work: 0,
    };

    let genesis_block = Block {
        header: genesis_header,
        transactions: vec![genesis_coinbase],
    };

    let utxo_set = Arc::new(UTXOSet::new(db_path_str).unwrap());
    let mut blockchain: Blockchain<TestSignature, TestProofOfWork> = Blockchain::new_with_retarget(
        genesis_block.clone(),
        utxo_set,
        db_path_str,
        retarget_interval,
    )
    .unwrap();

    // Add blocks 1-4 with the same difficulty
    for i in 1..retarget_interval {
        let coinbase = Transaction::new(
            1,
            vec![Input::new([0; 32], 0xffffffff, vec![])],
            vec![Output::new(
                test_chain_config().block_subsidy(i),
                QDWScript::new([i as u8; 20]),
                i,
                true,
            )],
            0,
        );

        let tip_block = blockchain.get_tip_block().unwrap();
        let block_header = BlockHeader {
            version: 1,
            previous_hash: tip_block.header.hash(),
            merkle_root: ParMerkleTree::calculate_merkle_root(std::slice::from_ref(&coinbase)),
            timestamp: 1000 + (i * 600), // 600 seconds per block
            difficulty: genesis_difficulty,
            nonce: 0,
            height: i,
            total_work: tip_block.header.total_work + (genesis_difficulty as u128),
        };

        let block = Block {
            header: block_header,
            transactions: vec![coinbase],
        };

        blockchain.add_block(block).unwrap();
    }

    // Block 5 is at the retarget interval
    // With 600s per block for 5 blocks (3000s actual), and 3000s ideal (5 * 600),
    // difficulty should remain approximately the same

    // Try to add block 5 with the WRONG difficulty (using old difficulty without adjustment)
    // The difficulty calculation will be checked
    let wrong_difficulty = genesis_difficulty * 2; // Pretend difficulty doubled

    let coinbase = Transaction::new(
        1,
        vec![Input::new([0; 32], 0xffffffff, vec![])],
        vec![Output::new(
            test_chain_config().block_subsidy(retarget_interval),
            QDWScript::new([retarget_interval as u8; 20]),
            retarget_interval,
            true,
        )],
        0,
    );

    let tip_block = blockchain.get_tip_block().unwrap();
    let wrong_block_header = BlockHeader {
        version: 1,
        previous_hash: tip_block.header.hash(),
        merkle_root: ParMerkleTree::calculate_merkle_root(std::slice::from_ref(&coinbase)),
        timestamp: 1000 + (retarget_interval * 600),
        difficulty: wrong_difficulty, // WRONG
        nonce: 0,
        height: retarget_interval,
        total_work: tip_block.header.total_work + (wrong_difficulty as u128),
    };

    let wrong_block = Block {
        header: wrong_block_header,
        transactions: vec![coinbase.clone()],
    };

    let result = blockchain.add_block(wrong_block);
    assert!(
        result.is_err(),
        "Block at retarget interval with incorrect difficulty should be REJECTED"
    );

    println!(
        "Test passed! Block at retarget interval with wrong difficulty was correctly rejected: {}",
        result.unwrap_err()
    );
}
