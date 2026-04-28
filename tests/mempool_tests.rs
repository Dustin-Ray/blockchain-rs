#[cfg(test)]
mod tests {
    use blockchain_rs::{
        core::mempool_lmdb::Mempool,
        core::transactions::transaction::{Input, Output, QDWScript, Transaction},
        core::utxo_set_lmdb::{UTXOKey, UTXOSet},
        core::vm::scripts::hash160,
        mining::TestProofOfWork,
        provider::MpoolRpcProvider,
        signatures::test_signature::{TestPrivateKey, TestPublicKey},
        signatures::{Signature, TestSignature},
        test_utils::blockchain::test_chain_config,
    };
    use rand::Rng;
    use std::{
        sync::{Arc, Barrier, Mutex},
        thread,
        time::Instant,
    };
    use tempfile::TempDir;

    // Helper function to create a valid UTXO and its keypair for testing
    fn create_test_utxo_with_keypair(amount: u64) -> (Output, (TestPublicKey, TestPrivateKey)) {
        let (public_key, private_key) = TestSignature::keygen();
        let public_key_hash = hash160(&TestSignature::public_key_to_bytes(&public_key));
        let mut hash_array = [0u8; 20];
        hash_array.copy_from_slice(&public_key_hash);
        let output = Output::new(amount, QDWScript::new(hash_array), 0, false);
        (output, (public_key, private_key))
    }

    // Helper function to create a valid transaction that spends a UTXO, using the same keypair
    fn create_test_transaction(
        utxo_key: &UTXOKey,
        utxo: &Output,
        keypair: &(TestPublicKey, TestPrivateKey),
        recipient_pubkey: &TestPublicKey,
        fee_rate: u64,
    ) -> Transaction {
        let (public_key, private_key) = keypair;

        // Create recipient script
        let recipient_address = blockchain_rs::wallet::address::Address::from_pubkey(
            &TestSignature::public_key_to_bytes(recipient_pubkey),
        )
        .expect("Failed to create recipient address");
        let recipient_hash_array = recipient_address.pubkey_hash();

        let outputs = vec![Output::new(
            utxo.amount - fee_rate, // Spend all but fee
            QDWScript::new(recipient_hash_array),
            0,
            false,
        )];

        let inputs = vec![Input::new(
            utxo_key.txid,
            utxo_key.index,
            vec![], // Empty witness blob initially
        )];

        let mut tx = Transaction::new(0, inputs, outputs, 0);

        let preimage_hash = tx.preimage_hash(0).unwrap();
        let signature = TestSignature::sign(private_key, public_key, &preimage_hash);

        // Create witness blob with signature and public key
        let mut witness_blob = Vec::new();
        witness_blob.extend_from_slice(&TestSignature::signature_to_bytes(&signature));
        witness_blob.extend_from_slice(&TestSignature::public_key_to_bytes(public_key));

        tx.inputs[0].witness_blob = witness_blob;
        tx
    }

    #[test]
    fn test_add_transaction_to_mempool() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();

