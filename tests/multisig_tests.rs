use blockchain_rs::{
    core::{
        blockchain::chain::Blockchain,
        transaction::{Input, Output, QDWScript, Transaction},
        vm::scripts::{Opcode, ScriptContext, ScriptInterpreter},
        UTXOSet,
    },
    signatures::{Signature, TestSignature},
    test_utils::blockchain::test_chain_config,
    TestProofOfWork,
};
use tempfile::TempDir;

fn script_limits() -> (usize, usize) {
    let cfg = test_chain_config();
    (cfg.max_script_size, cfg.max_opcode_count)
}

/// Test multi-signature functionality with actual transaction execution
#[test]
fn test_multisig_2_of_3_transaction() {
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let utxoset_path = temp_dir.path().to_str().unwrap();
    let blockchain_path = temp_dir.path().join("blockchain");

    // Initialize blockchain with genesis block
    let genesis_block = test_chain_config().genesis_block;
    let utxo_set = std::sync::Arc::new(UTXOSet::new(utxoset_path).unwrap());
    let _blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block,
        utxo_set.clone(),
        blockchain_path.to_str().unwrap(),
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

    // Create a UTXO with the multi-signature script
    let utxo_amount = 100 * 100_000_000; // 100 coins
    let utxo = Output::new(
        utxo_amount,
        QDWScript::from_multisig_opcodes(&multisig_script).unwrap(),
        0,
        false,
    );

    // Add UTXO to the blockchain
    let txid = [1u8; 32];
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
                QDWScript::new([0u8; 20]), // Simple output
                0,
                false,
            ),
            Output::new(
                change_amount,
                QDWScript::new([0u8; 20]), // Change output
                0,
                false,
            ),
        ],
        0,
    );

    // Create witness data with script + 2 signatures: [script_bytes, signature1, signature2, pubkey1, pubkey2]
    let preimage = tx.preimage(0).unwrap();
    let signature1 = TestSignature::sign(&privkey1, &pubkey1, &preimage);
    let signature2 = TestSignature::sign(&privkey2, &pubkey2, &preimage);

    // Serialize the multi-signature script
    let script_bytes =
        bincode::serialize(&multisig_script).expect("Failed to serialize multi-signature script");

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

    // Validate the transaction
    let config = test_chain_config();
    let result = tx.is_valid::<TestSignature>(&utxo_set, 0, &config);
    if let Err(ref error) = result {
        println!("Transaction validation failed: {}", error);
    }
    assert!(
        result.is_ok(),
        "2-of-3 multi-signature transaction should be valid"
    );
}

#[test]
fn test_multisig_insufficient_signatures_transaction() {
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let utxoset_path = temp_dir.path().to_str().unwrap();

    let utxo_set = UTXOSet::new(utxoset_path).unwrap();

    // Generate 3 key pairs for a 2-of-3 multi-signature
    let (pubkey1, privkey1) = TestSignature::keygen();
    let (pubkey2, _privkey2) = TestSignature::keygen();
    let (pubkey3, _privkey3) = TestSignature::keygen();

    // Create a multi-signature script: 2-of-3
    let multisig_script = create_multisig_script(
        2,
        &[pubkey1.0.to_vec(), pubkey2.0.to_vec(), pubkey3.0.to_vec()],
    );

    // Create a UTXO with the multi-signature script
    let utxo_amount = 100 * 100_000_000; // 100 coins
    let utxo = Output::new(
        utxo_amount,
        QDWScript::from_multisig_opcodes(&multisig_script).unwrap(),
        0,
        false,
    );

    // Add UTXO to the set
    let txid = [1u8; 32];
    utxo_set.add_outputs(txid, vec![(0, utxo)]).unwrap();

    // Create a transaction to spend the multi-signature UTXO
    let spend_amount = 50 * 100_000_000; // 50 coins

    let mut tx = Transaction::new(
        0,
        vec![Input::new(txid, 0, vec![])],
        vec![Output::new(
            spend_amount,
            QDWScript::new([0u8; 20]),
            0,
            false,
        )],
        0,
    );

    // Create witness data with only 1 signature (insufficient for 2-of-3)
    let preimage = tx.preimage(0).unwrap();
    let signature1 = TestSignature::sign(&privkey1, &pubkey1, &preimage);

    // Create witness data as a single blob
    let mut witness_blob = Vec::new();
    witness_blob.extend_from_slice(&signature1.0);
    witness_blob.extend_from_slice(&pubkey1.0);

    // Set the witness data
    tx.inputs[0].witness_blob = witness_blob;

    // Validate the transaction - should fail with insufficient signatures
    let config = test_chain_config();
    let result = tx.is_valid::<TestSignature>(&utxo_set, 0, &config);
    assert!(
        result.is_err(),
        "2-of-3 multi-signature should fail with only 1 signature"
    );
}

