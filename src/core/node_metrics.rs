use once_cell::sync::Lazy;
use parking_lot::RwLock;
use prometheus_client::{
    encoding::EncodeLabelSet,
    metrics::{
        counter::Counter,
        family::Family,
        gauge::Gauge,
        histogram::{exponential_buckets, Histogram},
    },
    registry::Registry,
};
use std::time::Instant;

// Global registry for node metrics
static NODE_REGISTRY: Lazy<RwLock<Registry>> = Lazy::new(Default::default);

/// Returns a write lock guard to the node registry
pub fn node_registry<'a>() -> parking_lot::RwLockWriteGuard<'a, Registry> {
    NODE_REGISTRY.write()
}

/// Returns a read lock guard to the node registry
pub fn node_registry_read<'a>() -> parking_lot::RwLockReadGuard<'a, Registry> {
    NODE_REGISTRY.read()
}

// Node uptime and health metrics
pub static NODE_UPTIME_SECONDS: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "node_uptime_seconds",
        "Node uptime in seconds since start",
        metric.clone(),
    );
    metric
});

pub static NODE_START_TIME: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "node_start_time",
        "Node start time as Unix timestamp",
        metric.clone(),
    );
    metric
});

pub static NODE_HEALTH_STATUS: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "node_health_status",
        "Node health status (1 = healthy, 0 = unhealthy)",
        metric.clone(),
    );
    metric
});

// Peer connection metrics
pub static PEER_CONNECTIONS_TOTAL: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "peer_connections_total",
        "Total number of connected peers",
        metric.clone(),
    );
    metric
});

pub static PEER_CONNECTIONS_ACTIVE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "peer_connections_active",
        "Number of active peer connections",
        metric.clone(),
    );
    metric
});

pub static PEER_CONNECTIONS_INCOMING: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "peer_connections_incoming",
        "Number of incoming peer connections",
        metric.clone(),
    );
    metric
});

pub static PEER_CONNECTIONS_OUTGOING: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "peer_connections_outgoing",
        "Number of outgoing peer connections",
        metric.clone(),
    );
    metric
});

pub static PEER_CONNECTION_ATTEMPTS: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    node_registry().register(
        "peer_connection_attempts_total",
        "Total number of peer connection attempts",
        metric.clone(),
    );
    metric
});

pub static PEER_CONNECTION_FAILURES: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    node_registry().register(
        "peer_connection_failures_total",
        "Total number of failed peer connection attempts",
        metric.clone(),
    );
    metric
});

pub static PEER_DISCONNECTIONS: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    node_registry().register(
        "peer_disconnections_total",
        "Total number of peer disconnections",
        metric.clone(),
    );
    metric
});

// Peer quality metrics
pub static PEER_SUCCESS_RATE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "peer_success_rate",
        "Average success rate of peer requests (0-100)",
        metric.clone(),
    );
    metric
});

pub static PEER_AVERAGE_RESPONSE_TIME: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "peer_average_response_time_seconds",
        "Average response time from peers in seconds",
        metric.clone(),
    );
    metric
});

pub static PEER_BAD_PEERS: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "peer_bad_peers",
        "Number of peers marked as bad",
        metric.clone(),
    );
    metric
});

pub static PEER_PROTECTED_PEERS: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "peer_protected_peers",
        "Number of protected peers",
        metric.clone(),
    );
    metric
});

// Miner tracking metrics
pub static MINER_CONNECTIONS_TOTAL: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "miner_connections_total",
        "Total number of connected miners",
        metric.clone(),
    );
    metric
});

pub static MINER_CONNECTIONS_ACTIVE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "miner_connections_active",
        "Number of active miner connections",
        metric.clone(),
    );
    metric
});

pub static MINER_BLOCKS_SUBMITTED: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    node_registry().register(
        "miner_blocks_submitted_total",
        "Total number of blocks submitted by miners",
        metric.clone(),
    );
    metric
});

