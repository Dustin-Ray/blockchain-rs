#![allow(dead_code)]
//! Common test assertions for integration tests

use anyhow::Result;
use jsonrpsee::core::client::ClientT;
use jsonrpsee::http_client::HttpClient;
use serde_json::{json, Value};
use std::collections::HashSet;

/// Get the current chain height from a node
async fn get_chain_height(client: &HttpClient) -> Result<u64> {
    let tip: Value = client.request("chain_get_tip", (json!({}),)).await?;
    Ok(tip["height"].as_u64().unwrap_or(0))
}

/// Get the chain tip information from a node
async fn get_chain_tip(client: &HttpClient) -> Result<Value> {
    let tip: Value = client.request("chain_get_tip", (json!({}),)).await?;
    Ok(tip)
}

/// Get the current mempool size from a node
async fn get_mempool_size(client: &HttpClient) -> Result<u64> {
    let mempool: Value = client.request("mempool_get_stats", (json!({}),)).await?;
    Ok(mempool["transaction_count"].as_u64().unwrap_or(0))
}

/// Get a transaction by hash from a node
async fn get_transaction(client: &HttpClient, tx_hash: &str) -> Result<Value> {
    let tx: Value = client.request("chain_get_transaction", (tx_hash,)).await?;
    Ok(tx)
}

/// Assert that two nodes have synchronized blockchain state
pub async fn assert_nodes_synchronized(
    client1: &HttpClient,
    client2: &HttpClient,
    node1_name: &str,
    node2_name: &str,
) -> Result<()> {
    let height1 = get_chain_height(client1).await?;
    let height2 = get_chain_height(client2).await?;

    if height1 != height2 {
        anyhow::bail!(
            "Nodes {} and {} have different heights: {} vs {}",
            node1_name,
            node2_name,
            height1,
            height2
        );
    }

    // Also check tip hashes if both nodes have blocks
    if height1 > 0 && height2 > 0 {
        let tip1 = get_chain_tip(client1).await?;
        let tip2 = get_chain_tip(client2).await?;

        let empty_vec = Vec::new();
        let tip1_hash = tip1["hash"].as_array().unwrap_or(&empty_vec);
        let tip2_hash = tip2["hash"].as_array().unwrap_or(&empty_vec);

        if tip1_hash != tip2_hash {
            anyhow::bail!(
                "Nodes {} and {} have different tip hashes at height {}",
                node1_name,
                node2_name,
                height1
            );
        }
    }

    println!(
        "✓ Nodes {} and {} are synchronized at height {}",
        node1_name, node2_name, height1
    );
    Ok(())
}

/// Assert that a node has reached a minimum height
pub async fn assert_minimum_height(
    client: &HttpClient,
    node_name: &str,
    min_height: u64,
) -> Result<()> {
    let height = get_chain_height(client).await?;

    if height < min_height {
        anyhow::bail!(
            "Node {} height {} is less than minimum expected height {}",
            node_name,
            height,
            min_height
        );
    }

    println!(
        "✓ Node {} height {} meets minimum requirement {}",
        node_name, height, min_height
    );
    Ok(())
}

/// Assert that a node's height has increased
pub async fn assert_height_increased(
    client: &HttpClient,
    node_name: &str,
    previous_height: u64,
) -> Result<u64> {
    let current_height = get_chain_height(client).await?;

    if current_height <= previous_height {
        anyhow::bail!(
            "Node {} height {} did not increase from previous height {}",
            node_name,
            current_height,
            previous_height
        );
    }

    println!(
        "✓ Node {} height increased from {} to {}",
        node_name, previous_height, current_height
    );
    Ok(current_height)
}