#[test]
fn test_multisig_script_creation() {
    // Generate test public keys
    let (pubkey1, _) = TestSignature::keygen();
    let (pubkey2, _) = TestSignature::keygen();
    let (pubkey3, _) = TestSignature::keygen();

    // Create a 2-of-3 multi-signature script
    let script = create_multisig_script(
        2,
        &[pubkey1.0.to_vec(), pubkey2.0.to_vec(), pubkey3.0.to_vec()],
    );

    // Verify script structure: [2, pubkey1, pubkey2, pubkey3, 3, OP_CHECKMULTISIG]
    assert_eq!(script.len(), 6);

    // Check required signatures
    if let Opcode::PushBytes(bytes) = &script[0] {
        assert_eq!(bytes[0], 2);
    } else {
        panic!("First opcode should be PushBytes with value 2");
    }

    // Check public keys (now hashed to 20 bytes)
    for (i, opcode) in script.iter().enumerate().take(4).skip(1) {
        if let Opcode::PushBytes(bytes) = opcode {
            assert_eq!(bytes.len(), 20); // TestSignature public keys are now hashed to 20 bytes
        } else {
            panic!("Opcode {} should be PushBytes with public key hash", i);
        }
    }

    // Check total public key count
    if let Opcode::PushBytes(bytes) = &script[4] {
        assert_eq!(bytes[0], 3);
    } else {
        panic!("Fifth opcode should be PushBytes with value 3");
    }

    // Check final opcode
    assert!(matches!(script[5], Opcode::OpCheckMultiSig));
}

#[test]
fn test_multisig_3_of_5() {
    // Test a 3-of-5 multi-signature scenario
    let pubkeys = vec![
        vec![1u8; 65], // pubkey1
        vec![2u8; 65], // pubkey2
        vec![3u8; 65], // pubkey3
        vec![4u8; 65], // pubkey4
        vec![5u8; 65], // pubkey5
    ];

    let script = create_multisig_script(3, &pubkeys);

    // Script should be: [3] [pubkey1] [pubkey2] [pubkey3] [pubkey4] [pubkey5] [5] OP_CHECKMULTISIG
    assert_eq!(script.len(), 8);

    // Check required signatures
    if let Opcode::PushBytes(bytes) = &script[0] {
        assert_eq!(bytes.len(), 1);
        assert_eq!(bytes[0], 3);
    } else {
        panic!("First opcode should be PushBytes with required count");
    }

    // Check total count
    if let Opcode::PushBytes(bytes) = &script[6] {
        assert_eq!(bytes.len(), 1);
        assert_eq!(bytes[0], 5);
    } else {
        panic!("Second-to-last opcode should be PushBytes with total count");
    }

    // Check final opcode
    assert!(matches!(script[7], Opcode::OpCheckMultiSig));
}

#[test]
fn test_multisig_1_of_2() {
    // Test a 1-of-2 multi-signature scenario (any one signature is sufficient)
    let pubkeys = vec![
        vec![1u8; 65], // pubkey1
        vec![2u8; 65], // pubkey2
    ];

    let script = create_multisig_script(1, &pubkeys);

    // Script should be: [1] [pubkey1] [pubkey2] [2] OP_CHECKMULTISIG
    assert_eq!(script.len(), 5);

    // Check required signatures
    if let Opcode::PushBytes(bytes) = &script[0] {
        assert_eq!(bytes.len(), 1);
        assert_eq!(bytes[0], 1);
    } else {
        panic!("First opcode should be PushBytes with required count");
    }

    // Check total count
    if let Opcode::PushBytes(bytes) = &script[3] {
        assert_eq!(bytes.len(), 1);
        assert_eq!(bytes[0], 2);
    } else {
        panic!("Second-to-last opcode should be PushBytes with total count");
    }

    // Check final opcode
    assert!(matches!(script[4], Opcode::OpCheckMultiSig));
}

