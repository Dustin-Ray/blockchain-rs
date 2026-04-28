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

// Global registry for mempool metrics
static MEMPOOL_REGISTRY: Lazy<RwLock<Registry>> = Lazy::new(Default::default);

/// Returns a write lock guard to the mempool registry
pub fn mempool_registry<'a>() -> parking_lot::RwLockWriteGuard<'a, Registry> {
    MEMPOOL_REGISTRY.write()
}

/// Returns a read lock guard to the mempool registry
pub fn mempool_registry_read<'a>() -> parking_lot::RwLockReadGuard<'a, Registry> {
    MEMPOOL_REGISTRY.read()
}

// Mempool capacity and size metrics
pub static MEMPOOL_SIZE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    mempool_registry().register(
        "mempool_size",
        "Current number of transactions in mempool",
        metric.clone(),
    );
    metric
});

pub static MEMPOOL_MAX_SIZE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    mempool_registry().register(
        "mempool_max_size",
        "Maximum number of transactions allowed in mempool",
        metric.clone(),
    );
    metric
});

pub static MEMPOOL_TOTAL_SIZE_BYTES: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    mempool_registry().register(
        "mempool_total_size_bytes",
        "Total size of all transactions in mempool in bytes",
        metric.clone(),
    );
    metric
});

pub static MEMPOOL_USAGE_PERCENT: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    mempool_registry().register(
        "mempool_usage_percent",
        "Percentage of mempool capacity used",
        metric.clone(),
    );
    metric
});

// Transaction operation metrics
pub static MEMPOOL_TRANSACTIONS_ADDED: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    mempool_registry().register(
        "mempool_transactions_added_total",
        "Total number of transactions added to mempool",
        metric.clone(),
    );
    metric
});

pub static MEMPOOL_TRANSACTIONS_REMOVED: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    mempool_registry().register(
        "mempool_transactions_removed_total",
        "Total number of transactions removed from mempool",
        metric.clone(),
    );
    metric
});

pub static MEMPOOL_TRANSACTIONS_EVICTED: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    mempool_registry().register(
        "mempool_transactions_evicted_total",
        "Total number of transactions evicted due to capacity limits",
        metric.clone(),
    );
    metric
});

pub static MEMPOOL_TRANSACTIONS_REJECTED: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    mempool_registry().register(
        "mempool_transactions_rejected_total",
        "Total number of transactions rejected by mempool",
        metric.clone(),
    );
    metric
});

// Fee-related metrics
pub static MEMPOOL_LOWEST_FEE_RATE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    mempool_registry().register(
        "mempool_lowest_fee_rate",
        "Lowest fee rate in mempool (smallest units per byte)",
        metric.clone(),
    );
    metric
});

pub static MEMPOOL_HIGHEST_FEE_RATE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    mempool_registry().register(
        "mempool_highest_fee_rate",
        "Highest fee rate in mempool (smallest units per byte)",
        metric.clone(),
    );
    metric
});

pub static MEMPOOL_TOTAL_FEES: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    mempool_registry().register(
        "mempool_total_fees",
        "Total fees of all transactions in mempool (smallest units)",
        metric.clone(),
    );
    metric
});

pub static MEMPOOL_AVERAGE_FEE_RATE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    mempool_registry().register(
        "mempool_average_fee_rate",
        "Average fee rate in mempool (smallest units per byte)",
        metric.clone(),
    );
    metric
});

// Performance metrics
pub static MEMPOOL_OPERATION_DURATION: Lazy<Histogram> = Lazy::new(|| {
    let metric = Histogram::new(exponential_buckets(0.001, 10.0, 8));
    mempool_registry().register(
        "mempool_operation_duration_seconds",
        "Duration of mempool operations in seconds",
        metric.clone(),
    );
    metric
});

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct MempoolOperationLabel {
    operation: String,
}