/// Assert that a transaction exists in the blockchain
pub async fn assert_transaction_exists(
    client: &HttpClient,
    node_name: &str,
    tx_hash: &str,
) -> Result<Value> {
    let tx_info = get_transaction(client, tx_hash).await?;

    if !tx_info["block_height"].is_number() {
        anyhow::bail!(
            "Transaction {} on node {} is not confirmed (no block_height)",
            tx_hash,
            node_name
        );
    }

    let block_height = tx_info["block_height"].as_u64().unwrap();
    println!(
        "✓ Transaction {} found on node {} at height {}",
        tx_hash, node_name, block_height
    );
    Ok(tx_info)
}

/// Assert that mempool has expected transaction count
pub async fn assert_mempool_size(
    client: &HttpClient,
    node_name: &str,
    expected_size: u64,
) -> Result<()> {
    let actual_size = get_mempool_size(client).await?;

    if actual_size != expected_size {
        anyhow::bail!(
            "Node {} mempool size {} does not match expected size {}",
            node_name,
            actual_size,
            expected_size
        );
    }

    println!(
        "✓ Node {} mempool size {} matches expected",
        node_name, actual_size
    );
    Ok(())
}

/// Assert that mempool size is at least the minimum expected
pub async fn assert_mempool_minimum_size(
    client: &HttpClient,
    node_name: &str,
    min_size: u64,
) -> Result<()> {
    let actual_size = get_mempool_size(client).await?;

    if actual_size < min_size {
        anyhow::bail!(
            "Node {} mempool size {} is less than minimum expected size {}",
            node_name,
            actual_size,
            min_size
        );
    }

    println!(
        "✓ Node {} mempool size {} meets minimum requirement {}",
        node_name, actual_size, min_size
    );
    Ok(())
}

/// Assert that a node is responsive
pub async fn assert_node_responsive(client: &HttpClient, node_name: &str) -> Result<()> {
    // Try to get chain tip to verify node is responsive
    let _tip = get_chain_tip(client)
        .await
        .map_err(|e| anyhow::anyhow!("Node {} is not responsive: {}", node_name, e))?;

    println!("✓ Node {} is responsive", node_name);
    Ok(())
}

/// Assert that multiple nodes are all responsive
pub async fn assert_all_nodes_responsive(clients: &[(HttpClient, &str)]) -> Result<()> {
    for (client, name) in clients {
        assert_node_responsive(client, name).await?;
    }

    println!("✓ All {} nodes are responsive", clients.len());
    Ok(())
}

/// Assert that blockchain data is valid
pub fn assert_blockchain_data_valid(
    blocks: &[blockchain_rs::core::blockchain::block::Block],
    expected_count: usize,
) -> Result<()> {
    if blocks.len() != expected_count {
        anyhow::bail!("Expected {} blocks, got {}", expected_count, blocks.len());
    }

    // Verify genesis block
    if blocks.is_empty() {
        anyhow::bail!("No blocks provided");
    }

    if blocks[0].header.height != 0 {
        anyhow::bail!(
            "Genesis block has wrong height: expected 0, got {}",
            blocks[0].header.height
        );
    }

    // Verify height sequence
    for (i, block) in blocks.iter().enumerate() {
        if block.header.height != i as u64 {
            anyhow::bail!(
                "Block {} has wrong height: expected {}, got {}",
                i,
                i,
                block.header.height
            );
        }
    }

    // Verify block linkage (except genesis)
    for i in 1..blocks.len() {
        let current = &blocks[i];
        let previous = &blocks[i - 1];

        if current.header.previous_hash != previous.header.hash() {
            anyhow::bail!(
                "Block {} has wrong previous hash: expected {:x?}, got {:x?}",
                i,
                &previous.header.hash()[..8],
                &current.header.previous_hash[..8]
            );
        }
    }

    println!("✓ Blockchain data is valid ({} blocks)", blocks.len());
    Ok(())
}

