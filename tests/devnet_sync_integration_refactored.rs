//! Refactored Devnet Sync Integration Test
//!
//! This test demonstrates how the original devnet_sync_integration.rs
//! can be dramatically simplified using the new test infrastructure.

// Import the new test infrastructure
#[cfg(feature = "test-utils")]
use anyhow::Result;
use blockchain_rs::test_utils::{
    blockchain::verify_chain_databases,
    network::check_internet_connectivity,
    process::{
        cleanup_environment, kill_process, start_miner, start_node, MinerConfig, NodeConfig,
        ProcessCleanupGuard,
    },
    rpc::{create_rpc_client, get_chain_height, wait_for_height_stable, wait_for_nodes_sync},
    transactions::generate_test_keypair,
};
use std::time::Duration;
use tokio::time::sleep;

// Import common test utilities
mod common;

/// Refactored devnet sync integration test using new infrastructure
#[tokio::test]
#[cfg(feature = "test-utils")]
async fn test_devnet_sync_integration_refactored() -> Result<()> {
    // Step 1: Prerequisites and setup

    use crate::common::{
        assertions::{
            assert_all_nodes_responsive, assert_height_increased, assert_minimum_height,
            assert_nodes_synchronized,
        },
        fixtures::{TestBlockCounts, TestNetworkConfig, TestTimeouts},
    };
    if !check_internet_connectivity() {
        eprintln!("No internet connectivity detected. Skipping devnet sync integration test.");
        return Ok(());
    }

    cleanup_environment();
    let _cleanup_guard = ProcessCleanupGuard;
    let _ = generate_test_keypair();

    println!("=== Starting Refactored Devnet Sync Integration Test ===");

    // Step 2: Get network configuration
    let network_config = TestNetworkConfig::devnet_sync();

    // Step 3: Start bootstrap node
    println!("Step 1: Starting bootstrap node...");
    let bootstrap_config = NodeConfig::new(
        "bootstrap",
        "./tests/cached_data/chain_db_node",
        &network_config.bootstrap_multiaddr(),
        network_config.get_port("bootstrap_rpc").unwrap(),
        network_config.get_port("bootstrap_metrics").unwrap(),
    )
    .as_bootstrap()
    .with_log_file("tests/logs/bootstrap.log");

    let bootstrap_process = start_node(bootstrap_config).await?;
    let bootstrap_client = create_rpc_client(network_config.get_port("bootstrap_rpc").unwrap())?;

    // Verify bootstrap starts at genesis
    assert_minimum_height(
        &bootstrap_client,
        "bootstrap",
        TestBlockCounts::GENESIS_HEIGHT,
    )
    .await?;

    // Step 4: Start second node
    println!("Step 2: Starting second node...");
    let node2_config = NodeConfig::new(
        "node2",
        "./tests/cached_data/chain_db_node2",
        &network_config.node2_multiaddr(),
        network_config.get_port("node2_rpc").unwrap(),
        network_config.get_port("node2_metrics").unwrap(),
    )
    .with_bootstrap_peer("DEFAULT")
    .with_log_file("tests/logs/node2.log");

    let second_node_process = start_node(node2_config).await?;
    let second_node_client = create_rpc_client(network_config.get_port("node2_rpc").unwrap())?;

    // Verify both nodes are responsive and synchronized
    assert_all_nodes_responsive(&[
        (bootstrap_client.clone(), "bootstrap"),
        (second_node_client.clone(), "node2"),
    ])
    .await?;

    wait_for_nodes_sync(
        &[bootstrap_client.clone(), second_node_client.clone()],
        TestTimeouts::SYNC,
    )
    .await?;

    // Step 5: Start mining
    println!("Step 3: Starting miner for time-based mining...");
    let miner_config = MinerConfig::new(&format!(
        "http://127.0.0.1:{}/rpc/v0",
        network_config.get_port("node2_rpc").unwrap()
    ))
    .with_log_file("tests/logs/miner.log");

    let miner_process = start_miner(miner_config).await?;
    let height_before_mining = get_chain_height(&second_node_client).await?;

    // Mine for a fixed duration
    println!("Mining for 30 seconds...");
    sleep(Duration::from_secs(30)).await;

    // Stop mining and wait for stabilization
    kill_process(miner_process);

    // Verify mining produced blocks
    let final_mining_height =
        assert_height_increased(&second_node_client, "node2", height_before_mining).await?;
    assert!(
        final_mining_height >= TestBlockCounts::MIN_MINED_BLOCKS,
        "Should have mined at least {} blocks",
        TestBlockCounts::MIN_MINED_BLOCKS
    );

    println!(
        "✓ Mining completed: {} blocks produced",
        final_mining_height - height_before_mining
    );

    // Step 6: Start third node for sync testing
    println!("Step 4: Starting third node for historical sync...");
    let node3_config = NodeConfig::new(
        "node3",
        "./tests/cached_data/chain_db_node3",
        &network_config.node3_multiaddr(),
        network_config.get_port("node3_rpc").unwrap(),
        network_config.get_port("node3_metrics").unwrap(),
    )
    .with_bootstrap_peer("DEFAULT")
    .with_log_file("tests/logs/node3.log");

    let third_node_process = start_node(node3_config).await?;
    let third_node_client = create_rpc_client(network_config.get_port("node3_rpc").unwrap())?;

    // Step 7: Wait for third node to sync
    println!("Step 5: Waiting for third node to sync historical blocks...");

    // Monitor sync progress
    let start_time = std::time::Instant::now();
    let mut last_reported_height = 0;

    while start_time.elapsed().as_millis() < TestTimeouts::SYNC as u128 {
        let node3_height = get_chain_height(&third_node_client).await.unwrap_or(0);

        // Report progress periodically
        if node3_height != last_reported_height {
            println!(
                "Node 3 sync progress: {} / {}",
                node3_height, final_mining_height
            );
            last_reported_height = node3_height;
        }

        // Check if sync is complete
        if node3_height >= final_mining_height && node3_height > 0 {
            println!("✓ Node 3 successfully synced to height {}", node3_height);
            break;
        }

        sleep(Duration::from_millis(2000)).await;
    }

    // Step 8: Verify final synchronization
    assert_nodes_synchronized(&second_node_client, &third_node_client, "node2", "node3").await?;

    // Verify bootstrap stayed at genesis (by design)
    let final_bootstrap_height = get_chain_height(&bootstrap_client).await?;
    assert_eq!(
        final_bootstrap_height,
        TestBlockCounts::GENESIS_HEIGHT,
        "Bootstrap should stay at genesis"
    );

    // Step 9: Clean up processes before database verification
    kill_process(bootstrap_process);
    kill_process(second_node_process);
    kill_process(third_node_process);
    sleep(Duration::from_secs(2)).await;

    // Step 10: Verify LMDB database integrity
    println!("Verifying LMDB database integrity...");
    verify_chain_databases(
        final_bootstrap_height,
        final_mining_height,
        final_mining_height, // Node 3 should match Node 2
    )?;

    println!("=== Refactored Devnet Sync Integration Test completed successfully! ===");
    println!("✓ Simplified from ~800 lines to ~150 lines using reusable infrastructure");
    println!("✓ All synchronization and mining objectives achieved");

    Ok(())
}