pub static MEMPOOL_OPERATION_FAILURES: Lazy<Family<MempoolOperationLabel, Counter>> =
    Lazy::new(|| {
        let metric = Family::default();
        mempool_registry().register(
            "mempool_operation_failures_total",
            "Total number of failed mempool operations by type",
            metric.clone(),
        );
        metric
    });

// Cache performance metrics
pub static MEMPOOL_CACHE_HIT_RATIO: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    mempool_registry().register(
        "mempool_cache_hit_ratio",
        "Cache hit ratio for signature validation (0-100)",
        metric.clone(),
    );
    metric
});

pub static MEMPOOL_CACHE_SIZE: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    mempool_registry().register(
        "mempool_cache_size",
        "Current number of entries in signature validation cache",
        metric.clone(),
    );
    metric
});

// Transaction size distribution metrics
pub static MEMPOOL_TRANSACTION_SIZE_BYTES: Lazy<Histogram> = Lazy::new(|| {
    let metric = Histogram::new(exponential_buckets(100.0, 2.0, 10));
    mempool_registry().register(
        "mempool_transaction_size_bytes",
        "Distribution of transaction sizes in mempool",
        metric.clone(),
    );
    metric
});

// Fee rate distribution metrics
pub static MEMPOOL_FEE_RATE_SAT_PER_BYTE: Lazy<Histogram> = Lazy::new(|| {
    let metric = Histogram::new(exponential_buckets(1.0, 2.0, 12));
    mempool_registry().register(
        "mempool_fee_rate_sat_per_byte",
        "Distribution of fee rates in mempool (smallest units per byte)",
        metric.clone(),
    );
    metric
});

// Age metrics
pub static MEMPOOL_OLDEST_TRANSACTION_AGE_SECONDS: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    mempool_registry().register(
        "mempool_oldest_transaction_age_seconds",
        "Age of oldest transaction in mempool in seconds",
        metric.clone(),
    );
    metric
});

pub static MEMPOOL_AVERAGE_TRANSACTION_AGE_SECONDS: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    mempool_registry().register(
        "mempool_average_transaction_age_seconds",
        "Average age of transactions in mempool in seconds",
        metric.clone(),
    );
    metric
});

// Batch operation metrics
pub static MEMPOOL_BATCH_OPERATIONS: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    mempool_registry().register(
        "mempool_batch_operations_total",
        "Total number of batch operations performed",
        metric.clone(),
    );
    metric
});

pub static MEMPOOL_BATCH_SIZE: Lazy<Histogram> = Lazy::new(|| {
    let metric = Histogram::new(exponential_buckets(1.0, 2.0, 8));
    mempool_registry().register(
        "mempool_batch_size",
        "Distribution of batch operation sizes",
        metric.clone(),
    );
    metric
});

// Helper struct for tracking mempool statistics
#[derive(Debug)]
pub struct MempoolStats {
    pub start_time: Instant,
    pub transactions_added: u64,
    pub transactions_removed: u64,
    pub transactions_evicted: u64,
    pub transactions_rejected: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub batch_operations: u64,
    pub last_update: Instant,
}

impl Default for MempoolStats {
    fn default() -> Self {
        Self::new()
    }
}

impl MempoolStats {
    pub fn new() -> Self {
        Self {
            start_time: Instant::now(),
            transactions_added: 0,
            transactions_removed: 0,
            transactions_evicted: 0,
            transactions_rejected: 0,
            cache_hits: 0,
            cache_misses: 0,
            batch_operations: 0,
            last_update: Instant::now(),
        }
    }

    pub fn transaction_added(&mut self) {
        self.transactions_added += 1;
        MEMPOOL_TRANSACTIONS_ADDED.inc();
    }

    pub fn transaction_removed(&mut self) {
        self.transactions_removed += 1;
        MEMPOOL_TRANSACTIONS_REMOVED.inc();
    }

    pub fn transaction_evicted(&mut self) {
        self.transactions_evicted += 1;
        MEMPOOL_TRANSACTIONS_EVICTED.inc();
    }

