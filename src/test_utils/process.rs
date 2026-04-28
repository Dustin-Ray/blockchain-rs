//! Process management utilities for integration tests
//!
//! This module provides utilities for starting, managing, and cleaning up
//! blockchain node and miner processes during integration tests.

use anyhow::Result;
use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tokio::time::sleep;

/// Configuration for starting a blockchain node
#[derive(Debug, Clone)]
pub struct NodeConfig {
    pub name: String,
    pub chain_db_path: String,
    pub listen_multiaddr: String,
    pub rpc_port: u16,
    pub metrics_port: u16,
    pub bootstrap_peer: Option<String>,
    pub log_file: String,
    pub is_bootstrap: bool,
}

impl NodeConfig {
    /// Create a new node configuration
    pub fn new(
        name: &str,
        chain_db_path: &str,
        listen_multiaddr: &str,
        rpc_port: u16,
        metrics_port: u16,
    ) -> Self {
        Self {
            name: name.to_string(),
            chain_db_path: chain_db_path.to_string(),
            listen_multiaddr: listen_multiaddr.to_string(),
            rpc_port,
            metrics_port,
            bootstrap_peer: None,
            log_file: format!("tests/logs/{}.log", name),
            is_bootstrap: false,
        }
    }

    /// Set bootstrap peer
    pub fn with_bootstrap_peer(mut self, peer: &str) -> Self {
        self.bootstrap_peer = Some(peer.to_string());
        self
    }

    /// Mark as bootstrap node
    pub fn as_bootstrap(mut self) -> Self {
        self.is_bootstrap = true;
        self.bootstrap_peer = None;
        self
    }

    /// Set custom log file
    pub fn with_log_file(mut self, log_file: &str) -> Self {
        self.log_file = log_file.to_string();
        self
    }
}

/// Configuration for starting a miner
#[derive(Debug, Clone)]
pub struct MinerConfig {
    pub rpc_endpoint: String,
    pub log_file: String,
    pub miner_address: Option<String>,
}

impl MinerConfig {
    /// Create a new miner configuration
    pub fn new(rpc_endpoint: &str) -> Self {
        Self {
            rpc_endpoint: rpc_endpoint.to_string(),
            log_file: "tests/logs/miner.log".to_string(),
            miner_address: None,
        }
    }

    /// Set custom log file
    pub fn with_log_file(mut self, log_file: &str) -> Self {
        self.log_file = log_file.to_string();
        self
    }

    /// Set miner address
    pub fn with_miner_address(mut self, address: &str) -> Self {
        self.miner_address = Some(address.to_string());
        self
    }
}

/// Guard that automatically kills blockchain node and miner processes on drop
pub struct ProcessCleanupGuard;

impl Drop for ProcessCleanupGuard {
    fn drop(&mut self) {
        let _ = Command::new("pkill")
            .arg("-9")
            .arg("blockchain-rs-node")
            .status();
        let _ = Command::new("pkill")
            .arg("-f")
            .arg("blockchain-rs-node")
            .status();
        let _ = Command::new("pkill")
            .arg("-9")
            .arg("blockchain-rs-miner")
            .status();
        let _ = Command::new("pkill")
            .arg("-f")
            .arg("blockchain-rs-miner")
            .status();
    }
}

/// Start a blockchain node with the given configuration
pub async fn start_node(config: NodeConfig) -> Result<Child> {
    // Try release binary first, then debug binary
    let binary_paths = [
        "./target/release/blockchain-rs-node",
        "./target/debug/blockchain-rs-node",
    ];
    let mut child = None;

    for path in &binary_paths {
        if Path::new(path).exists() {
            println!("Starting {} from: {}", config.name, path);

            let mut args = vec![
                "--chain-db".to_string(),
                config.chain_db_path.clone(),
                "--listen-multiaddr".to_string(),
                config.listen_multiaddr.clone(),
                "--rpc-port".to_string(),
                config.rpc_port.to_string(),
                "--metrics-port".to_string(),
                config.metrics_port.to_string(),
                "--log-file".to_string(),
                config.log_file.clone(),
            ];

            // Add bootstrap peer if specified
            if let Some(peer) = &config.bootstrap_peer {
                args.extend_from_slice(&["--bootstrap-peer".to_string(), peer.clone()]);
            }

            // Add bootstrap flag if this is the bootstrap node
            if config.is_bootstrap {
                args.push("--is-bootstrap".to_string());
            }

            child = Some(
                Command::new(path)
                    .args(args)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?,
            );
            break;
        }
    }

    let child = child.ok_or_else(|| anyhow::anyhow!("No blockchain-rs-node binary found"))?;

    // Wait for node to be ready
    wait_for_node_ready(&config).await?;

    Ok(child)
}

