use std::sync::Arc;
use std::time::Duration;

use crate::core::blockchain::block::Block;
use crate::core::transactions::transaction::Transaction;

/// Complete protocol configuration for a blockchain network.
///
/// This struct replaces compile-time protocol constants, making the blockchain
/// library fully configurable at runtime. Users create a `ChainConfig` specifying
/// their desired economics, block parameters, and genesis block, then pass it
/// into a [`NodeLauncher`] to start a node.
///
/// # Example
///
/// ```rust,no_run
/// use blockchain_rs::ChainConfig;
///
/// let config = ChainConfig::builder()
///     .smallest_unit_per_coin(100_000_000)
///     .max_coin_supply(21_000_000)
///     .target_block_time_ms(600_000)
///     .build();
/// ```
#[derive(Debug, Clone)]
pub struct ChainConfig {
    //  Economics
    /// Number of smallest units per whole coin (e.g., 100_000_000 satoshis per BTC).
    pub smallest_unit_per_coin: u64,
    /// Total maximum coin supply in smallest units.
    pub max_coin_supply: u64,
    /// Number of blocks between reward halvings.
    pub halving_interval: u64,
    /// Initial block reward in smallest units.
    pub initial_block_reward: u64,
    /// Number of blocks before coinbase outputs become spendable.
    pub coinbase_maturity: u64,

    //  Block parameters
    /// Maximum block size in bytes.
    pub max_block_size: usize,
    /// Target block time in milliseconds.
    pub target_block_time_ms: u64,
    /// Number of blocks between difficulty adjustments.
    pub retarget_interval: u64,
    /// Initial network difficulty (used for the genesis block).
    pub initial_difficulty: u64,

    //  Script / VM limits
    /// Maximum serialized script size in bytes.
    pub max_script_size: usize,
    /// Maximum number of opcodes in a script.
    pub max_opcode_count: usize,
    /// Maximum stack depth during script execution.
    pub max_stack_depth: usize,

    //  Chain management
    /// Maximum number of orphan blocks to keep in memory.
    pub max_orphan_blocks: usize,
    /// Timeout (in seconds) before orphan blocks are pruned.
    pub orphan_timeout_secs: u64,
    /// Maximum mempool size in bytes.
    pub mempool_max_size: usize,
    /// Maximum reorganization depth (blocks).
    pub max_reorg_depth: u64,
    /// Number of days after which forks are considered final.
    pub finality_days: u64,
    /// Allowable clock drift for timestamp validation.
    pub allowable_clock_drift: u64,

    //  Genesis
    /// The genesis block for this chain.
    pub genesis_block: Block,
    /// The coinbase transaction in the genesis block.
    pub genesis_coinbase: Transaction,

    //  Network identity
    /// Network name used for peer discovery and hello handshakes (e.g., "my-chain-mainnet").
    pub network_name: String,
    /// Optional tag embedded in mined blocks (like Bitcoin's coinbase string).
    pub miner_tag: Vec<u8>,
}

impl ChainConfig {
    /// Returns a builder for constructing a `ChainConfig`.
    pub fn builder() -> ChainConfigBuilder {
        ChainConfigBuilder::default()
    }

    /// Ideal total timespan for one retarget interval.
    pub fn ideal_timespan(&self) -> u64 {
        self.retarget_interval * self.target_block_time_ms
    }

    /// Chain finality in blocks, derived from `finality_days` and `target_block_time_ms`.
    pub fn chain_finality(&self) -> u64 {
        (self.finality_days * 24 * 60 * 60 * 1000) / self.target_block_time_ms
    }

    /// Calculate the block subsidy (reward) at a given height.
    pub fn block_subsidy(&self, height: u64) -> u64 {
        let halvings = height / self.halving_interval;
        if halvings >= 64 {
            0
        } else {
            self.initial_block_reward >> halvings
        }
    }

    /// Orphan timeout as a `Duration`.
    pub fn orphan_timeout(&self) -> Duration {
        Duration::from_secs(self.orphan_timeout_secs)
    }
}

/// Builder for [`ChainConfig`].
///
/// All fields default to reasonable Bitcoin-like values. Override what you need.
#[derive(Debug, Clone)]
pub struct ChainConfigBuilder {
    smallest_unit_per_coin: u64,
    max_coin_supply: u64,
    halving_interval: u64,
    initial_block_reward: u64,
    coinbase_maturity: u64,
    max_block_size: usize,
    target_block_time_ms: u64,
    retarget_interval: u64,
    initial_difficulty: u64,
    max_script_size: usize,
    max_opcode_count: usize,
    max_stack_depth: usize,
    max_orphan_blocks: usize,
    orphan_timeout_secs: u64,
    mempool_max_size: usize,
    max_reorg_depth: u64,
    finality_days: u64,
    allowable_clock_drift: u64,
    genesis_block: Option<Block>,
    genesis_coinbase: Option<Transaction>,
    network_name: String,
    miner_tag: Vec<u8>,
}