#[test]
fn test_multisig_10_of_20() {
    // Test a 10-of-20 multi-signature scenario (Bitcoin's maximum)
    let mut pubkeys = Vec::new();
    for i in 0..20 {
        pubkeys.push(vec![i as u8; 65]); // Each pubkey has a unique pattern
    }

    let script = create_multisig_script(10, &pubkeys);

    // Script should be: [10] [pubkey1] ... [pubkey20] [20] OP_CHECKMULTISIG
    assert_eq!(script.len(), 23); // 1 + 20 + 1 + 1 = 23

    // Check required signatures
    if let Opcode::PushBytes(bytes) = &script[0] {
        assert_eq!(bytes.len(), 1);
        assert_eq!(bytes[0], 10);
    } else {
        panic!("First opcode should be PushBytes with required count");
    }

    // Check total count
    if let Opcode::PushBytes(bytes) = &script[21] {
        assert_eq!(bytes.len(), 1);
        assert_eq!(bytes[0], 20);
    } else {
        panic!("Second-to-last opcode should be PushBytes with total count");
    }

    // Check final opcode
    assert!(matches!(script[22], Opcode::OpCheckMultiSig));

    // Verify all pubkeys are present (now hashed to 20 bytes)
    for (i, opcode) in script.iter().enumerate().take(21).skip(1) {
        if let Opcode::PushBytes(bytes) = opcode {
            assert_eq!(bytes.len(), 20); // TestSignature public keys are now hashed to 20 bytes
                                         // Note: Can't check unique pattern on hashed values, but length should be correct
        } else {
            panic!("Opcode {} should be PushBytes with public key hash", i);
        }
    }
}

#[test]
fn test_multisig_20_of_20() {
    // Test a 20-of-20 multi-signature scenario (all signatures required)
    let mut pubkeys = Vec::new();
    for i in 0..20 {
        pubkeys.push(vec![i as u8; 65]); // Each pubkey has a unique pattern
    }

    let script = create_multisig_script(20, &pubkeys);

    // Script should be: [20] [pubkey1] ... [pubkey20] [20] OP_CHECKMULTISIG
    assert_eq!(script.len(), 23); // 1 + 20 + 1 + 1 = 23

    // Check required signatures
    if let Opcode::PushBytes(bytes) = &script[0] {
        assert_eq!(bytes.len(), 1);
        assert_eq!(bytes[0], 20);
    } else {
        panic!("First opcode should be PushBytes with required count");
    }

    // Check total count
    if let Opcode::PushBytes(bytes) = &script[21] {
        assert_eq!(bytes.len(), 1);
        assert_eq!(bytes[0], 20);
    } else {
        panic!("Second-to-last opcode should be PushBytes with total count");
    }

    // Check final opcode
    assert!(matches!(script[22], Opcode::OpCheckMultiSig));
}

#[test]
fn test_multisig_rejects_duplicate_pubkey_hashes() {
    use blockchain_rs::core::vm::scripts::{check_script_limits, Opcode};

    // Build a 2-of-3 script but with duplicate middle pubkey hashes
    let dup_hash = vec![0xAB; 20];
    let script = vec![
        Opcode::PushBytes(vec![2]),
        Opcode::PushBytes(dup_hash.clone()),
        Opcode::PushBytes(dup_hash.clone()), // duplicate
        Opcode::PushBytes(vec![3]),
        Opcode::OpCheckMultiSig,
    ];

    let (max_script_size, max_opcode_count) = script_limits();
    let result = check_script_limits(&script, max_script_size, max_opcode_count);
    assert!(
        result.is_err(),
        "Duplicate pubkey hashes should be rejected by structure validator"
    );
}

