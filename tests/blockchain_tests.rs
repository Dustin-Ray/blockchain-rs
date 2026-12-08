#[cfg(test)]
mod tests {
    use blockchain_rs::{
        core::{
            blockchain::{
                block::{Block, BlockHeader},
                chain::Blockchain,
            },
            transactions::transaction::{Input, Output, QDWScript, Transaction},
            utils::merkle_tree::ParMerkleTree,
            utxo_set_lmdb::{UTXOKey, UTXOSet},
            vm::scripts::hash160,
        },
        mining::TestProofOfWork,
        signatures::{
            test_signature::{TestPrivateKey, TestPublicKey},
            Signature, TestSignature,
        },
        wallet::address::Address,
    };

    fn test_config() -> blockchain_rs::ChainConfig {
        blockchain_rs::test_utils::blockchain::test_chain_config()
    }
    use tempfile::TempDir;

    // Helper function to convert Vec<u8> to [u8; 32]
    fn vec_to_txid(vec: &[u8]) -> [u8; 32] {
        let mut txid = [0u8; 32];
        txid.copy_from_slice(vec);
        txid
    }

    /*
        Test: Create and Validate Detached Witness Transaction

        Block 1:
        [ 50 coins ] → Miner Reward
                 ┌─────────────┐
                 │ 50 coins      │
                 ▼             ▼
              Miner          Fee (0 coins)

        Block 2:
        Miner → [ 25 coins ] → Recipient 1
                 ┌────────────┐
                 │ 25 coins     │
                 ▼            ▼
            Recipient 1     Miner Fee (0.00001 coins)

        Block 3:
        Recipient 1 → [ 10 coins ] → Recipient 2
                 ┌────────────┐
                 │ 10 coins     │
                 ▼            ▼
            Recipient 2     Miner Fee (0.000005 coins)

        Final State:
        - Block 1: Miner Reward UTXO Spent
        - Block 2: UTXO to Recipient 1 Spent
        - Block 3: UTXO to Recipient 2 Created
        - Miner Fees Collected: 0.000015 coins
        - Total Supply Consistency: Maintained
    */
    #[test]
    fn test_create_and_validate_detached_witness_transaction() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let blockchain_path = temp_dir.path().to_str().unwrap();

        let config = test_config();
        let genesis_block = config.genesis_block.clone();

