// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

pub mod db;

// use crate::db::DBStatistics;
use axum::{http::StatusCode, response::IntoResponse, routing::get, Router};
use once_cell::sync::Lazy;
use parking_lot::{RwLock, RwLockWriteGuard};
use prometheus_client::{
    encoding::EncodeLabelSet,
    metrics::{
        counter::Counter,
        family::Family,
        histogram::{exponential_buckets, Histogram},
    },
};
use std::sync::Arc;
use std::{path::PathBuf, time::Instant};
use tokio::net::TcpListener;
use tower_http::compression::CompressionLayer;
use tracing::warn;

static DEFAULT_REGISTRY: Lazy<RwLock<prometheus_client::registry::Registry>> =
    Lazy::new(Default::default);

pub fn default_registry<'a>() -> RwLockWriteGuard<'a, prometheus_client::registry::Registry> {
    DEFAULT_REGISTRY.write()
}

pub static LRU_CACHE_HIT: Lazy<Family<KindLabel, Counter>> = Lazy::new(|| {
    let metric = Family::default();
    DEFAULT_REGISTRY
        .write()
        .register("lru_cache_hit", "Stats of lru cache hit", metric.clone());
    metric
});
pub static LRU_CACHE_MISS: Lazy<Family<KindLabel, Counter>> = Lazy::new(|| {
    let metric = Family::default();
    DEFAULT_REGISTRY
        .write()
        .register("lru_cache_miss", "Stats of lru cache miss", metric.clone());
    metric
});

pub static RPC_METHOD_FAILURE: Lazy<Family<RpcMethodLabel, Counter>> = Lazy::new(|| {
    let metric = Family::default();
    DEFAULT_REGISTRY.write().register(
        "rpc_method_failure",
        "Number of failed RPC calls",
        metric.clone(),
    );
    metric
});

pub static RPC_METHOD_TIME: Lazy<Family<RpcMethodLabel, Histogram>> = Lazy::new(|| {
    let metric = Family::<RpcMethodLabel, Histogram>::new_with_constructor(|| {
        // Histogram with 5 buckets starting from 0.1ms going to 1s, each bucket 10 times as big as the last.
        Histogram::new(exponential_buckets(0.1, 10., 5))
    });
    default_registry().register(
        "rpc_processing_time",
        "Duration of RPC method call in milliseconds",
        metric.clone(),
    );
    metric
});

pub async fn init_prometheus<DB>(
    prometheus_listener: TcpListener,
    db_directory: PathBuf,
    db: Arc<DB>,
) -> anyhow::Result<()>
where
    DB: Send + Sync + 'static,
{
    // Add the process collector to the registry
    if let Err(err) =
        kubert_prometheus_process::register(default_registry().sub_registry_with_prefix("process"))
    {
        warn!("Failed to register process metrics: {err}");
    }

    DEFAULT_REGISTRY.write().register_collector(Box::new(
        crate::core::utils::version::VersionCollector::new(),
    ));
    DEFAULT_REGISTRY
        .write()
        .register_collector(Box::new(db::DBCollector::new(db_directory)));

    // Register node metrics with the default registry
    register_node_metrics_with_default_registry();

    // Register mempool metrics - we'll register them individually instead of iterating
    // The mempool metrics are already registered in their own registry

    // Register node metrics - we'll register them individually instead of iterating
    // The node metrics are already registered in their own registry

    // Create an configure HTTP server
    let app = Router::new()
        .route("/metrics", get(collect_prometheus_metrics))
        .route("/stats/db", get(collect_db_metrics::<DB>))
        .layer(CompressionLayer::new())
        .with_state(db);

    // Wait for server to exit
    Ok(axum::serve(prometheus_listener, app.into_make_service()).await?)
}

async fn collect_prometheus_metrics() -> impl IntoResponse {
    let mut metrics = String::new();
    match prometheus_client::encoding::text::encode(&mut metrics, &DEFAULT_REGISTRY.read()) {
        Ok(()) => {}
        Err(e) => warn!("{e}"),
    };

    (
        StatusCode::OK,
        [("content-type", "text/plain; charset=utf-8")],
        metrics,
    )
}