pub static MINER_BLOCKS_ACCEPTED: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    node_registry().register(
        "miner_blocks_accepted_total",
        "Total number of blocks accepted from miners",
        metric.clone(),
    );
    metric
});

pub static MINER_BLOCKS_REJECTED: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    node_registry().register(
        "miner_blocks_rejected_total",
        "Total number of blocks rejected from miners",
        metric.clone(),
    );
    metric
});

pub static MINER_WORK_REQUESTS: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    node_registry().register(
        "miner_work_requests_total",
        "Total number of work requests from miners",
        metric.clone(),
    );
    metric
});

// RPC health and performance metrics
pub static RPC_CONNECTIONS_TOTAL: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "rpc_connections_total",
        "Total number of RPC connections",
        metric.clone(),
    );
    metric
});

pub static RPC_CONNECTIONS_ACTIVE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "rpc_connections_active",
        "Number of active RPC connections",
        metric.clone(),
    );
    metric
});

pub static RPC_REQUESTS_TOTAL: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    node_registry().register(
        "rpc_requests_total",
        "Total number of RPC requests",
        metric.clone(),
    );
    metric
});

pub static RPC_REQUESTS_IN_FLIGHT: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "rpc_requests_in_flight",
        "Number of RPC requests currently being processed",
        metric.clone(),
    );
    metric
});

pub static RPC_REQUEST_DURATION: Lazy<Histogram> = Lazy::new(|| {
    let metric = Histogram::new(exponential_buckets(0.001, 10.0, 8));
    node_registry().register(
        "rpc_request_duration_seconds",
        "Duration of RPC requests in seconds",
        metric.clone(),
    );
    metric
});

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct RpcMethodLabel {
    method: String,
}

pub static RPC_METHOD_REQUESTS: Lazy<Family<RpcMethodLabel, Counter>> = Lazy::new(|| {
    let metric = Family::default();
    node_registry().register(
        "rpc_method_requests_total",
        "Total number of RPC requests by method",
        metric.clone(),
    );
    metric
});

pub static RPC_METHOD_FAILURES: Lazy<Family<RpcMethodLabel, Counter>> = Lazy::new(|| {
    let metric = Family::default();
    node_registry().register(
        "rpc_method_failures_total",
        "Total number of failed RPC requests by method",
        metric.clone(),
    );
    metric
});

// Network metrics
pub static NETWORK_BANDWIDTH_IN: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "network_bandwidth_in_bytes_per_sec",
        "Network bandwidth in bytes per second",
        metric.clone(),
    );
    metric
});

pub static NETWORK_BANDWIDTH_OUT: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "network_bandwidth_out_bytes_per_sec",
        "Network bandwidth out bytes per second",
        metric.clone(),
    );
    metric
});

pub static NETWORK_MESSAGES_RECEIVED: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    node_registry().register(
        "network_messages_received_total",
        "Total number of network messages received",
        metric.clone(),
    );
    metric
});

pub static NETWORK_MESSAGES_SENT: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    node_registry().register(
        "network_messages_sent_total",
        "Total number of network messages sent",
        metric.clone(),
    );
    metric
});

// Blockchain state metrics
pub static BLOCKCHAIN_HEIGHT: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "blockchain_height",
        "Current blockchain height",
        metric.clone(),
    );
    metric
});

pub static NETWORK_BEST_HEIGHT: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "network_best_height",
        "Best known height from network peers",
        metric.clone(),
    );
    metric
});

pub static BLOCKCHAIN_DIFFICULTY: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "blockchain_difficulty",
        "Current blockchain difficulty",
        metric.clone(),
    );
    metric
});

pub static UTXO_SET_SIZE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "utxo_set_size",
        "Number of UTXOs in the UTXO set",
        metric.clone(),
    );
    metric
});

pub static UTXO_SET_SIZE_BYTES: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "utxo_set_size_bytes",
        "Total size of UTXO set in bytes",
        metric.clone(),
    );
    metric
});

