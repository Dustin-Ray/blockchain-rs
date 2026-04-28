use blockchain_rs::core::blockchain::chain::Blockchain;
use blockchain_rs::core::utxo_set_lmdb::UTXOSet;
use blockchain_rs::mining::TestProofOfWork;
use blockchain_rs::signatures::TestSignature;
use std::sync::Arc;
use tempfile::tempdir;

fn test_config() -> blockchain_rs::ChainConfig {
    blockchain_rs::test_utils::blockchain::test_chain_config()
}

// Configure minimal logging for tests to reduce console output
fn setup_test_logging() {
    use tracing_subscriber::fmt;

    // Only show warnings and errors during tests
    fmt()
        .with_max_level(tracing::Level::WARN)
        .with_test_writer()
        .init();
}

#[test]
fn test_blockchain_with_cached_data() {
    setup_test_logging();

    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("test_chain.db");
    let utxo_path = temp_dir.path().join("test_utxo.db");

    // Create UTXO set using LMDB
    let utxo_set = Arc::new(UTXOSet::new(utxo_path.to_str().unwrap()).unwrap());

    // Create genesis block
    let config = test_config();
    let genesis_block = config.genesis_block.clone();

    // Create blockchain with LMDB storage
    let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
        genesis_block.clone(),
        utxo_set,
        db_path.to_str().unwrap(),
    )
    .unwrap();

    // Add a few blocks
    for i in 1..=5 {
        let block = create_test_block(&blockchain, i, &config);
        blockchain.add_block(block).unwrap();
    }

    assert_eq!(blockchain.tip_height, 5);
}

fn create_test_block(
    blockchain: &Blockchain<TestSignature, TestProofOfWork>,
    height: u64,
    config: &blockchain_rs::ChainConfig,
) -> blockchain_rs::core::blockchain::block::Block {
    use blockchain_rs::core::blockchain::block::{Block, BlockHeader};
    use blockchain_rs::core::transactions::transaction::{Input, Output, QDWScript, Transaction};
    use blockchain_rs::core::utils::merkle_tree::ParMerkleTree;

    // Create a simple coinbase transaction
    let miner_pubkey = [1u8; 32];
    let miner_address = blockchain_rs::wallet::address::Address::from_pubkey(&miner_pubkey)
        .expect("Failed to create test miner address");
    let hash_array = miner_address.pubkey_hash();

    let coinbase_tx = Transaction::new(
        0,
        vec![Input::new([0; 32], 0xffffffff, vec![])],
        vec![Output::new(
            config.block_subsidy(height),
            QDWScript::new(hash_array),
            height,
            true,
        )],
        0,
    );

    let previous_hash = blockchain.tip_hash.clone();
    let merkle_root = ParMerkleTree::new(&[coinbase_tx.hash()]).root;

    // Use the blockchain's current difficulty (inherited from genesis/previous blocks)
    let difficulty = blockchain.current_difficulty;
    let previous_total_work = blockchain.tip_total_work().unwrap_or(0);
    let total_work = previous_total_work + difficulty as u128;

    Block {
        header: BlockHeader {
            previous_hash,
            merkle_root,
            timestamp: chrono::Utc::now().timestamp_millis() as u64,
            nonce: 0,
            height,
            difficulty,
            version: 0,
            total_work,
        },
        transactions: vec![coinbase_tx],
    }
}

pub mod multisig_tests;
pub mod signature_performance_tests;
pub mod simple_cache_demo;
pub mod test_data_cache;
