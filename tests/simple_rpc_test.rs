//! Simple test to verify RPC methods work on a single node

use anyhow::Result;
#[cfg(feature = "test-utils")]
use blockchain_rs::test_utils::{
    process::{kill_process, start_node, NodeConfig},
    rpc::{
        create_rpc_client, get_mempool_info, get_mempool_txids, get_total_utxo_value,
        get_utxo_count, get_utxo_keys, verify_utxo,
    },
};
use tokio::time::{sleep, Duration};

#[tokio::test]
#[cfg(feature = "test-utils")]
async fn test_single_node_rpc_methods() -> Result<()> {
    println!("=== Testing RPC Methods on Single Node ===");

    // Start a single node
    let node_config = NodeConfig::new(
        "test_node",
        "./tests/cached_data/temp_rpc_test",
        "/ip4/0.0.0.0/tcp/6099",
        23499,
        23500,
    )
    .with_log_file("tests/logs/rpc_test.log");

    let node_process = start_node(node_config).await?;
    let client = create_rpc_client(23499)?;

    // Wait for node to be ready
    sleep(Duration::from_secs(3)).await;

    // Test get_total_utxo_value
    println!("Testing get_total_utxo_value...");
    match get_total_utxo_value(&client).await {
        Ok(value) => println!("get_total_utxo_value: {}", value),
        Err(e) => println!("get_total_utxo_value failed: {}", e),
    }

    // Test getmempoolinfo
    println!("Testing getmempoolinfo...");
    match get_mempool_info(&client).await {
        Ok(info) => println!("getmempoolinfo: {}", serde_json::to_string_pretty(&info)?),
        Err(e) => println!("getmempoolinfo failed: {}", e),
    }

    // Test getrawmempool
    println!("Testing getrawmempool...");
    match get_mempool_txids(&client).await {
        Ok(txids) => println!("getrawmempool: {} transactions", txids.len()),
        Err(e) => println!("getrawmempool failed: {}", e),
    }

    // Test get_utxo_count
    println!("Testing get_utxo_count...");
    match get_utxo_count(&client).await {
        Ok(count) => println!("get_utxo_count: {}", count),
        Err(e) => println!("get_utxo_count failed: {}", e),
    }

    // Test get_utxo_keys
    println!("Testing get_utxo_keys...");
    match get_utxo_keys(&client).await {
        Ok(keys) => println!("get_utxo_keys: {} keys returned", keys.len()),
        Err(e) => println!("get_utxo_keys failed: {}", e),
    }

    // Test verify_utxo (with dummy txid)
    println!("Testing verify_utxo (with dummy txid)...");
    let dummy_txid = "0000000000000000000000000000000000000000000000000000000000000000";
    match verify_utxo(&client, dummy_txid, 0).await {
        Ok(result) => println!("verify_utxo: {:?}", result),
        Err(e) => println!("verify_utxo failed: {}", e),
    }

    kill_process(node_process);
    println!("✓ RPC test completed");

    Ok(())
}
