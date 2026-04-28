#[cfg(test)]
mod tests {
    use blockchain_rs::{
        core::{
            blockchain::chain::Blockchain,
            mempool_lmdb::Mempool,
            transactions::transaction::{Input, Output, QDWScript, Transaction},
            utxo_set_lmdb::UTXOSet,
        },
        mining::TestProofOfWork,
        provider::MpoolRpcProvider,
        signatures::{
            test_signature::{TestPrivateKey as SecretKey, TestPublicKey as PublicKey},
            Signature, TestSignature,
        },
        test_utils::blockchain::test_chain_config,
        wallet::address::Address,
    };
    use std::sync::Arc;
    use tempfile::TempDir;

    // Helper function to create a valid UTXO and its keypair for testing
    fn create_test_utxo_with_keypair(amount: u64) -> (Output, (PublicKey, SecretKey)) {
        let (public_key, private_key) = TestSignature::keygen();
        let address = Address::from_pubkey(&public_key.0).expect("Failed to create test address");
        let output = Output::new(amount, QDWScript::new(address.pubkey_hash()), 0, false);
        (output, (public_key, private_key))
    }

    // Helper function to create a valid transaction that spends a UTXO
    fn create_test_transaction(
        utxo_key: &blockchain_rs::core::utxo_set_lmdb::UTXOKey,
        utxo: &Output,
        keypair: &(PublicKey, SecretKey),
        recipient_pubkey: &PublicKey,
        fee_rate: u64,
    ) -> Transaction {
        let (public_key, private_key) = keypair;

        // Create recipient script
        let recipient_address =
            Address::from_pubkey(&recipient_pubkey.0).expect("Failed to create recipient address");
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
        witness_blob.extend_from_slice(&signature.0);
        witness_blob.extend_from_slice(&public_key.0);

        tx.inputs[0].witness_blob = witness_blob;
        tx
    }

    #[test]
    fn test_mempool_basic_operations() {
        // Create temporary directories
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();

        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = Arc::new(UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap());

        // Create mempool
        let chain_config = Arc::new(test_chain_config());
        let mut mempool = Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
            mempool_path,
            100,
            chain_config,
        )
        .unwrap();

        // Test empty mempool
        assert_eq!(mempool.size(), 0);
        assert_eq!(mempool.get_all_transaction_ids().len(), 0);

        // Add a transaction to the mempool
        let utxo_key = blockchain_rs::core::utxo_set_lmdb::UTXOKey {
            txid: [0x01; 32],
            index: 0,
        };
        let (utxo, keypair) = create_test_utxo_with_keypair(1000);

        // Add UTXO to UTXO set
        utxo_set
            .add_outputs(utxo_key.txid, vec![(0, utxo.clone())])
            .unwrap();

        let tx = create_test_transaction(&utxo_key, &utxo, &keypair, &keypair.0, 10);
        mempool
            .add_transaction::<TestSignature>(tx.clone(), &utxo_set, 0, 10)
            .unwrap();

