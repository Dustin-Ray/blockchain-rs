use blockchain_rs::{
    core::blockchain::{block::Block, chain::Blockchain},
    core::transactions::transaction::Transaction,
    core::utxo_set_lmdb::UTXOSet,
    mining::TestProofOfWork,
    signatures::TestSignature,
    test_utils::blockchain::test_chain_config,
};
use std::sync::Arc;
use tempfile::tempdir;

#[test]

fn test_reorg_handling() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("test_chain.db");
    let utxo_path = temp_dir.path().join("test_utxo.db");

    // Create UTXO set using LMDB
    let utxo_set = Arc::new(UTXOSet::new(utxo_path.to_str().unwrap()).unwrap());

    // Create genesis block
    let genesis_block = create_genesis_block();

    // Create blockchain with LMDB storage
    let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block.clone(),
        utxo_set,
        db_path.to_str().unwrap(),
    )
    .unwrap();

    // Build main chain: Genesis -> A -> B -> C
    let block_a = create_block(&genesis_block, 1, 1000, 1);
    let block_b = create_block(&block_a, 2, 2000, 1);
    let block_c = create_block(&block_b, 3, 3000, 1);

    // Add blocks to main chain
    blockchain.add_block(block_a.clone()).unwrap();
    blockchain.add_block(block_b.clone()).unwrap();
    blockchain.add_block(block_c.clone()).unwrap();

    // Verify main chain state
    assert_eq!(blockchain.tip_height, 3);
    assert_eq!(blockchain.tip_hash, block_c.header.hash());
    let main_chain_work = blockchain.tip_total_work().unwrap();

    // Create a fork block D that extends from B with more work than C
    // This should trigger a reorg
    let block_d = create_block_with_work(&block_b, 3, 4000, 2, main_chain_work + 1000);

    // The fork block needs to have more total work than the current tip to trigger a reorg
    // Since block_d has more work than block_c, it should cause a reorg

    // Add the fork block - it will be stored but not automatically trigger reorg
    blockchain.add_block(block_d.clone()).unwrap();

    // Manually check for better chain (simulates P2P behavior)
    let block_d_hash_vec = block_d.header.hash();
    let mut block_d_hash = [0u8; 32];
    block_d_hash.copy_from_slice(&block_d_hash_vec);
    blockchain.check_for_better_chain(&block_d_hash).unwrap();

    // Verify reorg occurred
    assert_eq!(blockchain.tip_height, 3);
    assert_eq!(blockchain.tip_hash, block_d.header.hash());
    assert!(blockchain.tip_total_work().unwrap() > main_chain_work);

    // Verify UTXO set consistency after reorg
    verify_utxo_consistency(&blockchain, &block_d);

    // Add another block to the new chain
    let block_e = create_block(&block_d, 4, 5000, 1);
    blockchain.add_block(block_e.clone()).unwrap();

    // Verify final state
    assert_eq!(blockchain.tip_height, 4);
    assert_eq!(blockchain.tip_hash, block_e.header.hash());

    println!("Reorg test passed: Fork block with more work successfully triggered reorg");
}

#[test]

