//! Transaction creation utilities for integration tests.
//!
//! Uses [`TestSignature`] for key generation and signing.

use crate::core::{
    transactions::transaction::{Input, Output, QDWScript, Transaction},
    vm::scripts::hash160,
};
use crate::signatures::{Signature, TestSignature};
use anyhow::Result;
use serde_json::{json, Value};

/// Generate a fresh test keypair and return (public_key_bytes, private_key_bytes).
pub fn generate_test_keypair() -> (Vec<u8>, Vec<u8>) {
    let (pk, sk) = TestSignature::keygen();
    (
        TestSignature::public_key_to_bytes(&pk),
        TestSignature::private_key_to_bytes(&sk),
    )
}

/// Create a test transaction that spends a coinbase UTXO
pub async fn create_test_transaction(
    client: &jsonrpsee::http_client::HttpClient,
    coinbase_height: u64,
) -> Result<Value> {
    use jsonrpsee::core::client::ClientT;

    let (sender_pk, sender_sk) = TestSignature::keygen();
    let (receiver_pk, _) = TestSignature::keygen();

    let sender_pk_bytes = TestSignature::public_key_to_bytes(&sender_pk);
    let receiver_pk_bytes = TestSignature::public_key_to_bytes(&receiver_pk);

    let receiver_address = crate::wallet::address::Address::from_pubkey(&receiver_pk_bytes)
        .expect("Valid test pubkey should create valid address");
    let receiver_hash_array = receiver_address.pubkey_hash();

    let block: Value = client
        .request("chain_get_block_by_height", (coinbase_height,))
        .await?;

    let transactions = block["transactions"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("No transactions in block"))?;

    if transactions.is_empty() {
        return Err(anyhow::anyhow!("No coinbase transaction found"));
    }

    let coinbase_tx = &transactions[0];
    let coinbase_outputs = coinbase_tx["outputs"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("No outputs in coinbase transaction"))?;

    if coinbase_outputs.is_empty() {
        return Err(anyhow::anyhow!("No outputs in coinbase transaction"));
    }

    let coinbase_tx_hash = coinbase_tx["hash"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("No hash in coinbase transaction"))?;

    let mut txid = [0u8; 32];
    for (i, byte_val) in coinbase_tx_hash.iter().enumerate() {
        if i < 32 {
            txid[i] = byte_val.as_u64().unwrap_or(0) as u8;
        }
    }

    let coinbase_amount = coinbase_outputs[0]["amount"]
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("No amount in coinbase output"))?;

    let mut tx = Transaction::new(
        1,
        vec![Input::new(txid, 0, vec![])],
        vec![Output::new(
            coinbase_amount - 1000,
            QDWScript::new(receiver_hash_array),
            coinbase_height + 1,
            false,
        )],
        0,
    );

    let preimage = tx
        .preimage_hash(0)
        .map_err(|e| anyhow::anyhow!("Failed to create preimage hash: {}", e))?;
    let signature = TestSignature::sign(&sender_sk, &sender_pk, &preimage);

    let mut witness_blob = Vec::new();
    witness_blob.extend_from_slice(&TestSignature::signature_to_bytes(&signature));
    witness_blob.extend_from_slice(&sender_pk_bytes);
    tx.inputs[0].witness_blob = witness_blob;

    let tx_json = json!({
        "version": tx.version,
        "inputs": tx.inputs.iter().map(|input| json!({
            "prev_txid": input.prev_txid,
            "vout_index": input.vout_index,
            "witness_blob": input.witness_blob
        })).collect::<Vec<_>>(),
        "outputs": tx.outputs.iter().map(|output| json!({
            "amount": output.amount,
            "script": {
                "op_qdw": output.script.op_qdw,
                "pubkey_hash": output.script.pubkey_hash
            },
            "created_height": output.created_height,
            "is_coinbase": output.is_coinbase
        })).collect::<Vec<_>>(),
        "lock_time": tx.lock_time
    });

    Ok(tx_json)
}

/// Load or generate a persistent stress test keypair from the artifacts directory.
pub fn get_persistent_stress_test_keypair() -> Result<(Vec<u8>, Vec<u8>)> {
    get_or_create_persistent_keypair("stress_test")
}

/// Load or generate a persistent miner keypair from the artifacts directory.
pub fn get_persistent_miner_keypair() -> Result<(Vec<u8>, Vec<u8>)> {
    get_or_create_persistent_keypair("miner")
}

fn get_or_create_persistent_keypair(name: &str) -> Result<(Vec<u8>, Vec<u8>)> {
    let artifacts_dir = std::path::PathBuf::from("artifacts");
    std::fs::create_dir_all(&artifacts_dir)?;

    let pk_path = artifacts_dir.join(format!("{}_pubkey.bin", name));
    let sk_path = artifacts_dir.join(format!("{}_privkey.bin", name));

    if pk_path.exists() && sk_path.exists() {
        let pk = std::fs::read(&pk_path)?;
        let sk = std::fs::read(&sk_path)?;
        Ok((pk, sk))
    } else {
        let (pk, sk) = generate_test_keypair();
        std::fs::write(&pk_path, &pk)?;
        std::fs::write(&sk_path, &sk)?;
        Ok((pk, sk))
    }
}

/// Create a simple coinbase transaction for testing
pub fn create_coinbase_transaction(
    block_height: u64,
    reward: u64,
    miner_pubkey_hash: [u8; 20],
) -> Transaction {
    let coinbase_output = Output::new(
        reward,
        QDWScript::new(miner_pubkey_hash),
        block_height,
        true,
    );

    Transaction::create_coinbase_transaction_with_outputs(block_height, &[coinbase_output])
}

/// Create a batch of signed test transactions
pub fn create_test_transactions(count: usize) -> Vec<Transaction> {
    let mut transactions = Vec::with_capacity(count);

    for i in 0..count {
        let (sender_pk, sender_sk) = TestSignature::keygen();
        let (receiver_pk, _) = TestSignature::keygen();

        let prev_txid = [i as u8; 32];
        let amount = 1000 + (i as u64 * 100);

        let receiver_pk_bytes = TestSignature::public_key_to_bytes(&receiver_pk);
        let receiver_address = crate::wallet::address::Address::from_pubkey(&receiver_pk_bytes)
            .expect("Failed to create test receiver address");
        let receiver_hash_array = receiver_address.pubkey_hash();

        let mut tx = Transaction::new(
            1,
            vec![Input::new(prev_txid, 0, vec![])],
            vec![Output::new(
                amount - 10,
                QDWScript::new(receiver_hash_array),
                1,
                false,
            )],
            0,
        );

        if let Ok(preimage) = tx.preimage_hash(0) {
            let signature = TestSignature::sign(&sender_sk, &sender_pk, &preimage);
            let mut witness_blob = Vec::new();
            witness_blob.extend_from_slice(&TestSignature::signature_to_bytes(&signature));
            witness_blob.extend_from_slice(&TestSignature::public_key_to_bytes(&sender_pk));
            tx.inputs[0].witness_blob = witness_blob;
        }

        transactions.push(tx);
    }

    transactions
}