pub static CIRCULATING_SUPPLY: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "circulating_supply",
        "Total circulating supply in coins",
        metric.clone(),
    );
    metric
});

pub static CURRENT_BLOCK_REWARD: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "current_block_reward",
        "Current block reward in coins",
        metric.clone(),
    );
    metric
});

pub static PEER_DISCOVERY_KNOWN_NODES: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "peer_discovery_known_nodes",
        "Total number of known nodes in peer discovery",
        metric.clone(),
    );
    metric
});

// Chain sync metrics
pub static CHAIN_SYNC_STATUS: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "chain_sync_status",
        "Chain sync status (1 = synced, 0 = syncing)",
        metric.clone(),
    );
    metric
});

pub static CHAIN_SYNC_PROGRESS: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "chain_sync_progress_percent",
        "Chain sync progress as percentage (0-100)",
        metric.clone(),
    );
    metric
});

pub static CHAIN_SYNC_BLOCKS_DOWNLOADED: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    node_registry().register(
        "chain_sync_blocks_downloaded_total",
        "Total number of blocks downloaded during sync",
        metric.clone(),
    );
    metric
});

pub static CHAIN_SYNC_BLOCKS_VALIDATED: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    node_registry().register(
        "chain_sync_blocks_validated_total",
        "Total number of blocks validated during sync",
        metric.clone(),
    );
    metric
});

// Service health metrics
pub static SERVICE_STATUS: Lazy<Family<ServiceLabel, Gauge>> = Lazy::new(|| {
    let metric = Family::default();
    node_registry().register(
        "service_status",
        "Service status (1 = running, 0 = stopped)",
        metric.clone(),
    );
    metric
});

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct ServiceLabel {
    service: String,
}

// System resource metrics
pub static SYSTEM_CPU_USAGE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "system_cpu_usage_percent",
        "System CPU usage percentage",
        metric.clone(),
    );
    metric
});

pub static SYSTEM_MEMORY_USAGE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "system_memory_usage_bytes",
        "System memory usage in bytes",
        metric.clone(),
    );
    metric
});

pub static SYSTEM_DISK_USAGE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    node_registry().register(
        "system_disk_usage_bytes",
        "System disk usage in bytes",
        metric.clone(),
    );
    metric
});

// Helper struct for tracking node statistics
#[derive(Debug)]
pub struct NodeStats {
    pub start_time: Instant,
    pub peer_connections: u32,
    pub miner_connections: u32,
    pub rpc_connections: u32,
    pub chain_sync_progress: f64,
    pub last_update: Instant,
}

impl Default for NodeStats {
    fn default() -> Self {
        Self::new()
    }
}

impl NodeStats {
    pub fn new() -> Self {
        Self {
            start_time: Instant::now(),
            peer_connections: 0,
            miner_connections: 0,
            rpc_connections: 0,
            chain_sync_progress: 0.0,
            last_update: Instant::now(),
        }
    }

    pub fn update_uptime(&self) {
        let uptime = self.start_time.elapsed().as_secs() as f64;
        NODE_UPTIME_SECONDS.set(uptime as i64);
    }

    pub fn update_peer_connections(&mut self, connections: u32) {
        self.peer_connections = connections;
        PEER_CONNECTIONS_TOTAL.set(connections as i64);
    }

    pub fn update_miner_connections(&mut self, connections: u32) {
        self.miner_connections = connections;
        MINER_CONNECTIONS_TOTAL.set(connections as i64);
    }

    pub fn update_rpc_connections(&mut self, connections: u32) {
        self.rpc_connections = connections;
        RPC_CONNECTIONS_TOTAL.set(connections as i64);
    }

    pub fn update_chain_sync_progress(&mut self, progress: f64) {
        self.chain_sync_progress = progress;
        CHAIN_SYNC_PROGRESS.set((progress * 100.0) as i64);
    }

