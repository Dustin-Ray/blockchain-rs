// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

mod channel;
mod client;
mod url;

mod log_layer;
mod metrics_layer;
mod request;
mod segregation_layer;
mod set_extension_layer;

pub use client::Client;
pub use error::ServerError;

use futures::FutureExt as _;
use log_layer::LogLayer;

use crate::core::blockchain::chain::Blockchain;
use crate::core::blockchain::store_lmdb;
use crate::core::mempool_lmdb::Mempool;
use crate::core::provider::MpoolRpcProvider;
use crate::mining::ProofOfWork;
use crate::signatures::Signature;

pub use reflect::{ApiPaths, Permission, RpcMethod, RpcMethodExt};
pub use request::Request;
use segregation_layer::SegregationLayer;
use set_extension_layer::SetExtensionLayer;
mod error;
mod reflect;
// pub mod types;
pub use methods::*;

/// Protocol or transport-specific error
pub use jsonrpsee::core::ClientError;

/// The macro `callback` will be passed in each type that implements
/// [`RpcMethod`].
///
/// This is a macro because there is no way to abstract the `ARITY` on that
/// trait.
///
/// All methods should be entered here.
#[macro_export]
macro_rules! for_each_rpc_method {
    ($callback:path) => {};
}

use tower_http::compression::CompressionLayer;
use tower_http::sensitive_headers::SetSensitiveRequestHeadersLayer;

#[allow(unused)]
/// All handler definitions.
///
/// Usage guide:
/// ```ignore
/// use crate::rpc::{self, prelude::*};
///
/// let client = rpc::Client::from(..);
/// ChainHead::call(&client, ()).await?;
/// fn foo() -> rpc::ClientError {..}
/// fn bar() -> rpc::ServerError {..}
/// ```
pub mod prelude {
    use super::*;

    pub use reflect::RpcMethodExt as _;

    macro_rules! export {
        ($ty:ty) => {
            pub use $ty;
        };
    }

    for_each_rpc_method!(export);
}

/// All the methods live in their own folder
///
/// # Handling types
/// - If a `struct` or `enum` is only used in the RPC API, it should live in `src/rpc`.
///   - If it is used in only one API vertical (i.e `auth` or `chain`), then it should live
///     in either:
///     - `src/rpc/methods/auth.rs` (if there are only a few).
///     - `src/rpc/methods/auth/types.rs` (if there are so many that they would cause clutter).
///   - If it is used _across_ API verticals, it should live in `src/rpc/types.rs`
///
/// [`JsonSchema`]: schemars::JsonSchema
mod methods {
    pub mod chain;
    pub mod mempool;
    pub mod miner;
    pub mod network;
    // ... other modules can be added here ...
}

use jsonrpsee::{
    server::{stop_channel, RpcModule, RpcServiceBuilder, Server, StopHandle, TowerServiceBuilder},
    Methods,
};
use once_cell::sync::Lazy;
use std::env;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot};
use tower::Service;

use crate::rpc::metrics_layer::MetricsLayer;

pub const DEFAULT_PORT: u16 = 2345;

/// Request timeout read from environment variables
static DEFAULT_REQUEST_TIMEOUT: Lazy<Duration> = Lazy::new(|| {
    env::var("BLOCKCHAIN_RS_RPC_DEFAULT_TIMEOUT")
        .ok()
        .and_then(|it| Duration::from_secs(it.parse().ok()?).into())
        .unwrap_or(Duration::from_secs(60))
});

const MAX_REQUEST_BODY_SIZE: u32 = 64 * 1024 * 1024;
const MAX_RESPONSE_BODY_SIZE: u32 = MAX_REQUEST_BODY_SIZE;

/// Generic notification for tip updates that any component can subscribe to
#[derive(Debug, Clone)]
pub struct TipUpdateNotification {
    pub new_tip_height: u64,
    pub new_tip_hash: [u8; 32],
    pub previous_tip_hash: [u8; 32],
    pub timestamp: u64,
    pub total_work: u128,
}

/// Legacy notification for miners (for backward compatibility)
#[derive(Debug, Clone)]
pub struct NewBlockNotification {
    pub work_id: String,
    pub block_height: u64,
    pub previous_block_hash: [u8; 32],
    pub timestamp: u64,
}

