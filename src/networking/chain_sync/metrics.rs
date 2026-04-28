use crate::libp2p::metrics;
use once_cell::sync::Lazy;
use prometheus_client::{
    encoding::{EncodeLabelKey, EncodeLabelSet, EncodeLabelValue, LabelSetEncoder},
    metrics::{counter::Counter, family::Family, gauge::Gauge, histogram::Histogram},
};

pub static BLOCK_PROCESSING_TIME: Lazy<Histogram> = Lazy::new(|| {
    let metric = crate::libp2p::metrics::default_histogram();
    metrics::default_registry().register(
        "block_processing_time",
        "Duration of routine which processes Blocks to include them in the store",
        metric.clone(),
    );
    metric
});
pub static BLOCK_VALIDATION_TIME: Lazy<Histogram> = Lazy::new(|| {
    let metric = metrics::default_histogram();
    metrics::default_registry().register(
        "block_validation_time",
        "Duration of routine which validate blocks with no cache hit",
        metric.clone(),
    );
    metric
});
pub static LIBP2P_MESSAGE_TOTAL: Lazy<Family<Libp2pMessageKindLabel, Counter>> = Lazy::new(|| {
    let metric = Family::default();
    metrics::default_registry().register(
        "libp2p_messsage_total",
        "Total number of libp2p messages by type",
        metric.clone(),
    );
    metric
});
pub static INVALID_BLOCK_TOTAL: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    metrics::default_registry().register(
        "invalid_block_total",
        "Total number of invalid blocks received over gossipsub",
        metric.clone(),
    );
    metric
});
pub static HEAD_HEIGHT: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    metrics::default_registry().register(
        "head_epoch",
        "Latest epoch synchronized to the node",
        metric.clone(),
    );
    metric
});

pub static SYNC_STUCK_DETECTED: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    metrics::default_registry().register(
        "sync_stuck_detected_total",
        "Total number of times stuck sync was detected",
        metric.clone(),
    );
    metric
});

pub static SYNC_RECOVERY_ATTEMPTS: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    metrics::default_registry().register(
        "sync_recovery_attempts_total",
        "Total number of sync recovery attempts",
        metric.clone(),
    );
    metric
});

pub static SYNC_UNSTUCK_SUCCESS: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    metrics::default_registry().register(
        "sync_unstuck_success_total",
        "Total number of successful sync recoveries",
        metric.clone(),
    );
    metric
});

pub static CHAIN_EXCHANGE_TIMEOUT: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    metrics::default_registry().register(
        "chain_exchange_timeout_ms",
        "Current adaptive timeout for chain exchange operations in milliseconds",
        metric.clone(),
    );
    metric
});

pub static CHAIN_EXCHANGE_TIMEOUT_ADJUSTED: Lazy<Counter> = Lazy::new(|| {
    let metric = Counter::default();
    metrics::default_registry().register(
        "chain_exchange_timeout_adjusted_total",
        "Total number of times chain exchange timeout was adjusted",
        metric.clone(),
    );
    metric
});

pub static TIME_SINCE_LAST_SYNC_PROGRESS: Lazy<Gauge> = Lazy::new(|| {
    let metric = Gauge::default();
    metrics::default_registry().register(
        "time_since_last_sync_progress_seconds",
        "Time in seconds since last sync progress was made",
        metric.clone(),
    );
    metric
});

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Libp2pMessageKindLabel(&'static str);

impl Libp2pMessageKindLabel {
    pub const fn new(kind: &'static str) -> Self {
        Self(kind)
    }
}

impl EncodeLabelSet for Libp2pMessageKindLabel {
    fn encode(&self, mut encoder: LabelSetEncoder) -> Result<(), std::fmt::Error> {
        let mut label_encoder = encoder.encode_label();
        let mut label_key_encoder = label_encoder.encode_label_key()?;
        EncodeLabelKey::encode(&"libp2p_message_kind", &mut label_key_encoder)?;
        let mut label_value_encoder = label_key_encoder.encode_label_value()?;
        EncodeLabelValue::encode(&self.0, &mut label_value_encoder)?;
        label_value_encoder.finish()
    }
}

pub mod values {
    use super::Libp2pMessageKindLabel;

    // libp2p_message_total
    pub const HELLO_REQUEST_INBOUND: Libp2pMessageKindLabel =
        Libp2pMessageKindLabel::new("hello_request_in");
    pub const HELLO_RESPONSE_OUTBOUND: Libp2pMessageKindLabel =
        Libp2pMessageKindLabel::new("hello_response_out");
    pub const HELLO_REQUEST_OUTBOUND: Libp2pMessageKindLabel =
        Libp2pMessageKindLabel::new("hello_request_out");
    pub const HELLO_RESPONSE_INBOUND: Libp2pMessageKindLabel =
        Libp2pMessageKindLabel::new("hello_response_in");
    pub const PEER_CONNECTED: Libp2pMessageKindLabel =
        Libp2pMessageKindLabel::new("peer_connected");
    pub const PEER_DISCONNECTED: Libp2pMessageKindLabel =
        Libp2pMessageKindLabel::new("peer_disconnected");
    pub const PUBSUB_BLOCK: Libp2pMessageKindLabel =
        Libp2pMessageKindLabel::new("pubsub_message_block");
    pub const PUBSUB_MESSAGE: Libp2pMessageKindLabel =
        Libp2pMessageKindLabel::new("pubsub_message_message");
    pub const CHAIN_EXCHANGE_REQUEST_OUTBOUND: Libp2pMessageKindLabel =
        Libp2pMessageKindLabel::new("chain_exchange_request_out");
    pub const CHAIN_EXCHANGE_RESPONSE_INBOUND: Libp2pMessageKindLabel =
        Libp2pMessageKindLabel::new("chain_exchange_response_in");
    pub const CHAIN_EXCHANGE_REQUEST_INBOUND: Libp2pMessageKindLabel =
        Libp2pMessageKindLabel::new("chain_exchange_request_in");
    pub const CHAIN_EXCHANGE_RESPONSE_OUTBOUND: Libp2pMessageKindLabel =
        Libp2pMessageKindLabel::new("chain_exchange_response_out");
}