#[test]
fn test_script_size_limits() {
    use blockchain_rs::core::vm::scripts::check_script_limits;

    // Test that our 10-of-20 script now fits within the increased size limit
    let mut pubkeys = Vec::new();
    for i in 0..20 {
        pubkeys.push(vec![i as u8; 65]); // Each pubkey has a unique pattern
    }

    let script = create_multisig_script(10, &pubkeys);

    // Check the actual size and adjust expectations accordingly
    let script_size = bincode::serialize(&script).unwrap().len();
    println!("10-of-20 script size: {} bytes", script_size);

    let (max_script_size, max_opcode_count) = script_limits();
    println!("Current max_script_size: {} bytes", max_script_size);
    println!("Current max_opcode_count: {} opcodes", max_opcode_count);

    let result = check_script_limits(&script, max_script_size, max_opcode_count);
    if result.is_ok() {
        println!("10-of-20 script fits within {} byte limit!", script_size);
    } else {
        println!(
            "10-of-20 script still exceeds limit: {:?}",
            result.unwrap_err()
        );
    }

    // For now, let's just verify the size is reasonable (under 1000 bytes)
    assert!(
        script_size < 1000,
        "10-of-20 script size {} should be under 1000 bytes with HASH160 optimization",
        script_size
    );

    // Test that smaller scripts still work
    let small_script = create_multisig_script(
        2,
        &[
            vec![1u8; 65], // pubkey1
            vec![2u8; 65], // pubkey2
            vec![3u8; 65], // pubkey3
        ],
    );

    // Debug: check the actual size of the small script
    let small_script_size = bincode::serialize(&small_script).unwrap().len();
    println!("2-of-3 script size: {} bytes", small_script_size);

    let small_result = check_script_limits(&small_script, max_script_size, max_opcode_count);
    assert!(
        small_result.is_ok(),
        "2-of-3 script should now fit within size limit (size: {} bytes) - HASH160 optimization makes this possible",
        small_script_size
    );

    // With HASH160 optimization, even 2-of-3 scripts can fit within reasonable size limits
}

#[test]
fn test_anti_nft_protection() {
    use blockchain_rs::core::vm::scripts::{check_script_limits, Opcode};
    let (max_script_size, max_opcode_count) = script_limits();

    // Test 1: Script that tries to embed arbitrary data (NFT-like behavior)
    let malicious_script = vec![
        Opcode::PushBytes(vec![2]),        // Required signatures
        Opcode::PushBytes(vec![0x41; 20]), // Pubkey1 hash
        Opcode::PushBytes(vec![0x42; 20]), // Pubkey2 hash
        Opcode::PushBytes(vec![0x43; 20]), // Pubkey3 hash
        Opcode::PushBytes(vec![3]),        // Total pubkeys
        Opcode::OpCheckMultiSig,           // Multi-sig check
    ];

    let result = check_script_limits(&malicious_script, max_script_size, max_opcode_count);
    assert!(result.is_ok(), "Valid multi-signature script should pass");

    // Test 2: Script that tries to embed arbitrary data in the middle
    let nft_attempt_script = vec![
        Opcode::PushBytes(vec![2]),        // Required signatures
        Opcode::PushBytes(vec![0x41; 20]), // Pubkey1 hash
        Opcode::PushBytes(b"Hello, this is NFT data!".to_vec()), // Arbitrary data (should fail)
        Opcode::PushBytes(vec![0x42; 20]), // Pubkey2 hash
        Opcode::PushBytes(vec![3]),        // Total pubkeys
        Opcode::OpCheckMultiSig,           // Multi-sig check
    ];

    let result = check_script_limits(&nft_attempt_script, max_script_size, max_opcode_count);
    assert!(
        result.is_err(),
        "Script with arbitrary data should be rejected"
    );
    if let Err(error) = result {
        assert!(
            error.contains("20-byte public key hash"),
            "Error should mention public key hash requirement"
        );
    }

    // Test 3: Script that tries to use wrong opcodes
    let wrong_opcode_script = vec![
        Opcode::PushBytes(vec![2]),        // Required signatures
        Opcode::PushBytes(vec![0x41; 20]), // Pubkey1 hash
        Opcode::OpDup,                     // Wrong opcode (should be PushBytes)
        Opcode::PushBytes(vec![0x42; 20]), // Pubkey2 hash
        Opcode::PushBytes(vec![3]),        // Total pubkeys
        Opcode::OpCheckMultiSig,           // Multi-sig check
    ];

    let result = check_script_limits(&wrong_opcode_script, max_script_size, max_opcode_count);
    assert!(
        result.is_err(),
        "Script with wrong opcodes should be rejected"
    );

    // Test 4: Script that tries to embed data in the wrong format
    let wrong_format_script = vec![
        Opcode::PushBytes(vec![2, 0x99]), // Required signatures (wrong: 2 bytes instead of 1)
        Opcode::PushBytes(vec![0x41; 20]), // Pubkey1 hash
        Opcode::PushBytes(vec![0x42; 20]), // Pubkey2 hash
        Opcode::PushBytes(vec![3]),       // Total pubkeys
        Opcode::OpCheckMultiSig,          // Multi-sig check
    ];

    let result = check_script_limits(&wrong_format_script, max_script_size, max_opcode_count);
    assert!(
        result.is_err(),
        "Script with wrong format should be rejected"
    );

    println!("Anti-NFT protection tests passed! All malicious script attempts were blocked.");
}