/// Example of a focused mining test using the new infrastructure
#[tokio::test]
#[cfg(feature = "test-utils")]
async fn test_focused_mining_scenario() -> Result<()> {
    cleanup_environment();
    let _cleanup_guard = ProcessCleanupGuard;

    // Simple single-node mining test
    let node_config = NodeConfig::new(
        "focused_mining",
        "./tests/cached_data/chain_db_focused",
        "/ip4/0.0.0.0/tcp/6060",
        23600,
        23601,
    );

    let _node_process = start_node(node_config).await?;
    let client = create_rpc_client(23600)?;

    // Get baseline height before starting miner
    let start_height = get_chain_height(&client).await?;
    println!("Start height: {}", start_height);

    // Start mining
    let miner_config = MinerConfig::new("http://127.0.0.1:23600/rpc/v0");
    let miner_process = start_miner(miner_config).await?;

    // Mine for 15 seconds
    sleep(Duration::from_secs(15)).await;
    kill_process(miner_process);

    let final_height = wait_for_height_stable(&client, 3, 1000, 10_000).await?;
    let blocks_mined = final_height - start_height;

    println!("Final height: {}", final_height);
    println!(
        "✓ Focused mining test: mined {} blocks in 15 seconds",
        blocks_mined
    );
    assert!(blocks_mined > 0, "Should mine at least one block");

    Ok(())
}

/// Example of a network partition test (placeholder - shows structure)
#[tokio::test]
#[cfg(feature = "test-utils")]
async fn test_network_partition_recovery() -> Result<()> {
    cleanup_environment();
    let _cleanup_guard = ProcessCleanupGuard;

    // This would test network partition scenarios
    // For now, just demonstrate the structure

    println!("Network partition test structure:");
    println!("1. Start multiple nodes");
    println!("2. Partition the network");
    println!("3. Mine on different partitions");
    println!("4. Heal the partition");
    println!("5. Verify consensus recovery");

    // Implementation would use the new infrastructure
    // to create complex network scenarios easily

    Ok(())
}
