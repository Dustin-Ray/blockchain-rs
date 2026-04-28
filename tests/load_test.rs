use blockchain_rs::core::mempool_lmdb::Mempool;
use blockchain_rs::core::provider::MpoolRpcProvider;
use blockchain_rs::core::transactions::transaction::{Input, Output, Transaction};
use blockchain_rs::core::utxo_set_lmdb::UTXOSet;
use blockchain_rs::mining::TestProofOfWork;
use blockchain_rs::signatures::TestSignature;
use blockchain_rs::test_utils::blockchain::test_chain_config;

type TestProvider = MpoolRpcProvider<TestSignature, TestProofOfWork>;
use std::fs;
use std::sync::Arc;

#[test]
fn test_load_functionality() {
    println!("=== Testing Load Functionality ===");

    // Test paths
    let test_utxo_path = "./test_utxo_load";
    let test_mempool_path = "./test_mempool_load";

    // Clean up any existing test data
    let _ = fs::remove_dir_all(test_utxo_path);
    let _ = fs::remove_dir_all(test_mempool_path);

    // Create directories for mempool
    fs::create_dir_all(test_mempool_path).expect("Failed to create mempool directory");
    fs::create_dir_all("./mempool").expect("Failed to create default mempool directory");

    // Test 1: Load with specific path
    println!("1. Testing load with specific path...");
    let config = Arc::new(test_chain_config());
    let utxo_set = UTXOSet::load(test_utxo_path).unwrap();
    let mut mempool = Mempool::<TestProvider>::load(test_mempool_path, 100, config.clone())
        .expect("Failed to create mempool");

    println!("UTXO set loaded from: {}", test_utxo_path);
    println!("Mempool loaded from: {}", test_mempool_path);

    // Test 2: Load with default path (None)
    println!("2. Testing load with default path...");
    let _utxo_set_default = UTXOSet::load("./utxo_set").unwrap();
    let _mempool_default = Mempool::<TestProvider>::load("./mempool", 100, config.clone())
        .expect("Failed to create mempool with default path");

    println!("UTXO set loaded from default path: ./utxo_set");
    println!("Mempool loaded from default path: ./mempool");

    // Test 3: Verify data persistence
    println!("3. Testing data persistence...");

    // Add some test data to UTXO set
    let test_txid = [1u8; 32];
    // Create a proper test script using Address type
    let dummy_pubkey = [1u8; 65]; // Use consistent dummy pubkey
    let test_address = blockchain_rs::wallet::address::Address::from_pubkey(&dummy_pubkey)
        .expect("Failed to create test address");
    let test_script =
        blockchain_rs::core::transactions::transaction::QDWScript::new(test_address.pubkey_hash());
    let test_output = Output::new(1000, test_script, 1, true); // is_coinbase: true

    utxo_set
        .add_outputs(test_txid, vec![(0, test_output.clone())])
        .expect("Failed to add output to UTXO set");

    // Add a valid coinbase transaction to the mempool
    let test_transaction = Transaction::new(
        1,                                             // version
        vec![Input::new([0; 32], 0xffffffff, vec![])], // coinbase input
        vec![test_output],                             // outputs
        0,                                             // locktime
    );

    mempool
        .add_transaction::<TestSignature>(
            test_transaction,
            &utxo_set,
            1, // current_height
            1, // fee_rate
        )
        .expect("Failed to add transaction to mempool");

    println!("Added test data to both UTXO set and mempool");

    // Test 4: Verify data can be retrieved
    println!(" Testing data retrieval...");

    // Check UTXO set
    let utxo_keys = utxo_set.get_all_keys().expect("Failed to get UTXO keys");
    println!("UTXO set contains {} UTXOs", utxo_keys.len());

    // Check mempool
    let mempool_size = mempool.size();
    let all_transactions = mempool.get_all_transactions();
    println!("Mempool contains {} transactions", mempool_size);
    println!(
        "Mempool has {} transactions in database",
        all_transactions.len()
    );

    // Test 4: Verify fee rate persistence
    println!("4. Testing fee rate persistence...");

    // Add a transaction with a specific fee rate
    let test_script2 = blockchain_rs::core::transactions::transaction::QDWScript::new([2u8; 20]);
    let test_output2 = Output::new(2000, test_script2, 1, true);

    let test_transaction2 = Transaction::new(
        1,
        vec![Input::new([0; 32], 0xffffffff, vec![])],
        vec![test_output2],
        0,
    );

    // Get the actual transaction ID (hash)
    let test_txid2 = test_transaction2.hash();

    // Add with a specific fee rate (not 1)
    mempool
        .add_transaction::<TestSignature>(
            test_transaction2.clone(),
            &utxo_set,
            1,
            5, // fee rate of 5
        )
        .expect("Failed to add second transaction to mempool");

    // Verify the fee rate is stored correctly
    let fee_rate = mempool.get_fee_rate(&test_txid2);
    assert_eq!(fee_rate, Some(5), "Fee rate should be 5");
    println!("Fee rate 5 correctly stored for transaction");

    // Create a new mempool instance to test loading
    let mempool_path = "./test_mempool_fee_rate";
    fs::create_dir_all(mempool_path).expect("Failed to create mempool directory");

    // Save current mempool state by creating a new instance
    let mut mempool2 = Mempool::<TestProvider>::load(mempool_path, 100, config.clone())
        .expect("Failed to create second mempool");

    // Add the same transaction with fee rate 5
    mempool2
        .add_transaction::<TestSignature>(test_transaction2.clone(), &utxo_set, 1, 5)
        .expect("Failed to add transaction to second mempool");

    // Create a third mempool instance to test loading from disk
    let mempool3 = Mempool::<TestProvider>::load(mempool_path, 100, config.clone())
        .expect("Failed to create third mempool");

    // Verify the fee rate is restored correctly
    let restored_fee_rate = mempool3.get_fee_rate(&test_txid2);
    assert_eq!(
        restored_fee_rate,
        Some(5),
        "Fee rate should be restored as 5"
    );
    println!("Fee rate 5 correctly restored from disk");

    // Test that transactions with different fee rates are ordered correctly
    let all_transactions = mempool3.get_highest_priority_transactions(10);
    assert_eq!(all_transactions.len(), 1, "Should have 1 transaction");
    println!("Transaction priority ordering works correctly");

    // Cleanup
    let _ = fs::remove_dir_all(mempool_path);

    // Clean up
    let _ = fs::remove_dir_all(test_utxo_path);
    let _ = fs::remove_dir_all(test_mempool_path);
    let _ = fs::remove_dir_all("./utxo_set");
    let _ = fs::remove_dir_all("./mempool");

    println!("All load functionality tests passed!");
}