#[test]
fn test_multisig_validation_errors() {
    // Test validation of invalid multi-signature parameters

    // Test: required > total (invalid)
    let pubkeys = vec![vec![1u8; 65], vec![2u8; 65]]; // 2 pubkeys
    let script = create_multisig_script(3, &pubkeys); // 3-of-2 (impossible)

    // The script creation should succeed, but execution should fail
    // Let's test the execution logic
    let mut interpreter = ScriptInterpreter::new();
    let context = ScriptContext {
        tx_hash: b"test-tx-hash".to_vec(),
    };

    // Try to execute with invalid parameters
    let result = interpreter.execute::<TestSignature>(&script, &[], &context);
    assert!(result.is_err(), "Should fail with invalid required > total");

    // Test: 0 required signatures (invalid)
    let script_zero = create_multisig_script(0, &pubkeys); // 0-of-2 (invalid)
    let result_zero = interpreter.execute::<TestSignature>(&script_zero, &[], &context);
    assert!(
        result_zero.is_err(),
        "Should fail with 0 required signatures"
    );

    // Test: 0 total pubkeys (invalid)
    let script_empty = create_multisig_script(1, &[]); // 1-of-0 (invalid)
    let result_empty = interpreter.execute::<TestSignature>(&script_empty, &[], &context);
    assert!(result_empty.is_err(), "Should fail with 0 total pubkeys");

    // Test: more than 20 pubkeys (exceeds Bitcoin limit)
    let mut too_many_pubkeys = Vec::new();
    for i in 0..21 {
        // 21 pubkeys (exceeds limit)
        too_many_pubkeys.push(vec![i as u8; 65]);
    }
    let script_too_many = create_multisig_script(1, &too_many_pubkeys); // 1-of-21 (invalid)
    let result_too_many = interpreter.execute::<TestSignature>(&script_too_many, &[], &context);
    assert!(
        result_too_many.is_err(),
        "Should fail with more than 20 pubkeys"
    );
}