async fn collect_db_metrics<DB>(
    axum::extract::State(_db): axum::extract::State<Arc<DB>>,
) -> impl IntoResponse {
    let mut metrics = "# DB statistics:\n".to_owned();

    // metrics.push_str("Not enabled. Set enable_statistics to true in config and restart daemon");
    metrics.push_str("Not implemented, need something akin to DBStatistics Trait");

    (
        StatusCode::OK,
        [("content-type", "text/plain; charset=utf-8")],
        metrics,
    )
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct RpcMethodLabel {
    pub method: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct KindLabel {
    kind: &'static str,
}

impl KindLabel {
    pub const fn new(kind: &'static str) -> Self {
        Self { kind }
    }
}

pub mod values {
    use super::KindLabel;

    /// `BlockCache`.
    pub const BLOCK: KindLabel = KindLabel::new("block");
    /// block cache in state manager
    pub const STATE_MANAGER_BLOCK: KindLabel = KindLabel::new("sm_block");
}

pub fn default_histogram() -> Histogram {
    // Default values from go client(https://github.com/prometheus/client_golang/blob/5d584e2717ef525673736d72cd1d12e304f243d7/prometheus/histogram.go#L68)
    Histogram::new(
        [
            0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
        ]
        .into_iter(),
    )
}

pub struct HistogramTimer<'a> {
    histogram: &'a Histogram,
    start: Instant,
}

impl Drop for HistogramTimer<'_> {
    fn drop(&mut self) {
        let duration = Instant::now() - self.start;
        self.histogram.observe(duration.as_secs_f64());
    }
}

pub trait HistogramTimerExt {
    fn start_timer(&self) -> HistogramTimer<'_>;
}

impl HistogramTimerExt for Histogram {
    fn start_timer(&self) -> HistogramTimer<'_> {
        HistogramTimer {
            histogram: self,
            start: Instant::now(),
        }
    }
}

/// Register node metrics with the default registry
fn register_node_metrics_with_default_registry() {
    use crate::core::node_metrics::*;

    // Register all the blockchain state metrics
    default_registry().register(
        "blockchain_height",
        "Current blockchain height",
        BLOCKCHAIN_HEIGHT.clone(),
    );

    default_registry().register(
        "blockchain_difficulty",
        "Current blockchain difficulty",
        BLOCKCHAIN_DIFFICULTY.clone(),
    );

    default_registry().register(
        "utxo_set_size",
        "Number of UTXOs in the UTXO set",
        UTXO_SET_SIZE.clone(),
    );

    default_registry().register(
        "utxo_set_size_bytes",
        "Total size of UTXO set in bytes",
        UTXO_SET_SIZE_BYTES.clone(),
    );

    default_registry().register(
        "circulating_supply",
        "Total circulating supply in coins",
        CIRCULATING_SUPPLY.clone(),
    );

    default_registry().register(
        "current_block_reward",
        "Current block reward in coins",
        CURRENT_BLOCK_REWARD.clone(),
    );

    default_registry().register(
        "peer_connections_total",
        "Total number of connected peers",
        PEER_CONNECTIONS_TOTAL.clone(),
    );

    default_registry().register(
        "peer_discovery_known_nodes",
        "Total number of known nodes in peer discovery",
        PEER_DISCOVERY_KNOWN_NODES.clone(),
    );

    default_registry().register(
        "node_uptime_seconds",
        "Node uptime in seconds since start",
        NODE_UPTIME_SECONDS.clone(),
    );

    default_registry().register(
        "chain_sync_status",
        "Chain sync status (1 = synced, 0 = syncing)",
        CHAIN_SYNC_STATUS.clone(),
    );

    default_registry().register(
        "chain_sync_progress_percent",
        "Chain sync progress as percentage (0-100)",
        CHAIN_SYNC_PROGRESS.clone(),
    );

    default_registry().register(
        "rpc_requests_total",
        "Total number of RPC requests",
        RPC_REQUESTS_TOTAL.clone(),
    );

    // Register mempool metrics
    register_mempool_metrics_with_default_registry();
}

/// Register mempool metrics with the default registry
fn register_mempool_metrics_with_default_registry() {
    use crate::core::mempool_metrics::*;

    default_registry().register(
        "mempool_size",
        "Current number of transactions in mempool",
        MEMPOOL_SIZE.clone(),
    );

    default_registry().register(
        "mempool_total_size_bytes",
        "Total size of all transactions in mempool in bytes",
        MEMPOOL_TOTAL_SIZE_BYTES.clone(),
    );

    default_registry().register(
        "mempool_usage_percent",
        "Percentage of mempool capacity used",
        MEMPOOL_USAGE_PERCENT.clone(),
    );

    default_registry().register(
        "mempool_transactions_added_total",
        "Total number of transactions added to mempool",
        MEMPOOL_TRANSACTIONS_ADDED.clone(),
    );

    default_registry().register(
        "mempool_transactions_removed_total",
        "Total number of transactions removed from mempool",
        MEMPOOL_TRANSACTIONS_REMOVED.clone(),
    );
}

/// Metrics error type
#[derive(Debug, thiserror::Error)]
pub enum MetricsError {
    #[error("Database error: {0}")]
    Database(String),
    #[error("Collection error: {0}")]
    Collection(String),
    #[error("Other metrics error: {0}")]
    Other(String),
}
