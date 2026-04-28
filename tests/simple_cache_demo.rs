// Simple demonstration of test data caching concept
// This shows how to speed up tests without complex module imports

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;
    use tempfile::TempDir;

    use blockchain_rs::{
        core::{
            blockchain::{
                block::{Block, BlockHeader},
                chain::Blockchain,
            },
            transactions::transaction::{Input, Output, QDWScript, Transaction},
            utils::merkle_tree::ParMerkleTree,
            utxo_set_lmdb::{UTXOKey, UTXOSet},
        },
        mining::TestProofOfWork,
        signatures::{
            test_signature::{TestPrivateKey as SecretKey, TestPublicKey as PublicKey},
            Signature, TestSignature,
        },
        test_utils::blockchain::test_chain_config,
        wallet::address::Address,
    };

    // Simple in-memory cache for demonstration
    static mut CACHE: Option<SimpleTestCache> = None;
    static INIT: std::sync::Once = std::sync::Once::new();

    struct SimpleTestCache {
        transactions: std::collections::HashMap<String, Vec<Transaction>>,
        blocks: std::collections::HashMap<String, Block>,
        keypairs: std::collections::HashMap<String, (PublicKey, SecretKey)>,
    }

    impl SimpleTestCache {
        fn new() -> Self {
            Self {
                transactions: std::collections::HashMap::new(),
                blocks: std::collections::HashMap::new(),
                keypairs: std::collections::HashMap::new(),
            }
        }

        fn get_or_create_keypair(&mut self, name: &str) -> (PublicKey, SecretKey) {
            if let Some(keypair) = self.keypairs.get(name) {
                return keypair.clone();
            }
            let keypair = TestSignature::keygen();
            self.keypairs.insert(name.to_string(), keypair.clone());
            keypair
        }

        fn get_or_create_transactions(
            &mut self,
            name: &str,
            count: usize,
            utxo_set: &UTXOSet,
        ) -> Vec<Transaction> {
            if let Some(txs) = self.transactions.get(name) {
                return txs.clone();
            }

            println!("Generating {} transactions for cache '{}'...", count, name);
            let start = Instant::now();

            let mut transactions = Vec::with_capacity(count);
            let sender_keypair = self.get_or_create_keypair("sender");
            let recipient_keypair = self.get_or_create_keypair("recipient");

            // Create UTXOs to spend from
            let utxo_txid = [
                0xaa, 0xbb, 0xcc, 0xdd, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 0,
            ];
            let utxo_amount = 1_000_000_000u64; // 10 coins

            // Add UTXOs to the set
            for i in 0..count {
                let sender_address = Address::from_pubkey(&sender_keypair.0 .0)
                    .expect("Failed to create sender address");
                let utxo = Output::new(
                    utxo_amount,
                    QDWScript::new(sender_address.pubkey_hash()),
                    0,
                    false,
                );

                utxo_set
                    .add_outputs(utxo_txid, vec![(i as u32, utxo)])
                    .unwrap();
            }

            // Generate transactions spending these UTXOs
            for i in 0..count {
                let utxo_key = UTXOKey {
                    txid: utxo_txid,
                    index: i as u32,
                };

                let amount = 500_000_000u64; // 5 coins
                let fee = 10_000u64; // 0.0001 coins

                let tx = create_transaction(
                    &sender_keypair,
                    &recipient_keypair.0,
                    amount,
                    fee,
                    &utxo_key,
                    utxo_set,
                )
                .unwrap();

                transactions.push(tx);
            }

            let duration = start.elapsed();
            println!("Generated {} transactions in {:?}", count, duration);

            // Cache the transactions
            self.transactions
                .insert(name.to_string(), transactions.clone());
            transactions
        }

        fn get_or_create_block(
            &mut self,
            name: &str,
            height: u64,
            num_transactions: usize,
            utxo_set: &UTXOSet,
        ) -> Block {
            if let Some(block) = self.blocks.get(name) {
                return block.clone();
            }

            println!(
                "Generating block '{}' at height {} with {} transactions...",
                name, height, num_transactions
            );
            let start = Instant::now();

            let miner_keypair = self.get_or_create_keypair("miner");
            let timestamp = chrono::Utc::now().timestamp_millis() as u64;
            let block_reward = test_chain_config().block_subsidy(height);

            // Generate normal transactions if requested
            let mut transactions = vec![];
            let mut total_fees = 0u64;

            if num_transactions > 1 {
                let normal_txs = self.get_or_create_transactions(
                    &format!("{}_txs", name),
                    num_transactions - 1,
                    utxo_set,
                );

                // Calculate total fees from normal transactions
                for tx in &normal_txs {
                    total_fees += tx.calculate_fee(utxo_set).unwrap_or(0);
                }

                transactions.extend(normal_txs);
            }

            // Create coinbase transaction with fees included
            let miner_address =
                Address::from_pubkey(&miner_keypair.0 .0).expect("Failed to create miner address");
            let coinbase_tx = Transaction::create_coinbase_transaction(
                miner_address,
                height,
                0,
                block_reward + total_fees,
                b"Test Coinbase",
            );
            transactions.insert(0, coinbase_tx);

            // Create block header
            let prev_hash = if height == 1 {
                test_chain_config().genesis_block.hash()
            } else {
                vec![0; 32] // Placeholder for previous hash
            };

            let block = Block {
                header: BlockHeader {
                    previous_hash: prev_hash,
                    merkle_root: ParMerkleTree::calculate_merkle_root(&transactions),
                    timestamp,
                    nonce: 0,
                    height,
                    difficulty: 1, // Easy difficulty for testing
                    version: 0,
                    total_work: 0,
                },
                transactions,
            };

            let duration = start.elapsed();
            println!("Generated block '{}' in {:?}", name, duration);

            // Cache the block
            self.blocks.insert(name.to_string(), block.clone());
            block
        }
    }

    #[allow(static_mut_refs)]
    fn get_cache() -> &'static mut SimpleTestCache {
        unsafe {
            INIT.call_once(|| {
                CACHE = Some(SimpleTestCache::new());
            });
            CACHE.as_mut().expect("Cache not initialized")
        }
    }

    // Helper functions
    fn get_locking_script(public_key: &PublicKey) -> QDWScript {
        // Use type-safe Address for pubkey hash calculation
        let address =
            Address::from_pubkey(&public_key.0).expect("Failed to create address from pubkey");
        QDWScript::new(address.pubkey_hash())
    }

    fn create_transaction(
        sender_keypair: &(PublicKey, SecretKey),
        recipient_public_key: &PublicKey,
        amount: u64,
        fee: u64,
        utxo_key: &UTXOKey,
        utxo_set: &UTXOSet,
    ) -> Result<Transaction, String> {
        let utxo_output = utxo_set
            .get_output(utxo_key)
            .map_err(|e| format!("Failed to retrieve UTXO: {:?}", e))?
            .ok_or_else(|| "UTXO not found".to_string())?;

        if utxo_output.amount < amount + fee {
            return Err("Insufficient UTXO value to cover amount and fee.".to_string());
        }

        let change_amount = utxo_output.amount - amount - fee;

        let mut outputs = vec![Output::new(
            amount,
            get_locking_script(recipient_public_key),
            0,
            false,
        )];

        if change_amount > 0 {
            outputs.push(Output::new(
                change_amount,
                get_locking_script(&sender_keypair.0),
                0,
                false,
            ));
        }

        let mut tx = Transaction::new(
            0,
            vec![Input::new(utxo_key.txid, utxo_key.index, vec![])],
            outputs,
            0,
        );

        let preimage = tx.preimage_hash(0).unwrap();
        let signature = TestSignature::sign(&sender_keypair.1, &sender_keypair.0, &preimage);
        let mut witness_blob = Vec::new();
        witness_blob.extend_from_slice(&signature.0);
        witness_blob.extend_from_slice(&sender_keypair.0 .0);
        tx.inputs[0].witness_blob = witness_blob;

        Ok(tx)
    }

    /// Example test that demonstrates the performance difference
    #[test]
    fn test_performance_comparison() {
        // Create UTXO set
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        let cache = get_cache();

        // Test 1: Using cached data (fast)
        let start = Instant::now();
        let cached_txs = cache.get_or_create_transactions("perf_test", 10, &utxo_set);
        let cached_time = start.elapsed();
        println!("Cached transactions: {:?}", cached_time);

        // Test 2: Using cached data again (should be instant)
        let start = Instant::now();
        let cached_txs2 = cache.get_or_create_transactions("perf_test", 10, &utxo_set);
        let cached_time2 = start.elapsed();
        println!("Cached transactions (second call): {:?}", cached_time2);

        // Second call should be much faster (just retrieving from memory)
        assert!(
            cached_time2 < cached_time,
            "Second cache call should be faster"
        );

        // Both should have the same number of transactions
        assert_eq!(cached_txs.len(), cached_txs2.len());
        assert_eq!(cached_txs.len(), 10);
    }

    /// Example test that uses cached transactions
    #[test]
    fn test_with_cached_transactions() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        let cache = get_cache();

        // Get 5 pre-generated transactions (fast after first generation)
        let transactions = cache.get_or_create_transactions("example_test_txs", 5, &utxo_set);
        assert_eq!(transactions.len(), 5);

        // Use these transactions in your test logic
        for (i, tx) in transactions.iter().enumerate() {
            println!(
                "Transaction {}: {} inputs, {} outputs",
                i,
                tx.inputs.len(),
                tx.outputs.len()
            );

            // Your test logic here...
            assert!(!tx.inputs.is_empty());
            assert!(!tx.outputs.is_empty());
        }
    }

    /// Example test that uses cached blocks
    #[test]
    fn test_with_cached_blocks() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        let cache = get_cache();

        // Get a pre-generated block with 3 transactions
        let block = cache.get_or_create_block("example_test_block", 1, 3, &utxo_set);
        assert_eq!(block.transactions.len(), 3);

        // Use the block in your test
        println!("Block height: {}", block.header.height);
        println!("Block has {} transactions", block.transactions.len());

        // Your test logic here...
        assert_eq!(block.header.height, 1);
    }

    /// Example test that shows how to use cached data with blockchain operations
    #[test]
    fn test_blockchain_with_cached_data() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = Arc::new(UTXOSet::new(utxoset_path).unwrap());

        let temp_dir2 = TempDir::new().expect("Failed to create temp directory");
        let blockchain_path = temp_dir2.path().to_str().unwrap();
        let genesis_block = test_chain_config().genesis_block;
        let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
            genesis_block,
            utxo_set,
            blockchain_path,
        )
        .unwrap();

        let cache = get_cache();

        // Force regeneration of block with correct coinbase value
        cache.blocks.remove("blockchain_test");
        let block = cache.get_or_create_block("blockchain_test", 1, 2, &blockchain.utxo_set);

        // Add the block to the blockchain
        blockchain.add_block(block).unwrap();

        // Verify the blockchain state
        assert_eq!(blockchain.len(), 2); // genesis + 1 block
        println!("Blockchain tip hash length: {}", blockchain.tip_hash.len());
    }
}