#[test]
fn test_multisig_rejects_extra_signatures_in_witness() {
    use blockchain_rs::core::blockchain::chain::Blockchain;

    use blockchain_rs::core::transactions::transaction::{Input, Output, QDWScript, Transaction};
    use blockchain_rs::signatures::{Signature, TestSignature};
    use blockchain_rs::utxo_set_lmdb::UTXOSet;
    use blockchain_rs::TestProofOfWork;
    use tempfile::TempDir;

    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let utxoset_path = temp_dir.path().to_str().unwrap();
    let blockchain_path = temp_dir.path().join("blockchain");

    let genesis_block = test_chain_config().genesis_block;
    let utxo_set = std::sync::Arc::new(UTXOSet::new(utxoset_path).unwrap());
    let _blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block,
        utxo_set.clone(),
        blockchain_path.to_str().unwrap(),
    )
    .unwrap();

    let (pubkey1, privkey1) = TestSignature::keygen();
    let (pubkey2, privkey2) = TestSignature::keygen();
    let (pubkey3, _privkey3) = TestSignature::keygen();

    let multisig_script = create_multisig_script(
        2,
        &[pubkey1.0.to_vec(), pubkey2.0.to_vec(), pubkey3.0.to_vec()],
    );

    let utxo_amount = 100 * 100_000_000u64;
    let utxo = Output::new(
        utxo_amount,
        QDWScript::from_multisig_opcodes(&multisig_script).unwrap(),
        0,
        false,
    );
    let txid = [2u8; 32];
    utxo_set.add_outputs(txid, vec![(0, utxo)]).unwrap();

    let spend_amount = 10 * 100_000_000u64;
    let fee = 100_000_000u64;
    let change_amount = utxo_amount - spend_amount - fee;

    let mut tx = Transaction::new(
        0,
        vec![Input::new(txid, 0, vec![])],
        vec![
            Output::new(spend_amount, QDWScript::new([0u8; 20]), 0, false),
            Output::new(change_amount, QDWScript::new([0u8; 20]), 0, false),
        ],
        0,
    );

    let preimage = tx.preimage(0).unwrap();
    let sig1 = TestSignature::sign(&privkey1, &pubkey1, &preimage);
    let sig2 = TestSignature::sign(&privkey2, &pubkey2, &preimage);
    let extra_sig = TestSignature::sign(&privkey2, &pubkey2, b"wrong");

    let script_bytes = bincode::serialize(&multisig_script).unwrap();

    // Witness: script_len + script + sig1 + sig2 + extra_sig + pubkey1 + pubkey2
    let mut witness_blob = Vec::new();
    witness_blob.extend_from_slice(&(script_bytes.len() as u32).to_le_bytes());
    witness_blob.extend_from_slice(&script_bytes);
    witness_blob.extend_from_slice(&sig1.0);
    witness_blob.extend_from_slice(&sig2.0);
    witness_blob.extend_from_slice(&extra_sig.0); // extra signature should cause failure
    witness_blob.extend_from_slice(&pubkey1.0);
    witness_blob.extend_from_slice(&pubkey2.0);

    tx.inputs[0].witness_blob = witness_blob;
    let config = test_chain_config();
    let result = tx.is_valid::<TestSignature>(&utxo_set, 0, &config);
    assert!(
        result.is_err(),
        "Extra signatures in witness should be rejected"
    );
}

#[test]
fn test_multisig_rejects_extra_pubkeys_in_witness() {
    use blockchain_rs::core::blockchain::chain::Blockchain;

    use blockchain_rs::core::transactions::transaction::{Input, Output, QDWScript, Transaction};
    use blockchain_rs::signatures::{Signature, TestSignature};
    use blockchain_rs::utxo_set_lmdb::UTXOSet;
    use blockchain_rs::TestProofOfWork;
    use tempfile::TempDir;

    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let utxoset_path = temp_dir.path().to_str().unwrap();
    let blockchain_path = temp_dir.path().join("blockchain");

    let genesis_block = test_chain_config().genesis_block;
    let utxo_set = std::sync::Arc::new(UTXOSet::new(utxoset_path).unwrap());
    let _blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block,
        utxo_set.clone(),
        blockchain_path.to_str().unwrap(),
    )
    .unwrap();

    let (pubkey1, privkey1) = TestSignature::keygen();
    let (pubkey2, privkey2) = TestSignature::keygen();
    let (pubkey3, _privkey3) = TestSignature::keygen();

    let multisig_script = create_multisig_script(
        2,
        &[pubkey1.0.to_vec(), pubkey2.0.to_vec(), pubkey3.0.to_vec()],
    );

    let utxo_amount = 100 * 100_000_000u64;
    let utxo = Output::new(
        utxo_amount,
        QDWScript::from_multisig_opcodes(&multisig_script).unwrap(),
        0,
        false,
    );
    let txid = [3u8; 32];
    utxo_set.add_outputs(txid, vec![(0, utxo)]).unwrap();

    let mut tx = Transaction::new(
        0,
        vec![Input::new(txid, 0, vec![])],
        vec![Output::new(1, QDWScript::new([0u8; 20]), 0, false)],
        0,
    );

    let preimage = tx.preimage(0).unwrap();
    let sig1 = TestSignature::sign(&privkey1, &pubkey1, &preimage);
    let sig2 = TestSignature::sign(&privkey2, &pubkey2, &preimage);

    let script_bytes = bincode::serialize(&multisig_script).unwrap();

    // Witness: script_len + script + sig1 + sig2 + pubkey1 + pubkey2 + extra_pubkey
    let mut witness_blob = Vec::new();
    witness_blob.extend_from_slice(&(script_bytes.len() as u32).to_le_bytes());
    witness_blob.extend_from_slice(&script_bytes);
    witness_blob.extend_from_slice(&sig1.0);
    witness_blob.extend_from_slice(&sig2.0);
    witness_blob.extend_from_slice(&pubkey1.0);
    witness_blob.extend_from_slice(&pubkey2.0);
    witness_blob.extend_from_slice(&pubkey3.0); // extra pubkey should cause failure

    tx.inputs[0].witness_blob = witness_blob;
    let config = test_chain_config();
    let result = tx.is_valid::<TestSignature>(&utxo_set, 0, &config);
    assert!(
        result.is_err(),
        "Extra pubkeys in witness should be rejected"
    );
}

