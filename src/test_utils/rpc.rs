//! RPC client utilities for integration tests
//!
//! This module provides utilities for creating RPC clients and common
//! RPC operations used in integration tests.

use anyhow::Result;
use jsonrpsee::core::client::ClientT;
use jsonrpsee::http_client::{HttpClient, HttpClientBuilder};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::sleep;

/// Create an RPC client for the given port
pub fn create_rpc_client(rpc_port: u16) -> Result<HttpClient> {
    Ok(HttpClientBuilder::default()
        .request_timeout(Duration::from_secs(30))
        .build(format!("http://127.0.0.1:{}/rpc/v0", rpc_port))?)
}

/// Get the current chain height from a node
pub async fn get_chain_height(client: &HttpClient) -> Result<u64> {
    let tip: Value = client.request("chain_get_tip", (json!({}),)).await?;
    Ok(tip["height"].as_u64().unwrap_or(0))
}

/// Get the current mempool size from a node
pub async fn get_mempool_size(client: &HttpClient) -> Result<u64> {
    let mempool: Value = client.request("mempool_get_stats", (json!({}),)).await?;
    Ok(mempool["transaction_count"].as_u64().unwrap_or(0))
}

/// Get the chain tip information from a node
pub async fn get_chain_tip(client: &HttpClient) -> Result<Value> {
    let tip: Value = client.request("chain_get_tip", (json!({}),)).await?;
    Ok(tip)
}

/// Get a block by height from a node
pub async fn get_block_by_height(client: &HttpClient, height: u64) -> Result<Value> {
    let block: Value = client
        .request("chain_get_block_by_height", (height,))
        .await?;
    Ok(block)
}

/// Get a transaction by hash from a node
pub async fn get_transaction(client: &HttpClient, tx_hash: &str) -> Result<Value> {
    let tx: Value = client.request("chain_get_transaction", (tx_hash,)).await?;
    Ok(tx)
}

/// Submit a transaction to the mempool
pub async fn submit_transaction(client: &HttpClient, tx_json: Value) -> Result<String> {
    let result: Value = client
        .request("mempool_submit_transaction", (tx_json,))
        .await?;

    Ok(result["tx_hash"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("No tx_hash in response"))?
        .to_string())
}

/// Get mempool transaction IDs from a node
pub async fn get_mempool_txids(client: &HttpClient) -> Result<Vec<String>> {
    let result: Value = client
        .request("getrawmempool", (false,)) // verbose = false, just return txids
        .await?;

    let txids: Vec<String> = serde_json::from_value(result)?;
    Ok(txids)
}

/// Get mempool information from a node  
pub async fn get_mempool_info(client: &HttpClient) -> Result<Value> {
    let result: Value = client.request("getmempoolinfo", (json!({}),)).await?;

    Ok(result)
}

/// Get total UTXO value from a node
pub async fn get_total_utxo_value(client: &HttpClient) -> Result<u64> {
    let result: u64 = client.request("get_total_utxo_value", (json!({}),)).await?;

    Ok(result)
}

/// Get mining work from a node
pub async fn get_mining_work(client: &HttpClient) -> Result<Value> {
    let work: Value = client.request("mining_getWork", (json!({}),)).await?;
    Ok(work)
}

/// Submit mining work to a node
pub async fn submit_mining_work(client: &HttpClient, work: Value) -> Result<Value> {
    let result: Value = client.request("mining_submitWork", (work,)).await?;
    Ok(result)
}

/// Wait until the chain height stops increasing for a specified number of consecutive checks
pub async fn wait_for_height_stable(
    client: &HttpClient,
    checks: u32,
    interval_ms: u64,
    timeout_ms: u64,
) -> Result<u64> {
    let start = std::time::Instant::now();
    let mut last_height = get_chain_height(client).await.unwrap_or(0);
    let mut stable_count: u32 = 0;

    loop {
        if start.elapsed().as_millis() as u64 >= timeout_ms {
            return Ok(last_height);
        }

        sleep(Duration::from_millis(interval_ms)).await;
        let height = get_chain_height(client).await.unwrap_or(last_height);
        if height == last_height {
            stable_count += 1;
            if stable_count >= checks {
                return Ok(height);
            }
        } else {
            stable_count = 0;
            last_height = height;
        }
    }
}

/// Wait for nodes to have synchronized heights
pub async fn wait_for_nodes_sync(clients: &[HttpClient], timeout_ms: u64) -> Result<()> {
    let start = std::time::Instant::now();
    let poll_interval = 500; // ms

    while start.elapsed().as_millis() < timeout_ms as u128 {
        let mut heights = Vec::new();

        for (i, client) in clients.iter().enumerate() {
            match get_chain_height(client).await {
                Ok(height) => heights.push((i, height)),
                Err(e) => {
                    println!("Failed to get height for node {}: {}", i, e);
                    continue;
                }
            }
        }

        if heights.len() == clients.len() {
            let first_height = heights[0].1;
            let all_same = heights.iter().all(|(_, height)| *height == first_height);

            if all_same {
                println!("All nodes synchronized at height {}", first_height);
                return Ok(());
            }
        }

        sleep(Duration::from_millis(poll_interval)).await;
    }

    Err(anyhow::anyhow!(
        "Timed out waiting for nodes to synchronize (waited {}ms)",
        timeout_ms
    ))
}

/// Wait for a specific height to be reached on a node
pub async fn wait_for_height(
    client: &HttpClient,
    target_height: u64,
    timeout_ms: u64,
) -> Result<u64> {
    let start = std::time::Instant::now();
    let poll_interval = 500; // ms

    while start.elapsed().as_millis() < timeout_ms as u128 {
        let current_height = get_chain_height(client).await.unwrap_or(0);

        if current_height >= target_height {
            return Ok(current_height);
        }

        sleep(Duration::from_millis(poll_interval)).await;
    }

    Err(anyhow::anyhow!(
        "Timed out waiting for height {} (waited {}ms)",
        target_height,
        timeout_ms
    ))
}

/// Wait for a transaction to be included in a block
pub async fn wait_for_transaction_confirmation(
    client: &HttpClient,
    tx_hash: &str,
    timeout_ms: u64,
) -> Result<Value> {
    let start = std::time::Instant::now();
    let poll_interval = 1000; // ms

    while start.elapsed().as_millis() < timeout_ms as u128 {
        match get_transaction(client, tx_hash).await {
            Ok(tx_info) => {
                if tx_info["block_height"].is_number() {
                    return Ok(tx_info);
                }
            }
            Err(_) => {
                // Transaction not found yet, continue polling
            }
        }

        sleep(Duration::from_millis(poll_interval)).await;
    }

    Err(anyhow::anyhow!(
        "Timed out waiting for transaction {} confirmation (waited {}ms)",
        tx_hash,
        timeout_ms
    ))
}

pub async fn get_utxo_count(client: &HttpClient) -> Result<usize> {
    let result: usize = client.request("get_utxo_count", (json!({}),)).await?;
    Ok(result)
}

pub async fn get_utxo_keys(client: &HttpClient) -> Result<Vec<serde_json::Value>> {
    let result: Vec<serde_json::Value> = client.request("get_utxo_keys", (json!({}),)).await?;
    Ok(result)
}

pub async fn verify_utxo(client: &HttpClient, txid: &str, index: u32) -> Result<serde_json::Value> {
    let result: serde_json::Value = client.request("verify_utxo", (txid, index)).await?;
    Ok(result)
}
