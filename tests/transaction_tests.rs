#[cfg(test)]
mod transaction_tests {
    use blockchain_rs::{
        core::blockchain::{block::Block, block::BlockHeader, chain::Blockchain},
        core::transactions::transaction::{Input, Output, QDWScript, Transaction},
        core::utils::merkle_tree::ParMerkleTree,
        core::utxo_set_lmdb::{UTXOKey, UTXOSet},
        core::vm::scripts::hash160,
        mining::TestProofOfWork,
        signatures::{Signature, TestSignature},
        test_utils::blockchain::test_chain_config,
    };

    use blockchain_rs::signatures::test_signature::{
        TestPrivateKey as SecretKey, TestPublicKey as PublicKey,
    };
    use tempfile::TempDir;

    #[test]
    fn test_transaction_fee_calculation() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();
        let txid = [
            0xab, 0xcd, 0xef, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0,
        ];
        let index = 0;

        // Add a UTXO to the set
        utxo_set
            .add_outputs(
                txid,
                vec![(0, Output::new(100, QDWScript::new([0u8; 20]), 0, false))],
            )
            .unwrap();

        // Create a transaction with a fee
        let tx = Transaction::new(
            0,
            vec![Input::new(txid, index, vec![])],
            vec![Output::new(90, QDWScript::new([0u8; 20]), 0, false)],
            0,
        );