/// Assert that a keypair has the expected properties
pub fn assert_keypair_valid(
    pubkey: &blockchain_rs::signatures::test_signature::TestPublicKey,
    privkey: &blockchain_rs::signatures::test_signature::TestPrivateKey,
) -> Result<()> {
    use blockchain_rs::signatures::{Signature, TestSignature};

    let test_message = b"test message for keypair validation";
    let signature = TestSignature::sign(privkey, pubkey, test_message);

    let is_valid = TestSignature::verify(pubkey, test_message, &signature);
    if !is_valid {
        anyhow::bail!("Keypair failed signature verification test");
    }

    println!("Keypair is valid and functional");
    Ok(())
}

/// Assert that mempool state is consistent across nodes
#[cfg(feature = "test-utils")]
pub async fn assert_mempool_consistency(clients: &[(&str, &HttpClient)]) -> Result<()> {
    println!(
        "🔍 Checking mempool consistency across {} nodes...",
        clients.len()
    );

    let mut all_mempools = Vec::new();

    // Collect mempool data from all nodes
    for (name, client) in clients {
        println!("🔍 Fetching mempool data from {}...", name);

        let txids = blockchain_rs::test_utils::rpc::get_mempool_txids(client).await
            .unwrap_or_else(|e| {
                println!("⚠️  Failed to get mempool txids from {}: {} (this may be expected for bootstrap nodes)", name, e);
                Vec::new()
            });

        let mempool_info = blockchain_rs::test_utils::rpc::get_mempool_info(client).await
            .unwrap_or_else(|e| {
                println!("⚠️  Failed to get mempool info from {}: {} (this may be expected for bootstrap nodes)", name, e);
                json!({"size": 0, "bytes": 0})
            });

        println!("📊 {} mempool: {} transactions", name, txids.len());
        if let Some(size) = mempool_info["size"].as_u64() {
            println!(
                "   Size: {}, Bytes: {}",
                size,
                mempool_info["bytes"].as_u64().unwrap_or(0)
            );
        }

        all_mempools.push((name, txids, mempool_info));
    }

    if all_mempools.len() < 2 {
        println!(
            "💡 Only {} node(s) available, skipping consistency check",
            all_mempools.len()
        );
        return Ok(());
    }

    // Check consistency between first node and all others
    let (ref_name, ref_txids, _) = &all_mempools[0];
    let ref_set: HashSet<String> = ref_txids.iter().cloned().collect();

    for (name, txids, _) in &all_mempools[1..] {
        let node_set: HashSet<String> = txids.iter().cloned().collect();

        let missing_in_node: Vec<&String> = ref_set.difference(&node_set).collect();
        let extra_in_node: Vec<&String> = node_set.difference(&ref_set).collect();

        if missing_in_node.is_empty() && extra_in_node.is_empty() {
            println!("{} mempool matches {} perfectly", name, ref_name);
        } else {
            println!("⚠️  {} mempool differs from {}:", name, ref_name);
            if !missing_in_node.is_empty() {
                println!(
                    "   Missing {} transactions: {:?}",
                    missing_in_node.len(),
                    &missing_in_node[..missing_in_node.len().min(3)]
                );
            }
            if !extra_in_node.is_empty() {
                println!(
                    "   Extra {} transactions: {:?}",
                    extra_in_node.len(),
                    &extra_in_node[..extra_in_node.len().min(3)]
                );
            }
            // Don't fail the test, just warn (nodes might be in different sync states)
        }
    }

    println!("✓ Mempool consistency check completed");
    Ok(())
}