    pub fn increment_miner_blocks_submitted(&self) {
        MINER_BLOCKS_SUBMITTED.inc();
    }

    pub fn increment_miner_blocks_accepted(&self) {
        MINER_BLOCKS_ACCEPTED.inc();
    }

    pub fn increment_miner_blocks_rejected(&self) {
        MINER_BLOCKS_REJECTED.inc();
    }

    pub fn increment_miner_work_requests(&self) {
        MINER_WORK_REQUESTS.inc();
    }

    pub fn increment_peer_connection_attempts(&self) {
        PEER_CONNECTION_ATTEMPTS.inc();
    }

    pub fn increment_peer_connection_failures(&self) {
        PEER_CONNECTION_FAILURES.inc();
    }

    pub fn increment_peer_disconnections(&self) {
        PEER_DISCONNECTIONS.inc();
    }

    pub fn increment_rpc_requests(&self) {
        RPC_REQUESTS_TOTAL.inc();
    }

    pub fn set_rpc_requests_in_flight(&self, count: u32) {
        RPC_REQUESTS_IN_FLIGHT.set(count as i64);
    }

    pub fn record_rpc_request_duration(&self, duration: std::time::Duration) {
        RPC_REQUEST_DURATION.observe(duration.as_secs_f64());
    }

    pub fn increment_rpc_method_requests(&self, method: &str) {
        RPC_METHOD_REQUESTS
            .get_or_create(&RpcMethodLabel {
                method: method.to_string(),
            })
            .inc();
    }

    pub fn increment_rpc_method_failures(&self, method: &str) {
        RPC_METHOD_FAILURES
            .get_or_create(&RpcMethodLabel {
                method: method.to_string(),
            })
            .inc();
    }

    pub fn set_service_status(&self, service: &str, status: bool) {
        SERVICE_STATUS
            .get_or_create(&ServiceLabel {
                service: service.to_string(),
            })
            .set(if status { 1 } else { 0 });
    }

    pub fn set_node_health_status(&self, healthy: bool) {
        NODE_HEALTH_STATUS.set(if healthy { 1 } else { 0 });
    }

    pub fn update_blockchain_metrics(
        &self,
        height: u64,
        difficulty: u64,
        total_supply: u64,
        config: &crate::config::ChainConfig,
    ) {
        BLOCKCHAIN_HEIGHT.set(height as i64);
        BLOCKCHAIN_DIFFICULTY.set(difficulty as i64);

        let supply_coins = total_supply / config.smallest_unit_per_coin;
        CIRCULATING_SUPPLY.set(supply_coins as i64);

        let block_reward = config.block_subsidy(height);
        let reward_coins = block_reward / config.smallest_unit_per_coin;
        CURRENT_BLOCK_REWARD.set(reward_coins as i64);
    }

    pub fn update_utxo_set_size(&self, utxo_count: usize, utxo_size_bytes: usize) {
        UTXO_SET_SIZE.set(utxo_count as i64);
        UTXO_SET_SIZE_BYTES.set(utxo_size_bytes as i64);
    }

    pub fn update_known_peers(&self, known_count: usize) {
        PEER_DISCOVERY_KNOWN_NODES.set(known_count as i64);
    }
}

// Helper function to update system metrics
pub fn update_system_metrics() {
    // Update CPU usage
    let mut system = sysinfo::System::new_all();
    system.refresh_cpu_usage();
    let cpu_usage = system.global_cpu_info().cpu_usage();
    SYSTEM_CPU_USAGE.set(cpu_usage as i64);

    // Update memory usage
    system.refresh_memory();
    let memory_usage = system.used_memory() * 1024; // Convert KB to bytes
    SYSTEM_MEMORY_USAGE.set(memory_usage as i64);

    // Update disk usage (simplified - in production you'd check specific paths)
    SYSTEM_DISK_USAGE.set(0); // Placeholder
}
