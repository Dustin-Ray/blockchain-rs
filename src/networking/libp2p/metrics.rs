use axum::{http::StatusCode, response::IntoResponse, routing::get, Router};
use once_cell::sync::Lazy;
use parking_lot::{RwLock, RwLockReadGuard, RwLockWriteGuard};
use prometheus_client::{
    collector::Collector,
    encoding::{text::encode, DescriptorEncoder, EncodeLabelSet, EncodeMetric},
    metrics::{
        counter::Counter,
        family::Family,
        gauge::Gauge,
        histogram::{exponential_buckets, Histogram},
    },
    registry::Registry,
};
use std::{fmt, path::PathBuf, time::Instant};
use tokio::net::TcpListener;
use tower_http::compression::CompressionLayer;
use tracing::{error, warn};

/// A label struct for Prometheus metrics indicating the 'kind' or category
/// of the metric (e.g., "hello_request_table", "cx_request_table").
#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct KindLabel {
    kind: &'static str,
}

impl KindLabel {
    /// Const constructor for a new `KindLabel`.
    pub const fn new(kind: &'static str) -> Self {
        Self { kind }
    }
}

// -----------------
// Default registry
// -----------------

/// A global, lazily-initialized Prometheus registry, wrapped in an RwLock
/// so we can add collectors or read metrics concurrently.
static DEFAULT_REGISTRY: Lazy<RwLock<Registry>> = Lazy::new(Default::default);

/// Returns a **write** lock guard to the registry,
/// allowing new metrics or collectors to be registered.
pub fn default_registry<'a>() -> RwLockWriteGuard<'a, Registry> {
    DEFAULT_REGISTRY.write()
}

/// Returns a **read** lock guard to the registry,
/// allowing safe read-only usage (like encoding metrics).
pub fn default_registry_read<'a>() -> RwLockReadGuard<'a, Registry> {
    DEFAULT_REGISTRY.read()
}

// -----------------
// Basic counters/gauges
// -----------------

/// Typically for the node’s P2P stats.
pub static PEER_FAILURE_TOTAL: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    default_registry().register(
        "peer_failure_total",
        "Total number of failed peer requests",
        metric.clone(),
    );
    metric
});

pub static FULL_PEERS: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    default_registry().register(
        "full_peers",
        "Number of healthy peers recognized by the node",
        metric.clone(),
    );
    metric
});

pub static BAD_PEERS: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    default_registry().register(
        "bad_peers",
        "Number of bad peers recognized by the node",
        metric.clone(),
    );
    metric
});

/// To track specific categories with a label:
///
///
/// pub static NETWORK_CONTAINER_CAPACITIES: Lazy<Family<KindLabel, Gauge>> = Lazy::new(|| {
///     let metric = Family::default();
///     default_registry().register(
///         "network_container_capacities",
///         "Capacity for each container",
///         metric.clone(),
///     );
///     metric
/// });
///
/// // Then use it:
/// NETWORK_CONTAINER_CAPACITIES
///     .get_or_create(&KindLabel::new("hello_request_table"))
///     .set(123);
///

// Example for labeling RPC method calls:
#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct RpcMethodLabel {
    pub method: String,
}

pub static RPC_METHOD_FAILURE: Lazy<Family<RpcMethodLabel, Counter>> = Lazy::new(|| {
    let metric = Family::default();
    default_registry().register(
        "rpc_method_failure",
        "Number of failed RPC calls",
        metric.clone(),
    );
    metric
});

pub static RPC_METHOD_TIME: Lazy<Family<RpcMethodLabel, Histogram>> = Lazy::new(|| {
    let metric = Family::<RpcMethodLabel, Histogram>::new_with_constructor(|| {
        // histogram with 5 buckets, from 0.1 ms → 1s
        Histogram::new(exponential_buckets(0.1, 10., 5))
    });
    default_registry().register(
        "rpc_processing_time",
        "Duration of RPC method call in milliseconds",
        metric.clone(),
    );
    metric
});

// -----------------
// Database metrics collector
// -----------------

/// Collects the size of a given directory (the database path) and exports
/// it as a gauge metric.
#[derive(Debug)]
pub struct DBCollector {
    db_directory: PathBuf,
    db_size: Gauge,
}

impl DBCollector {
    pub fn new(db_directory: PathBuf) -> Self {
        Self {
            db_directory,
            db_size: Gauge::default(),
        }
    }
}

impl Collector for DBCollector {
    fn encode(&self, mut encoder: DescriptorEncoder) -> Result<(), fmt::Error> {
        // measure dir size
        let db_size = match fs_extra::dir::get_size(&self.db_directory) {
            Ok(sz) => sz,
            Err(e) => {
                error!("Calculating DB size for metrics failed: {:?}", e);
                0
            }
        };
        self.db_size.set(db_size as i64);

        // describe metric
        let metric_encoder = encoder.encode_descriptor(
            "node_db_size_bytes", // renamed from legacy name
            "Size of node database in bytes",
            None,
            self.db_size.metric_type(),
        )?;
        // encode value
        self.db_size.encode(metric_encoder)?;

        Ok(())
    }
}

// -----------------
// Start metrics HTTP server
// -----------------

/// Start a small HTTP server exposing `/metrics`.
///
/// `db_directory` is used by `DBCollector` to measure DB size
pub async fn init_prometheus(
    prometheus_listener: TcpListener,
    db_directory: PathBuf,
) -> anyhow::Result<()> {
    // Register DBCollector to measure DB size
    default_registry().register_collector(Box::new(DBCollector::new(db_directory)));

    // CPU/memory usage via `kubert_prometheus_process`:
    // if let Err(err) = kubert_prometheus_process::register(default_registry().sub_registry_with_prefix("process")) {
    //     warn!("Failed to register process metrics: {err}");
    // }

    let app = Router::new()
        .route("/metrics", get(collect_prometheus_metrics))
        .layer(CompressionLayer::new());

    // Serve
    axum::serve(prometheus_listener, app.into_make_service()).await?;
    Ok(())
}

async fn collect_prometheus_metrics() -> impl IntoResponse {
    let mut out = String::new();

    // Acquire a read lock on the registry so we can safely encode metrics
    let reg_guard = default_registry_read();

    match encode(&mut out, &reg_guard) {
        Ok(()) => {}
        Err(e) => warn!("Error encoding metrics: {e}"),
    };

    // reg_guard drops automatically here

    (
        StatusCode::OK,
        [("content-type", "text/plain; charset=utf-8")],
        out,
    )
}

// -----------------
// Extra Helpers
// -----------------

/// Example: a default histogram for time measurements (like request latencies).
pub fn default_histogram() -> Histogram {
    Histogram::new(
        [
            0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
        ]
        .into_iter(),
    )
}

/// Times how long a scope (or function) takes, then records it in a `Histogram`.
pub struct HistogramTimer<'a> {
    histogram: &'a Histogram,
    start: Instant,
}

impl Drop for HistogramTimer<'_> {
    fn drop(&mut self) {
        let duration = Instant::now().duration_since(self.start);
        self.histogram.observe(duration.as_secs_f64());
    }
}

/// Extension trait to easily create a timer for a histogram.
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