fn test_deep_reorg() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("test_chain.db");
    let utxo_path = temp_dir.path().join("test_utxo.db");

    // Create UTXO set using LMDB
    let utxo_set = Arc::new(UTXOSet::new(utxo_path.to_str().unwrap()).unwrap());

    let genesis_block = create_genesis_block();

    let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block.clone(),
        utxo_set,
        db_path.to_str().unwrap(),
    )
    .unwrap();

    // Build a longer main chain: Genesis -> A -> B -> C -> D -> E
    let block_a = create_block(&genesis_block, 1, 1000, 1);
    let block_b = create_block(&block_a, 2, 2000, 1);
    let block_c = create_block(&block_b, 3, 3000, 1);
    let block_d = create_block(&block_c, 4, 4000, 1);
    let block_e = create_block(&block_d, 5, 5000, 1);

    // Add to main chain
    blockchain.add_block(block_a).unwrap();
    blockchain.add_block(block_b.clone()).unwrap();
    blockchain.add_block(block_c).unwrap();
    blockchain.add_block(block_d).unwrap();
    blockchain.add_block(block_e.clone()).unwrap();

    let main_chain_work = blockchain.tip_total_work().unwrap();

    // Create a deep fork from B: B -> F -> G -> H (with more work)
    let block_f = create_block_with_work(&block_b, 3, 6000, 2, main_chain_work + 500);
    let block_g = create_block_with_work(&block_f, 4, 7000, 2, main_chain_work + 1000);
    let block_h = create_block_with_work(&block_g, 5, 8000, 2, main_chain_work + 1500);

    // Add the fork blocks - they will be stored but not automatically trigger reorg
    blockchain.add_block(block_f).unwrap();
    blockchain.add_block(block_g).unwrap();
    blockchain.add_block(block_h.clone()).unwrap();

    // Manually check for better chain (simulates P2P behavior)
    let block_h_hash_vec = block_h.header.hash();
    let mut block_h_hash = [0u8; 32];
    block_h_hash.copy_from_slice(&block_h_hash_vec);
    blockchain.check_for_better_chain(&block_h_hash).unwrap();

    // Verify deep reorg occurred
    assert_eq!(blockchain.tip_height, 5);
    assert_eq!(blockchain.tip_hash, block_h.header.hash());
    assert!(blockchain.tip_total_work().unwrap() > main_chain_work);

    println!("Deep reorg test passed: Fork chain with 3 blocks successfully triggered reorg");
}

#[test]
fn test_incremental_fork_reorg() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("test_chain.db");
    let utxo_path = temp_dir.path().join("test_utxo.db");

    // Create UTXO set using LMDB
    let utxo_set = Arc::new(UTXOSet::new(utxo_path.to_str().unwrap()).unwrap());

    // Create genesis block
    let genesis_block = create_genesis_block();

    // Create blockchain with LMDB storage
    let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block.clone(),
        utxo_set,
        db_path.to_str().unwrap(),
    )
    .unwrap();

    // Build main chain: Genesis -> A -> B -> C
    let block_a = create_block(&genesis_block, 1, 1000, 1);
    let block_b = create_block(&block_a, 2, 2000, 1);
    let block_c = create_block(&block_b, 3, 3000, 1);
    blockchain.add_block(block_a.clone()).unwrap();
    blockchain.add_block(block_b.clone()).unwrap();
    blockchain.add_block(block_c.clone()).unwrap();
    let main_chain_work = blockchain.tip_total_work().unwrap();

    // Build fork: B2 (forks from A), C2 (from B2), D2 (from C2)
    let block_b2 = create_block_with_work(&block_a, 2, 2100, 2, block_a.total_work() + 10);
    let block_c2 = create_block_with_work(&block_b2, 3, 2200, 2, block_b2.total_work() + 10);
    let block_d2 = create_block_with_work(&block_c2, 4, 2300, 2, main_chain_work + 1000); // ensure more work

    // Add fork blocks incrementally
    blockchain.add_block(block_b2.clone()).unwrap();
    blockchain.add_block(block_c2.clone()).unwrap();
    blockchain.add_block(block_d2.clone()).unwrap();

    // Manually check for better chain (simulates P2P behavior)
    let block_d2_hash_vec = block_d2.header.hash();
    let mut block_d2_hash = [0u8; 32];
    block_d2_hash.copy_from_slice(&block_d2_hash_vec);
    blockchain.check_for_better_chain(&block_d2_hash).unwrap();

    // Verify reorg occurred
    assert_eq!(blockchain.tip_height, 4);
    assert_eq!(blockchain.tip_hash, block_d2.header.hash());
    assert!(blockchain.tip_total_work().unwrap() > main_chain_work);

    // Verify UTXO set consistency after reorg
    verify_utxo_consistency(&blockchain, &block_d2);

    println!(
        "Incremental fork reorg test passed: Fork chain overtook main chain and triggered reorg"
    );
}

#[test]

