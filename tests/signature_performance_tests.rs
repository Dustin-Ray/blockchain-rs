use blockchain_rs::core::transactions::transaction::{Input, Output, QDWScript, Transaction};
use blockchain_rs::core::vm::scripts::{Opcode, ScriptContext, ScriptInterpreter};
use blockchain_rs::signatures::Signature;
use blockchain_rs::signatures::TestSignature as Scheme;
use blockchain_rs::test_utils::blockchain::test_chain_config;
use blockchain_rs::utxo_set_lmdb::UTXOKey;
use blockchain_rs::utxo_set_lmdb::UTXOSet;
use std::time::{Duration, Instant};

#[test]
fn test_transaction_verification_performance() {
    // Generate a key pair once
    let (pubkey, privkey) = Scheme::keygen();

    // Create a temporary UTXO set for testing
    let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
    let utxo_set = UTXOSet::new(temp_dir.path().to_str().unwrap()).unwrap();

    // Create a UTXO that we'll spend
    let utxo_key = UTXOKey {
        txid: [0x42; 32], // Some fake transaction ID
        index: 0,
    };

    // Create the locking script for the UTXO (QDWPKH)
    let address = blockchain_rs::wallet::address::Address::from_pubkey(&pubkey.0)
        .expect("Failed to create test address");
    let hash_array = address.pubkey_hash();

    // Create the UTXO output
    let utxo_output = Output::new(
        1000000, // 1 million smallest units
        QDWScript::new(hash_array),
        1,
        false,
    );

    // Insert the UTXO into the set
    utxo_set
        .add_outputs(utxo_key.txid, vec![(utxo_key.index, utxo_output)])
        .expect("Failed to insert UTXO");

    // Create a transaction that spends this UTXO
    let recipient_hash = vec![0x99; 20];
    let mut recipient_hash_array = [0u8; 20];
    recipient_hash_array.copy_from_slice(&recipient_hash);

    let mut transaction = Transaction::new(
        0,
        vec![Input::new(
            utxo_key.txid,
            utxo_key.index,
            vec![], // Will be filled in after creating the transaction
        )],
        vec![Output::new(
            999000,                               // Spend most of it (1000 smallest units fee)
            QDWScript::new(recipient_hash_array), // Different recipient
            2,
            false,
        )],
        0,
    );

    // Now create the signature using the actual transaction preimage hash
    let preimage_hash = transaction.preimage_hash(0).unwrap();
    let signature = Scheme::sign(&privkey, &pubkey, &preimage_hash);

    // Add the witness data
    let mut witness_blob = Vec::new();
    witness_blob.extend_from_slice(&signature.0);
    witness_blob.extend_from_slice(&pubkey.0);
    transaction.inputs[0].witness_blob = witness_blob;

    let config = test_chain_config();

    // Warm up the system
    for _ in 0..10 {
        let _ = transaction.is_valid::<Scheme>(&utxo_set, 100, &config);
    }

    // Benchmark transaction verification performance
    let iterations = 500; // Fewer iterations since this is more complex
    let mut total_time = Duration::ZERO;
    let mut min_time = Duration::from_secs(3600); // Start with 1 hour
    let mut max_time = Duration::ZERO;

    println!("Running {} transaction verifications...", iterations);

    for i in 0..iterations {
        let start = Instant::now();

        // Perform the actual transaction verification
        let result = transaction.is_valid::<Scheme>(&utxo_set, 100, &config);

        let elapsed = start.elapsed();

        // Update statistics
        total_time += elapsed;
        min_time = min_time.min(elapsed);
        max_time = max_time.max(elapsed);

        // Print progress every 100 iterations
        if (i + 1) % 100 == 0 {
            println!("Completed {} verifications...", i + 1);
        }

        // Ensure verification is working
        assert!(
            result.is_ok(),
            "Transaction verification failed at iteration {}: {:?}",
            i,
            result
        );
    }

    // Calculate statistics
    let avg_time = total_time / iterations;
    let avg_ms = avg_time.as_micros() as f64 / 1000.0;
    let min_ms = min_time.as_micros() as f64 / 1000.0;
    let max_ms = max_time.as_micros() as f64 / 1000.0;

    println!("\n=== Transaction Verification Performance Results ===");
    println!("Iterations: {}", iterations);
    println!("Average time: {:.3} ms", avg_ms);
    println!("Minimum time: {:.3} ms", min_ms);
    println!("Maximum time: {:.3} ms", max_ms);
    println!("Total time: {:.3} ms", total_time.as_millis() as f64);
    println!("Verifications per second: {:.0}", 1000.0 / avg_ms);
}

#[test]
fn test_script_verification_performance() {
    let mut interpreter = ScriptInterpreter::new();

    // Generate a key pair
    let (pubkey, privkey) = Scheme::keygen();

    // Build the locking script => OP_0 <20-byte hash160(pubkey)>
    let address = blockchain_rs::wallet::address::Address::from_pubkey(&pubkey.0)
        .expect("Failed to create test address");
    let pubkey_hash = address.pubkey_hash().to_vec();
    let locking_script = vec![Opcode::Op0, Opcode::PushBytes(pubkey_hash.clone())];

    // Create a realistic transaction hash
    let tx_hash = b"realistic-detached-witness-transaction-hash-32b".to_vec();

    // Pre-generate signature
    let signature = Scheme::sign(&privkey, &pubkey, &tx_hash);

    // Create witness
    let witness = vec![signature.0.to_vec(), pubkey.0.to_vec()];

    // Create context
    let context = ScriptContext {
        tx_hash: tx_hash.clone(),
    };

    // Warm up
    for _ in 0..10 {
        let _ = interpreter.verify_qdwpkh::<Scheme>(&locking_script, &witness, &context);
    }

    // Benchmark script verification
    let iterations = 1000; // More iterations since this is simpler than full transaction verification
    let mut total_time = Duration::ZERO;
    let mut min_time = Duration::from_secs(3600);
    let mut max_time = Duration::ZERO;

    println!("Running {} script verifications...", iterations);

    for i in 0..iterations {
        let start = Instant::now();

        // Perform script verification
        let result = interpreter.verify_qdwpkh::<Scheme>(&locking_script, &witness, &context);

        let elapsed = start.elapsed();

        total_time += elapsed;
        min_time = min_time.min(elapsed);
        max_time = max_time.max(elapsed);

        if (i + 1) % 100 == 0 {
            println!("Completed {} script verifications...", i + 1);
        }

        assert!(
            result.is_ok(),
            "Script verification failed at iteration {}",
            i
        );
    }

    let avg_time = total_time / iterations;
    let avg_ms = avg_time.as_micros() as f64 / 1000.0;
    let min_ms = min_time.as_micros() as f64 / 1000.0;
    let max_ms = max_time.as_micros() as f64 / 1000.0;

    println!("\n=== Script Verification Performance Results ===");
    println!("Iterations: {}", iterations);
    println!("Average time: {:.3} ms", avg_ms);
    println!("Minimum time: {:.3} ms", min_ms);
    println!("Maximum time: {:.3} ms", max_ms);
    println!("Total time: {:.3} ms", total_time.as_millis() as f64);
    println!("Verifications per second: {:.0}", 1000.0 / avg_ms);
}