/// Start a miner with the given configuration
pub async fn start_miner(config: MinerConfig) -> Result<Child> {
    // Try release binary first, then debug binary
    let binary_paths = [
        "./target/release/blockchain-rs-miner",
        "./target/debug/blockchain-rs-miner",
    ];
    let mut child = None;

    for path in &binary_paths {
        if Path::new(path).exists() {
            println!("Starting miner from: {}", path);

            // Miner address is required - use a default if not provided
            let miner_addr = config.miner_address.clone().unwrap_or_else(|| {
                println!("No miner address provided, using default test address");
                "qVzqzW3N9x5pQPGvH8r2TjK4L9m6YnXfRpSt".to_string()
            });

            let args = vec![
                "--rpc-endpoint".to_string(),
                config.rpc_endpoint.clone(),
                "--miner-address".to_string(),
                miner_addr.clone(),
            ];

            println!("Using miner address: {}", miner_addr);

            child = Some(
                Command::new(path)
                    .args(args)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?,
            );
            break;
        }
    }

    let child = child.ok_or_else(|| anyhow::anyhow!("No blockchain-rs-miner binary found"))?;

    // Wait a bit for miner to initialize
    sleep(Duration::from_millis(2000)).await;
    println!("Miner started successfully");

    Ok(child)
}

/// Wait for a node to be ready by checking RPC connectivity
async fn wait_for_node_ready(config: &NodeConfig) -> Result<()> {
    use crate::test_utils::rpc::create_rpc_client;
    use jsonrpsee::core::client::ClientT;
    use serde_json::json;

    let timeout = Duration::from_secs(60);
    let start = std::time::Instant::now();
    let mut attempts = 0;

    // Give the node a bit of time to start up before we start checking
    sleep(Duration::from_millis(2000)).await;

    while start.elapsed() < timeout {
        attempts += 1;
        println!(
            "Attempt {}: Checking if {} is ready on port {}...",
            attempts, config.name, config.rpc_port
        );

        // First check if TCP port is open
        if std::net::TcpStream::connect(format!("127.0.0.1:{}", config.rpc_port)).is_ok() {
            // Wait a bit more for RPC server to be fully initialized
            sleep(Duration::from_millis(2000)).await;

            // Try to create RPC client and make a test call
            match create_rpc_client(config.rpc_port) {
                Ok(client) => {
                    // Try a basic RPC method to verify server is ready
                    let result: Result<serde_json::Value, _> =
                        client.request("getmempoolinfo", (json!({}),)).await;
                    if result.is_ok() {
                        println!(
                            "{} is ready after {} attempts ({})",
                            config.name,
                            attempts,
                            if config.is_bootstrap {
                                "bootstrap node"
                            } else {
                                "regular node"
                            }
                        );
                        return Ok(());
                    } else {
                        println!("RPC call failed for {}, will retry...", config.name);
                    }
                }
                Err(e) => {
                    // RPC client creation failed, continue trying
                    println!(
                        "Failed to create RPC client for {}: {}, will retry...",
                        config.name, e
                    );
                }
            }
        }

        // Use exponential backoff with cap at 2 seconds
        let backoff = std::cmp::min(500 * (1 + attempts / 10), 2000);
        sleep(Duration::from_millis(backoff as u64)).await;
    }

    Err(anyhow::anyhow!(
        "{} failed to start within {} seconds",
        config.name,
        timeout.as_secs()
    ))
}

