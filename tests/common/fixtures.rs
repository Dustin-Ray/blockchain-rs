#![allow(dead_code)]
//! Test fixtures and data for integration tests

use std::collections::HashMap;

use blockchain_rs::{core::transaction::QDWScript, wallet::address::Address};

/// Common test database directory patterns
pub const TEST_DB_PATTERNS: &[&str] = &[
    "./tests/cached_data/chain_db_node",
    "./tests/cached_data/chain_db_node2",
    "./tests/cached_data/chain_db_node3",
    "./tests/cached_data/chain_db_tx_node",
    "./tests/cached_data/chain_db_tx_node2",
    "./tests/cached_data/chain_db_tx_node3",
    "./tests/cached_data/chain_db_tx_bootstrap",
    "./tests/cached_data/chain_db",
];

/// Common log file patterns for tests
pub const LOG_FILE_PATTERNS: &[&str] = &[
    "tests/logs/bootstrap.log",
    "tests/logs/node2.log",
    "tests/logs/node3.log",
    "tests/logs/miner.log",
    "tests/logs/tx_bootstrap.log",
    "tests/logs/tx_node2.log",
    "tests/logs/tx_node3.log",
    "tests/logs/tx_miner.log",
    "tests/logs/tx_miner2.log",
];

/// Test network configurations
pub struct TestNetworkConfig {
    pub name: String,
    pub ports: HashMap<String, u16>,
    pub peer_id: Option<String>,
}

impl TestNetworkConfig {
    /// Get the devnet sync test configuration
    pub fn devnet_sync() -> Self {
        let mut ports = HashMap::new();
        ports.insert("bootstrap_p2p".to_string(), 6009);
        ports.insert("bootstrap_rpc".to_string(), 23450);
        ports.insert("bootstrap_metrics".to_string(), 23451);
        ports.insert("node2_p2p".to_string(), 6010);
        ports.insert("node2_rpc".to_string(), 23452);
        ports.insert("node2_metrics".to_string(), 23453);
        ports.insert("node3_p2p".to_string(), 6011);
        ports.insert("node3_rpc".to_string(), 23454);
        ports.insert("node3_metrics".to_string(), 23455);

        Self {
            name: "devnet_sync".to_string(),
            ports,
            peer_id: Some("12D3KooWSBBVWBGBSFjFhwoJUwbUDJQh1pv4H5WpFKygwocenwC7".to_string()),
        }
    }

    /// Get the transaction propagation test configuration
    pub fn transaction_propagation() -> Self {
        let mut ports = HashMap::new();
        ports.insert("bootstrap_p2p".to_string(), 6009);
        ports.insert("bootstrap_rpc".to_string(), 23460);
        ports.insert("bootstrap_metrics".to_string(), 23461);
        ports.insert("node2_p2p".to_string(), 6021);
        ports.insert("node2_rpc".to_string(), 23462);
        ports.insert("node2_metrics".to_string(), 23463);
        ports.insert("node3_p2p".to_string(), 6022);
        ports.insert("node3_rpc".to_string(), 23464);
        ports.insert("node3_metrics".to_string(), 23465);

        Self {
            name: "transaction_propagation".to_string(),
            ports,
            peer_id: Some("12D3KooWSBBVWBGBSFjFhwoJUwbUDJQh1pv4H5WpFKygwocenwC7".to_string()),
        }
    }

    /// Get mining RPC test configuration
    pub fn mining_rpc() -> Self {
        let mut ports = HashMap::new();
        ports.insert("node_rpc".to_string(), 23456);
        ports.insert("node_metrics".to_string(), 23457);

        Self {
            name: "mining_rpc".to_string(),
            ports,
            peer_id: None,
        }
    }

    /// Get a port by name
    pub fn get_port(&self, name: &str) -> Option<u16> {
        self.ports.get(name).copied()
    }

    /// Get bootstrap multiaddr
    pub fn bootstrap_multiaddr(&self) -> String {
        format!(
            "/ip4/0.0.0.0/tcp/{}",
            self.get_port("bootstrap_p2p").unwrap()
        )
    }

    /// Get node2 multiaddr
    pub fn node2_multiaddr(&self) -> String {
        format!("/ip4/0.0.0.0/tcp/{}", self.get_port("node2_p2p").unwrap())
    }