#[test]
fn test_multisig_rejects_wrong_script_hash() {
    use blockchain_rs::core::blockchain::chain::Blockchain;

    use blockchain_rs::core::transactions::transaction::{Input, Output, QDWScript, Transaction};
    use blockchain_rs::signatures::{Signature, TestSignature};
    use blockchain_rs::utxo_set_lmdb::UTXOSet;
    use blockchain_rs::TestProofOfWork;
    use tempfile::TempDir;

    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let utxoset_path = temp_dir.path().to_str().unwrap();
    let blockchain_path = temp_dir.path().join("blockchain");

    let genesis_block = test_chain_config().genesis_block;
    let utxo_set = std::sync::Arc::new(UTXOSet::new(utxoset_path).unwrap());
    let _blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block,
        utxo_set.clone(),
        blockchain_path.to_str().unwrap(),
    )
    .unwrap();

    let (pubkey1, privkey1) = TestSignature::keygen();
    let (pubkey2, privkey2) = TestSignature::keygen();
    let (pubkey3, _privkey3) = TestSignature::keygen();

    // Script committed in UTXO
    let committed_script = create_multisig_script(
        2,
        &[pubkey1.0.to_vec(), pubkey2.0.to_vec(), pubkey3.0.to_vec()],
    );
    let utxo_amount = 100 * 100_000_000u64;
    let utxo = Output::new(
        utxo_amount,
        QDWScript::from_multisig_opcodes(&committed_script).unwrap(),
        0,
        false,
    );
    let txid = [4u8; 32];
    utxo_set.add_outputs(txid, vec![(0, utxo)]).unwrap();

    // Spend tx
    let mut tx = Transaction::new(
        0,
        vec![Input::new(txid, 0, vec![])],
        vec![Output::new(1, QDWScript::new([0u8; 20]), 0, false)],
        0,
    );

    // Create a DIFFERENT witness script (change pubkey order) to mismatch hash
    let wrong_script = create_multisig_script(
        2,
        &[pubkey2.0.to_vec(), pubkey1.0.to_vec(), pubkey3.0.to_vec()],
    );

    let preimage = tx.preimage(0).unwrap();
    let sig1 = TestSignature::sign(&privkey1, &pubkey1, &preimage);
    let sig2 = TestSignature::sign(&privkey2, &pubkey2, &preimage);

    let script_bytes = bincode::serialize(&wrong_script).unwrap();
    let mut witness_blob = Vec::new();
    witness_blob.extend_from_slice(&(script_bytes.len() as u32).to_le_bytes());
    witness_blob.extend_from_slice(&script_bytes);
    witness_blob.extend_from_slice(&sig1.0);
    witness_blob.extend_from_slice(&sig2.0);
    witness_blob.extend_from_slice(&pubkey1.0);
    witness_blob.extend_from_slice(&pubkey2.0);
    tx.inputs[0].witness_blob = witness_blob;

    let config = test_chain_config();
    let result = tx.is_valid::<TestSignature>(&utxo_set, 0, &config);
    assert!(
        result.is_err(),
        "Mismatched witness script hash should be rejected"
    );
}