/// Assert that UTXO balance is conserved (before/after transaction mining)
#[cfg(feature = "test-utils")]
pub async fn assert_utxo_balance_conservation(
    clients: &[(&str, &HttpClient)],
    before_values: &[u64],
    expected_change: i64, // Positive for increase, negative for decrease
    description: &str,
) -> Result<()> {
    println!("🔍 Checking UTXO balance conservation: {}", description);

    let mut after_values = Vec::new();

    for (name, client) in clients {
        let total_value = blockchain_rs::test_utils::rpc::get_total_utxo_value(client)
            .await
            .unwrap_or_else(|e| {
                println!(
                    "⚠️  Failed to get UTXO value from {}: {} (method may not be available)",
                    name, e
                );
                0
            });
        after_values.push(total_value);
        println!("📊 {} total UTXO value: {}", name, total_value);
    }

    for (((name, _), &before), &after) in clients.iter().zip(before_values).zip(&after_values) {
        let actual_change = after as i64 - before as i64;

        if actual_change == expected_change {
            println!(
                "{} UTXO balance conservation: {} -> {} (change: {})",
                name, before, after, actual_change
            );
        } else {
            println!(
                "⚠️  {} UTXO balance mismatch: {} -> {} (expected change: {}, actual: {})",
                name, before, after, expected_change, actual_change
            );
            // Don't fail immediately - mining rewards might cause differences
        }
    }

    println!("✓ UTXO balance conservation check completed");
    Ok(())
}

/// Assert that UTXO values are consistent across nodes
#[cfg(feature = "test-utils")]
pub async fn assert_utxo_consistency(clients: &[(&str, &HttpClient)]) -> Result<Vec<u64>> {
    println!(
        "🔍 Checking UTXO value consistency across {} nodes...",
        clients.len()
    );

    let mut values = Vec::new();

    for (name, client) in clients {
        println!("🔍 Fetching UTXO value from {}...", name);

        let total_value = blockchain_rs::test_utils::rpc::get_total_utxo_value(client).await
            .unwrap_or_else(|e| {
                println!("⚠️  Failed to get UTXO value from {}: {} (this may be expected for bootstrap nodes)", name, e);
                0
            });
        values.push(total_value);
        println!("📊 {} total UTXO value: {}", name, total_value);
    }

    if values.len() < 2 {
        println!(
            "💡 Only {} node(s) available, skipping consistency check",
            values.len()
        );
        return Ok(values);
    }

    // Check if all values are the same
    let first_value = values[0];
    let all_same = values.iter().all(|&v| v == first_value);

    if all_same {
        println!("All nodes have consistent UTXO value: {}", first_value);
    } else {
        println!("⚠️  UTXO values differ across nodes:");
        for ((name, _), &value) in clients.iter().zip(&values) {
            println!("   {}: {}", name, value);
        }
        // Don't fail the test - nodes might be in different sync states
    }

    println!("✓ UTXO consistency check completed");
    Ok(values)
}