        // Test mempool with transaction
        assert_eq!(mempool.size(), 1);
        assert_eq!(mempool.get_all_transaction_ids().len(), 1);
        assert!(mempool.has_transaction(&tx.hash()));
        assert_eq!(mempool.get_fee_rate(&tx.hash()), Some(10));
    }

    #[test]
    fn test_mempool_transaction_management() {
        // Create temporary directories
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();

        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = Arc::new(UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap());

        // Create mempool
        let chain_config = Arc::new(test_chain_config());
        let mut mempool = Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
            mempool_path,
            100,
            chain_config,
        )
        .unwrap();

        // Test empty mempool
        assert_eq!(mempool.get_all_transaction_ids().len(), 0);

        // Add transactions to the mempool
        let utxo_key1 = blockchain_rs::core::utxo_set_lmdb::UTXOKey {
            txid: [0x01; 32],
            index: 0,
        };
        let utxo_key2 = blockchain_rs::core::utxo_set_lmdb::UTXOKey {
            txid: [0x02; 32],
            index: 0,
        };

        let (utxo1, keypair1) = create_test_utxo_with_keypair(1000);
        let (utxo2, keypair2) = create_test_utxo_with_keypair(1000);

        // Add UTXOs to UTXO set
        utxo_set
            .add_outputs(utxo_key1.txid, vec![(0, utxo1.clone())])
            .unwrap();
        utxo_set
            .add_outputs(utxo_key2.txid, vec![(0, utxo2.clone())])
            .unwrap();

        let tx1 = create_test_transaction(&utxo_key1, &utxo1, &keypair1, &keypair1.0, 10);
        let tx2 = create_test_transaction(&utxo_key2, &utxo2, &keypair2, &keypair2.0, 20);

        mempool
            .add_transaction::<TestSignature>(tx1.clone(), &utxo_set, 0, 10)
            .unwrap();
        mempool
            .add_transaction::<TestSignature>(tx2.clone(), &utxo_set, 0, 20)
            .unwrap();

        // Test mempool with transactions
        let txids = mempool.get_all_transaction_ids();
        assert_eq!(txids.len(), 2);
        assert!(txids.contains(&tx1.hash()));
        assert!(txids.contains(&tx2.hash()));

        // Test transaction retrieval
        let retrieved_tx1 = mempool.get_transaction(&tx1.hash());
        assert!(retrieved_tx1.is_some());
        assert_eq!(retrieved_tx1.unwrap().hash(), tx1.hash());

        // Test fee rates
        assert_eq!(mempool.get_fee_rate(&tx1.hash()), Some(10));
        assert_eq!(mempool.get_fee_rate(&tx2.hash()), Some(20));
        assert_eq!(mempool.get_lowest_fee_rate(), Some(10));
        assert_eq!(mempool.get_highest_fee_rate(), Some(20));
    }

    #[tokio::test]
    async fn test_mempool_rpc_integration() {
        // Create temporary directories
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let mempool_path = temp_dir.path().to_str().unwrap();

        let utxo_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxo_set = Arc::new(UTXOSet::new(utxo_temp_dir.path().to_str().unwrap()).unwrap());

        let blockchain_temp_dir = TempDir::new().expect("Failed to create temp directory");
        let genesis_block = test_chain_config().genesis_block;
        let _blockchain = Arc::new(
            Blockchain::<TestSignature, TestProofOfWork>::new(
                genesis_block,
                utxo_set.clone(),
                blockchain_temp_dir.path().to_str().unwrap(),
            )
            .unwrap(),
        );

        // Create mempool
        let chain_config = Arc::new(test_chain_config());
        let mut mempool = Mempool::<MpoolRpcProvider<TestSignature, TestProofOfWork>>::new(
            mempool_path,
            100,
            chain_config,
        )
        .unwrap();

        // Test that mempool starts empty
        assert_eq!(mempool.size(), 0);

        // Add a transaction to the mempool
        let utxo_key = blockchain_rs::core::utxo_set_lmdb::UTXOKey {
            txid: [0x01; 32],
            index: 0,
        };
        let (utxo, keypair) = create_test_utxo_with_keypair(1000);

        // Add UTXO to UTXO set
        utxo_set
            .add_outputs(utxo_key.txid, vec![(0, utxo.clone())])
            .unwrap();

        let tx = create_test_transaction(&utxo_key, &utxo, &keypair, &keypair.0, 10);
        mempool
            .add_transaction::<TestSignature>(tx.clone(), &utxo_set, 0, 10)
            .unwrap();

        // Test that transaction was added
        assert_eq!(mempool.size(), 1);
        assert!(mempool.has_transaction(&tx.hash()));
        assert_eq!(mempool.get_fee_rate(&tx.hash()), Some(10));

        // Test that we can retrieve the transaction
        let retrieved_tx = mempool.get_transaction(&tx.hash());
        assert!(retrieved_tx.is_some());
        assert_eq!(retrieved_tx.unwrap().hash(), tx.hash());

        // Test that transaction IDs are returned correctly
        let txids = mempool.get_all_transaction_ids();
        assert_eq!(txids.len(), 1);
        assert!(txids.contains(&tx.hash()));
    }
}
