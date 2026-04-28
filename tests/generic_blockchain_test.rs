use blockchain_rs::core::blockchain::chain::Blockchain;
use blockchain_rs::core::utxo_set_lmdb::UTXOSet;
use blockchain_rs::mining::{ProofOfWork, TestProofOfWork};
use blockchain_rs::signatures::TestSignature;
use blockchain_rs::test_utils::blockchain::test_chain_config;
use std::sync::Arc;
use tempfile::TempDir;

#[test]
fn test_generic_blockchain_with_test_pow() {
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let utxoset_path = temp_dir.path().to_str().unwrap();
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let blockchain_path = temp_dir.path().to_str().unwrap();

    let utxo_set = Arc::new(UTXOSet::new(utxoset_path).unwrap());
    let genesis_block = test_chain_config().genesis_block;

    // Create blockchain with test proof-of-work
    let blockchain: Blockchain<TestSignature, TestProofOfWork> =
        Blockchain::new(genesis_block, utxo_set, blockchain_path).unwrap();

    assert_eq!(blockchain.len(), 1);
    assert_eq!(blockchain.tip_height, 0);
}

#[test]
fn test_pow_validation() {
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let utxoset_path = temp_dir.path().to_str().unwrap();
    let temp_dir = TempDir::new().expect("Failed to create temp directory");
    let blockchain_path = temp_dir.path().to_str().unwrap();

    let utxo_set = Arc::new(UTXOSet::new(utxoset_path).unwrap());
    let genesis_block = test_chain_config().genesis_block;

    let blockchain: Blockchain<TestSignature, TestProofOfWork> =
        Blockchain::new(genesis_block, utxo_set, blockchain_path).unwrap();

    // Test that the genesis block validates with test POW
    let genesis_block = blockchain.get_tip_block().unwrap();
    let key = vec![0; 32];

    // Should pass validation
    TestProofOfWork::validate_proof_of_work(&genesis_block, &key).unwrap();

    // Test that any block validates with trivial test POW
    let mut test_block = genesis_block.clone();
    test_block.header.nonce = 1; // Any nonce should work

    let result = TestProofOfWork::validate_proof_of_work(&test_block, &key);
    assert!(
        result.is_ok(),
        "TestProofOfWork should always validate successfully"
    );
}