        let utxo_set = std::sync::Arc::new(UTXOSet::new(utxoset_path).unwrap());
        let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
            genesis_block,
            utxo_set,
            blockchain_path,
        )
        .unwrap();

        let miner_keypair = TestSignature::keygen();
        let block = create_block(
            &blockchain,
            &[],
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        let res = blockchain.add_block(block.clone());
        // Sleep to ensure timestamps differ
        std::thread::sleep(std::time::Duration::from_millis(1));

        assert!(res.is_ok(), "Genesis block should be added successfully");

        let mut txid_array = [0u8; 32];
        txid_array.copy_from_slice(&block.transactions[0].hash());
        let utxo_key = UTXOKey {
            txid: txid_array,
            index: 0,
        };

        // Add a ton of spacer blocks to mature the coinbase
        let required_maturity = 100;
        for _ in 0..required_maturity {
            let spacer_block = create_block(
                &blockchain,
                &[],
                &miner_keypair.0,
                chrono::Utc::now().timestamp_millis() as u64,
            );
            blockchain
                .add_block(spacer_block)
                .expect("Failed to add spacer block");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }

        let recipient1_keypair = TestSignature::keygen();
        let tx1 = create_transaction(
            &miner_keypair,
            &recipient1_keypair.0,
            25 * 100_000_000,     // Amount to send to recipient
            1_000,                // Transaction fee
            &utxo_key,            // Spend the block reward
            &blockchain.utxo_set, // Access the UTXO set
        )
        .unwrap(); // Unwrap the result

        // Validate the first transaction
        let config = test_config();
        let res = tx1.is_valid::<TestSignature>(&blockchain.utxo_set, blockchain.len(), &config);
        assert!(res.is_ok(), "Transaction 1 should be valid");

        // Add the transactions to a block
        let block2 = create_block(
            &blockchain,
            &[tx1],
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );

        // Add the block to the blockchain
        blockchain
            .add_block(block2.clone())
            .expect("Failed to add block 2");
        // Sleep to ensure timestamps differ
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Verify UTXOs in the UTXO set after block 2
        let total_unspent_after_block2 = blockchain.utxo_set.get_total_unspent().unwrap();
        println!(
            "Total Unspent After Block 2: {}",
            total_unspent_after_block2
        );

        // Add assertions for total supply and unspent
        assert_eq!(
            total_unspent_after_block2, blockchain.total_supply,
            "Total unspent value does not match total supply after accounting for fees"
        );

        // Spend an output from block 2
        let mut txid_array2 = [0u8; 32];
        txid_array2.copy_from_slice(&block2.transactions[1].hash());
        let utxo_key_from_block2 = UTXOKey {
            txid: txid_array2, // Transaction 1 in block 2
            index: 0,          // First output
        };

        let recipient2_keypair = TestSignature::keygen();
        let tx2 = create_transaction(
            &recipient1_keypair,
            &recipient2_keypair.0,
            10 * 100_000_000,      // Amount to send to recipient 2
            500,                   // Transaction fee
            &utxo_key_from_block2, // Spend output from block 2
            &blockchain.utxo_set,  // Access the UTXO set
        )
        .unwrap();

        // Validate the second transaction
        let res = tx2.is_valid::<TestSignature>(&blockchain.utxo_set, blockchain.len(), &config);
        assert!(res.is_ok(), "Transaction 2 should be valid");

        // Add the transactions to a new block
        let block3 = create_block(
            &blockchain,
            &[tx2],
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );

        // Add the block to the blockchain
        blockchain
            .add_block(block3.clone())
            .expect("Failed to add block 2");
        // Sleep to ensure timestamps differ
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Verify UTXOs in the UTXO set after block 3
        let total_unspent_after_block3 = blockchain.utxo_set.get_total_unspent().unwrap();
        println!(
            "Total Unspent After Block 3: {}",
            total_unspent_after_block3
        );

        // Verify total supply consistency
        assert_eq!(
            total_unspent_after_block3, blockchain.total_supply,
            "Total unspent value does not match total supply after accounting for fees"
        );
    }

    /*
        Test: Create and Validate Transaction with Multiple Recipients

        Miner → [ 25 coins ] → Recipients A, B
                 ┌──────────┬─────────┐
                 │ 20 coins   │  5 coins  │
                 ▼          ▼         ▼
                (A)        (B)       Fee (Miner)

        Transaction Fee: 0.00002 coins

        Final State:
        - Miner Reward UTXO: Spent
        - Recipient UTXOs:
            (A): 20 coins
            (B): 5 coins
        - Transaction Fee: Sent to Miner
    */
    #[test]
    fn test_create_and_validate_transaction_with_multiple_recipients() {
        use tempfile::TempDir;

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let blockchain_path = temp_dir.path().to_str().unwrap();

        // Initialize the blockchain with a genesis block
        let config = test_config();
        let genesis_block = config.genesis_block.clone();
        let utxo_set = std::sync::Arc::new(UTXOSet::new(utxoset_path).unwrap());
        let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
            genesis_block,
            utxo_set,
            blockchain_path,
        )
        .unwrap();

        // Miner mines the first block to collect a block reward
        let miner_keypair = TestSignature::keygen();
        let block1 = create_block(
            &blockchain,
            &[],
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        blockchain
            .add_block(block1.clone())
            .expect("Failed to add block 1");
        // Sleep to ensure timestamps differ
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Use the miner's reward from block1 as the input
        let mut txid_array1 = [0u8; 32];
        txid_array1.copy_from_slice(&block1.transactions[0].hash());
        let utxo_key = UTXOKey {
            txid: txid_array1,
            index: 0, // Coinbase output
        };

        // Create two new recipients
        let recipient1_keypair = TestSignature::keygen();
        let recipient2_keypair = TestSignature::keygen();

        // Mature the coinbase by adding 100 blocks
        let required_maturity = 100;
        for _ in 0..required_maturity {
            let spacer_block = create_block(
                &blockchain,
                &[],
                &miner_keypair.0,
                chrono::Utc::now().timestamp_millis() as u64,
            );
            blockchain
                .add_block(spacer_block)
                .expect("Failed to add spacer block");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }

        // Create a transaction that sends to multiple recipients
        let tx = create_transaction_with_multiple_recipients(
            &miner_keypair,
            &[
                (recipient1_keypair.0, 20 * 100_000_000), // Send 20 coins
                (recipient2_keypair.0, 5 * 100_000_000),
            ],
            2_000,     // Fee
            &utxo_key, // Spend the miner's reward
            &blockchain.utxo_set,
        )
        .unwrap();

        // Validate the transaction
        let config = test_config();
        assert!(
            tx.is_valid::<TestSignature>(&blockchain.utxo_set, blockchain.len(), &config)
                .is_ok(),
            "Transaction should be valid"
        );

        // Add the transaction to a new block
        let block2 = create_block(
            &blockchain,
            &[tx],
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        blockchain
            .add_block(block2.clone())
            .expect("Failed to add block 2");
        // Sleep to ensure timestamps differ
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Print the blockchain for debugging
        println!("{}", blockchain);

        // Verify UTXOs in the UTXO set
        let total_unspent = blockchain.utxo_set.get_total_unspent().unwrap();
        println!("Total Unspent After Block 2: {}", total_unspent);

        // Add assertions
        let expected_total = blockchain.total_supply; // Total supply minus the fee
        assert_eq!(
            total_unspent, expected_total,
            "Total unspent value does not match total supply after accounting for fees"
        );

        // Check that recipient UTXOs exist
        let mut txid_array2_1 = [0u8; 32];
        txid_array2_1.copy_from_slice(&block2.transactions[1].hash());
        let recipient1_utxo = UTXOKey {
            txid: txid_array2_1,
            index: 0,
        };
        let mut txid_array2_2 = [0u8; 32];
        txid_array2_2.copy_from_slice(&block2.transactions[1].hash());
        let recipient2_utxo = UTXOKey {
            txid: txid_array2_2,
            index: 1,
        };

        assert!(
            blockchain
                .utxo_set
                .get_output(&recipient1_utxo)
                .unwrap()
                .is_some(),
            "Recipient 1's UTXO should exist"
        );
        assert!(
            blockchain
                .utxo_set
                .get_output(&recipient2_utxo)
                .unwrap()
                .is_some(),
            "Recipient 2's UTXO should exist"
        );
    }

    /*
        Test: Send to Multiple Recipients

        Miner → [ 5 coins ] → Recipients A, B, C
                 ┌─────────┬─────────┐
                 │ 0.00001 │ 0.00001 │ 0.00001
                 ▼         ▼         ▼
                (A)       (B)       (C)

        Transaction Fee: 0.00001 coins

        Final State:
        - Miner Reward UTXO: Spent
        - Recipient UTXOs:
            (A): 0.00001 coins
            (B): 0.00001 coins
            (C): 0.00001 coins
    */
    #[test]
    fn test_send_to_multiple_recipients() {
        use tempfile::TempDir;

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let blockchain_path = temp_dir.path().to_str().unwrap();

        // Initialize blockchain with genesis block
        let config = test_config();
        let genesis_block = config.genesis_block.clone();
        let utxo_set = std::sync::Arc::new(UTXOSet::new(utxoset_path).unwrap());
        let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
            genesis_block,
            utxo_set,
            blockchain_path,
        )
        .unwrap();

        // Miner receives the initial block reward
        let miner_keypair = TestSignature::keygen();
        let block = create_block(
            &blockchain,
            &[],
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        blockchain
            .add_block(block.clone())
            .expect("Failed to add block");
        // Sleep to ensure timestamps differ
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Reference the miner's UTXO (block reward)
        let mut txid_array = [0u8; 32];
        txid_array.copy_from_slice(&block.transactions[0].hash());
        let utxo_key = UTXOKey {
            txid: txid_array,
            index: 0,
        };

        // Create multiple recipients
        let recipient_keypairs: Vec<_> = (0..3).map(|_| TestSignature::keygen()).collect();
        let recipients: Vec<_> = recipient_keypairs
            .iter()
            .map(|keypair| (keypair.0.clone(), 1000)) // Each recipient gets 1000 smallest units
            .collect();

        let required_maturity = 100;
        for _ in 0..required_maturity {
            let spacer_block = create_block(
                &blockchain,
                &[],
                &miner_keypair.0,
                chrono::Utc::now().timestamp_millis() as u64,
            );
            blockchain
                .add_block(spacer_block)
                .expect("Failed to add spacer block");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }

        // Create a transaction that sends to multiple recipients
        let tx = create_transaction_with_multiple_recipients(
            &miner_keypair,
            &recipients,
            500, // Transaction fee
            &utxo_key,
            &blockchain.utxo_set,
        )
        .expect("Failed to create transaction");

        // Validate the transaction
        let config = test_config();
        assert!(
            tx.is_valid::<TestSignature>(&blockchain.utxo_set, blockchain.len(), &config)
                .is_ok(),
            "Transaction should be valid"
        );

        // Add the transaction to a new block
        let block2 = create_block(
            &blockchain,
            std::slice::from_ref(&tx),
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        blockchain
            .add_block(block2.clone())
            .expect("Failed to add block with multiple recipients");
        // Sleep to ensure timestamps differ
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Verify the new UTXOs in the UTXO set
        for (i, recipient) in recipients.iter().enumerate() {
            let mut txid_array = [0u8; 32];
            txid_array.copy_from_slice(&tx.hash());
            let utxo_key = UTXOKey {
                txid: txid_array,
                index: i as u32,
            };

            let retrieved_utxo = blockchain
                .utxo_set
                .get_output(&utxo_key)
                .expect("Failed to retrieve UTXO")
                .expect("UTXO does not exist");

            assert_eq!(
                retrieved_utxo.amount, recipient.1,
                "UTXO amount for recipient {} does not match",
                i
            );
        }

        // Verify UTXOs in the UTXO set
        let total_unspent = blockchain.utxo_set.get_total_unspent().unwrap();
        println!("Total Unspent After Block 2: {}", total_unspent);

        // Add assertions
        let expected_total = blockchain.total_supply; // Total supply minus the fee
        assert_eq!(
            total_unspent, expected_total,
            "Total unspent value does not match total supply after accounting for fees"
        );
    }

    /*
        Test: Spend Entire Balance to Multiple Recipients (Including Fees)

        Miner → [ 5 coins ] → Recipients A, B, C
                 ┌────────────┬─────────────┐
                 │ 2 coins      │ 1.5 coins     │ 1.499999 coins
                 ▼            ▼             ▼
                (A)          (B)           (C)

        Transaction Fee: 0.00001 coins
        Total Disbursed: 4.999999 coins
        Miner Reward for Fee: 0.00001 coins

        Final State:
            Miner Reward UTXO: Spent
            Recipient UTXOs:
                (A): 2 coins
                (B): 1.5 coins
                (C): 1.499999 coins
            Miner Receives Fee as Reward in New Block:
                Miner UTXO: 5 coins (from block reward) + 0.00001 coins (fee)
    */
    #[test]
    fn test_spend_entire_balance_to_multiple_recipients() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let blockchain_path = temp_dir.path().to_str().unwrap();

        // Initialize blockchain with a genesis block
        let config = test_config();
        let genesis_block = config.genesis_block.clone();
        let utxo_set = std::sync::Arc::new(UTXOSet::new(utxoset_path).unwrap());
        let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
            genesis_block,
            utxo_set,
            blockchain_path,
        )
        .unwrap();

        // Create a block and mine it to generate a reward UTXO
        let miner_keypair = TestSignature::keygen();

        let block = create_block(
            &blockchain,
            &[],
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        blockchain
            .add_block(block.clone())
            .expect("Failed to add block");
        // Sleep to ensure timestamps differ
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Use the miner's reward UTXO as the input
        let mut txid_array = [0u8; 32];
        txid_array.copy_from_slice(&block.transactions[0].hash());
        let utxo_key = UTXOKey {
            txid: txid_array,
            index: 0,
        };

        // Define the total amount and the fee
        let total_amount = 5000000000; // Miner reward
        let tx_fee = 1000; // Transaction fee

        // Define specific amounts for each recipient
        let recipient_amounts = [2000000000, 1500000000, 1499999000];
        let total_recipients_amount: u64 = recipient_amounts.iter().sum();

        // Verify the total recipients' amount + fee matches the UTXO amount
        assert_eq!(
            total_recipients_amount + tx_fee,
            total_amount,
            "The sum of recipients' amounts and fee must match the total balance"
        );

        // Generate recipients
        let recipient_keypairs: Vec<(TestPublicKey, TestPrivateKey)> = (0..recipient_amounts.len())
            .map(|_| TestSignature::keygen())
            .collect();

        // Create a transaction spending the entire balance to recipients
        // Produce a `Vec<(TestPublicKey, u64)>`
        let recipients: Vec<(TestPublicKey, u64)> = recipient_keypairs
            .iter()
            .zip(recipient_amounts.iter())
            .map(|((pub_key, _), &amount)| (pub_key.clone(), amount))
            .collect();

        let tx = create_transaction_with_multiple_recipients(
            &(miner_keypair.clone().0, miner_keypair.1),
            &recipients, // Pass a reference to a `Vec<(TestPublicKey, u64)>`, i.e. `&[(TestPublicKey, u64)]`
            500,
            &utxo_key,
            &blockchain.utxo_set,
        )
        .expect("Failed to create transaction");

        // Add the transaction to a new block
        let new_block = create_block(
            &blockchain,
            std::slice::from_ref(&tx),
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        blockchain
            .add_block(new_block.clone())
            .expect("Failed to add new block");
        // Sleep to ensure timestamps differ
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Ensure the spent UTXO is evicted
        let spent_utxo_exists = blockchain.utxo_set.get_output(&utxo_key).unwrap();
        assert!(
            spent_utxo_exists.is_none(),
            "Spent UTXO was not evicted from the UTXO set"
        );

        // Verify the new UTXOs are added for the recipients
        for (i, (_recipient, &expected_amount)) in recipient_keypairs
            .iter()
            .zip(recipient_amounts.iter())
            .enumerate()
        {
            let recipient_utxo_key = UTXOKey {
                txid: vec_to_txid(&tx.hash()),
                index: i as u32,
            };
            let recipient_utxo = blockchain
                .utxo_set
                .get_output(&recipient_utxo_key)
                .expect("Failed to retrieve recipient UTXO")
                .expect("Recipient UTXO not found");
            assert_eq!(
                recipient_utxo.amount, expected_amount,
                "Recipient UTXO amount does not match"
            );
        }

        println!("{}", blockchain);

        // Verify total unspent matches the expected value after fee deduction
        let total_unspent = blockchain.utxo_set.get_total_unspent().unwrap();
        assert_eq!(
            total_unspent,
            // The total spendable amount that each recipient has, plus the tx fee paid to the miner, plus the remaining unspent coins
            // should equal the total coin supply from all blocks (genesis + 2 mined blocks = 15 billion)
            total_recipients_amount + tx_fee + 10000000000,
            "Total unspent does not match expected total after spending entire balance"
        );
    }

    /*
        Test: Multiple Transactions in a Block

        Miner → [ 5 coins ] → Recipients A, B, C
             ┌───────────┬───────────┐
             │ 1 coins     │ 2 coins     │ 2 coins
             ▼           ▼           ▼
            (A)         (B)         (C)

        Block 2 Transactions:

        (C) → [ 1 coins ] → (A)
        (B) → [ 0.5 coins ] → (C)
        (A) → [ 0.5 coins ] → (B)

    */
    #[test]
    fn test_multiple_transactions_in_same_block() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let blockchain_path = temp_dir.path().to_str().unwrap();

        // Initialize blockchain with a genesis block
        let config = test_config();
        let genesis_block = config.genesis_block.clone();
        let utxo_set = std::sync::Arc::new(UTXOSet::new(utxoset_path).unwrap());
        let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
            genesis_block,
            utxo_set,
            blockchain_path,
        )
        .unwrap();

        // Create a block and mine it to generate a reward UTXO
        let miner_keypair = TestSignature::keygen();
        let block = create_block(
            &blockchain,
            &[],
            &miner_keypair.clone().0,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        blockchain
            .add_block(block.clone())
            .expect("Failed to add block");
        // Sleep to ensure timestamps differ
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Use the miner's reward UTXO as the input
        let utxo_key = UTXOKey {
            txid: vec_to_txid(&block.transactions[0].hash()),
            index: 0,
        };

        // Generate recipients A, B, C
        let recipient_keypairs: Vec<(TestPublicKey, TestPrivateKey)> =
            (0..3).map(|_| TestSignature::keygen()).collect();

        // Disburse funds from the miner's UTXO to A, B, and C
        let amounts = [2000000000, 1500000000, 1499999000];

        // Create a `Vec<(TestPublicKey, u64)>` for recipients
        let recipients: Vec<(TestPublicKey, u64)> = recipient_keypairs
            .iter()
            .zip(amounts.iter())
            .map(|(keypair, &amount)| (keypair.0.clone(), amount))
            .collect();

        let tx1 = create_transaction_with_multiple_recipients(
            &(miner_keypair.clone().0, miner_keypair.1),
            &recipients,
            1000, // Fee
            &utxo_key,
            &blockchain.utxo_set,
        )
        .expect("Failed to create transaction 1");

        let block1 = create_block(
            &blockchain,
            std::slice::from_ref(&tx1),
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        blockchain
            .add_block(block1.clone())
            .expect("Failed to add block 1");
        // Sleep to ensure timestamps differ
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Create transactions for the second block:
        // C sends to A
        let tx_c_to_a = create_transaction(
            &(
                recipient_keypairs[2].0.clone(),
                recipient_keypairs[2].1.clone(),
            ),
            &recipient_keypairs[0].0,
            1000000000, // Amount to A
            1000,       // Fee
            &UTXOKey {
                txid: vec_to_txid(&tx1.hash()),
                index: 2, // Output index for C
            },
            &blockchain.utxo_set,
        )
        .expect("Failed to create transaction C to A");

        // B sends to C
        let tx_b_to_c = create_transaction(
            &(
                recipient_keypairs[1].0.clone(),
                recipient_keypairs[1].1.clone(),
            ),
            &recipient_keypairs[2].0,
            500000000, // Amount to C
            1000,      // Fee
            &UTXOKey {
                txid: vec_to_txid(&tx1.hash()),
                index: 1, // Output index for B
            },
            &blockchain.utxo_set,
        )
        .expect("Failed to create transaction B to C");

        // A sends to B
        let tx_a_to_b = create_transaction(
            &(
                recipient_keypairs[0].0.clone(),
                recipient_keypairs[0].1.clone(),
            ),
            &recipient_keypairs[1].0,
            500000000, // Amount to B
            1000,      // Fee
            &UTXOKey {
                txid: vec_to_txid(&tx1.hash()),
                index: 0, // Output index for A
            },
            &blockchain.utxo_set,
        )
        .expect("Failed to create transaction A to B");

        // Add all transactions to the second block
        let block2 = create_block(
            &blockchain,
            &[tx_c_to_a.clone(), tx_b_to_c.clone(), tx_a_to_b.clone()],
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        blockchain
            .add_block(block2.clone())
            .expect("Failed to add block 2");
        // Sleep to ensure timestamps differ
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Verify the UTXOs were correctly updated
        for i in 0..3 {
            let utxo_key = UTXOKey {
                txid: vec_to_txid(&tx1.hash()),
                index: i as u32,
            };
            let utxo = blockchain.utxo_set.get_output(&utxo_key).unwrap();
            assert!(
                utxo.is_none(),
                "Original UTXO from block 1 was not consumed in block 2"
            );
        }

        // Verify the new UTXOs created in block 2
        let txs = [tx_c_to_a, tx_b_to_c, tx_a_to_b];
        for (i, tx) in txs.iter().enumerate() {
            let utxo_key = UTXOKey {
                txid: vec_to_txid(&tx.hash()),
                index: 0, // Only 1 output per transaction in block 2
            };
            let utxo = blockchain
                .utxo_set
                .get_output(&utxo_key)
                .expect("Failed to retrieve new UTXO")
                .expect("New UTXO not found");
            let expected_amount = if i == 0 {
                1000000000 // C to A
            } else {
                500000000
            }; // B to C, A to B
            assert_eq!(
                utxo.amount, expected_amount,
                "New UTXO amount: {} does not match expected value {}",
                utxo.amount, expected_amount,
            );
        }

        // Verify the total unspent amount
        let total_unspent = blockchain.utxo_set.get_total_unspent().unwrap();
        println!("Total unspent after block 2: {}", total_unspent);
        assert_eq!(
            total_unspent,
            blockchain.total_supply, // Accounting for fees in block 2
            "Total unspent does not match expected value"
        );
    }

    // See https://bitcoinops.org/en/topics/merkle-tree-vulnerabilities/
    #[test]
    fn test_mutated_block_is_rejected() {
        // 1. Set up a chain and mine a valid block
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let blockchain_path = temp_dir.path().to_str().unwrap();

        let config = test_config();
        let genesis_block = config.genesis_block.clone();
        let utxo_set = std::sync::Arc::new(UTXOSet::new(utxoset_path).unwrap());
        let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
            genesis_block,
            utxo_set,
            blockchain_path,
        )
        .unwrap();

        let (miner_pubkey, _) = TestSignature::keygen();

        // Create a block with just a coinbase (no extra txs)
        let timestamp = chrono::Utc::now().timestamp_millis() as u64;
        let valid_block = create_block(&blockchain, &[], &miner_pubkey, timestamp);

        // Add the block normally and ensure it's accepted
        blockchain
            .add_block(valid_block.clone())
            .expect("Valid block should be accepted");

        // 2. Build a "mutated" copy of that block by duplicating the last transaction
        //    but keep the old merkle root from the valid block's header.
        let mut mutated_block = valid_block.clone();

        // Suppose we just replicate the coinbase transaction as an extra entry
        // in the block's 'transactions' field—something that should alter the merkle root
        if let Some(last_tx) = valid_block.transactions.last() {
            mutated_block.transactions.push(last_tx.clone());
        }

        // Now the block has 2 transactions, but we leave the mutated_block.header.merkle_root
        // unchanged (the same as the valid_block's merkle root). This intentionally creates
        // a mismatch between the block header and actual transaction set.
        mutated_block.header = BlockHeader {
            previous_hash: valid_block.header.previous_hash.clone(),
            merkle_root: valid_block.header.merkle_root.clone(), // Keep the old root
            timestamp: timestamp + 1,                            // Slightly increment the timestamp
            nonce: 0,
            height: valid_block.header.height, // Same height as the valid block
            difficulty: valid_block.header.difficulty,
            version: 0,
            total_work: 0,
        };

        // 3. Attempt to add the mutated block to the chain
        let result = blockchain.add_block(mutated_block.clone());

        // 4. Confirm the chain rejects this block
        //    Because the block's recalculated merkle root won't match mutated_block.header.merkle_root
        //    Or a double-spend / duplication check might fail.
        assert!(
            result.is_err(),
            "Mutated block was incorrectly accepted by the chain!"
        );

        println!(
            "Mutated block was correctly rejected. Error: {:?}",
            result.err().unwrap()
        );
    }

    fn create_transaction_with_multiple_recipients(
        sender_keypair: &(TestPublicKey, TestPrivateKey),
        recipients: &[(TestPublicKey, u64)], // (Recipient's public key, amount)
        fee: u64,
        utxo_key: &UTXOKey,
        utxo_set: &UTXOSet,
    ) -> Result<Transaction, String> {
        // Retrieve the UTXO output
        let utxo_output = utxo_set
            .get_output(utxo_key)
            .map_err(|e| format!("Failed to retrieve UTXO: {:?}", e))?
            .ok_or("UTXO not found".to_string())?;

        // Ensure total amount is covered
        let total_output_amount: u64 = recipients.iter().map(|(_, amt)| amt).sum();
        if utxo_output.amount < total_output_amount + fee {
            return Err("Insufficient UTXO value to cover amount and fee.".to_string());
        }

        // Calculate change
        let change_amount = utxo_output.amount - total_output_amount - fee;

        // Construct outputs for recipients
        let mut outputs: Vec<Output> = recipients
            .iter()
            .map(|(recipient_pk, amount)| {
                let recipient_address =
                    Address::from_pubkey(&TestSignature::public_key_to_bytes(recipient_pk))
                        .expect("Failed to create recipient address");

                Output::new(
                    *amount,
                    QDWScript::new(recipient_address.pubkey_hash()),
                    0,
                    false,
                )
            })
            .collect();

        // Add change output if any
        if change_amount > 0 {
            let sender_address =
                Address::from_pubkey(&TestSignature::public_key_to_bytes(&sender_keypair.0))
                    .expect("Failed to create sender address");
            let sender_hash_array = sender_address.pubkey_hash();

            outputs.push(Output::new(
                change_amount,
                QDWScript::new(sender_hash_array),
                0,
                false,
            ));
        }

        // Create the transaction with a single input
        let mut tx = Transaction::new(
            0,
            vec![Input::new(
                utxo_key.txid,
                utxo_key.index,
                vec![], // We will fill this in after signing
            )],
            outputs,
            0,
        );

        // Sign the transaction preimage for input 0
        let preimage = tx.preimage_hash(0).unwrap();
        let signature = TestSignature::sign(&sender_keypair.1, &sender_keypair.0, &preimage);

        // Put the signature and public key into the witness blob for input 0
        let mut witness_blob = Vec::new();
        witness_blob.extend_from_slice(&TestSignature::signature_to_bytes(&signature));
        witness_blob.extend_from_slice(&TestSignature::public_key_to_bytes(&sender_keypair.0));
        tx.inputs[0].witness_blob = witness_blob;

        Ok(tx)
    }

    fn create_transaction(
        sender_keypair: &(TestPublicKey, TestPrivateKey),
        recipient_public_key: &TestPublicKey,
        amount: u64,
        fee: u64,
        utxo_key: &UTXOKey,
        utxo_set: &UTXOSet,
    ) -> Result<Transaction, String> {
        // Retrieve the UTXO being spent
        let utxo_output = utxo_set
            .get_output(utxo_key)
            .map_err(|e| format!("Failed to retrieve UTXO: {:?}", e))?
            .ok_or_else(|| "UTXO not found".to_string())?;

        // Ensure the UTXO can cover amount + fee
        if utxo_output.amount < amount + fee {
            return Err("Insufficient UTXO value to cover amount and fee.".to_string());
        }

        // Calculate change
        let change_amount = utxo_output.amount - amount - fee;

        // Construct outputs
        let recipient_address = blockchain_rs::wallet::address::Address::from_pubkey(
            &TestSignature::public_key_to_bytes(recipient_public_key),
        )
        .expect("Failed to create recipient address");
        let recipient_hash_array = recipient_address.pubkey_hash();

        let mut outputs = vec![Output::new(
            amount,
            QDWScript::new(recipient_hash_array),
            0,
            false,
        )];

        // Add a change output if there's leftover value
        if change_amount > 0 {
            let sender_address = blockchain_rs::wallet::address::Address::from_pubkey(
                &TestSignature::public_key_to_bytes(&sender_keypair.0),
            )
            .expect("Failed to create sender address");
            let sender_hash_array = sender_address.pubkey_hash();

            outputs.push(Output::new(
                change_amount,
                QDWScript::new(sender_hash_array),
                0,
                false,
            ));
        }

        // Build the transaction with a single input
        let mut tx = Transaction::new(
            0,
            vec![Input::new(
                utxo_key.txid,
                utxo_key.index,
                vec![], // Will fill in after signing
            )],
            outputs,
            0,
        );

        // Create and sign the preimage for input[0]
        let preimage = tx.preimage_hash(0).unwrap();
        let signature = TestSignature::sign(&sender_keypair.1, &sender_keypair.0, &preimage);

        // Attach the signature & public key to the per-input witness blob
        let mut witness_blob = Vec::new();
        witness_blob.extend_from_slice(&TestSignature::signature_to_bytes(&signature));
        witness_blob.extend_from_slice(&TestSignature::public_key_to_bytes(&sender_keypair.0));
        tx.inputs[0].witness_blob = witness_blob;

        Ok(tx)
    }

    /*
        Test: Multi-Signature Transaction Flow with Real Blockchain Integration

        Block 1: Miner Reward
        [ 50 coins ] → Miner

        Block 2: Create Multi-Signature UTXO
        Miner → [ 25 coins ] → 2-of-3 Multi-Signature (A, B, C)
                 ┌────────────┐
                 │ 25 coins     │
                 ▼            ▼
            Multi-Sig UTXO   Fee (0.00001 coins)

        Block 3: Spend Multi-Signature UTXO
        2-of-3 Multi-Signature → [ 20 coins ] → Recipient D
                 ┌────────────┐
                 │ 20 coins     │
                 ▼            ▼
            Recipient D      Change (4.99999 coins)

        Block 4: Multi-Signature Change Spending
        Multi-Signature Change → [ 4 coins ] → Recipient E
                 ┌────────────┐
                 │ 4 coins      │
                 ▼            ▼
            Recipient E      Fee (0.99999 coins)

        Final State:
        - Block 1: Miner Reward UTXO Spent
        - Block 2: Multi-Signature UTXO Created (25 coins)
        - Block 3: Multi-Signature UTXO Partially Spent (20 coins to D, 4.99999 coins change)
        - Block 4: Multi-Signature Change Spent (4 coins to E, 0.99999 coins fee)
        - Total Fees Collected: 1.00001 coins
        - Multi-Signature Participants: A, B, C (2-of-3 required)
    */
    #[test]
    fn test_multisig_transaction_flow_with_blockchain_integration() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();

        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let blockchain_path = temp_dir.path().to_str().unwrap();

        // Initialize blockchain with genesis block
        let config = test_config();
        let genesis_block = config.genesis_block.clone();
        let utxo_set = std::sync::Arc::new(UTXOSet::new(utxoset_path).unwrap());
        let mut blockchain = Blockchain::<TestSignature, TestProofOfWork>::new(
            genesis_block,
            utxo_set,
            blockchain_path,
        )
        .unwrap();

        // Generate key pairs for multi-signature participants
        let (pubkey_a, privkey_a) = TestSignature::keygen();
        let (pubkey_b, privkey_b) = TestSignature::keygen();
        let (pubkey_c, _privkey_c) = TestSignature::keygen();

        // Create multi-signature script: 2-of-3
        let multisig_script = create_multisig_script(
            2,
            &[
                TestSignature::public_key_to_bytes(&pubkey_a),
                TestSignature::public_key_to_bytes(&pubkey_b),
                TestSignature::public_key_to_bytes(&pubkey_c),
            ],
        );

        // Block 1: Miner mines first block to get reward
        let miner_keypair = TestSignature::keygen();
        let block1 = create_block(
            &blockchain,
            &[],
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        blockchain
            .add_block(block1.clone())
            .expect("Failed to add block 1");
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Mature the coinbase by adding spacer blocks
        let required_maturity = 100;
        for _ in 0..required_maturity {
            let spacer_block = create_block(
                &blockchain,
                &[],
                &miner_keypair.0,
                chrono::Utc::now().timestamp_millis() as u64,
            );
            blockchain
                .add_block(spacer_block)
                .expect("Failed to add spacer block");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }

        // Block 2: Create multi-signature UTXO
        // Use the miner's reward from block1 as input
        let mut txid_array1 = [0u8; 32];
        txid_array1.copy_from_slice(&block1.transactions[0].hash());
        let utxo_key_block1 = UTXOKey {
            txid: txid_array1,
            index: 0, // Coinbase output
        };

        // Create transaction to multi-signature address
        let tx_to_multisig = create_transaction_to_multisig(
            &miner_keypair,
            &multisig_script,
            25 * 100_000_000, // 25 coins to multi-signature
            1_000,            // 0.00001 coins fee
            &utxo_key_block1,
            &blockchain.utxo_set,
        )
        .expect("Failed to create transaction to multi-signature");

        // Validate the transaction
        let config = test_config();
        assert!(
            tx_to_multisig
                .is_valid::<TestSignature>(&blockchain.utxo_set, blockchain.len(), &config)
                .is_ok(),
            "Transaction to multi-signature should be valid"
        );

        // Add to block 2
        let block2 = create_block(
            &blockchain,
            std::slice::from_ref(&tx_to_multisig),
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        blockchain
            .add_block(block2.clone())
            .expect("Failed to add block 2");
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Block 3: Spend multi-signature UTXO (2-of-3 signatures required)
        let mut txid_array2 = [0u8; 32];
        txid_array2.copy_from_slice(&tx_to_multisig.hash());
        let multisig_utxo_key = UTXOKey {
            txid: txid_array2,
            index: 0, // Multi-signature output
        };

        // Create transaction spending from multi-signature UTXO
        let recipient_d_keypair = TestSignature::keygen();
        let tx_from_multisig = create_transaction_from_multisig(
            &multisig_script,
            &[
                (pubkey_a.clone(), privkey_a.clone()),
                (pubkey_b.clone(), privkey_b.clone()),
            ], // 2 signatures
            20 * 100_000_000, // 20 coins to recipient D
            1_000,            // 0.00001 coins fee
            &multisig_utxo_key,
            &blockchain.utxo_set,
            &recipient_d_keypair.0,
        )
        .expect("Failed to create transaction from multi-signature");

        // Validate the multi-signature transaction
        assert!(
            tx_from_multisig
                .is_valid::<TestSignature>(&blockchain.utxo_set, blockchain.len(), &config)
                .is_ok(),
            "Multi-signature transaction should be valid"
        );

        // Add to block 3
        let block3 = create_block(
            &blockchain,
            std::slice::from_ref(&tx_from_multisig),
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        blockchain
            .add_block(block3.clone())
            .expect("Failed to add block 3");
        std::thread::sleep(std::time::Duration::from_millis(1));

        // Block 4: Spend the multi-signature change (4.99999 coins)
        let mut txid_array3 = [0u8; 32];
        txid_array3.copy_from_slice(&tx_from_multisig.hash());
        let multisig_change_utxo_key = UTXOKey {
            txid: txid_array3,
            index: 1, // Change output from multi-signature transaction
        };

        // Create transaction spending the multi-signature change
        let recipient_e_keypair = TestSignature::keygen();
        let tx_from_multisig_change = create_transaction_from_multisig(
            &multisig_script,
            &[
                (pubkey_a.clone(), privkey_a.clone()),
                (pubkey_c.clone(), _privkey_c.clone()),
            ], // Different 2 signatures
            4 * 100_000_000, // 4 coins to recipient E
            999_999,         // 0.99999 coins fee
            &multisig_change_utxo_key,
            &blockchain.utxo_set,
            &recipient_e_keypair.0,
        )
        .expect("Failed to create transaction from multi-signature change");

        // Validate the multi-signature change transaction
        assert!(
            tx_from_multisig_change
                .is_valid::<TestSignature>(&blockchain.utxo_set, blockchain.len(), &config)
                .is_ok(),
            "Multi-signature change transaction should be valid"
        );

        // Add to block 4
        let block4 = create_block(
            &blockchain,
            std::slice::from_ref(&tx_from_multisig_change),
            &miner_keypair.0,
            chrono::Utc::now().timestamp_millis() as u64,
        );
        blockchain
            .add_block(block4.clone())
            .expect("Failed to add block 4");

        // Verify final blockchain state
        println!("{}", blockchain);

        // Verify total unspent matches expected value after all fees
        let total_unspent = blockchain.utxo_set.get_total_unspent().unwrap();
        let expected_total = blockchain.total_supply; // Total supply minus all fees
        assert_eq!(
            total_unspent, expected_total,
            "Total unspent value does not match total supply after accounting for all fees"
        );

        // Verify the multi-signature UTXOs were properly spent
        let spent_multisig_utxo = blockchain.utxo_set.get_output(&multisig_utxo_key).unwrap();
        assert!(
            spent_multisig_utxo.is_none(),
            "Multi-signature UTXO should be spent"
        );

        let spent_multisig_change = blockchain
            .utxo_set
            .get_output(&multisig_change_utxo_key)
            .unwrap();
        assert!(
            spent_multisig_change.is_none(),
            "Multi-signature change UTXO should be spent"
        );

        // Verify recipient UTXOs exist
        let recipient_d_utxo_key = UTXOKey {
            txid: vec_to_txid(&tx_from_multisig.hash()),
            index: 0,
        };
        let recipient_d_utxo = blockchain
            .utxo_set
            .get_output(&recipient_d_utxo_key)
            .unwrap();
        assert!(recipient_d_utxo.is_some(), "Recipient D UTXO should exist");
        assert_eq!(
            recipient_d_utxo.unwrap().amount,
            20 * 100_000_000,
            "Recipient D should have 20 coins"
        );

        let recipient_e_utxo_key = UTXOKey {
            txid: vec_to_txid(&tx_from_multisig_change.hash()),
            index: 0,
        };
        let recipient_e_utxo = blockchain
            .utxo_set
            .get_output(&recipient_e_utxo_key)
            .unwrap();
        assert!(recipient_e_utxo.is_some(), "Recipient E UTXO should exist");
        assert_eq!(
            recipient_e_utxo.unwrap().amount,
            4 * 100_000_000,
            "Recipient E should have 4 coins"
        );

        println!("Multi-signature blockchain integration test completed successfully!");
        println!("- Created 2-of-3 multi-signature UTXO with 25 coins");
        println!("- Spent 20 coins to recipient D (2 signatures: A + B)");
        println!("- Spent 4 coins to recipient E (2 signatures: A + C)");
        println!("- Total fees collected: 1.00001 coins");
        println!("- Blockchain height: {}", blockchain.len());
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

    /// Helper function to create a transaction TO a multi-signature address
    fn create_transaction_to_multisig(
        sender_keypair: &(TestPublicKey, TestPrivateKey),
        multisig_script: &[blockchain_rs::core::vm::scripts::Opcode],
        amount: u64,
        fee: u64,
        utxo_key: &UTXOKey,
        utxo_set: &UTXOSet,
    ) -> Result<Transaction, String> {
        // Retrieve the UTXO being spent
        let utxo_output = utxo_set
            .get_output(utxo_key)
            .map_err(|e| format!("Failed to retrieve UTXO: {:?}", e))?
            .ok_or_else(|| "UTXO not found".to_string())?;

        // Ensure the UTXO can cover amount + fee
        if utxo_output.amount < amount + fee {
            return Err("Insufficient UTXO value to cover amount and fee.".to_string());
        }

        // Calculate change
        let change_amount = utxo_output.amount - amount - fee;

        // Construct outputs
        let mut outputs = vec![Output::new(
            amount,
            QDWScript::from_multisig_opcodes(multisig_script).unwrap(),
            0,
            false,
        )];

        // Add change output if there's leftover value
        if change_amount > 0 {
            let sender_pubkey_hash =
                hash160(&TestSignature::public_key_to_bytes(&sender_keypair.0));
            let mut sender_hash_array = [0u8; 20];
            sender_hash_array.copy_from_slice(&sender_pubkey_hash);

            outputs.push(Output::new(
                change_amount,
                QDWScript::new(sender_hash_array),
                0,
                false,
            ));
        }

        // Create the transaction
        let mut tx = Transaction::new(
            0,
            vec![Input::new(
                utxo_key.txid,
                utxo_key.index,
                vec![], // Will fill in after signing
            )],
            outputs,
            0,
        );

        // Create and sign the preimage
        let preimage = tx.preimage_hash(0).unwrap();
        let signature = TestSignature::sign(&sender_keypair.1, &sender_keypair.0, &preimage);

        // Add witness data
        let mut witness_blob = Vec::new();
        witness_blob.extend_from_slice(&TestSignature::signature_to_bytes(&signature));
        witness_blob.extend_from_slice(&TestSignature::public_key_to_bytes(&sender_keypair.0));
        tx.inputs[0].witness_blob = witness_blob;

        Ok(tx)
    }

    /// Helper function to create a transaction FROM a multi-signature address
    fn create_transaction_from_multisig(
        multisig_script: &[blockchain_rs::core::vm::scripts::Opcode],
        signers: &[(TestPublicKey, TestPrivateKey)],
        amount: u64,
        fee: u64,
        utxo_key: &UTXOKey,
        utxo_set: &UTXOSet,
        recipient_public_key: &TestPublicKey,
    ) -> Result<Transaction, String> {
        // Retrieve the UTXO being spent
        let utxo_output = utxo_set
            .get_output(utxo_key)
            .map_err(|e| format!("Failed to retrieve UTXO: {:?}", e))?
            .ok_or_else(|| "UTXO not found".to_string())?;

        // Ensure the UTXO can cover amount + fee
        if utxo_output.amount < amount + fee {
            return Err("Insufficient UTXO value to cover amount and fee.".to_string());
        }

        // Calculate change
        let change_amount = utxo_output.amount - amount - fee;

        // Construct outputs
        let recipient_address =
            Address::from_pubkey(&TestSignature::public_key_to_bytes(recipient_public_key))
                .expect("Failed to create recipient address");
        let recipient_hash_array = recipient_address.pubkey_hash();

        let mut outputs = vec![Output::new(
            amount,
            QDWScript::new(recipient_hash_array),
            0,
            false,
        )];

        // Add change output if there's leftover value (back to multi-signature address)
        if change_amount > 0 {
            outputs.push(Output::new(
                change_amount,
                QDWScript::from_multisig_opcodes(multisig_script).unwrap(),
                0,
                false,
            ));
        }

        // Create the transaction
        let mut tx = Transaction::new(
            0,
            vec![Input::new(
                utxo_key.txid,
                utxo_key.index,
                vec![], // Will fill in after signing
            )],
            outputs,
            0,
        );

        // Create witness data with script + signatures + public keys
        let preimage = tx.preimage_hash(0).unwrap();

        // Collect signatures from all signers
        let mut signatures = Vec::new();
        let mut pubkeys = Vec::new();

        for (pubkey, privkey) in signers {
            let signature = TestSignature::sign(privkey, pubkey, &preimage);
            signatures.push(TestSignature::signature_to_bytes(&signature));
            pubkeys.push(TestSignature::public_key_to_bytes(pubkey));
        }

        // Serialize the multi-signature script
        let script_bytes = bincode::serialize(multisig_script)
            .map_err(|_| "Failed to serialize multi-signature script")?;

        // Create witness data: [script_length, script_bytes, signatures..., pubkeys...]
        let mut witness_blob = Vec::new();
        witness_blob.extend_from_slice(&(script_bytes.len() as u32).to_le_bytes()); // 4 bytes for length
        witness_blob.extend_from_slice(&script_bytes);

        // Add signatures
        for signature in &signatures {
            witness_blob.extend_from_slice(signature);
        }

        // Add public keys
        for pubkey in &pubkeys {
            witness_blob.extend_from_slice(pubkey);
        }

        tx.inputs[0].witness_blob = witness_blob;

        Ok(tx)
    }

    fn create_block(
        blockchain: &Blockchain<TestSignature, TestProofOfWork>,
        txs: &[Transaction],
        miner_address: &TestPublicKey,
        timestamp: u64,
    ) -> Block {
        let next_height = blockchain.len();
        let config = test_config();

        let tx_fees: u64 = txs
            .iter()
            .map(|tx| tx.calculate_fee(&blockchain.utxo_set).unwrap_or(0))
            .sum();

        let reward = config.block_subsidy(next_height);

        let miner_address_obj =
            Address::from_pubkey(&TestSignature::public_key_to_bytes(miner_address))
                .expect("Failed to create miner address");
        let coinbase_tx = Transaction::create_coinbase_transaction(
            miner_address_obj,
            next_height,
            tx_fees,
            reward,
            b"Miner data or something",
        );

        let all_txs = std::iter::once(coinbase_tx.clone())
            .chain(txs.iter().cloned())
            .collect::<Vec<_>>();

        // Use blockchain's current difficulty
        let difficulty = blockchain.current_difficulty;
        let previous_total_work = blockchain.tip_total_work().unwrap_or(0);
        let total_work = previous_total_work + difficulty as u128;

        Block {
            header: BlockHeader {
                previous_hash: blockchain.tip_hash.clone(),
                merkle_root: ParMerkleTree::calculate_merkle_root(&all_txs),
                timestamp,
                nonce: 0,
                height: next_height,
                difficulty,
                version: 0,
                total_work,
            },
            transactions: all_txs,
        }
    }
}