    /// Get node3 multiaddr
    pub fn node3_multiaddr(&self) -> String {
        format!("/ip4/0.0.0.0/tcp/{}", self.get_port("node3_p2p").unwrap())
    }
}

/// Common test timeouts
pub struct TestTimeouts;

impl TestTimeouts {
    /// Node startup timeout
    pub const NODE_STARTUP: u64 = 30_000; // 30 seconds

    /// Mining timeout
    pub const MINING: u64 = 30_000; // 30 seconds

    /// Sync timeout
    pub const SYNC: u64 = 120_000; // 2 minutes

    /// Transaction confirmation timeout
    pub const TX_CONFIRMATION: u64 = 10_000; // 10 seconds

    /// Network connectivity timeout
    pub const NETWORK_CONNECTIVITY: u64 = 5_000; // 5 seconds
}

/// Common test block counts
pub struct TestBlockCounts;

impl TestBlockCounts {
    /// Number of mature blocks for testing (100 for maturity + 10 extra)
    pub const MATURE_BLOCKS: usize = 110;

    /// Minimum blocks expected from mining
    pub const MIN_MINED_BLOCKS: u64 = 10;

    /// Genesis block height
    pub const GENESIS_HEIGHT: u64 = 0;
}

/// Test keypair information
pub struct TestKeypairs;

impl TestKeypairs {
    /// Integration test miner keypair files (stored in artifacts/)
    pub const MINER_PUBKEY_FILE: &'static str = "artifacts/integration_miner_pubkey.bin";
    pub const MINER_PRIVKEY_FILE: &'static str = "artifacts/integration_miner_privkey.bin";
    pub const MINER_INFO_FILE: &'static str = "artifacts/integration_miner_keypair_info.json";

    /// Test keystore directory
    pub const TEST_KEYSTORE_DIR: &'static str = "tests/cached_data/test_keystore";
}

/// Common test assertions data
pub struct TestAssertions;

impl TestAssertions {
    /// Expected signature sizes
    pub const TEST_PUBKEY_SIZE: usize = 32;
    pub const TEST_PRIVKEY_SIZE: usize = 32;
    pub const TEST_SIGNATURE_SIZE: usize = 64;

    /// Expected hash sizes
    pub const HASH160_SIZE: usize = 20;
    pub const BLOCK_HASH_SIZE: usize = 32;
    pub const TX_HASH_SIZE: usize = 32;
}

/// Helper functions for creating test addresses and scripts
pub struct TestAddressUtils;

impl TestAddressUtils {
    /// Create a test address from a public key
    pub fn address_from_pubkey(
        pubkey: &blockchain_rs::signatures::test_signature::TestPublicKey,
    ) -> Address {
        Address::from_pubkey(&pubkey.0).expect("Failed to create test address from pubkey")
    }

    /// Create a test address from raw pubkey bytes
    pub fn address_from_pubkey_bytes(pubkey_bytes: &[u8]) -> Address {
        Address::from_pubkey(pubkey_bytes).expect("Failed to create test address from pubkey bytes")
    }

    /// Create a QDWScript from a public key using Address type
    pub fn script_from_pubkey(
        pubkey: &blockchain_rs::signatures::test_signature::TestPublicKey,
    ) -> QDWScript {
        let address = Self::address_from_pubkey(pubkey);
        QDWScript::new(address.pubkey_hash())
    }

    /// Create a QDWScript from raw pubkey bytes using Address type
    pub fn script_from_pubkey_bytes(pubkey_bytes: &[u8]) -> QDWScript {
        let address = Self::address_from_pubkey_bytes(pubkey_bytes);
        QDWScript::new(address.pubkey_hash())
    }

    /// Create a dummy test address for testing (uses fixed pubkey)
    pub fn dummy_test_address() -> Address {
        let dummy_pubkey = [1u8; 32]; // Fixed dummy pubkey for consistent tests
        Self::address_from_pubkey_bytes(&dummy_pubkey)
    }

    /// Create a QDWScript from a dummy test address
    pub fn dummy_test_script() -> QDWScript {
        let address = Self::dummy_test_address();
        QDWScript::new(address.pubkey_hash())
    }
}
