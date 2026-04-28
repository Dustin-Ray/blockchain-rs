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

use std::time::{Duration, Instant};

// Global registry for miner metrics
static MINER_REGISTRY: Lazy<RwLock<Registry>> = Lazy::new(Default::default);

/// Returns a write lock guard to the miner registry
pub fn miner_registry<'a>() -> parking_lot::RwLockWriteGuard<'a, Registry> {
    MINER_REGISTRY.write()
}

/// Returns a read lock guard to the miner registry
pub fn miner_registry_read<'a>() -> parking_lot::RwLockReadGuard<'a, Registry> {
    MINER_REGISTRY.read()
}

// Mining performance metrics
pub static MINING_HASH_RATE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    miner_registry().register(
        "mining_hash_rate",
        "Current mining hash rate in hashes per second",
        metric.clone(),
    );
    metric
});

pub static MINING_TOTAL_HASHES: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    miner_registry().register(
        "mining_total_hashes",
        "Total number of hashes computed since miner start",
        metric.clone(),
    );
    metric
});

pub static MINING_BLOCKS_FOUND: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    miner_registry().register(
        "mining_blocks_found",
        "Total number of blocks found and submitted",
        metric.clone(),
    );
    metric
});

pub static MINING_BLOCKS_REJECTED: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    miner_registry().register(
        "mining_blocks_rejected",
        "Total number of blocks rejected by the node",
        metric.clone(),
    );
    metric
});

// Blockchain state metrics
pub static CHAIN_HEIGHT: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    miner_registry().register("chain_height", "Current blockchain height", metric.clone());
    metric
});

pub static CHAIN_DIFFICULTY: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    miner_registry().register(
        "chain_difficulty",
        "Current mining difficulty",
        metric.clone(),
    );
    metric
});

pub static CHAIN_TOTAL_WORK: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    miner_registry().register(
        "chain_total_work",
        "Total work of the current chain tip",
        metric.clone(),
    );
    metric
});

// RPC connection metrics
pub static RPC_CONNECTION_STATUS: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    miner_registry().register(
        "rpc_connection_status",
        "RPC connection status (1 = connected, 0 = disconnected)",
        metric.clone(),
    );
    metric
});

pub static RPC_REQUEST_DURATION: Lazy<Histogram> = Lazy::new(|| {
    let metric = Histogram::new(exponential_buckets(0.001, 10.0, 8));
    miner_registry().register(
        "rpc_request_duration_seconds",
        "Duration of RPC requests in seconds",
        metric.clone(),
    );
    metric
});

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct RpcMethodLabel {
    pub method: String,
}

pub static RPC_REQUEST_FAILURES: Lazy<Family<RpcMethodLabel, Counter>> = Lazy::new(|| {
    let metric = Family::default();
    miner_registry().register(
        "rpc_request_failures_total",
        "Total number of failed RPC requests by method",
        metric.clone(),
    );
    metric
});

// Work monitoring metrics
pub static WORK_CHANGES: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    miner_registry().register(
        "work_changes_total",
        "Total number of work template changes",
        metric.clone(),
    );
    metric
});

pub static WORK_STALENESS: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    miner_registry().register(
        "work_staleness_total",
        "Total number of times work became stale during mining",
        metric.clone(),
    );
    metric
});

// CPU and system metrics
pub static CPU_USAGE_PERCENT: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    miner_registry().register(
        "cpu_usage_percent",
        "Current CPU usage percentage",
        metric.clone(),
    );
    metric
});

pub static MEMORY_USAGE_BYTES: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    miner_registry().register(
        "memory_usage_bytes",
        "Current memory usage in bytes",
        metric.clone(),
    );
    metric
});

pub static MINING_UPTIME_SECONDS: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    miner_registry().register(
        "mining_uptime_seconds",
        "Miner uptime in seconds",
        metric.clone(),
    );
    metric
});

pub static AVERAGE_BLOCK_TIME: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    miner_registry().register(
        "average_block_time_seconds",
        "Average time to find a block in seconds",
        metric.clone(),
    );
    metric
});

pub static LAST_BLOCK_COINBASE: Lazy<parking_lot::RwLock<String>> =
    Lazy::new(|| parking_lot::RwLock::new("No blocks found yet".to_string()));

// Mining efficiency metrics
pub static MINING_EFFICIENCY_RATIO: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    miner_registry().register(
        "mining_efficiency_ratio",
        "Ratio of accepted blocks to total blocks found",
        metric.clone(),
    );
    metric
});

pub static MINING_SHARE_DIFFICULTY: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    miner_registry().register(
        "mining_share_difficulty",
        "Current share difficulty for mining",
        metric.clone(),
    );
    metric
});