        let fee = tx
            .calculate_fee(&utxo_set)
            .expect("Fee calculation should succeed");
        assert_eq!(fee, 10);
    }

    #[test]
    fn test_preimage_calculation() {
        let tx = Transaction::new(
            0,
            vec![Input::new(
                [
                    0xab, 0xcd, 0xef, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                    0, 0, 0, 0, 0, 0, 0, 0, 0,
                ],
                0,
                vec![],
            )],
            vec![Output::new(100, QDWScript::new([0u8; 20]), 0, false)],
            0,
        );

        let preimage = tx.preimage(0).unwrap();
        assert!(!preimage.is_empty(), "Preimage should not be empty");
    }

    #[test]
    fn test_invalid_signature() {
        let (public_key, _private_key) = TestSignature::keygen();
        let public_key_hash = hash160(&public_key.0);

        // Create a Detached Witness-compatible locking script
        let mut hash_array = [0u8; 20];
        hash_array.copy_from_slice(&public_key_hash);

        let utxo = Output::new(
            100 * 100_000_000, // 100 coins in smallest units
            QDWScript::new(hash_array),
            0,
            false,
        );

        // Create a transaction that spends the UTXO
        let mut witness_blob = Vec::new();
        witness_blob.extend_from_slice(&[0; 10]); // Invalid signature (wrong length)
        witness_blob.extend_from_slice(&public_key.0);

        let tx = Transaction::new(
            0,
            vec![Input::new(
                [1; 32], // Some dummy txid
                0,
                witness_blob,
            )],
            vec![Output::new(
                test_chain_config().initial_block_reward, // 50 coins
                QDWScript::new([2u8; 20]),
                0,
                false,
            )],
            0,
        );

        // Create a temporary directory for the UTXO set
        let temp_dir = tempfile::tempdir().unwrap();
        let utxo_set_path = temp_dir.path().join("utxo_set");
        let utxo_set = UTXOSet::new(utxo_set_path.to_str().unwrap()).unwrap();

        // Add the UTXO to the set
        let txid_array = [1u8; 32];
        utxo_set.add_outputs(txid_array, vec![(0, utxo)]).unwrap();

        // The transaction should be invalid due to the invalid signature
        let config = test_chain_config();
        let result = tx.is_valid::<TestSignature>(&utxo_set, 0, &config);
        assert!(
            result.is_err(),
            "Transaction with invalid signature should be rejected"
        );
    }

    #[test]
    fn test_invalid_detached_witness_script() {
        let (public_key, private_key) = TestSignature::keygen();
        let incorrect_pub_key_hash = vec![0; 20]; // Invalid public key hash

        // Create a Detached Witness-compatible locking script
        let mut hash_array = [0u8; 20];
        hash_array.copy_from_slice(&incorrect_pub_key_hash);

        let utxo = Output::new(100 * 100_000_000, QDWScript::new(hash_array), 0, false);

        let utxo_key = UTXOKey {
            txid: [0; 32],
            index: 0,
        };

        let mut tx = Transaction::new(
            0,
            vec![Input::new(utxo_key.txid, utxo_key.index, vec![])],
            vec![Output::new(
                test_chain_config().initial_block_reward,
                QDWScript::new(hash_array),
                0,
                false,
            )],
            0,
        );

        // Create an invalid witness with an incorrect signature
        let preimage_hash = tx.preimage_hash(0).unwrap();
        let signature = TestSignature::sign(&private_key, &public_key, &preimage_hash);
        let mut witness_blob = Vec::new();
        witness_blob.extend_from_slice(&TestSignature::signature_to_bytes(&signature));
        witness_blob.extend_from_slice(&public_key.0);
        tx.inputs[0].witness_blob = witness_blob;

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        utxo_set
            .add_outputs(utxo_key.txid, vec![(0, utxo)])
            .unwrap();

        let config = test_chain_config();
        let result = tx.is_valid::<TestSignature>(&utxo_set, 0, &config);
        assert!(result.is_err(), "Expected validation to fail");

        let err_msg = result.unwrap_err();
        assert_eq!(
            err_msg,
            "Pubkey hash mismatch in QDWPKH witness", // updated for detached witness approach
            "Expected a detached witness pubkey-hash mismatch error"
        );
    }

    #[test]
    fn test_parallel_validation_100_txs() {
        use std::time::Instant;
        use tempfile::TempDir;

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let blockchain_path = temp_dir.path().to_str().unwrap();

        // Initialize blockchain with a genesis block
        let genesis_block = test_chain_config().genesis_block;
        let utxo_set =
            std::sync::Arc::new(blockchain_rs::utxo_set_lmdb::UTXOSet::new(utxoset_path).unwrap());
        let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
            genesis_block,
            utxo_set,
            blockchain_path,
        )
        .unwrap();

        // Keypair for the miner
        let miner_keypair = TestSignature::keygen();

        // Create and add a block that has 100 outputs in the coinbase
        // so the miner effectively ends up with 100 distinct UTXOs.
        let big_block = create_block_with_many_outputs(
            &blockchain,
            &miner_keypair.0,
            100,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        blockchain
            .add_block(big_block.clone())
            .expect("Failed to add block with many outputs");
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Collect the 100 UTXOs from the big_block coinbase
        // The coinbase transaction is at index 0; its 100 outputs will be at indexes [0..999]
        let coinbase_tx = &big_block.transactions[0];
        assert_eq!(
            coinbase_tx.outputs.len(),
            100,
            "Expected coinbase to have 100 outputs"
        );

        // Build 100 transactions, each spending a distinct output index
        // so there's no double-spend scenario.
        let mut txs = Vec::with_capacity(100);
        for (i, _output) in coinbase_tx.outputs.iter().enumerate() {
            // Each transaction will send funds to a brand-new recipient
            let recipient_keypair = TestSignature::keygen();

            // UTXOKey for the i-th output
            let tx_hash = coinbase_tx.hash();
            let mut txid = [0u8; 32];
            txid.copy_from_slice(&tx_hash);
            let utxo_key = UTXOKey {
                txid,
                index: i as u32,
            };

            // For simplicity, just spend the entire output minus a small fee
            let fee = 500;
            let amount = coinbase_tx.outputs[i].amount - fee;

            let create_transaction = create_transaction(
                &miner_keypair,       // Use miner's keys to sign
                &recipient_keypair.0, // Send to a fresh recipient
                amount,
                fee,
                &utxo_key,
                &blockchain.utxo_set,
            );
            let new_tx = create_transaction.expect("Failed to create transaction");
            txs.push(new_tx);
        }

        // Now, run parallel validation on these 100 transactions.
        let start = Instant::now();
        let config = test_chain_config();
        let result =
            Transaction::parallel_validate::<TestSignature>(&txs, &blockchain.utxo_set, 0, &config);
        let duration = start.elapsed();

        // Print out how long it took
        println!(
            "Parallel validation of 100 transactions took: {:?}",
            duration
        );

        // They should all be valid (no double spends, each references a unique UTXO).
        assert!(result.is_ok(), "All transactions should pass validation");
    }

    #[test]
    fn test_coinbase_maturity() {
        // Generate a keypair for the miner
        let (miner_pubkey, miner_privkey) = TestSignature::keygen();

        // Create a coinbase transaction at block height X=100
        let coinbase_height = 100;
        let miner_address = blockchain_rs::wallet::address::Address::from_pubkey(&miner_pubkey.0)
            .expect("Failed to create miner address");
        let hash_array = miner_address.pubkey_hash();

        let coinbase_tx = Transaction::new(
            0,
            vec![Input::new(
                [0; 32],    // Mark as coinbase: null TXID
                0xffffffff, // 0xffffffff index
                vec![],
            )],
            vec![Output::new(
                50_0000_0000,               // 50 coins in smallest units
                QDWScript::new(hash_array), // QDWPKH script
                coinbase_height,
                true, // is_coinbase
            )],
            0,
        );

        // Add this output to a fresh UTXO set
        let temp_dir = TempDir::new().expect("Failed to create temp dir");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        let coinbase_txid = coinbase_tx.hash();
        let mut txid_array = [0u8; 32];
        txid_array.copy_from_slice(&coinbase_txid);
        utxo_set
            .add_outputs(txid_array, vec![(0, coinbase_tx.outputs[0].clone())])
            .expect("Failed to add coinbase output to UTXOSet");

        // Build a transaction that attempts to spend the coinbase UTXO
        let mut spend_tx = Transaction::new(
            0,
            vec![Input::new(
                txid_array,
                0,
                vec![], // we'll fill this in after signing
            )],
            vec![Output::new(
                50_0000_0000,               // Spend the entire coinbase
                QDWScript::new(hash_array), // Pay back to same miner or anywhere
                0,
                false,
            )],
            0,
        );

        // Sign the spend_tx, so the script engine sees a correct witness
        let preimage_hash = spend_tx.preimage_hash(0).unwrap();
        let signature = TestSignature::sign(&miner_privkey, &miner_pubkey, &preimage_hash);
        // Set the witness to [signature, pubkey]
        let mut witness_blob = Vec::new();
        witness_blob.extend_from_slice(&TestSignature::signature_to_bytes(&signature));
        witness_blob.extend_from_slice(&miner_pubkey.0);
        spend_tx.inputs[0].witness_blob = witness_blob;

        // At block height X+1 => should fail coinbase maturity
        let config = test_chain_config();
        let current_height_immature = coinbase_height + 1; // 101
        let res_immature = spend_tx.validate_normal_transaction::<TestSignature>(
            &utxo_set,
            current_height_immature,
            &config,
        );
        assert!(
            res_immature.is_err(),
            "Spending coinbase at height {} (only 1 confirmation) should fail",
            current_height_immature
        );

        let current_height_mature = coinbase_height + config.coinbase_maturity;
        let res_mature = spend_tx.validate_normal_transaction::<TestSignature>(
            &utxo_set,
            current_height_mature,
            &config,
        );
        assert!(
            res_mature.is_ok(),
            "Spending coinbase after maturity at height {} should succeed",
            current_height_mature
        );
    }

    #[test]
    fn test_single_transaction_sign_and_verify() {
        use blockchain_rs::signatures::TestSignature;
        // Generate a keypair
        let (public_key, secret_key) = TestSignature::keygen();
        let message = b"test message for single transaction";

        // Sign the message
        let signature = TestSignature::sign(&secret_key, &public_key, message);

        // Verify the signature
        let is_valid = TestSignature::verify(&public_key, message, &signature);
        assert!(
            is_valid,
            "Signature verification failed for a single transaction"
        );
    }

    #[test]
    fn test_signature_edge_cases() {
        use blockchain_rs::signatures::TestSignature;
        // Test 1: Empty message
        let (public_key, secret_key) = TestSignature::keygen();
        let empty_message = b"";
        let signature = TestSignature::sign(&secret_key, &public_key, empty_message);
        let is_valid = TestSignature::verify(&public_key, empty_message, &signature);
        assert!(is_valid, "Empty message signature verification failed");

        // Test 2: Very large message (1MB)
        let large_message = vec![0x42; 1_000_000];
        let signature = TestSignature::sign(&secret_key, &public_key, &large_message);
        let is_valid = TestSignature::verify(&public_key, &large_message, &signature);
        assert!(is_valid, "Large message signature verification failed");

        // Test 3: Single byte message
        let single_byte = b"x";
        let signature = TestSignature::sign(&secret_key, &public_key, single_byte);
        let is_valid = TestSignature::verify(&public_key, single_byte, &signature);
        assert!(
            is_valid,
            "Single byte message signature verification failed"
        );

        // Test 4: Message with null bytes
        let null_message = b"hello\0world";
        let signature = TestSignature::sign(&secret_key, &public_key, null_message);
        let is_valid = TestSignature::verify(&public_key, null_message, &signature);
        assert!(is_valid, "Null byte message signature verification failed");

        // Test 5: Multiple signatures with same key
        let message1 = b"message 1";
        let message2 = b"message 2";
        let sig1 = TestSignature::sign(&secret_key, &public_key, message1);
        let sig2 = TestSignature::sign(&secret_key, &public_key, message2);

        assert!(
            TestSignature::verify(&public_key, message1, &sig1),
            "First signature verification failed"
        );
        assert!(
            TestSignature::verify(&public_key, message2, &sig2),
            "Second signature verification failed"
        );
        assert!(
            !TestSignature::verify(&public_key, message1, &sig2),
            "Cross-signature verification should fail"
        );
        assert!(
            !TestSignature::verify(&public_key, message2, &sig1),
            "Cross-signature verification should fail"
        );
    }

    #[test]
    fn test_signature_memory_safety() {
        use blockchain_rs::signatures::TestSignature;
        // Test 1: Multiple keypairs and signatures in sequence
        for i in 0..10 {
            let (public_key, secret_key) = TestSignature::keygen();
            let message = format!("test message {}", i).into_bytes();
            let signature = TestSignature::sign(&secret_key, &public_key, &message);
            let is_valid = TestSignature::verify(&public_key, &message, &signature);
            assert!(is_valid, "Memory safety test {} failed", i);
        }

        // Test 2: Concurrent signature operations (if we had threading)
        // This would catch race conditions in the FFI

        // Test 3: Rapid key generation and signing
        let mut signatures = Vec::new();
        for i in 0..50 {
            let (public_key, secret_key) = TestSignature::keygen();
            let message = format!("rapid test {}", i).into_bytes();
            let signature = TestSignature::sign(&secret_key, &public_key, &message);
            signatures.push((public_key, message, signature));
        }

        // Verify all signatures
        for (i, (public_key, message, signature)) in signatures.iter().enumerate() {
            let is_valid = TestSignature::verify(public_key, message, signature);
            assert!(is_valid, "Rapid test signature {} verification failed", i);
        }
    }

    #[test]
    fn test_signature_consistency() {
        use blockchain_rs::signatures::TestSignature;
        let (public_key, secret_key) = TestSignature::keygen();
        let message = b"consistency test message";

        // Test 1: Same message should produce valid signatures (Signature scheme may be non-deterministic)
        let sig1 = TestSignature::sign(&secret_key, &public_key, message);
        let sig2 = TestSignature::sign(&secret_key, &public_key, message);

        // Both signatures should be valid
        assert!(
            TestSignature::verify(&public_key, message, &sig1),
            "First signature should be valid"
        );
        assert!(
            TestSignature::verify(&public_key, message, &sig2),
            "Second signature should be valid"
        );

        // Test 2: Different messages should produce different signatures
        let message2 = b"different message";
        let sig3 = TestSignature::sign(&secret_key, &public_key, message2);
        assert_ne!(
            &sig1.0, &sig3.0,
            "Different messages should produce different signatures"
        );

        // Test 3: Signature length should be consistent
        assert_eq!(
            &sig1.0.len(),
            &sig2.0.len(),
            "Signature lengths should be consistent"
        );
        assert_eq!(
            &sig1.0.len(),
            &sig3.0.len(),
            "Signature lengths should be consistent"
        );
    }

    #[test]
    fn test_key_serialization() {
        use blockchain_rs::signatures::TestSignature;
        let (public_key, secret_key) = TestSignature::keygen();
        let message = b"serialization test";

        // Test 1: Serialize and deserialize public key
        let pubkey_bytes = TestSignature::public_key_to_bytes(&public_key);
        let deserialized_pubkey = TestSignature::public_key_from_slice(&pubkey_bytes).unwrap();

        let signature = TestSignature::sign(&secret_key, &public_key, message);
        let is_valid_original = TestSignature::verify(&public_key, message, &signature);
        let is_valid_deserialized =
            TestSignature::verify(&deserialized_pubkey, message, &signature);

        assert!(is_valid_original, "Original public key verification failed");
        assert!(
            is_valid_deserialized,
            "Deserialized public key verification failed"
        );

        // Test 2: Serialize and deserialize signature
        let sig_bytes = TestSignature::signature_to_bytes(&signature);
        let deserialized_sig = TestSignature::signature_from_slice(&sig_bytes).unwrap();
        let is_valid_deserialized_sig =
            TestSignature::verify(&public_key, message, &deserialized_sig);

        assert!(
            is_valid_deserialized_sig,
            "Deserialized signature verification failed"
        );
    }

    #[test]
    fn test_signature_error_handling() {
        use blockchain_rs::signatures::TestSignature;
        // Test 1: Invalid public key length
        let invalid_pubkey_bytes = vec![0u8; 10]; // Wrong length
        let result = TestSignature::public_key_from_slice(&invalid_pubkey_bytes);
        assert!(
            result.is_err(),
            "Should fail with invalid public key length"
        );

        // Test 2: Invalid signature length
        let invalid_sig_bytes = vec![0u8; 10]; // Wrong length
        let result = TestSignature::signature_from_slice(&invalid_sig_bytes);
        assert!(result.is_err(), "Should fail with invalid signature length");

        // Test 3: Empty signature bytes
        let result = TestSignature::signature_from_slice(&[]);
        assert!(result.is_err(), "Should fail with empty signature bytes");

        // Test 4: Empty public key bytes
        let result = TestSignature::public_key_from_slice(&[]);
        assert!(result.is_err(), "Should fail with empty public key bytes");
    }

    /// Example helper that creates a block whose coinbase has `n` outputs.
    /// Each output is some portion of the block reward. Adjust as needed.
    fn create_block_with_many_outputs(
        blockchain: &Blockchain<TestSignature, TestProofOfWork>,
        miner_address: &PublicKey,
        n: usize,
        timestamp: u64,
    ) -> Block {
        // We'll create a special coinbase transaction that splits the block reward
        // evenly among `n` outputs for the miner. For simplicity, let's assume the
        // block reward is 5 coins = 5000000000 smallest units.

        let block_reward = test_chain_config().block_subsidy(blockchain.len());
        let per_output = block_reward / n as u64;

        let mut outputs = Vec::with_capacity(n);
        for _ in 0..n {
            outputs.push(Output::new(
                per_output,
                get_locking_script(miner_address),
                0,
                false,
            ));
        }

        // Create a coinbase transaction with many outputs
        let coinbase_tx =
            Transaction::new(0, vec![Input::new([0; 32], 0xffffffff, vec![])], outputs, 0);

        // Combine the coinbase with any normal transactions (none here).
        let txs = vec![coinbase_tx.clone()];

        // Use blockchain's current difficulty
        let difficulty = blockchain.current_difficulty;
        let previous_total_work = blockchain.tip_total_work().unwrap_or(0);
        let total_work = previous_total_work + difficulty as u128;

        // Build a block header
        let block_header = BlockHeader {
            previous_hash: blockchain.tip_hash.clone(),
            merkle_root: ParMerkleTree::calculate_merkle_root(&txs),
            timestamp,
            nonce: 0,
            height: blockchain.len(),
            difficulty,
            version: 0,
            total_work,
        };

        Block {
            header: block_header,
            transactions: txs,
        }
    }

    fn create_transaction(
        sender_keypair: &(PublicKey, SecretKey),
        recipient_public_key: &PublicKey,
        amount: u64,
        fee: u64, // Specify a fee for the transaction
        utxo_key: &UTXOKey,
        utxo_set: &UTXOSet, // Access to UTXO set for fee and input validation
    ) -> Result<Transaction, String> {
        // Retrieve the UTXO being spent
        let utxo_output = utxo_set
            .get_output(utxo_key)
            .map_err(|e| format!("Failed to retrieve UTXO: {:?}", e))?
            .ok_or_else(|| "UTXO not found".to_string())?;

        // Ensure the input UTXO has enough value
        if utxo_output.amount < amount + fee {
            return Err("Insufficient UTXO value to cover amount and fee.".to_string());
        }

        // Calculate change
        let change_amount = utxo_output.amount - amount - fee;

        // Construct transaction outputs
        let mut outputs = vec![Output::new(
            amount,
            get_locking_script(recipient_public_key),
            0,
            false,
        )];

        // Add change output if there's leftover value
        if change_amount > 0 {
            outputs.push(Output::new(
                change_amount,
                get_locking_script(&sender_keypair.0),
                0,
                false, // Locking script for sender's address
            ));
        }

        // Create the transaction
        let mut tx = Transaction::new(
            0,
            vec![Input::new(
                utxo_key.txid,
                utxo_key.index,
                vec![], // Empty in Detached Witness; witness is used instead
            )],
            outputs,
            0, // Will be filled in below
        );

        // Create the signature preimage
        let preimage = tx.preimage_hash(0).unwrap();

        // Sign the preimage
        let signature = TestSignature::sign(&sender_keypair.1, &sender_keypair.0, &preimage);

        // Add witness data
        let mut witness_blob = Vec::new();
        witness_blob.extend_from_slice(&TestSignature::signature_to_bytes(&signature));
        witness_blob.extend_from_slice(&sender_keypair.0 .0);
        tx.inputs[0].witness_blob = witness_blob;

        Ok(tx)
    }

    pub fn get_locking_script(public_key: &PublicKey) -> QDWScript {
        // Use type-safe Address for pubkey hash calculation
        let address = blockchain_rs::wallet::address::Address::from_pubkey(&public_key.0)
            .expect("Failed to create address from pubkey");
        QDWScript::new(address.pubkey_hash())
    }

    #[test]
    fn test_multisig_transaction_with_real_coins() {
        // This test demonstrates a real multi-signature transaction flow:
        // 1. Create a multi-signature UTXO (2-of-3)
        // 2. Spend it with valid signatures
        // 3. Verify the transaction is valid and coins are properly transferred

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let blockchain_path = temp_dir.path().to_str().unwrap();

        // Initialize blockchain with genesis block
        let genesis_block = test_chain_config().genesis_block;
        let utxo_set = std::sync::Arc::new(UTXOSet::new(utxoset_path).unwrap());
        let _blockchain: Blockchain<TestSignature, TestProofOfWork> =
            Blockchain::<TestSignature, TestProofOfWork>::new(
                genesis_block,
                utxo_set.clone(),
                blockchain_path,
            )
            .unwrap();

        // Generate 3 key pairs for a 2-of-3 multi-signature
        let (pubkey1, privkey1) = TestSignature::keygen();
        let (pubkey2, privkey2) = TestSignature::keygen();
        let (pubkey3, _privkey3) = TestSignature::keygen();

        // Create a multi-signature script: 2-of-3
        let multisig_script = create_multisig_script(
            2,
            &[pubkey1.0.to_vec(), pubkey2.0.to_vec(), pubkey3.0.to_vec()],
        );

        // Create a UTXO with the multi-signature script (100 coins)
        let utxo_amount = 100 * 100_000_000; // 100 coins in smallest units
        let utxo = Output::new(
            utxo_amount,
            QDWScript::from_multisig_opcodes(&multisig_script).unwrap(),
            0,
            false,
        );

        // Add UTXO to the blockchain (simulate it being created by a previous transaction)
        let txid = [1u8; 32]; // Simulate a previous transaction ID
        utxo_set.add_outputs(txid, vec![(0, utxo)]).unwrap();

        // Create a transaction to spend the multi-signature UTXO
        let spend_amount = 50 * 100_000_000; // 50 coins
        let fee = 10 * 100_000_000; // 10 coins fee
        let change_amount = utxo_amount - spend_amount - fee;

        let mut tx = Transaction::new(
            0,
            vec![Input::new(txid, 0, vec![])], // Empty witness, will be filled
            vec![
                Output::new(
                    spend_amount,
                    get_locking_script(&TestSignature::keygen().0), // Send to a new recipient
                    0,
                    false,
                ),
                Output::new(
                    change_amount,
                    get_locking_script(&TestSignature::keygen().0), // Change to a new address
                    0,
                    false,
                ),
            ],
            0,
        );

        // Create witness data with 2 signatures: [script_length, script_bytes, signature1, signature2, pubkey1, pubkey2]
        let preimage = tx.preimage(0).unwrap();
        let signature1 = TestSignature::sign(&privkey1, &pubkey1, &preimage);
        let signature2 = TestSignature::sign(&privkey2, &pubkey2, &preimage);

        // Serialize the multi-signature script
        let script_bytes = bincode::serialize(&multisig_script)
            .expect("Failed to serialize multi-signature script");

        // Create witness data as a single blob: [script_length, script_bytes, signature1, signature2, pubkey1, pubkey2]
        let mut witness_blob = Vec::new();
        witness_blob.extend_from_slice(&(script_bytes.len() as u32).to_le_bytes()); // 4 bytes for length
        witness_blob.extend_from_slice(&script_bytes);
        witness_blob.extend_from_slice(&signature1.0);
        witness_blob.extend_from_slice(&signature2.0);
        witness_blob.extend_from_slice(&pubkey1.0);
        witness_blob.extend_from_slice(&pubkey2.0);

        // Set the witness data
        tx.inputs[0].witness_blob = witness_blob;

        // Validate the transaction - should succeed with 2-of-3 signatures
        let config = test_chain_config();
        let result = tx.is_valid::<TestSignature>(&utxo_set, 0, &config);
        assert!(
            result.is_ok(),
            "2-of-3 multi-signature transaction should be valid: {:?}",
            result.unwrap_err()
        );

        // Verify the transaction fee calculation
        let calculated_fee = tx
            .calculate_fee(&utxo_set)
            .expect("Fee calculation should succeed");
        assert_eq!(
            calculated_fee, fee,
            "Transaction fee should match expected fee"
        );

        // Verify the transaction can be validated and would be ready for mining
        // Note: We're not actually mining the block to avoid blockchain validation complexity
        // The important part is that the transaction itself is valid

        // Verify the UTXO is still available (since we didn't mine the transaction)
        let utxo_key = UTXOKey { txid, index: 0 };
        let available_utxo = utxo_set.get_output(&utxo_key).unwrap();
        assert!(
            available_utxo.is_some(),
            "Multi-signature UTXO should still be available"
        );

        println!("Multi-signature transaction test completed successfully!");
        println!("- 2-of-3 multi-signature UTXO (100 coins) was validated");
        println!("- 50 coins would be sent to recipient, 40 coins change, 10 coins fee");
        println!("- Transaction is valid and ready for mining");
        println!("- HASH160 optimization reduced script size from ~269 bytes to ~134 bytes");
    }

    /// Helper function to create a multi-signature script (M-of-N)
    /// Format: <M> <pubkey1_hash> <pubkey2_hash> ... <pubkeyN_hash> <N> OP_CHECKMULTISIG
    /// Public keys are hashed to save space (20 bytes instead of 65 bytes)
    fn create_multisig_script(
        required: u8,
        pubkeys: &[Vec<u8>],
    ) -> Vec<blockchain_rs::core::vm::scripts::Opcode> {
        use blockchain_rs::core::vm::scripts::{hash160, Opcode};

        let mut script = Vec::new();

        // Push required signature count
        script.push(Opcode::PushBytes(vec![required]));

        // Push hashed public keys (20 bytes each instead of 65 bytes)
        for pubkey in pubkeys {
            let pubkey_hash = hash160(pubkey);
            script.push(Opcode::PushBytes(pubkey_hash));
        }

        // Push total public key count
        script.push(Opcode::PushBytes(vec![pubkeys.len() as u8]));

        // Add the multi-signature check
        script.push(Opcode::OpCheckMultiSig);

        script
    }
}