/// This is where you store persistent data, or at least access to stateful
/// data.
pub struct RPCState<S: Signature + Send + Sync + 'static, P: ProofOfWork, DB> {
    pub store: Arc<DB>,
    pub blockchain: Arc<parking_lot::RwLock<Blockchain<S, P>>>,
    pub mempool: Arc<parking_lot::Mutex<Mempool<MpoolRpcProvider<S, P>>>>,
    pub start_time: std::time::Instant,
    pub shutdown_tx: mpsc::Sender<()>,
    pub block_sender: Option<flume::Sender<std::sync::Arc<crate::core::blockchain::block::Block>>>,
    pub tip_update_notifications: broadcast::Sender<TipUpdateNotification>,
    pub miner_notifications: broadcast::Sender<NewBlockNotification>,
    #[allow(clippy::type_complexity)]
    pub block_feedback_sender: mpsc::Sender<(
        std::sync::Arc<crate::core::blockchain::block::Block>,
        oneshot::Sender<Result<(), String>>,
    )>,
    pub is_bootstrap: bool,
    pub network_sender: Option<flume::Sender<crate::networking::NetworkMessage>>,
    pub peer_manager: Arc<crate::networking::libp2p::peer_manager::PeerManager>,
}

impl<S: Signature + Send + Sync + 'static, P: ProofOfWork, DB: store_lmdb::BlockStore>
    RPCState<S, P, DB>
{
    pub fn store(&self) -> &DB {
        &self.store
    }

    pub fn store_owned(&self) -> Arc<DB> {
        self.store.clone()
    }
}

#[derive(Clone)]
struct PerConnection<RpcMiddleware, HttpMiddleware> {
    methods: Methods,
    stop_handle: StopHandle,
    svc_builder: TowerServiceBuilder<RpcMiddleware, HttpMiddleware>,
}

pub async fn start_rpc<S, P, DB>(
    state: RPCState<S, P, DB>,
    rpc_endpoint: SocketAddr,
) -> anyhow::Result<()>
where
    S: Signature + Send + Sync + 'static,
    P: ProofOfWork,
    DB: store_lmdb::BlockStore + Send + Sync + 'static,
{
    let state = Arc::new(state);
    let module = create_module(state.clone());

    let (stop_handle, _server_handle) = stop_channel();

    let per_conn = PerConnection {
        methods: module.into(),
        stop_handle: stop_handle.clone(),
        svc_builder: Server::builder()
            // Default size (10 MiB) is not enough for large RPC methods
            .max_request_body_size(MAX_REQUEST_BODY_SIZE)
            .max_response_body_size(MAX_RESPONSE_BODY_SIZE)
            .to_service_builder(),
    };

    let listener = tokio::net::TcpListener::bind(rpc_endpoint).await?;
    tracing::info!("Ready for RPC connections");
    loop {
        let sock = tokio::select! {
        res = listener.accept() => {
            match res {
              Ok((stream, _remote_addr)) => stream,
              Err(e) => {
                tracing::error!("failed to accept v4 connection: {:?}", e);
                continue;
              }
            }
          }
          _ = per_conn.stop_handle.clone().shutdown() => break,
        };

        let svc = tower::service_fn({
            let per_conn = per_conn.clone();

            move |req| {
                let is_websocket = jsonrpsee::server::ws::is_upgrade_request(&req);
                let PerConnection {
                    methods,
                    stop_handle,
                    svc_builder,
                } = per_conn.clone();
                let http_middleware = tower::ServiceBuilder::new()
                    .layer(CompressionLayer::new())
                    // Mark the `Authorization` request header as sensitive so it doesn't show in logs
                    .layer(SetSensitiveRequestHeadersLayer::new(std::iter::once(
                        http::header::AUTHORIZATION,
                    )));
                // NOTE, the rpc middleware must be initialized here to be able to be created once per connection
                // with data from the connection such as the headers in this example
                let rpc_middleware = RpcServiceBuilder::new()
                    .layer(SetExtensionLayer {
                        path: ApiPaths::from_uri(req.uri()).ok(),
                    })
                    .layer(SegregationLayer)
                    .layer(LogLayer::default())
                    .layer(MetricsLayer::default());

                let mut jsonrpsee_svc = svc_builder
                    .set_http_middleware(http_middleware)
                    .set_rpc_middleware(rpc_middleware)
                    .build(methods, stop_handle);

                if is_websocket {
                    // Utilize the session close future to know when the actual WebSocket
                    // session was closed.
                    let session_close = jsonrpsee_svc.on_session_closed();

                    // A little bit weird API but the response to HTTP request must be returned below
                    // and we spawn a task to register when the session is closed.
                    tokio::spawn(async move {
                        session_close.await;
                        tracing::trace!("Closed WebSocket connection");
                    });

                    async move {
                        tracing::trace!("Opened WebSocket connection");
                        // https://github.com/rust-lang/rust/issues/102211 the error type can't be inferred
                        // to be `Box<dyn std::error::Error + Send + Sync>` so we need to convert it to a concrete type
                        // as workaround.
                        jsonrpsee_svc
                            .call(req)
                            .await
                            .map_err(|e| anyhow::anyhow!("{:?}", e))
                    }
                    .boxed()
                } else {
                    // HTTP.
                    async move {
                        tracing::trace!("Opened HTTP connection");
                        let rp = jsonrpsee_svc.call(req).await;
                        tracing::trace!("Closed HTTP connection");
                        // https://github.com/rust-lang/rust/issues/102211 the error type can't be inferred
                        // to be `Box<dyn std::error::Error + Send + Sync>` so we need to convert it to a concrete type
                        // as workaround.
                        rp.map_err(|e| anyhow::anyhow!("{:?}", e))
                    }
                    .boxed()
                }
            }
        });

        tokio::spawn(jsonrpsee::server::serve_with_graceful_shutdown(
            sock,
            svc,
            stop_handle.clone().shutdown(),
        ));
    }

    Ok(())
}