// Helper struct for tracking mining statistics
#[derive(Debug)]
pub struct MiningStats {
    pub start_time: Instant,
    pub total_hashes: u64,
    pub blocks_found: u64,
    pub blocks_rejected: u64,
    pub work_changes: u64,
    pub work_staleness: u64,
    pub last_hash_rate_update: Instant,
    pub hash_count_since_update: u64,
    pub block_times: Vec<Duration>,
    pub last_block_start: Option<Instant>,
}

impl Default for MiningStats {
    fn default() -> Self {
        Self::new()
    }
}

impl MiningStats {
    pub fn new() -> Self {
        Self {
            start_time: Instant::now(),
            total_hashes: 0,
            blocks_found: 0,
            blocks_rejected: 0,
            work_changes: 0,
            work_staleness: 0,
            last_hash_rate_update: Instant::now(),
            hash_count_since_update: 0,
            block_times: Vec::new(),
            last_block_start: None,
        }
    }

    pub fn increment_hashes(&mut self, count: u64) {
        self.total_hashes += count;
        self.hash_count_since_update += count;

        // Update hash rate every second
        let now = Instant::now();
        if now.duration_since(self.last_hash_rate_update).as_secs() >= 1 {
            let elapsed = now.duration_since(self.last_hash_rate_update).as_secs_f64();
            let hash_rate = self.hash_count_since_update as f64 / elapsed;
            MINING_HASH_RATE.set(hash_rate as i64);

            self.last_hash_rate_update = now;
            self.hash_count_since_update = 0;
        }

        // Increment by calling inc() multiple times for large counts
        for _ in 0..count {
            MINING_TOTAL_HASHES.inc();
        }
    }

    pub fn block_found(&mut self) {
        self.blocks_found += 1;
        MINING_BLOCKS_FOUND.inc();

        // Track block time if we have a start time
        if let Some(start_time) = self.last_block_start {
            let block_time = start_time.elapsed();
            self.block_times.push(block_time);

            // Keep only the last 20 block times for average calculation
            if self.block_times.len() > 20 {
                self.block_times.remove(0);
            }

            // Calculate and update average block time
            let avg_time = self.block_times.iter().sum::<Duration>().as_secs_f64()
                / self.block_times.len() as f64;
            AVERAGE_BLOCK_TIME.set(avg_time as i64);
        }

        // Reset start time for next block
        self.last_block_start = Some(Instant::now());

        self.update_efficiency();
    }

    pub fn block_rejected(&mut self) {
        self.blocks_rejected += 1;
        MINING_BLOCKS_REJECTED.inc();
        self.update_efficiency();
    }

    pub fn work_changed(&mut self) {
        self.work_changes += 1;
        WORK_CHANGES.inc();

        // Start timing for new block if we don't have a start time
        if self.last_block_start.is_none() {
            self.last_block_start = Some(Instant::now());
        }
    }

    pub fn work_stale(&mut self) {
        self.work_staleness += 1;
        WORK_STALENESS.inc();
    }

    pub fn update_uptime(&self) {
        let uptime = self.start_time.elapsed().as_secs() as f64;
        MINING_UPTIME_SECONDS.set(uptime as i64);
    }

    fn update_efficiency(&self) {
        let total_blocks = self.blocks_found + self.blocks_rejected;
        if total_blocks > 0 {
            let efficiency = self.blocks_found as f64 / total_blocks as f64;
            MINING_EFFICIENCY_RATIO.set((efficiency * 100.0) as i64);
        }
    }
}

// System state for CPU tracking (needs to persist between calls)
static SYSTEM_INFO: Lazy<parking_lot::Mutex<sysinfo::System>> = Lazy::new(|| {
    let mut sys = sysinfo::System::new_all();
    sys.refresh_all();
    parking_lot::Mutex::new(sys)
});

// System monitoring helper - call periodically to update metrics
pub fn update_system_metrics() {
    let mut sys = SYSTEM_INFO.lock();

    // Refresh CPU and process info (needs time between calls to measure CPU accurately)
    sys.refresh_all();

    // Try to find the miner process specifically
    let mut miner_cpu_usage = 0.0_f32;
    let mut miner_memory_usage = 0_u64;
    let mut found_miner = false;

    for (pid, process) in sys.processes() {
        let process_name = process.name();

        if process_name.contains("miner") {
            miner_cpu_usage = process.cpu_usage();
            miner_memory_usage = process.memory();
            found_miner = true;
            tracing::debug!(
                "Found miner process (PID {}): CPU={:.2}%, Memory={} bytes",
                pid,
                miner_cpu_usage,
                miner_memory_usage
            );
            break;
        }
    }

    if found_miner {
        CPU_USAGE_PERCENT.set(miner_cpu_usage as i64);
        MEMORY_USAGE_BYTES.set(miner_memory_usage as i64);
    } else {
        CPU_USAGE_PERCENT.set(0);
        MEMORY_USAGE_BYTES.set(0);
        tracing::trace!("Miner process not found, metrics set to 0");
    }
}