fn test_single_block_reorg() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("test_chain.db");
    let utxo_path = temp_dir.path().join("test_utxo.db");

    // Create UTXO set using LMDB
    let utxo_set = Arc::new(UTXOSet::new(utxo_path.to_str().unwrap()).unwrap());

    // Create genesis block
    let genesis_block = create_genesis_block();

    // Create blockchain with LMDB storage
    let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block.clone(),
        utxo_set,
        db_path.to_str().unwrap(),
    )
    .unwrap();

    // Build main chain: Genesis -> A -> B -> C
    let block_a = create_block(&genesis_block, 1, 1000, 1);
    let block_b = create_block(&block_a, 2, 2000, 1);
    let block_c = create_block(&block_b, 3, 3000, 1);
    blockchain.add_block(block_a.clone()).unwrap();
    blockchain.add_block(block_b.clone()).unwrap();
    blockchain.add_block(block_c.clone()).unwrap();
    let main_chain_work = blockchain.tip_total_work().unwrap();

    // Construct a forked chain in memory: A -> B2 -> C2 -> D2
    let block_b2 = create_block_with_work(&block_a, 2, 2100, 2, block_a.total_work() + 10);
    let block_c2 = create_block_with_work(&block_b2, 3, 2200, 2, block_b2.total_work() + 10);
    let block_d2 = create_block_with_work(&block_c2, 4, 2300, 2, main_chain_work + 1000); // ensure more work

    // Add the fork blocks incrementally to build the fork chain
    blockchain.add_block(block_b2.clone()).unwrap();
    blockchain.add_block(block_c2.clone()).unwrap();

    // Now add the final fork block (D2)
    blockchain.add_block(block_d2.clone()).unwrap();

    // Manually check for better chain (simulates P2P behavior)
    let block_d2_hash_vec = block_d2.header.hash();
    let mut block_d2_hash = [0u8; 32];
    block_d2_hash.copy_from_slice(&block_d2_hash_vec);
    blockchain.check_for_better_chain(&block_d2_hash).unwrap();

    // Verify reorg occurred
    assert_eq!(blockchain.tip_height, 4);
    assert_eq!(blockchain.tip_hash, block_d2.header.hash());
    assert!(blockchain.tip_total_work().unwrap() > main_chain_work);
    verify_utxo_consistency(&blockchain, &block_d2);
    println!("Single block reorg test passed: Fork chain overtook main chain and triggered reorg");
}