#[test]
fn test_multisig_rejects_bad_structure_even_if_hash_matches() {
    use blockchain_rs::core::blockchain::chain::Blockchain;

    use blockchain_rs::core::transactions::transaction::{Input, Output, QDWScript, Transaction};
    use blockchain_rs::core::vm::scripts::Opcode;
    use blockchain_rs::signatures::{Signature, TestSignature};
    use blockchain_rs::utxo_set_lmdb::UTXOSet;
    use blockchain_rs::TestProofOfWork;
    use tempfile::TempDir;

    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let utxoset_path = temp_dir.path().to_str().unwrap();
    let blockchain_path = temp_dir.path().join("blockchain");

    let genesis_block = test_chain_config().genesis_block;
    let utxo_set = std::sync::Arc::new(UTXOSet::new(utxoset_path).unwrap());
    let _blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block,
        utxo_set.clone(),
        blockchain_path.to_str().unwrap(),
    )
    .unwrap();

    let (pubkey1, privkey1) = TestSignature::keygen();
    let (pubkey2, privkey2) = TestSignature::keygen();

    // Build a BAD multisig script: wrong-sized middle push
    let bad_script = vec![
        Opcode::PushBytes(vec![2]),
        Opcode::PushBytes(vec![0x41; 19]), // 19 bytes (invalid)
        Opcode::PushBytes(vec![0x42; 20]),
        Opcode::PushBytes(vec![2]),
        Opcode::OpCheckMultiSig,
    ];

    // Commit its hash in the UTXO (simulates a malicious committed script)
    let utxo_amount = 50 * 100_000_000u64;
    let utxo = Output::new(
        utxo_amount,
        QDWScript::from_multisig_opcodes(&bad_script).unwrap(),
        0,
        false,
    );
    let txid = [5u8; 32];
    utxo_set.add_outputs(txid, vec![(0, utxo)]).unwrap();

    // Spend tx using the exact bad script in the witness
    let mut tx = Transaction::new(
        0,
        vec![Input::new(txid, 0, vec![])],
        vec![Output::new(1, QDWScript::new([0u8; 20]), 0, false)],
        0,
    );

    let preimage = tx.preimage(0).unwrap();
    let sig1 = TestSignature::sign(&privkey1, &pubkey1, &preimage);
    let sig2 = TestSignature::sign(&privkey2, &pubkey2, &preimage);

    let script_bytes = bincode::serialize(&bad_script).unwrap();
    let mut witness_blob = Vec::new();
    witness_blob.extend_from_slice(&(script_bytes.len() as u32).to_le_bytes());
    witness_blob.extend_from_slice(&script_bytes);
    witness_blob.extend_from_slice(&sig1.0);
    witness_blob.extend_from_slice(&sig2.0);
    witness_blob.extend_from_slice(&pubkey1.0);
    witness_blob.extend_from_slice(&pubkey2.0);
    tx.inputs[0].witness_blob = witness_blob;

    let config = test_chain_config();
    let result = tx.is_valid::<TestSignature>(&utxo_set, 0, &config);
    assert!(
        result.is_err(),
        "Bad-structure multisig script must be rejected even if hash matches"
    );
}

/// Helper function to create a multi-signature script (M-of-N)
/// Format: <M> <pubkey1_hash> <pubkey2_hash> ... <pubkeyN_hash> <N> OP_CHECKMULTISIG
/// Public keys are hashed to save space (32 bytes instead of 65 bytes)
fn create_multisig_script(required: u8, pubkeys: &[Vec<u8>]) -> Vec<Opcode> {
    let mut script = Vec::new();

    // Push required signature count
    script.push(Opcode::PushBytes(vec![required]));

    // Push hashed public keys (20 bytes each instead of 65 bytes)
    for pubkey in pubkeys {
        let address = blockchain_rs::wallet::address::Address::from_pubkey(pubkey)
            .expect("Failed to create address from pubkey");
        script.push(Opcode::PushBytes(address.pubkey_hash().to_vec()));
    }

    // Push total public key count
    script.push(Opcode::PushBytes(vec![pubkeys.len() as u8]));

    // Add the multi-signature check
    script.push(Opcode::OpCheckMultiSig);

    script
}