    pub fn transaction_rejected(&mut self) {
        self.transactions_rejected += 1;
        MEMPOOL_TRANSACTIONS_REJECTED.inc();
    }

    pub fn cache_hit(&mut self) {
        self.cache_hits += 1;
        self.update_cache_ratio();
    }

    pub fn cache_miss(&mut self) {
        self.cache_misses += 1;
        self.update_cache_ratio();
    }

    pub fn batch_operation(&mut self, batch_size: usize) {
        self.batch_operations += 1;
        MEMPOOL_BATCH_OPERATIONS.inc();
        MEMPOOL_BATCH_SIZE.observe(batch_size as f64);
    }

    fn update_cache_ratio(&self) {
        let total = self.cache_hits + self.cache_misses;
        if total > 0 {
            let ratio = (self.cache_hits as f64 / total as f64) * 100.0;
            MEMPOOL_CACHE_HIT_RATIO.set(ratio as i64);
        }
    }

    pub fn update_uptime(&self) -> f64 {
        self.start_time.elapsed().as_secs() as f64
    }
}

// Helper function to update mempool metrics from mempool state
pub fn update_mempool_metrics<P>(
    mempool: &crate::core::mempool_lmdb::Mempool<P>,
    stats: &MempoolStats,
) {
    let size = mempool.size();
    let max_size = mempool.max_size();
    let total_size_bytes = mempool.get_total_size();

    // Update basic metrics
    MEMPOOL_SIZE.set(size as i64);
    MEMPOOL_MAX_SIZE.set(max_size as i64);
    MEMPOOL_TOTAL_SIZE_BYTES.set(total_size_bytes as i64);

    // Update usage percentage
    if max_size > 0 {
        let usage_percent = (size as f64 / max_size as f64) * 100.0;
        MEMPOOL_USAGE_PERCENT.set(usage_percent as i64);
    }

    // Update fee metrics
    if let Some(lowest_fee) = mempool.get_lowest_fee_rate() {
        MEMPOOL_LOWEST_FEE_RATE.set(lowest_fee as i64);
    }

    if let Some(highest_fee) = mempool.get_highest_fee_rate() {
        MEMPOOL_HIGHEST_FEE_RATE.set(highest_fee as i64);
    }

    // Calculate total fees and average fee rate
    let transactions = mempool.get_all_transactions();
    if !transactions.is_empty() {
        // For metrics, we can't calculate fees without a proper UTXO set
        // This is a limitation of the current metrics implementation
        let total_fees: u64 = 0;
        MEMPOOL_TOTAL_FEES.set(total_fees as i64);

        let total_size: usize = transactions.iter().map(|tx| tx.size()).sum();
        if total_size > 0 {
            let avg_fee_rate = total_fees as f64 / total_size as f64;
            MEMPOOL_AVERAGE_FEE_RATE.set(avg_fee_rate as i64);
        }

        // Update transaction size distribution
        for tx in &transactions {
            MEMPOOL_TRANSACTION_SIZE_BYTES.observe(tx.size() as f64);
        }

        // Update fee rate distribution
        // Note: Fee calculation requires UTXO set access, which is not available in metrics context
        // This is a limitation of the current metrics implementation
        for tx in &transactions {
            let size = tx.size();
            if size > 0 {
                // Use a placeholder fee rate since we can't calculate actual fees
                let fee_rate = 0.0;
                MEMPOOL_FEE_RATE_SAT_PER_BYTE.observe(fee_rate);
            }
        }
    }

    // Update cache metrics
    let cache_size = match mempool.sig_val_cache.lock() {
        Ok(cache) => cache.len(),
        Err(_) => {
            tracing::warn!("Failed to lock signature validation cache for metrics");
            0
        }
    };
    MEMPOOL_CACHE_SIZE.set(cache_size as i64);

    // Update stats
    stats.update_cache_ratio();
}
