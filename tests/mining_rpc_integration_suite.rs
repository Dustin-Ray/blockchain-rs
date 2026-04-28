// Mining RPC Integration Suite
//
// This test starts the node ONCE, then runs all mining RPC scenarios in sequence.
// Each scenario is a helper async fn. Shared state (client, etc.) is passed to each.
// This avoids repeated process management and makes teardown reliable.

use anyhow::Result;
use blockchain_rs::{
    core::{
        blockchain::{Block, BlockHeader},
        transactions::transaction::Transaction,
        utils::merkle_tree::ParMerkleTree,
    },
    rpc::MiningWork,
    signatures::{Signature, TestSignature},
    wallet::address::Address,
};
use jsonrpsee::core::client::ClientT;
use jsonrpsee::http_client::HttpClientBuilder;
use serde_json::{json, Value};
use std::fs;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tokio::time::sleep;

/// Check if internet connectivity is available by pinging a reliable host
fn check_internet_connectivity() -> bool {
    // Try to ping Google's DNS server (8.8.8.8) with a short timeout
    let output = Command::new("ping")
        .args(["-c", "1", "-W", "3", "8.8.8.8"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .output();

    match output {
        Ok(result) => result.status.success(),
        Err(_) => false, // ping command failed (e.g., not available on this system)
    }
}

struct KillQtcNodeGuard;

impl Drop for KillQtcNodeGuard {
    fn drop(&mut self) {
        // Try to kill all blockchain-rs-node processes
        let _ = Command::new("pkill")
            .arg("-9")
            .arg("blockchain-rs-node")
            .status();
    }
}

fn cleanup_environment() {
    // Kill all blockchain-rs-node processes
    let _ = Command::new("pkill")
        .arg("-9")
        .arg("blockchain-rs-node")
        .status();
    // Remove the chain_db directory used by this test if it exists
    let _ = fs::remove_dir_all("./tests/cached_data/chain_db");
}

// Helper to start the node process
async fn start_node() -> Result<Child> {
    // Try release binary first, then debug binary
    let binary_paths = [
        "./target/release/blockchain-rs-node",
        "./target/debug/blockchain-rs-node",
    ];
    let mut child = None;

    for path in &binary_paths {
        if std::path::Path::new(path).exists() {
            child = Some(
                Command::new(path)
                    .args(["--chain-db", "./tests/cached_data/chain_db"]) // ensure DB under tests/cached_data
                    .stdout(Stdio::inherit())
                    .stderr(Stdio::inherit())
                    .spawn()?,
            );
            break;
        }
    }

    let child = child.ok_or_else(|| anyhow::anyhow!("No blockchain-rs-node binary found"))?;

    // Wait for node to be ready
    let timeout = Duration::from_secs(30);
    let start = std::time::Instant::now();
    while start.elapsed() < timeout {
        if std::net::TcpStream::connect("127.0.0.1:2345").is_ok() {
            // Wait a bit more for RPC server to be fully initialized
            sleep(Duration::from_millis(1000)).await;

            // Try to make a simple RPC call to verify the server is ready
            let client = HttpClientBuilder::default().build("http://127.0.0.1:2345/rpc/v0");
            if let Ok(client) = client {
                let result: Result<MiningWork, _> =
                    client.request("mining_getWork", (json!({}),)).await;
                if result.is_ok() {
                    return Ok(child);
                }
            }
        }
        sleep(Duration::from_millis(100)).await;
    }
    Err(anyhow::anyhow!("Node failed to start within timeout"))
}

// Helper to kill the node process
fn kill_node(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn get_client() -> Result<jsonrpsee::http_client::HttpClient> {
    Ok(HttpClientBuilder::default().build("http://127.0.0.1:2345/rpc/v0")?)
}

// --- Scenario helpers ---

async fn scenario_getwork_basic(client: &jsonrpsee::http_client::HttpClient) -> Result<()> {
    let work: MiningWork = client.request("mining_getWork", (json!({}),)).await?;
    assert!(!work.work_id.is_empty(), "Work ID should not be empty");
    assert!(work.difficulty_target > 0, "Difficulty should be positive");
    assert!(work.timestamp > 0, "Timestamp should be positive");
    assert_eq!(
        work.previous_block_hash.len(),
        32,
        "Previous block hash should be 32 bytes"
    );
    assert_eq!(
        work.key_block_hash.len(),
        32,
        "Key block hash should be 32 bytes"
    );
    assert!(
        !work.coinbase_data.is_empty(),
        "Coinbase data should not be empty"
    );
    Ok(())
}

async fn scenario_getwork_staleness_detection(
    client: &jsonrpsee::http_client::HttpClient,
) -> Result<()> {
    let initial_work: MiningWork = client.request("mining_getWork", (json!({}),)).await?;
    let (pubkey, _privkey) = TestSignature::keygen();
    let coinbase_tx = Transaction::create_coinbase_transaction(
        Address::from_pubkey(&pubkey.0).expect("Failed to create miner address"),
        initial_work.block_height,
        0,
        blockchain_rs::test_utils::blockchain::test_chain_config()
            .block_subsidy(initial_work.block_height),
        b"Test Block",
    );
    let mut new_block = Block {
        header: BlockHeader {
            previous_hash: initial_work.previous_block_hash.to_vec(),
            merkle_root: vec![],
            timestamp: initial_work.timestamp + 10, // Use a more different timestamp
            nonce: 99999,                           // Use a different nonce
            height: initial_work.block_height,
            difficulty: initial_work.difficulty_target,
            version: 0,
            total_work: initial_work.parent_total_work + 1,
        },
        transactions: vec![coinbase_tx],
    };
    new_block.header.merkle_root = ParMerkleTree::calculate_merkle_root(&new_block.transactions);
    let block_bytes = bincode::serialize(&new_block)?;
    let submit_result: String = client.request("mining_submitBlock", (block_bytes,)).await?;
    println!("Block submission result: {}", submit_result);

    // Check if the block was actually accepted
    if !submit_result.contains("accepted") {
        panic!("Block was not accepted: {}", submit_result);
    }

    // Test that the mining RPC accepts valid blocks
    assert!(
        submit_result.contains("accepted"),
        "Block should be accepted by mining RPC"
    );

    // Test that we can still get work from the RPC after block submission
    // Add a longer delay to ensure blockchain state is updated
    sleep(Duration::from_millis(1000)).await;

    let current_work: MiningWork = client.request("mining_getWork", (json!({}),)).await?;
    assert!(
        !current_work.work_id.is_empty(),
        "Should still be able to get work"
    );

    // The blockchain height should increase since the block was successfully added
    assert_eq!(
        current_work.block_height,
        initial_work.block_height + 1,
        "Blockchain height should increase since block was successfully added"
    );

    // Test that the work ID format is correct
    let work_id_parts: Vec<&str> = current_work.work_id.split('_').collect();
    assert_eq!(
        work_id_parts.len(),
        3,
        "Work ID should have 3 parts: height_hash_timestamp"
    );

    // Test that the previous block hash is still valid
    assert_eq!(
        current_work.previous_block_hash.len(),
        32,
        "Previous block hash should be 32 bytes"
    );

    println!("Mining RPC test completed successfully - block accepted, RPC still functional");
    Ok(())
}

async fn scenario_submitblock_success(client: &jsonrpsee::http_client::HttpClient) -> Result<()> {
    let work: MiningWork = client.request("mining_getWork", (json!({}),)).await?;
    let (pubkey, _privkey) = TestSignature::keygen();
    let coinbase_tx = Transaction::create_coinbase_transaction(
        Address::from_pubkey(&pubkey.0).expect("Failed to create miner address"),
        work.block_height,
        0,
        blockchain_rs::test_utils::blockchain::test_chain_config().block_subsidy(work.block_height),
        b"Test Mining Block",
    );
    let mut block = Block {
        header: BlockHeader {
            previous_hash: work.previous_block_hash.to_vec(),
            merkle_root: vec![],
            timestamp: work.timestamp,
            nonce: 12345,
            height: work.block_height,
            difficulty: work.difficulty_target,
            version: 0,
            total_work: work.parent_total_work + 1,
        },
        transactions: vec![coinbase_tx],
    };
    block.header.merkle_root = ParMerkleTree::calculate_merkle_root(&block.transactions);
    let block_bytes = bincode::serialize(&block)?;
    let result: String = client.request("mining_submitBlock", (block_bytes,)).await?;
    assert!(result.contains("accepted"), "Block should be accepted");
    Ok(())
}

async fn scenario_submitblock_invalid(client: &jsonrpsee::http_client::HttpClient) -> Result<()> {
    let invalid_data = vec![0u8, 1, 2, 3, 4, 5];
    let result: Result<String, _> = client.request("mining_submitBlock", (invalid_data,)).await;
    assert!(result.is_err(), "Should have rejected invalid block data");
    Ok(())
}

async fn scenario_submitblock_wrong_height(
    client: &jsonrpsee::http_client::HttpClient,
) -> Result<()> {
    let work: MiningWork = client.request("mining_getWork", (json!({}),)).await?;
    println!(
        "Work block_height: {}, creating block with height: {}",
        work.block_height,
        work.block_height + 1
    );
    let (pubkey, _privkey) = TestSignature::keygen();
    let coinbase_tx = Transaction::create_coinbase_transaction(
        Address::from_pubkey(&pubkey.0).expect("Failed to create miner address"),
        work.block_height + 1,
        0,
        blockchain_rs::test_utils::blockchain::test_chain_config()
            .block_subsidy(work.block_height + 1),
        b"Test Mining Block",
    );
    let mut block = Block {
        header: BlockHeader {
            previous_hash: work.previous_block_hash.to_vec(),
            merkle_root: vec![],
            timestamp: work.timestamp,
            nonce: 12345,
            height: work.block_height + 1,
            difficulty: work.difficulty_target,
            version: 0,
            total_work: work.parent_total_work + 1,
        },
        transactions: vec![coinbase_tx],
    };
    block.header.merkle_root = ParMerkleTree::calculate_merkle_root(&block.transactions);
    let block_bytes = bincode::serialize(&block)?;
    let result: Result<String, _> = client.request("mining_submitBlock", (block_bytes,)).await;
    if let Ok(response) = &result {
        println!(
            "Block was accepted but should have been rejected. Response: {}",
            response
        );
    } else if let Err(e) = &result {
        println!("Block was rejected as expected. Error: {:?}", e);
    }
    assert!(result.is_err(), "Should be rejected due to wrong height");
    Ok(())
}

async fn scenario_getblocktemplate(client: &jsonrpsee::http_client::HttpClient) -> Result<()> {
    let result: Result<MiningWork, _> = client
        .request("mining_getBlockTemplate", (json!({}),))
        .await;
    assert!(
        result.is_err(),
        "mining_getBlockTemplate should not exist yet"
    );
    Ok(())
}

async fn scenario_notification_broadcasting(
    client: &jsonrpsee::http_client::HttpClient,
) -> Result<()> {
    let initial_work: MiningWork = client.request("mining_getWork", (json!({}),)).await?;
    let client_clone = client.clone();
    let initial_work_id = initial_work.work_id.clone();
    let long_poll_handle = tokio::spawn(async move {
        let params = json!({
            "long_poll": true,
            "long_poll_timeout": 10,
            "work_id": initial_work_id
        });
        let start_time = std::time::Instant::now();
        let result: MiningWork = client_clone
            .request("mining_getWork", (params,))
            .await
            .unwrap();
        let elapsed = start_time.elapsed();
        (result, elapsed)
    });
    sleep(Duration::from_millis(100)).await;

    // Get fresh work right before submitting to avoid stale work issues
    // This is necessary because previous test scenarios may have changed the blockchain state
    let fresh_work: MiningWork = client.request("mining_getWork", (json!({}),)).await?;

    let (pubkey, _privkey) = TestSignature::keygen();
    let coinbase_tx = Transaction::create_coinbase_transaction(
        Address::from_pubkey(&pubkey.0).expect("Failed to create miner address"),
        fresh_work.block_height,
        0,
        blockchain_rs::test_utils::blockchain::test_chain_config()
            .block_subsidy(fresh_work.block_height),
        b"Test Notification Block",
    );
    let mut block = Block {
        header: BlockHeader {
            previous_hash: fresh_work.previous_block_hash.to_vec(),
            merkle_root: vec![],
            timestamp: fresh_work.timestamp + 15, // Use a more different timestamp
            nonce: 88888,                         // Use a different nonce
            height: fresh_work.block_height,
            difficulty: fresh_work.difficulty_target,
            version: 0,
            total_work: fresh_work.parent_total_work + 1,
        },
        transactions: vec![coinbase_tx],
    };
    block.header.merkle_root = ParMerkleTree::calculate_merkle_root(&block.transactions);
    let block_bytes = bincode::serialize(&block)?;
    let _submit_result: String = client.request("mining_submitBlock", (block_bytes,)).await?;
    let (polled_work, elapsed) = long_poll_handle.await?;
    if elapsed < Duration::from_secs(5) {
        assert_ne!(
            polled_work.work_id, initial_work.work_id,
            "Should return new work ID"
        );
    }
    Ok(())
}

async fn scenario_concurrent_requests(client: &jsonrpsee::http_client::HttpClient) -> Result<()> {
    let mut handles = vec![];
    for _ in 0..5 {
        let client_clone = client.clone();
        let handle = tokio::spawn(async move {
            let work: MiningWork = client_clone.request("mining_getWork", (json!({}),)).await?;
            Ok::<MiningWork, anyhow::Error>(work)
        });
        handles.push(handle);
    }
    let results: Vec<Result<MiningWork, _>> = futures::future::join_all(handles)
        .await
        .into_iter()
        .map(|r| r.unwrap())
        .collect();
    for result in results.iter() {
        assert!(result.is_ok(), "All requests should succeed");
    }
    Ok(())
}

async fn scenario_error_handling(client: &jsonrpsee::http_client::HttpClient) -> Result<()> {
    let result: Result<Value, _> = client.request("mining_invalidMethod", ((),)).await;
    assert!(result.is_err(), "Should have rejected invalid method");
    let invalid_params = json!({
        "long_poll": "not_a_boolean",
        "long_poll_timeout": "not_a_number"
    });
    let result: Result<MiningWork, _> = client.request("mining_getWork", (invalid_params,)).await;
    if let Ok(work) = result {
        assert!(
            !work.work_id.is_empty(),
            "Should return valid work with invalid params"
        );
    }
    let result: Result<String, _> = client.request("mining_submitBlock", ((),)).await;
    assert!(result.is_err(), "Should have rejected empty parameters");
    Ok(())
}

async fn scenario_performance(client: &jsonrpsee::http_client::HttpClient) -> Result<()> {
    let start_time = std::time::Instant::now();
    let num_requests = 10;
    for _ in 0..num_requests {
        let work: MiningWork = client.request("mining_getWork", (json!({}),)).await?;
        assert!(!work.work_id.is_empty(), "Request should return valid work");
    }
    let total_time = start_time.elapsed();
    let avg_time = total_time / num_requests;
    assert!(
        avg_time < Duration::from_millis(100),
        "Average request time should be under 100ms"
    );
    Ok(())
}

// --- Orchestrator ---

#[tokio::test]
#[ignore] // Run with: cargo test mining_rpc_integration_suite -- --ignored
async fn mining_rpc_integration_suite() -> Result<()> {
    // Check internet connectivity before starting the test
    if !check_internet_connectivity() {
        eprintln!("No internet connectivity detected. Skipping mining RPC integration test.");
        eprintln!("This test requires internet access for libp2p networking.");
        eprintln!("Run with internet connection or set up a local network environment.");
        return Ok(());
    }

    // Clean up environment before starting
    cleanup_environment();
    // Ensure all blockchain-rs-node processes are killed after the test
    let _kill_guard = KillQtcNodeGuard;
    // Start node ONCE
    let node = start_node().await?;
    let client = get_client()?;
    let mut errors = vec![];

    // Run scenarios in sequence
    macro_rules! run_scenario {
        ($name:ident) => {
            if let Err(e) = $name(&client).await {
                errors.push(format!("{}: {}", stringify!($name), e));
            }
        };
    }
    run_scenario!(scenario_getwork_basic);
    // run_scenario!(scenario_getwork_long_polling);
    run_scenario!(scenario_getwork_staleness_detection);
    run_scenario!(scenario_submitblock_success);
    run_scenario!(scenario_submitblock_invalid);
    run_scenario!(scenario_submitblock_wrong_height);
    run_scenario!(scenario_getblocktemplate);
    run_scenario!(scenario_notification_broadcasting);
    run_scenario!(scenario_concurrent_requests);
    run_scenario!(scenario_error_handling);
    // run_scenario!(scenario_work_id_uniqueness);
    run_scenario!(scenario_performance);
    // run_scenario!(scenario_complete_mining_workflow);

    // Teardown
    kill_node(node);

    if !errors.is_empty() {
        panic!("Some scenarios failed:\n{}", errors.join("\n"));
    }
    Ok(())
}