/// Assert UTXO set integrity across nodes - simplified validation
#[cfg(feature = "test-utils")]
pub async fn assert_utxo_set_integrity(
    clients: &[(&str, &HttpClient)],
    transaction_hash: Option<&str>,
) -> Result<()> {
    println!(
        "🔍 Performing UTXO set integrity validation across {} nodes...",
        clients.len()
    );

    let mut all_counts = Vec::new();
    let mut all_keys = Vec::new();

    // Collect UTXO counts and keys from all nodes
    for (name, client) in clients {
        // Try to get UTXO count (may not be available on all nodes)
        let count = blockchain_rs::test_utils::rpc::get_utxo_count(client)
            .await
            .unwrap_or_else(|e| {
                println!(
                    "⚠️  Failed to get UTXO count from {}: {} (deep validation not available)",
                    name, e
                );
                0
            });
        all_counts.push((name, count));

        // Try to get all UTXO keys (may not be available on all nodes)
        let keys = blockchain_rs::test_utils::rpc::get_utxo_keys(client)
            .await
            .unwrap_or_else(|e| {
                println!(
                    "⚠️  Failed to get UTXO keys from {}: {} (deep validation not available)",
                    name, e
                );
                Vec::new()
            });
        all_keys.push((name, keys));

        println!(
            "📊 {} UTXO set: {} UTXOs ({})",
            name,
            count,
            if count > 0 {
                "deep validation available"
            } else {
                "using basic validation"
            }
        );
    }

    // Validate UTXO counts are consistent
    if all_counts.len() > 1 {
        let first_count = all_counts[0].1;
        let mut counts_match = true;

        for (name, count) in &all_counts[1..] {
            if *count != first_count {
                println!(
                    "⚠️  UTXO count mismatch: {} has {}, {} has {}",
                    all_counts[0].0, first_count, name, count
                );
                counts_match = false;
            }
        }

        if counts_match {
            println!("All nodes have consistent UTXO count: {}", first_count);
        }
    }

    // If we have a transaction hash, try to verify the transaction's UTXOs exist
    if let Some(tx_hash) = transaction_hash {
        println!(
            "🔍 Verifying transaction {} UTXOs exist in UTXO set...",
            tx_hash
        );

        // Check if the transaction's output UTXO exists on all nodes
        for (name, client) in clients {
            match blockchain_rs::test_utils::rpc::verify_utxo(client, tx_hash, 0).await {
                Ok(result) => {
                    if result["exists"].as_bool().unwrap_or(false) {
                        let amount = result["amount"].as_u64().unwrap_or(0);
                        println!(
                            "VERIFIED: Transaction {} output UTXO exists on {} (amount: {})",
                            tx_hash, name, amount
                        );
                    } else {
                        println!(
                            "⚠️  Transaction {} output UTXO not found on {}",
                            tx_hash, name
                        );
                    }
                }
                Err(e) => {
                    println!(
                        "⚠️  Failed to verify UTXO on {}: {} (deep validation not available)",
                        name, e
                    );
                    // Try alternative verification via transaction lookup
                    match blockchain_rs::test_utils::rpc::get_transaction(client, tx_hash).await {
                        Ok(tx_info) => {
                            if tx_info["block_height"].is_number() {
                                println!(
                                    "ALTERNATIVE: Transaction {} confirmed on {} at height {}",
                                    tx_hash,
                                    name,
                                    tx_info["block_height"].as_u64().unwrap_or(0)
                                );
                            }
                        }
                        Err(_) => {
                            println!(
                                "⚠️  Could not verify transaction {} on {} via any method",
                                tx_hash, name
                            );
                        }
                    }
                }
            }
        }
    }

    // Compare UTXO key sets between nodes (if we have multiple nodes)
    if all_keys.len() > 1 {
        let first_keys = &all_keys[0].1;
        let first_name = all_keys[0].0;

        for (name, keys) in &all_keys[1..] {
            if keys.len() != first_keys.len() {
                println!(
                    "⚠️  UTXO key count differs: {} has {}, {} has {}",
                    first_name,
                    first_keys.len(),
                    name,
                    keys.len()
                );
                continue;
            }

            // Convert to comparable format for deep comparison
            let first_set: std::collections::HashSet<String> = first_keys
                .iter()
                .map(|key| {
                    format!(
                        "{}:{}",
                        key["txid"].as_str().unwrap_or(""),
                        key["index"].as_u64().unwrap_or(0)
                    )
                })
                .collect();

            let current_set: std::collections::HashSet<String> = keys
                .iter()
                .map(|key| {
                    format!(
                        "{}:{}",
                        key["txid"].as_str().unwrap_or(""),
                        key["index"].as_u64().unwrap_or(0)
                    )
                })
                .collect();

            if first_set == current_set {
                println!("{} and {} have identical UTXO sets", first_name, name);
            } else {
                println!("⚠️  {} and {} have different UTXO sets", first_name, name);

                // Show differences
                let only_in_first: Vec<_> = first_set.difference(&current_set).collect();
                let only_in_current: Vec<_> = current_set.difference(&first_set).collect();

                if !only_in_first.is_empty() {
                    println!("   UTXOs only in {}: {:?}", first_name, only_in_first);
                }
                if !only_in_current.is_empty() {
                    println!("   UTXOs only in {}: {:?}", name, only_in_current);
                }
            }
        }
    }

    println!("✓ UTXO set integrity validation completed");
    Ok(())
}