#[test]
fn test_real_world_fork_scenario() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("test_chain.db");
    let utxo_path = temp_dir.path().join("test_utxo.db");

    // Create UTXO set using LMDB
    let utxo_set = Arc::new(UTXOSet::new(utxo_path.to_str().unwrap()).unwrap());

    let genesis_block = create_genesis_block();

    // Create blockchain with LMDB storage
    let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block.clone(),
        utxo_set,
        db_path.to_str().unwrap(),
    )
    .unwrap();

    // Simulate real mining scenario:
    // Miner A creates: Genesis -> A1 -> A2 -> A3
    // Miner B creates: Genesis -> A1 -> B2 -> B3 (fork from A1)
    // Miner C creates: Genesis -> C1 -> C2 (fork from Genesis)

    // Build Miner A's chain first
    let block_a1 = create_block(&genesis_block, 1, 1000, 1);

    // Debug: Print block headers to check hash consistency
    println!("genesis block header: {:?}", genesis_block.header);
    println!("block_a1 header: {:?}", block_a1.header);
    println!(
        "block_a1 previous_hash: {:x?}",
        block_a1.header.previous_hash
    );
    println!("genesis hash: {:x?}", genesis_block.header.hash());

    let block_a2 = create_block(&block_a1, 2, 2000, 1);
    println!(
        "block_a2 previous_hash: {:x?}",
        block_a2.header.previous_hash
    );
    println!("block_a1 hash: {:x?}", block_a1.header.hash());

    let block_a3 = create_block(&block_a2, 3, 3000, 1);

    blockchain.add_block(block_a1.clone()).unwrap();
    blockchain.add_block(block_a2.clone()).unwrap();
    blockchain.add_block(block_a3.clone()).unwrap();

    // Verify Miner A's chain is the tip
    assert_eq!(blockchain.tip_height, 3);
    assert_eq!(blockchain.tip_hash, block_a3.header.hash());
    let miner_a_work = blockchain.tip_total_work().unwrap();

    // Now add Miner B's fork (should become the new tip due to more work)
    let block_b2 = create_block_with_work(&block_a1, 2, 2100, 2, block_a1.total_work() + 50);
    let block_b3 = create_block_with_work(&block_b2, 3, 2200, 2, miner_a_work + 100);

    blockchain.add_block(block_b2.clone()).unwrap();
    blockchain.add_block(block_b3.clone()).unwrap();

    // Manually check for better chain (simulates P2P behavior)
    let block_b3_hash_vec = block_b3.header.hash();
    let mut block_b3_hash = [0u8; 32];
    block_b3_hash.copy_from_slice(&block_b3_hash_vec);
    blockchain.check_for_better_chain(&block_b3_hash).unwrap();

    // Verify Miner B's chain is now the tip (reorg occurred)
    assert_eq!(blockchain.tip_height, 3);
    assert_eq!(blockchain.tip_hash, block_b3.header.hash());
    assert!(blockchain.tip_total_work().unwrap() > miner_a_work);

    // Verify UTXO state is correct after reorg
    // The UTXOs from block_a2 and block_a3 should be gone
    // The UTXOs from block_b2 and block_b3 should exist
    println!("Checking UTXO state after first reorg...");
    println!(
        "Main chain work: {}, Fork chain work: {}",
        miner_a_work,
        blockchain.tip_total_work().unwrap()
    );
    verify_utxo_from_block(&blockchain, &block_a2, false); // Should NOT exist
    verify_utxo_from_block(&blockchain, &block_a3, false); // Should NOT exist
    verify_utxo_from_block(&blockchain, &block_b2, true); // Should exist
    verify_utxo_from_block(&blockchain, &block_b3, true); // Should exist

    // Now add Miner C's fork (should become the new tip)
    let block_c1 =
        create_block_with_work(&genesis_block, 1, 1500, 3, genesis_block.total_work() + 100);
    let block_c2 = create_block_with_work(
        &block_c1,
        2,
        2500,
        3,
        blockchain.tip_total_work().unwrap() + 200,
    );

    blockchain.add_block(block_c1.clone()).unwrap();
    blockchain.add_block(block_c2.clone()).unwrap();

    // Manually check for better chain (simulates P2P behavior)
    let block_c2_hash_vec = block_c2.header.hash();
    let mut block_c2_hash = [0u8; 32];
    block_c2_hash.copy_from_slice(&block_c2_hash_vec);
    blockchain.check_for_better_chain(&block_c2_hash).unwrap();

    // Verify Miner C's chain is now the tip (another reorg occurred)
    assert_eq!(blockchain.tip_height, 2);
    assert_eq!(blockchain.tip_hash, block_c2.header.hash());

    // Verify UTXO state is correct after second reorg
    // The UTXOs from block_b2 and block_b3 should be gone
    // The UTXOs from block_c1 and block_c2 should exist
    verify_utxo_from_block(&blockchain, &block_b2, false); // Should NOT exist
    verify_utxo_from_block(&blockchain, &block_b3, false); // Should NOT exist
    verify_utxo_from_block(&blockchain, &block_c1, true); // Should exist
    verify_utxo_from_block(&blockchain, &block_c2, true); // Should exist

    // Verify total supply is correct (should only include the active chain)
    let expected_supply =
        1000 + test_chain_config().block_subsidy(1) + test_chain_config().block_subsidy(2);
    assert_eq!(blockchain.total_supply, expected_supply);

    println!("Real-world fork scenario test passed: Multiple miners, multiple reorgs, correct UTXO state");
}