impl Default for ChainConfigBuilder {
    fn default() -> Self {
        let sats_per_coin = 100_000_000u64;
        Self {
            smallest_unit_per_coin: sats_per_coin,
            max_coin_supply: 21_000_000 * sats_per_coin,
            halving_interval: 210_000,
            initial_block_reward: 50 * sats_per_coin,
            coinbase_maturity: 100,
            max_block_size: 3_145_728,
            target_block_time_ms: 600_000,
            retarget_interval: 720,
            initial_difficulty: 1,
            max_script_size: 1000,
            max_opcode_count: 25,
            max_stack_depth: 20,
            max_orphan_blocks: 100,
            orphan_timeout_secs: 3600,
            mempool_max_size: 3_579_139_456,
            max_reorg_depth: 288,
            finality_days: 1,
            allowable_clock_drift: 1,
            genesis_block: None,
            genesis_coinbase: None,
            network_name: "blockchain-rs-devnet".to_string(),
            miner_tag: Vec::new(),
        }
    }
}

impl ChainConfigBuilder {
    pub fn smallest_unit_per_coin(mut self, v: u64) -> Self {
        self.smallest_unit_per_coin = v;
        self
    }
    pub fn max_coin_supply(mut self, v: u64) -> Self {
        self.max_coin_supply = v;
        self
    }
    pub fn halving_interval(mut self, v: u64) -> Self {
        self.halving_interval = v;
        self
    }
    pub fn initial_block_reward(mut self, v: u64) -> Self {
        self.initial_block_reward = v;
        self
    }
    pub fn coinbase_maturity(mut self, v: u64) -> Self {
        self.coinbase_maturity = v;
        self
    }
    pub fn max_block_size(mut self, v: usize) -> Self {
        self.max_block_size = v;
        self
    }
    pub fn target_block_time_ms(mut self, v: u64) -> Self {
        self.target_block_time_ms = v;
        self
    }
    pub fn retarget_interval(mut self, v: u64) -> Self {
        self.retarget_interval = v;
        self
    }
    pub fn initial_difficulty(mut self, v: u64) -> Self {
        self.initial_difficulty = v;
        self
    }
    pub fn max_script_size(mut self, v: usize) -> Self {
        self.max_script_size = v;
        self
    }
    pub fn max_opcode_count(mut self, v: usize) -> Self {
        self.max_opcode_count = v;
        self
    }
    pub fn max_stack_depth(mut self, v: usize) -> Self {
        self.max_stack_depth = v;
        self
    }
    pub fn max_orphan_blocks(mut self, v: usize) -> Self {
        self.max_orphan_blocks = v;
        self
    }
    pub fn orphan_timeout_secs(mut self, v: u64) -> Self {
        self.orphan_timeout_secs = v;
        self
    }
    pub fn mempool_max_size(mut self, v: usize) -> Self {
        self.mempool_max_size = v;
        self
    }
    pub fn max_reorg_depth(mut self, v: u64) -> Self {
        self.max_reorg_depth = v;
        self
    }
    pub fn finality_days(mut self, v: u64) -> Self {
        self.finality_days = v;
        self
    }
    pub fn allowable_clock_drift(mut self, v: u64) -> Self {
        self.allowable_clock_drift = v;
        self
    }
    pub fn genesis_block(mut self, block: Block) -> Self {
        self.genesis_block = Some(block);
        self
    }
    pub fn genesis_coinbase(mut self, tx: Transaction) -> Self {
        self.genesis_coinbase = Some(tx);
        self
    }
    pub fn network_name(mut self, name: impl Into<String>) -> Self {
        self.network_name = name.into();
        self
    }
    pub fn miner_tag(mut self, tag: Vec<u8>) -> Self {
        self.miner_tag = tag;
        self
    }

