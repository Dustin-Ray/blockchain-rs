//! Network utilities for integration tests
//!
//! This module provides utilities for network connectivity testing,
//! peer management, and network-related test scenarios.

use anyhow::Result;
use std::process::{Command, Stdio};
use std::time::Duration;

/// Check if internet connectivity is available by pinging a reliable host
pub fn check_internet_connectivity() -> bool {
    let output = Command::new("ping")
        .args(["-c", "1", "-W", "3", "8.8.8.8"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .output();

    match output {
        Ok(result) => result.status.success(),
        Err(_) => false,
    }
}

/// Configuration for network test scenarios
#[derive(Debug, Clone)]
pub struct NetworkTestConfig {
    pub bootstrap_port: u16,
    pub bootstrap_rpc_port: u16,
    pub bootstrap_metrics_port: u16,
    pub node2_port: u16,
    pub node2_rpc_port: u16,
    pub node2_metrics_port: u16,
    pub node3_port: u16,
    pub node3_rpc_port: u16,
    pub node3_metrics_port: u16,
    pub bootstrap_peer_id: Option<String>,
}

impl Default for NetworkTestConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkTestConfig {
    /// Create a default network test configuration
    pub fn new() -> Self {
        Self {
            bootstrap_port: 6009,
            bootstrap_rpc_port: 23450,
            bootstrap_metrics_port: 23451,
            node2_port: 6010,
            node2_rpc_port: 23452,
            node2_metrics_port: 23453,
            node3_port: 6011,
            node3_rpc_port: 23454,
            node3_metrics_port: 23455,
            bootstrap_peer_id: Some(
                "12D3KooWSBBVWBGBSFjFhwoJUwbUDJQh1pv4H5WpFKygwocenwC7".to_string(),
            ),
        }
    }

    /// Create a transaction propagation test configuration (different ports)
    pub fn transaction_propagation() -> Self {
        Self {
            bootstrap_port: 6009,
            bootstrap_rpc_port: 23460,
            bootstrap_metrics_port: 23461,
            node2_port: 6021,
            node2_rpc_port: 23462,
            node2_metrics_port: 23463,
            node3_port: 6022,
            node3_rpc_port: 23464,
            node3_metrics_port: 23465,
            bootstrap_peer_id: Some(
                "12D3KooWSBBVWBGBSFjFhwoJUwbUDJQh1pv4H5WpFKygwocenwC7".to_string(),
            ),
        }
    }

    /// Get bootstrap multiaddr
    pub fn bootstrap_multiaddr(&self) -> String {
        format!("/ip4/0.0.0.0/tcp/{}", self.bootstrap_port)
    }

    /// Get node2 multiaddr
    pub fn node2_multiaddr(&self) -> String {
        format!("/ip4/0.0.0.0/tcp/{}", self.node2_port)
    }

    /// Get node3 multiaddr
    pub fn node3_multiaddr(&self) -> String {
        format!("/ip4/0.0.0.0/tcp/{}", self.node3_port)
    }

    /// Get bootstrap peer multiaddr for connections
    pub fn bootstrap_peer_multiaddr(&self) -> String {
        if let Some(peer_id) = &self.bootstrap_peer_id {
            format!("/ip4/127.0.0.1/tcp/{}/p2p/{}", self.bootstrap_port, peer_id)
        } else {
            "DEFAULT".to_string()
        }
    }

    /// Get RPC endpoint for bootstrap node
    pub fn bootstrap_rpc_endpoint(&self) -> String {
        format!("http://127.0.0.1:{}/rpc/v0", self.bootstrap_rpc_port)
    }

    /// Get RPC endpoint for node2
    pub fn node2_rpc_endpoint(&self) -> String {
        format!("http://127.0.0.1:{}/rpc/v0", self.node2_rpc_port)
    }

    /// Get RPC endpoint for node3
    pub fn node3_rpc_endpoint(&self) -> String {
        format!("http://127.0.0.1:{}/rpc/v0", self.node3_rpc_port)
    }
}

/// Network test scenario builder
pub struct NetworkTestScenario {
    config: NetworkTestConfig,
    skip_internet_check: bool,
}

impl NetworkTestScenario {
    /// Create a new network test scenario
    pub fn new(config: NetworkTestConfig) -> Self {
        Self {
            config,
            skip_internet_check: false,
        }
    }

    /// Skip internet connectivity check
    pub fn skip_internet_check(mut self) -> Self {
        self.skip_internet_check = true;
        self
    }

    /// Validate network prerequisites
    pub fn validate_prerequisites(&self) -> Result<()> {
        if !self.skip_internet_check && !check_internet_connectivity() {
            return Err(anyhow::anyhow!(
                "No internet connectivity detected. Network tests require internet access for libp2p networking."
            ));
        }

        // Check that required ports are available
        self.check_port_availability()?;

        Ok(())
    }

    /// Check if required ports are available
    fn check_port_availability(&self) -> Result<()> {
        let ports = [
            self.config.bootstrap_port,
            self.config.bootstrap_rpc_port,
            self.config.bootstrap_metrics_port,
            self.config.node2_port,
            self.config.node2_rpc_port,
            self.config.node2_metrics_port,
            self.config.node3_port,
            self.config.node3_rpc_port,
            self.config.node3_metrics_port,
        ];

        for port in &ports {
            if is_port_in_use(*port) {
                return Err(anyhow::anyhow!("Port {} is already in use", port));
            }
        }

        Ok(())
    }

    /// Get the network configuration
    pub fn config(&self) -> &NetworkTestConfig {
        &self.config
    }
}

/// Check if a port is currently in use
fn is_port_in_use(port: u16) -> bool {
    std::net::TcpListener::bind(format!("127.0.0.1:{}", port)).is_err()
}

/// Wait for network connectivity between nodes
pub async fn wait_for_network_connectivity(
    clients: &[jsonrpsee::http_client::HttpClient],
    timeout: Duration,
) -> Result<()> {
    use crate::test_utils::rpc::get_chain_height;
    use tokio::time::sleep;

    let start = std::time::Instant::now();

    while start.elapsed() < timeout {
        let mut all_responsive = true;

        for (i, client) in clients.iter().enumerate() {
            match get_chain_height(client).await {
                Ok(_) => {
                    // Node is responsive
                }
                Err(_) => {
                    println!("Node {} not yet responsive", i);
                    all_responsive = false;
                    break;
                }
            }
        }

        if all_responsive {
            println!("All nodes are responsive");
            return Ok(());
        }

        sleep(Duration::from_millis(1000)).await;
    }

    Err(anyhow::anyhow!("Timeout waiting for network connectivity"))
}