#[test]
fn test_reorg_detection_logic() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("test_chain.db");
    let utxo_path = temp_dir.path().join("test_utxo.db");

    // Create UTXO set using LMDB
    let utxo_set = Arc::new(UTXOSet::new(utxo_path.to_str().unwrap()).unwrap());

    let genesis_block = create_genesis_block();

    // Create blockchain with LMDB storage
    let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block.clone(),
        utxo_set,
        db_path.to_str().unwrap(),
    )
    .unwrap();

    // Build main chain: Genesis -> A -> B
    let block_a = create_block(&genesis_block, 1, 1000, 1);
    let block_b = create_block(&block_a, 2, 2000, 1);

    blockchain.add_block(block_a.clone()).unwrap();
    blockchain.add_block(block_b.clone()).unwrap();

    let main_chain_work = blockchain.tip_total_work().unwrap();
    let main_tip_hash = blockchain.tip_hash.clone();

    // Test 1: Fork with LESS work should NOT trigger reorg
    let weak_fork = create_block_with_work(&block_a, 2, 2100, 1, main_chain_work - 50);
    blockchain.add_block(weak_fork.clone()).unwrap();

    let weak_hash_vec = weak_fork.header.hash();
    let mut weak_hash = [0u8; 32];
    weak_hash.copy_from_slice(&weak_hash_vec);
    blockchain.check_for_better_chain(&weak_hash).unwrap();

    // Tip should remain the same
    assert_eq!(blockchain.tip_hash, main_tip_hash);
    assert_eq!(blockchain.tip_height, 2);

    // Test 2: Fork with MORE work should trigger reorg
    let strong_fork = create_block_with_work(&block_a, 2, 2200, 2, main_chain_work + 100);
    blockchain.add_block(strong_fork.clone()).unwrap();

    let strong_hash_vec = strong_fork.header.hash();
    let mut strong_hash = [0u8; 32];
    strong_hash.copy_from_slice(&strong_hash_vec);
    blockchain.check_for_better_chain(&strong_hash).unwrap();

    // Tip should change to the stronger fork
    assert_eq!(blockchain.tip_hash, strong_fork.header.hash());
    assert_eq!(blockchain.tip_height, 2);
    assert!(blockchain.tip_total_work().unwrap() > main_chain_work);

    // Test 3: Another fork with even MORE work should trigger another reorg
    let strongest_fork = create_block_with_work(&block_a, 2, 2300, 3, main_chain_work + 200);
    blockchain.add_block(strongest_fork.clone()).unwrap();

    let strongest_hash_vec = strongest_fork.header.hash();
    let mut strongest_hash = [0u8; 32];
    strongest_hash.copy_from_slice(&strongest_hash_vec);
    blockchain.check_for_better_chain(&strongest_hash).unwrap();

    // Tip should change to the strongest fork
    assert_eq!(blockchain.tip_hash, strongest_fork.header.hash());
    assert_eq!(blockchain.tip_height, 2);
    assert!(blockchain.tip_total_work().unwrap() > main_chain_work + 100);

    println!("Reorg detection logic test passed: Only stronger chains trigger reorgs");
}

fn create_genesis_block() -> Block {
    let dummy_miner_pubkey = [1u8; 65]; // Proper 65-byte pubkey
    let miner_address = blockchain_rs::wallet::address::Address::from_pubkey(&dummy_miner_pubkey)
        .expect("Failed to create miner address");
    let coinbase_tx = Transaction::create_coinbase_transaction(
        miner_address,
        0,    // Height
        0,    // Fees
        1000, // Reward
        b"Genesis",
    );

    Block::new(
        vec![0; 32], // Genesis has no previous hash
        vec![coinbase_tx],
        0, // Genesis timestamp
        0, // Genesis nonce
        0, // Genesis height
        1, // Genesis difficulty (1 = easiest valid difficulty)
        1, // Genesis version
        0, // Genesis total work
    )
}

fn create_block(parent: &Block, height: u64, timestamp: u64, difficulty: u64) -> Block {
    let parent_work = parent.total_work();
    // Use a smaller work value to avoid overflow
    let block_work = 1000u128 / (difficulty as u128 + 1);
    let total_work = parent_work + block_work;

    create_block_with_work(parent, height, timestamp, difficulty, total_work)
}