    /// Build the `ChainConfig`.
    ///
    /// # Panics
    /// Panics if `genesis_block` or `genesis_coinbase` have not been set.
    pub fn build(self) -> ChainConfig {
        let genesis_block = self
            .genesis_block
            .expect("genesis_block is required - call .genesis_block() on the builder");
        let genesis_coinbase = self
            .genesis_coinbase
            .expect("genesis_coinbase is required - call .genesis_coinbase() on the builder");

        ChainConfig {
            smallest_unit_per_coin: self.smallest_unit_per_coin,
            max_coin_supply: self.max_coin_supply,
            halving_interval: self.halving_interval,
            initial_block_reward: self.initial_block_reward,
            coinbase_maturity: self.coinbase_maturity,
            max_block_size: self.max_block_size,
            target_block_time_ms: self.target_block_time_ms,
            retarget_interval: self.retarget_interval,
            initial_difficulty: self.initial_difficulty,
            max_script_size: self.max_script_size,
            max_opcode_count: self.max_opcode_count,
            max_stack_depth: self.max_stack_depth,
            max_orphan_blocks: self.max_orphan_blocks,
            orphan_timeout_secs: self.orphan_timeout_secs,
            mempool_max_size: self.mempool_max_size,
            max_reorg_depth: self.max_reorg_depth,
            finality_days: self.finality_days,
            allowable_clock_drift: self.allowable_clock_drift,
            genesis_block,
            genesis_coinbase,
            network_name: self.network_name,
            miner_tag: self.miner_tag,
        }
    }
}

/// Role of a node in the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeRole {
    /// A bootstrap node that other nodes connect to for initial peer discovery.
    /// Does not initiate outbound peer connections or run Kademlia DHT.
    Bootstrap,
    /// A regular participant that connects to bootstrap nodes and syncs the chain.
    Participant,
}

impl NodeRole {
    pub fn is_bootstrap(&self) -> bool {
        matches!(self, NodeRole::Bootstrap)
    }
}

/// Complete configuration for launching a blockchain node.
///
/// Combines the chain protocol configuration with node-specific operational
/// settings like network addresses and storage paths.
#[derive(Debug, Clone)]
pub struct NodeConfig {
    /// Protocol-level chain configuration.
    pub chain: Arc<ChainConfig>,
    /// Role of this node in the network.
    pub role: NodeRole,
    /// Multiaddr to listen on for P2P connections (e.g., "/ip4/0.0.0.0/tcp/6009").
    pub listen_addr: String,
    /// Bootstrap peer multiaddr(s) to connect to (ignored for bootstrap nodes).
    pub bootstrap_peers: Vec<String>,
    /// Target number of peers to maintain.
    pub target_peer_count: u32,
    /// Port for the JSON-RPC server.
    pub rpc_port: u16,
    /// Path to the chain database directory.
    pub chain_db_path: String,
    /// Whether to enable the Prometheus metrics endpoint.
    pub enable_metrics: bool,
    /// Prometheus metrics port.
    pub metrics_port: u16,
    /// Prometheus metrics host.
    pub metrics_host: String,
}

impl NodeConfig {
    /// Create a minimal config for a bootstrap node.
    pub fn bootstrap(chain: Arc<ChainConfig>, listen_addr: impl Into<String>) -> Self {
        Self {
            chain,
            role: NodeRole::Bootstrap,
            listen_addr: listen_addr.into(),
            bootstrap_peers: vec![],
            target_peer_count: 50,
            rpc_port: 2345,
            chain_db_path: "./chain_db".to_string(),
            enable_metrics: false,
            metrics_port: 9090,
            metrics_host: "127.0.0.1".to_string(),
        }
    }

    /// Create a minimal config for a participant node.
    pub fn participant(
        chain: Arc<ChainConfig>,
        listen_addr: impl Into<String>,
        bootstrap_peers: Vec<String>,
    ) -> Self {
        Self {
            chain,
            role: NodeRole::Participant,
            listen_addr: listen_addr.into(),
            bootstrap_peers,
            target_peer_count: 20,
            rpc_port: 2345,
            chain_db_path: "./chain_db".to_string(),
            enable_metrics: false,
            metrics_port: 9090,
            metrics_host: "127.0.0.1".to_string(),
        }
    }

    pub fn with_rpc_port(mut self, port: u16) -> Self {
        self.rpc_port = port;
        self
    }

    pub fn with_chain_db_path(mut self, path: impl Into<String>) -> Self {
        self.chain_db_path = path.into();
        self
    }

    pub fn with_metrics(mut self, enabled: bool, host: impl Into<String>, port: u16) -> Self {
        self.enable_metrics = enabled;
        self.metrics_host = host.into();
        self.metrics_port = port;
        self
    }

    pub fn with_target_peer_count(mut self, count: u32) -> Self {
        self.target_peer_count = count;
        self
    }
}