/// Clean up the test environment
pub fn cleanup_environment() {
    // Kill all blockchain-rs-node and blockchain-rs-miner processes
    let _ = Command::new("pkill")
        .arg("-9")
        .arg("blockchain-rs-node")
        .status();
    let _ = Command::new("pkill")
        .arg("-f")
        .arg("blockchain-rs-node")
        .status();
    let _ = Command::new("pkill")
        .arg("-9")
        .arg("blockchain-rs-miner")
        .status();
    let _ = Command::new("pkill")
        .arg("-f")
        .arg("blockchain-rs-miner")
        .status();

    // Clean up common test database directories
    let test_db_patterns = [
        "./tests/cached_data/chain_db_node",
        "./tests/cached_data/chain_db_node2",
        "./tests/cached_data/chain_db_node3",
        "./tests/cached_data/chain_db_tx_node",
        "./tests/cached_data/chain_db_tx_node2",
        "./tests/cached_data/chain_db_tx_node3",
        "./tests/cached_data/chain_db_tx_bootstrap",
        "./tests/cached_data/chain_db_focused",
        "./tests/cached_data/chain_db_mining_test",
        "./tests/cached_data/chain_db",
    ];

    for pattern in &test_db_patterns {
        let _ = fs::remove_dir_all(pattern);
    }

    // Clean up any other chain_db_* directories at repo root (legacy)
    if let Ok(entries) = fs::read_dir(".") {
        for entry in entries.flatten() {
            if let Ok(metadata) = entry.metadata() {
                if metadata.is_dir() {
                    let name = entry.file_name();
                    if let Some(name_str) = name.to_str() {
                        if name_str.starts_with("chain_db_") || name_str.contains("devnet") {
                            let _ = fs::remove_dir_all(entry.path());
                        }
                    }
                }
            }
        }
    }

    // Create logs directory
    let _ = fs::create_dir_all("tests/logs");

    // Wait a moment for cleanup to complete
    std::thread::sleep(Duration::from_millis(2000));
}

/// Kill a process gracefully
pub fn kill_process(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Check if a process is still running
pub fn is_process_running(pid: u32) -> bool {
    let output = Command::new("kill").args(["-0", &pid.to_string()]).output();
    output.is_ok() && output.unwrap().status.success()
}

/// Copy blockchain data from source to destination directories
pub fn copy_blockchain_data(
    src_chain_store: &str,
    src_utxo: &str,
    dest_chain_store: &str,
    dest_utxo: &str,
) -> Result<()> {
    // Remove existing destination directories
    if Path::new(dest_chain_store).exists() {
        fs::remove_dir_all(dest_chain_store)?;
    }
    if Path::new(dest_utxo).exists() {
        fs::remove_dir_all(dest_utxo)?;
    }

    // Create parent directories
    if let Some(parent) = Path::new(dest_chain_store).parent() {
        fs::create_dir_all(parent)?;
    }
    if let Some(parent) = Path::new(dest_utxo).parent() {
        fs::create_dir_all(parent)?;
    }

    // Copy the directories recursively
    copy_dir_recursively(src_chain_store, dest_chain_store)?;
    copy_dir_recursively(src_utxo, dest_utxo)?;

    println!("Copied blockchain data:");
    println!("{} → {}", src_chain_store, dest_chain_store);
    println!("{} → {}", src_utxo, dest_utxo);

    Ok(())
}

/// Recursively copy a directory and all its contents
fn copy_dir_recursively(src: &str, dest: &str) -> Result<()> {
    let src_path = Path::new(src);
    let dest_path = Path::new(dest);

    if !src_path.exists() {
        return Err(anyhow::anyhow!("Source directory does not exist: {}", src));
    }

    fs::create_dir_all(dest_path)?;

    for entry in fs::read_dir(src_path)? {
        let entry = entry?;
        let src_entry = entry.path();
        let dest_entry = dest_path.join(entry.file_name());

        if src_entry.is_dir() {
            copy_dir_recursively(src_entry.to_str().unwrap(), dest_entry.to_str().unwrap())?;
        } else {
            fs::copy(&src_entry, &dest_entry)?;
        }
    }

    Ok(())
}