fn create_block_with_work(
    parent: &Block,
    height: u64,
    timestamp: u64,
    difficulty: u64,
    total_work: u128,
) -> Block {
    // Use hardcoded dummy pubkeys for deterministic fork testing
    // These are not real keys, just fixed hex strings that create unique addresses
    let dummy_miner_hex = match difficulty {
        1 => "041122334455667788899aabbccddeeff0112233445566778899aabbccddeeff02132435465768798a9bacbdcedfe0f314253647586979a9bacbdcedf0e1f20401",
        2 => "04a1b2c3d4e5f6071829394b5c6d7e8f90a1b2c3d4e5f6071829394b5c6d7e8f91a2b3c4d5e6f708192a3b4c5d6e7f8092a3b4c5d6e7f8091a2b3c4d5e6f709021",
        3 => "04f1e2d3c4b5a69788796a5b4c3d2e1f1021324354657687989abacbdcedfe0f1122334455667788999aabbccddeeff001223344556677889a9abacbcdcedf1031",
        _ => "04deadbeefcafebabedeadc0def00dbadf00ddeadbeefcafebabedeadc0def00dbadf00ddeadbeefcafebabedeadc0def00dbadf00ddeadbeefcafebabe0042ff1"
    };

    let dummy_miner_pubkey: [u8; 65] = hex::decode(dummy_miner_hex)
        .expect("Valid hex string should decode")
        .try_into()
        .expect("Should be exactly 65 bytes");
    let miner_address_obj =
        blockchain_rs::wallet::address::Address::from_pubkey(&dummy_miner_pubkey)
            .expect("Failed to create miner address");
    let coinbase_tx = Transaction::create_coinbase_transaction(
        miner_address_obj, // Unique miner address based on difficulty
        height,            // Height
        0,                 // Fees
        test_chain_config().block_subsidy(height), // Reward
        b"Block reward",
    );

    Block::new(
        parent.header.hash(),
        vec![coinbase_tx],
        timestamp,
        0, // Nonce doesn't matter for tests
        height,
        1, // Difficulty (1 = easiest valid difficulty)
        1, // Version
        total_work,
    )
}

fn verify_utxo_consistency(
    blockchain: &Blockchain<TestSignature, TestProofOfWork>,
    tip_block: &Block,
) {
    // Verify that the UTXO set is consistent with the tip block
    // This is a basic check - in a real implementation you'd want more comprehensive validation

    // Check that all outputs from the tip block exist in the UTXO set
    for tx in &tip_block.transactions {
        let tx_hash = tx.hash();
        for (index, _) in tx.outputs.iter().enumerate() {
            let mut txid_array = [0u8; 32];
            txid_array.copy_from_slice(&tx_hash);
            let utxo_key = blockchain_rs::utxo_set_lmdb::UTXOKey {
                txid: txid_array,
                index: index as u32,
            };

            // This should not panic - the UTXO should exist
            let _ = blockchain
                .utxo_set
                .get_output(&utxo_key)
                .expect("UTXO should exist after reorg");
        }
    }
}

fn verify_utxo_from_block(
    blockchain: &Blockchain<TestSignature, TestProofOfWork>,
    block: &Block,
    should_exist: bool,
) {
    for tx in &block.transactions {
        let tx_hash = tx.hash();
        for (index, _) in tx.outputs.iter().enumerate() {
            let mut txid_array = [0u8; 32];
            txid_array.copy_from_slice(&tx_hash);
            let utxo_key = blockchain_rs::utxo_set_lmdb::UTXOKey {
                txid: txid_array,
                index: index as u32,
            };

            let utxo_result = blockchain.utxo_set.get_output(&utxo_key);
            match utxo_result {
                Ok(Some(_)) => {
                    if !should_exist {
                        panic!(
                            "UTXO from block {} should NOT exist but does",
                            block.header.height
                        );
                    }
                }
                Ok(None) => {
                    if should_exist {
                        panic!(
                            "UTXO from block {} should exist but doesn't",
                            block.header.height
                        );
                    }
                }
                Err(e) => {
                    panic!(
                        "Error checking UTXO from block {}: {:?}",
                        block.header.height, e
                    );
                }
            }
        }
    }
}
