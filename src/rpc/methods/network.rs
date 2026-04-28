use crate::core::blockchain::store_lmdb::BlockStore;
use crate::mining::ProofOfWork;
use crate::rpc::RPCState;
use crate::signatures::Signature;
use jsonrpsee::types::ErrorObjectOwned;
use jsonrpsee::RpcModule;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct NetworkInfo {
    pub peer_connections: u32,  // Number of connected peers
    pub num_connections: u32,   // Number of active connections
    pub local_peer_id: String,  // Local peer ID as hex string
    pub network_status: String, // Network status (e.g., "connected", "syncing")
    pub uptime: u64,            // Node uptime in seconds
}

/// Registers the network RPC methods.
pub fn register_network_methods<S, P, DB>(module: &mut RpcModule<Arc<RPCState<S, P, DB>>>)
where
    S: Signature + Send + Sync + 'static,
    P: ProofOfWork,
    DB: BlockStore + Send + Sync + 'static,
{
    // getnetworkinfo - Get network information
    module
        .register_async_method("getnetworkinfo", |_params, ctx, _extensions| async move {
            // Calculate uptime
            let uptime = ctx.start_time.elapsed().as_secs();

            // Get actual peer connection count from metrics
            let peer_count = crate::core::node_metrics::PEER_CONNECTIONS_TOTAL.get() as u32;

            // Get actual local peer ID from the network service if available
            let local_peer_id = if let Some(network_sender) = &ctx.network_sender {
                let (tx, rx) = flume::bounded(1);
                let _ = network_sender.send(crate::networking::NetworkMessage::JSONRPCRequest {
                    method: crate::networking::libp2p::NetRPCMethods::Info(tx),
                });

                // Wait for response with timeout
                match tokio::time::timeout(std::time::Duration::from_secs(1), async move {
                    rx.recv_async().await
                })
                .await
                {
                    Ok(Ok(info)) => info.local_peer_id.to_string(),
                    _ => "unknown".to_string(), // Fallback if network service unavailable
                }
            } else {
                "unknown".to_string() // No network sender available
            };

            let info = NetworkInfo {
                peer_connections: peer_count,
                num_connections: peer_count, // For now, same as peer_connections
                local_peer_id,
                network_status: "connected".to_string(),
                uptime,
            };

            Ok::<NetworkInfo, ErrorObjectOwned>(info)
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register getnetworkinfo method: {}", e);
            panic!("Critical error: failed to register getnetworkinfo method")
        });

    // getpeerinfo - Get information about connected peers (simplified version)
    module
        .register_async_method("getpeerinfo", |_params, _ctx, _extensions| async move {
            // Return empty peer list for now - can be enhanced later
            let peers: Vec<serde_json::Value> = vec![];
            Ok::<Vec<serde_json::Value>, ErrorObjectOwned>(peers)
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register getpeerinfo method: {}", e);
            panic!("Critical error: failed to register getpeerinfo method")
        });
}