fn create_module<S, P, DB>(state: Arc<RPCState<S, P, DB>>) -> RpcModule<Arc<RPCState<S, P, DB>>>
where
    S: Signature + Send + Sync + 'static,
    P: ProofOfWork,
    DB: store_lmdb::BlockStore + Send + Sync + 'static,
{
    let mut module = RpcModule::new(state.clone());
    // Register chain methods
    methods::chain::register_chain_methods(&mut module);

    // Only register mining methods for non-bootstrap nodes
    if !state.is_bootstrap {
        methods::miner::register_miner_methods(&mut module);
    } else {
        tracing::debug!("Bootstrap node: Skipping mining method registration - bootstrap nodes don't accept mining submissions");
    }

    // Register mempool methods
    methods::mempool::register_mempool_methods(&mut module);

    // Register network methods
    methods::network::register_network_methods(&mut module);

    for_each_rpc_method!(register);
    module
}

/// If `include` is not [`None`], only methods that are listed will be returned
pub fn openrpc(_path: ApiPaths, _include: Option<&[&str]>) -> openrpc_types::OpenRPC {
    use schemars::r#gen::{SchemaGenerator, SchemaSettings};

    let methods = vec![];
    // spec says draft07
    let mut settings = SchemaSettings::draft07();
    // ..but uses `components`
    settings.definitions_path = String::from("#/components/schemas/");
    let mut generator = SchemaGenerator::new(settings);
    for_each_rpc_method!(callback);
    openrpc_types::OpenRPC {
        methods,
        components: Some(openrpc_types::Components {
            schemas: Some(generator.take_definitions().into_iter().collect()),
            ..Default::default()
        }),
        openrpc: openrpc_types::OPEN_RPC_SPECIFICATION_VERSION,
        info: openrpc_types::Info {
            title: String::from("blockchain-rs"),
            version: env!("CARGO_PKG_VERSION").into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub use crate::rpc::methods::miner::MiningWork;

/// RPC error type
#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    #[error("Channel error: {0}")]
    Channel(String),
    #[error("Client error: {0}")]
    Client(String),
    #[error("Method error: {0}")]
    Method(String),
    #[error("Other RPC error: {0}")]
    Other(String),
}