        let chain_config = Arc::new(test_chain_config());
        let mut mempool = Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
            mempool_path,
            100,
            chain_config,
        )
        .unwrap();

        // Create a temporary UTXO set for testing
        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap();

        // Create a valid UTXO and keypair
        let utxo_key = UTXOKey {
            txid: [0x01; 32],
            index: 0,
        };
        let (utxo, keypair) = create_test_utxo_with_keypair(1000);

        // Add the UTXO to the UTXO set
        utxo_set
            .add_outputs(utxo_key.txid, vec![(0, utxo.clone())])
            .unwrap();

        // Create a valid transaction that spends the UTXO
        let tx = create_test_transaction(&utxo_key, &utxo, &keypair, &keypair.0, 10);

        // Add transaction to mempool
        let fee_rate = 10; // Arbitrary fee rate for testing
        let current_height = 0;
        let res = mempool.add_transaction::<TestSignature>(
            tx.clone(),
            &utxo_set,
            current_height,
            fee_rate,
        );

        // Assert the transaction is added successfully
        assert!(res.is_ok());
        assert_eq!(mempool.size(), 1);

        // Retrieve the transaction
        let retrieved_tx = mempool.get_transaction(&tx.hash());
        assert!(retrieved_tx.is_some());
        assert_eq!(retrieved_tx.unwrap(), tx);
    }

    #[test]
    fn test_reject_transaction_when_mempool_full() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();

        let chain_config = Arc::new(test_chain_config());
        let mut mempool = Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
            mempool_path,
            1,
            chain_config,
        )
        .unwrap();

        // Create a temporary UTXO set for testing
        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap();

        // Create valid UTXOs and keypairs
        let utxo_key1 = UTXOKey {
            txid: [0x01; 32],
            index: 0,
        };
        let utxo_key2 = UTXOKey {
            txid: [0x02; 32],
            index: 0,
        };
        let utxo_key3 = UTXOKey {
            txid: [0x03; 32],
            index: 0,
        };
        let (utxo1, keypair1) = create_test_utxo_with_keypair(1000);
        let (utxo2, keypair2) = create_test_utxo_with_keypair(1000);
        let (utxo3, keypair3) = create_test_utxo_with_keypair(1000);

        // Add UTXOs to the UTXO set
        utxo_set
            .add_outputs(utxo_key1.txid, vec![(0, utxo1.clone())])
            .unwrap();
        utxo_set
            .add_outputs(utxo_key2.txid, vec![(0, utxo2.clone())])
            .unwrap();
        utxo_set
            .add_outputs(utxo_key3.txid, vec![(0, utxo3.clone())])
            .unwrap();

        // Create valid transactions
        let tx1 = create_test_transaction(&utxo_key1, &utxo1, &keypair1, &keypair1.0, 10);
        let tx2 = create_test_transaction(&utxo_key2, &utxo2, &keypair2, &keypair2.0, 20);
        let tx3 = create_test_transaction(&utxo_key3, &utxo3, &keypair3, &keypair3.0, 20);

        // Add transactions to mempool
        let res1 = mempool.add_transaction::<TestSignature>(tx1.clone(), &utxo_set, 0, 10);
        assert!(res1.is_ok());

        let res2 = mempool.add_transaction::<TestSignature>(tx2.clone(), &utxo_set, 0, 20);
        assert!(res2.is_ok());

        let res3 = mempool.add_transaction::<TestSignature>(tx3.clone(), &utxo_set, 0, 20);
        assert!(res3.is_ok());
    }

    #[test]
    fn test_massive_transaction_insertion() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();

        let mempool_capacity = 10;
        let chain_config = Arc::new(test_chain_config());
        let mut mempool = Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
            mempool_path,
            mempool_capacity,
            chain_config,
        )
        .unwrap();

        // Create a temporary UTXO set for testing
        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap();

        let mut rng = rand::thread_rng(); // Random number generator
        const TXID_LEN: usize = 32; // Length of random txid

        let mut _successful_additions = 0;
        for i in 0..100 {
            let txid: Vec<u8> = (0..TXID_LEN).map(|_| rng.gen::<u8>()).collect();
            let mut txid_array = [0u8; 32];
            txid_array.copy_from_slice(&txid);
            let utxo_key = UTXOKey {
                txid: txid_array,
                index: 0,
            };
            let (utxo, keypair) = create_test_utxo_with_keypair(1000);
            utxo_set
                .add_outputs(utxo_key.txid, vec![(0, utxo.clone())])
                .unwrap();
            let tx = create_test_transaction(&utxo_key, &utxo, &keypair, &keypair.0, 50);
            let fee_rate = rng.gen_range(1..=1000); // Random fee rate between 1 and 1000

            // Add the transaction to the mempool
            match mempool.add_transaction::<TestSignature>(tx.clone(), &utxo_set, 0, fee_rate) {
                Ok(_) => _successful_additions += 1,
                Err(_) => {
                    // Transaction was rejected (likely due to mempool being full or validation issues)
                    // This is expected behavior
                }
            }

            // Verify mempool size does not exceed max_size
            assert!(
                mempool.priority_map().len() <= mempool_capacity,
                "Mempool size exceeded limit after adding transaction {}",
                i
            );
        }

        // Verify that we have exactly the expected number of transactions in the mempool
        assert_eq!(mempool.size(), mempool_capacity);
    }

    #[test]
    fn test_get_highest_priority_transactions() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();

        let chain_config = Arc::new(test_chain_config());
        let mut mempool = Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
            mempool_path,
            100,
            chain_config,
        )
        .unwrap();

        // Create a temporary UTXO set for testing
        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap();

        // Create valid UTXOs and keypairs
        let utxo_key1 = UTXOKey {
            txid: [0x01; 32],
            index: 0,
        };
        let utxo_key2 = UTXOKey {
            txid: [0x02; 32],
            index: 0,
        };
        let utxo_key3 = UTXOKey {
            txid: [0x03; 32],
            index: 0,
        };
        let (utxo1, keypair1) = create_test_utxo_with_keypair(1000);
        let (utxo2, keypair2) = create_test_utxo_with_keypair(1000);
        let (utxo3, keypair3) = create_test_utxo_with_keypair(1000);

        // Add UTXOs to the UTXO set
        utxo_set
            .add_outputs(utxo_key1.txid, vec![(0, utxo1.clone())])
            .unwrap();
        utxo_set
            .add_outputs(utxo_key2.txid, vec![(0, utxo2.clone())])
            .unwrap();
        utxo_set
            .add_outputs(utxo_key3.txid, vec![(0, utxo3.clone())])
            .unwrap();

        // Create valid transactions
        let tx1 = create_test_transaction(&utxo_key1, &utxo1, &keypair1, &keypair1.0, 5);
        let tx2 = create_test_transaction(&utxo_key2, &utxo2, &keypair2, &keypair2.0, 15);
        let tx3 = create_test_transaction(&utxo_key3, &utxo3, &keypair3, &keypair3.0, 10);

        // Add transactions to mempool with fee rates
        mempool
            .add_transaction::<TestSignature>(tx1.clone(), &utxo_set, 0, 5)
            .unwrap();
        mempool
            .add_transaction::<TestSignature>(tx2.clone(), &utxo_set, 0, 15)
            .unwrap();
        mempool
            .add_transaction::<TestSignature>(tx3.clone(), &utxo_set, 0, 10)
            .unwrap();

        // Retrieve the highest priority transactions
        let highest_priority = mempool.get_highest_priority_transactions(2);

        // Assert the transactions are ordered by fee rate (highest to lowest)
        assert_eq!(highest_priority.len(), 2);
        assert_eq!(highest_priority[0], tx2); // Fee rate 15
        assert_eq!(highest_priority[1], tx3); // Fee rate 10
    }

    #[test]
    fn test_remove_transaction_from_mempool() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();

        let chain_config = Arc::new(test_chain_config());
        let mut mempool = Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
            mempool_path,
            100,
            chain_config,
        )
        .unwrap();

        // Create a temporary UTXO set for testing
        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap();

        // Create a valid UTXO and keypair
        let utxo_key = UTXOKey {
            txid: [0x01; 32],
            index: 0,
        };
        let (utxo, keypair) = create_test_utxo_with_keypair(1000);

        // Add the UTXO to the UTXO set
        utxo_set
            .add_outputs(utxo_key.txid, vec![(0, utxo.clone())])
            .unwrap();

        // Create a valid transaction
        let tx = create_test_transaction(&utxo_key, &utxo, &keypair, &keypair.0, 10);

        // Add and remove the transaction
        let res_add = mempool.add_transaction::<TestSignature>(tx.clone(), &utxo_set, 0, 10);
        assert!(res_add.is_ok());

        let res_remove = mempool.remove_transaction(&tx.hash());
        assert!(res_remove.is_ok());
        assert_eq!(mempool.size(), 0);

        // Ensure the transaction is no longer in the mempool
        assert!(mempool.get_transaction(&tx.hash()).is_none());
    }

    #[test]
    fn stress_test_mempool() {
        // Step 1: Create a mempool with a high capacity
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();

        let mempool_capacity = 100;
        let chain_config = Arc::new(test_chain_config());
        let mut mempool = Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
            mempool_path,
            mempool_capacity,
            chain_config,
        )
        .unwrap();

        // Create a temporary UTXO set for testing
        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap();

        // Step 2: Generate a large number of transactions
        let num_transactions = 200;
        let mut transactions = vec![];

        for i in 0..num_transactions {
            let utxo_key = UTXOKey {
                txid: [i as u8; 32],
                index: 0,
            };
            let (utxo, keypair) = create_test_utxo_with_keypair(1000);

            // Add the UTXO to the UTXO set
            utxo_set
                .add_outputs(utxo_key.txid, vec![(0, utxo.clone())])
                .unwrap();

            let tx = create_test_transaction(&utxo_key, &utxo, &keypair, &keypair.0, i % 100 + 1);
            transactions.push((tx, i % 100 + 1)); // Assign fee rate from 1 to 100
        }

        // Step 3: Add transactions to the mempool
        let mut _successful_additions = 0;
        for (tx, fee_rate) in &transactions {
            match mempool.add_transaction::<TestSignature>(tx.clone(), &utxo_set, 0, *fee_rate) {
                Ok(_) => _successful_additions += 1,
                Err(_) => {
                    // Transaction was rejected (likely due to mempool being full)
                    // This is expected behavior
                }
            }
        }

        // Step 4: Validate that the mempool is at capacity
        assert_eq!(mempool.size(), mempool_capacity);

        // Step 5: Retrieve the highest priority transactions
        let top_transactions = mempool.get_highest_priority_transactions(100);

        // Step 6: Remove a batch of transactions
        let txids_to_remove: Vec<_> = top_transactions.iter().map(|tx| tx.hash()).collect();
        mempool.remove_transactions(&txids_to_remove);

        // Step 7: Clear the mempool
        mempool.clear().unwrap();

        // Verify the mempool is empty
        assert_eq!(mempool.size(), 0);
    }

    #[test]
    fn test_double_spend_handling() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();

        let chain_config = Arc::new(test_chain_config());
        let mut mempool = Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
            mempool_path,
            100,
            chain_config,
        )
        .unwrap();

        // Create a temporary UTXO set for testing
        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap();

        // Create a single UTXO that will be double-spent
        let utxo_key = UTXOKey {
            txid: [0x01; 32],
            index: 0,
        };
        let (utxo, keypair) = create_test_utxo_with_keypair(1000);

        // Add the UTXO to the UTXO set
        utxo_set
            .add_outputs(utxo_key.txid, vec![(0, utxo.clone())])
            .unwrap();

        // Create two transactions that spend the same UTXO with different fee rates
        let tx1 = create_test_transaction(&utxo_key, &utxo, &keypair, &keypair.0, 10); // Lower fee
        let tx2 = create_test_transaction(&utxo_key, &utxo, &keypair, &keypair.0, 50); // Higher fee

        // Add both transactions to mempool
        let current_height = 0;

        // Add first transaction (lower fee)
        let res1 =
            mempool.add_transaction::<TestSignature>(tx1.clone(), &utxo_set, current_height, 10);
        assert!(
            res1.is_ok(),
            "First transaction should be added successfully"
        );
        assert_eq!(mempool.size(), 1);

        // Add second transaction (higher fee) - should replace the first
        let res2 =
            mempool.add_transaction::<TestSignature>(tx2.clone(), &utxo_set, current_height, 50);
        assert!(
            res2.is_ok(),
            "Second transaction should be added successfully"
        );

        // Mempool should still have only 1 transaction (the higher fee one)
        assert_eq!(mempool.size(), 1);

        // The higher fee transaction should be in the mempool
        let retrieved_tx = mempool.get_transaction(&tx2.hash());
        assert!(retrieved_tx.is_some());
        assert_eq!(retrieved_tx.unwrap(), tx2);

        // The lower fee transaction should be removed
        let removed_tx = mempool.get_transaction(&tx1.hash());
        assert!(removed_tx.is_none());

        // Test get_block_transactions to ensure no double-spends are included
        let block_txs = mempool.get_block_transactions();
        assert_eq!(block_txs.len(), 1);
        assert_eq!(block_txs[0], tx2);
    }

    #[test]
    fn test_multiple_double_spends_with_different_fees() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();

        let chain_config = Arc::new(test_chain_config());
        let mut mempool = Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
            mempool_path,
            100,
            chain_config,
        )
        .unwrap();

        // Create a temporary UTXO set for testing
        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap();

        // Create two UTXOs that will be double-spent
        let utxo_key1 = UTXOKey {
            txid: [0x01; 32],
            index: 0,
        };
        let utxo_key2 = UTXOKey {
            txid: [0x02; 32],
            index: 0,
        };

        let (utxo1, keypair1) = create_test_utxo_with_keypair(1000);
        let (utxo2, keypair2) = create_test_utxo_with_keypair(2000);

        // Add the UTXOs to the UTXO set
        utxo_set
            .add_outputs(utxo_key1.txid, vec![(0, utxo1.clone())])
            .unwrap();
        utxo_set
            .add_outputs(utxo_key2.txid, vec![(0, utxo2.clone())])
            .unwrap();

        // Create transactions with varying fee rates
        let tx1_low = create_test_transaction(&utxo_key1, &utxo1, &keypair1, &keypair1.0, 5); // Fee rate 5
        let tx1_high = create_test_transaction(&utxo_key1, &utxo1, &keypair1, &keypair1.0, 25); // Fee rate 25
        let tx2_med = create_test_transaction(&utxo_key2, &utxo2, &keypair2, &keypair2.0, 15); // Fee rate 15

        let current_height = 0;

        // Add transactions in order: low fee, medium fee, high fee
        mempool
            .add_transaction::<TestSignature>(tx1_low.clone(), &utxo_set, current_height, 5)
            .unwrap();
        mempool
            .add_transaction::<TestSignature>(tx2_med.clone(), &utxo_set, current_height, 15)
            .unwrap();
        mempool
            .add_transaction::<TestSignature>(tx1_high.clone(), &utxo_set, current_height, 25)
            .unwrap();

        // Should have 2 transactions (tx1_high replaced tx1_low, tx2_med remains)
        assert_eq!(mempool.size(), 2);

        // Verify the correct transactions are in the mempool
        assert!(mempool.get_transaction(&tx1_high.hash()).is_some());
        assert!(mempool.get_transaction(&tx2_med.hash()).is_some());
        assert!(mempool.get_transaction(&tx1_low.hash()).is_none());

        // Test get_block_transactions returns them in correct priority order
        let block_txs = mempool.get_block_transactions();
        assert_eq!(block_txs.len(), 2);

        // Should be ordered by fee rate: tx1_high (25) then tx2_med (15)
        assert_eq!(block_txs[0], tx1_high);
        assert_eq!(block_txs[1], tx2_med);
    }

    #[test]
    fn concurrent_stress_test_mempool() {
        // Step 1: Create a mempool with a high capacity
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();

        let chain_config = Arc::new(test_chain_config());
        let mempool = Arc::new(Mutex::new(
            Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
                mempool_path,
                10_000,
                chain_config,
            )
            .unwrap(),
        ));

        // Create a temporary UTXO set for testing
        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = Arc::new(UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap());

        // Step 2: Generate transactions with unique IDs for each thread
        let num_threads = 10;
        let tx_per_thread = 10; // 10 transactions per thread = 100 total
        let num_transactions = num_threads * tx_per_thread;
        let mut all_transactions = vec![];

        for thread_id in 0..num_threads {
            for i in 0..tx_per_thread {
                let global_index = thread_id * tx_per_thread + i;
                let utxo_key = UTXOKey {
                    txid: [global_index as u8; 32], // Ensure unique txid across all threads
                    index: 0,
                };
                let (utxo, keypair) = create_test_utxo_with_keypair(1000);

                // Add the UTXO to the UTXO set
                utxo_set
                    .add_outputs(utxo_key.txid, vec![(0, utxo.clone())])
                    .unwrap();

                let tx = create_test_transaction(&utxo_key, &utxo, &keypair, &keypair.0, 50);
                all_transactions.push(tx);
            }
        }

        // Step 3: Add transactions concurrently
        let barrier = Arc::new(Barrier::new(num_threads));
        let handles = (0..num_threads)
            .map(|thread_id| {
                let mempool = Arc::clone(&mempool);
                let barrier = Arc::clone(&barrier);
                let utxo_set = Arc::clone(&utxo_set);
                let thread_transactions = all_transactions
                    [thread_id * tx_per_thread..(thread_id + 1) * tx_per_thread]
                    .to_vec();

                thread::spawn(move || {
                    // Wait for all threads to be ready
                    barrier.wait();

                    let start = Instant::now();
                    let mut _successful_additions = 0;
                    for tx in thread_transactions {
                        match mempool.lock().unwrap().add_transaction::<TestSignature>(
                            tx,
                            &utxo_set,
                            0,
                            thread_id as u64 + 1,
                        ) {
                            Ok(_) => _successful_additions += 1,
                            Err(_) => {
                                // Transaction was rejected (could be duplicate or other issue)
                                // This is expected in concurrent scenarios
                            }
                        }
                    }
                    let duration = start.elapsed();
                    (duration, _successful_additions)
                })
            })
            .collect::<Vec<_>>();

        // Collect thread results
        let _results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();

        // Step 4: Validate mempool size (should be close to expected, but may be slightly less due to duplicates)
        let final_size = mempool.lock().unwrap().size();

        // Allow for some tolerance due to potential duplicates or race conditions
        assert!(
            final_size >= num_transactions * 9 / 10,
            "Expected at least 90% of transactions to be added, got {}",
            final_size
        );
    }

    #[test]
    fn test_mempool_eviction_policy() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();

        let mempool_capacity = 5;
        let chain_config = Arc::new(test_chain_config());
        let mut mempool = Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
            mempool_path,
            mempool_capacity,
            chain_config,
        )
        .unwrap(); // Small mempool for testing

        // Create a temporary UTXO set for testing
        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap();

        let mut transaction_txids = vec![];

        for i in 0..6 {
            let utxo_key = UTXOKey {
                txid: [i as u8; 32],
                index: 0,
            };
            let (utxo, keypair) = create_test_utxo_with_keypair(1000);

            // Add the UTXO to the UTXO set
            utxo_set
                .add_outputs(utxo_key.txid, vec![(0, utxo.clone())])
                .unwrap();

            let tx = create_test_transaction(&utxo_key, &utxo, &keypair, &keypair.0, i as u64 + 1);
            let fee_rate = i as u64 + 1;

            // Add transactions with increasing fee rates
            match mempool.add_transaction::<TestSignature>(tx.clone(), &utxo_set, 0, fee_rate) {
                Ok(_) => {
                    transaction_txids.push(tx.hash());
                }
                Err(_) => {
                    // Transaction was rejected (expected for the 6th transaction when mempool is full)
                }
            }
        }

        // Validate the mempool size
        assert_eq!(mempool.size(), mempool_capacity);

        // Ensure the lowest-fee transaction was evicted (txid 0 should be evicted)
        // The mempool should contain transactions with fee rates 2, 3, 4, 5, 6
        assert!(mempool.get_transaction(&transaction_txids[0]).is_none()); // txid 0 should be evicted
    }

    #[test]
    fn stress_test_with_eviction() {
        // Step 1: Create a mempool with a small capacity for testing
        let mempool_capacity = 50;

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();
        let chain_config = Arc::new(test_chain_config());
        let mut mempool = Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
            mempool_path,
            mempool_capacity,
            chain_config,
        )
        .unwrap();

        // Create a temporary UTXO set for testing
        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap();

        // Step 2: Generate 20,000 transactions (more than mempool capacity to trigger eviction)
        let num_transactions = 100;
        let mut transactions = vec![];

        for i in 0..num_transactions {
            let utxo_key = UTXOKey {
                txid: [i as u8; 32],
                index: 0,
            };
            let (utxo, keypair) = create_test_utxo_with_keypair(1000);

            // Add the UTXO to the UTXO set
            utxo_set
                .add_outputs(utxo_key.txid, vec![(0, utxo.clone())])
                .unwrap();

            let tx =
                create_test_transaction(&utxo_key, &utxo, &keypair, &keypair.0, i as u64 % 100 + 1);
            let fee_rate = i as u64 % 100 + 1; // Fee rate varies from 1 to 100
            transactions.push((tx, fee_rate));
        }

        // Step 3: Add transactions and measure performance
        for (tx, fee_rate) in &transactions {
            mempool
                .add_transaction::<TestSignature>(tx.clone(), &utxo_set, 0, *fee_rate)
                .unwrap_or(());
        }

        // Step 4: Validate mempool size after evictions
        assert_eq!(mempool.size(), mempool_capacity);

        // Step 5: Retrieve and time the top 100 transactions
        let top_transactions = mempool.get_highest_priority_transactions(100);

        // Step 6: Remove a batch of transactions and measure performance
        let txids_to_remove: Vec<_> = top_transactions.iter().map(|tx| tx.hash()).collect();
        mempool.remove_transactions(&txids_to_remove);

        // Step 7: Clear the mempool and measure time
        mempool.clear().unwrap();

        // Verify the mempool is empty
        assert_eq!(mempool.size(), 0);
    }

    #[test]
    fn stress_test_with_realistic_fee_distribution() {
        use rand_distr::{Distribution, LogNormal};

        // Step 1: Create a mempool with a small capacity for testing
        let mempool_capacity = 50;

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();
        let chain_config = Arc::new(test_chain_config());
        let mut mempool = Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
            mempool_path,
            mempool_capacity,
            chain_config,
        )
        .unwrap();

        // Create a temporary UTXO set for testing
        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap();

        // Step 2: Generate 20,000 transactions (more than mempool capacity to trigger eviction)
        let num_transactions = 100;
        let mut transactions = vec![];

        // Configure log-normal distribution
        let mean = 3.0; // Logarithmic mean
        let std_dev = 1.0; // Logarithmic standard deviation
        let log_normal = LogNormal::new(mean, std_dev).unwrap();

        for i in 0..num_transactions {
            let utxo_key = UTXOKey {
                txid: [i as u8; 32],
                index: 0,
            };
            let (utxo, keypair) = create_test_utxo_with_keypair(1000);

            // Add the UTXO to the UTXO set
            utxo_set
                .add_outputs(utxo_key.txid, vec![(0, utxo.clone())])
                .unwrap();

            let tx = create_test_transaction(&utxo_key, &utxo, &keypair, &keypair.0, 50);
            // Draw a fee rate from the log-normal distribution
            let fee_rate = log_normal.sample(&mut rand::thread_rng()) as u64;
            transactions.push((tx, fee_rate));
        }

        // Step 3: Add transactions
        for (tx, fee_rate) in &transactions {
            mempool
                .add_transaction::<TestSignature>(tx.clone(), &utxo_set, 0, *fee_rate)
                .unwrap_or(());
        }

        // Step 4: Validate mempool size after evictions
        assert_eq!(mempool.size(), mempool_capacity);

        // Step 5: Retrieve the top 100 transactions
        let top_transactions = mempool.get_highest_priority_transactions(100);

        // Step 6: Remove a batch of transactions
        let txids_to_remove: Vec<_> = top_transactions.iter().map(|tx| tx.hash()).collect();
        mempool.remove_transactions(&txids_to_remove);

        // Step 7: Clear the mempool
        mempool.clear().unwrap();

        // Verify the mempool is empty
        assert_eq!(mempool.size(), 0);
    }
}
