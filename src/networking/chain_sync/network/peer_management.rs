// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT
//! Peer connection and management utilities

use crate::core::blockchain::store_lmdb::BlockStore;
use crate::core::blockchain::store_lmdb::ChainStore;
use crate::core::blockchain::Block;
use crate::networking::chain_sync::network_context::SyncNetworkContext;
use crate::networking::libp2p::hello::HelloRequest;
use crate::networking::{chain_sync::metrics as chain_sync_metrics, libp2p::NetworkEvent};
use chrono::Utc;
use libp2p::PeerId;
use std::sync::Arc;
use std::time::SystemTime;
use tracing::debug;

/// Increment the gossipsub event metrics.
pub fn inc_gossipsub_event_metrics(event: &NetworkEvent) {
    let label = match event {
        NetworkEvent::HelloRequestInbound { .. } => {
            chain_sync_metrics::values::HELLO_REQUEST_INBOUND
        }
        NetworkEvent::HelloResponseOutbound { .. } => {
            chain_sync_metrics::values::HELLO_RESPONSE_OUTBOUND
        }
        NetworkEvent::HelloRequestOutbound => chain_sync_metrics::values::HELLO_REQUEST_OUTBOUND,
        NetworkEvent::HelloResponseInbound { peer_id: _ } => {
            chain_sync_metrics::values::HELLO_RESPONSE_INBOUND
        }
        NetworkEvent::PeerConnected(_) => chain_sync_metrics::values::PEER_CONNECTED,
        NetworkEvent::PeerDisconnected(_) => chain_sync_metrics::values::PEER_DISCONNECTED,
        NetworkEvent::PubsubMessage { message } => match message {
            crate::networking::libp2p::PubsubMessage::Block(_) => {
                chain_sync_metrics::values::PUBSUB_BLOCK
            }
            crate::networking::libp2p::PubsubMessage::Tx(_) => {
                chain_sync_metrics::values::PUBSUB_MESSAGE
            }
        },
        NetworkEvent::ChainExchangeRequestOutbound => {
            chain_sync_metrics::values::CHAIN_EXCHANGE_REQUEST_OUTBOUND
        }
        NetworkEvent::ChainExchangeResponseInbound => {
            chain_sync_metrics::values::CHAIN_EXCHANGE_RESPONSE_INBOUND
        }
        NetworkEvent::ChainExchangeRequestInbound => {
            chain_sync_metrics::values::CHAIN_EXCHANGE_REQUEST_INBOUND
        }
        NetworkEvent::ChainExchangeResponseOutbound => {
            chain_sync_metrics::values::CHAIN_EXCHANGE_RESPONSE_OUTBOUND
        }
    };

    chain_sync_metrics::LIBP2P_MESSAGE_TOTAL
        .get_or_create(&label)
        .inc();
}

/// Keep our peer manager up to date.
pub fn update_peer_info<DB: BlockStore + Sync + Send + 'static>(
    event: &NetworkEvent,
    network: SyncNetworkContext<DB>,
    chain_store: Arc<ChainStore>,
    genesis: &Block,
) {
    match event {
        NetworkEvent::PeerConnected(peer_id) => {
            // Use the raw hash of the genesis block header.
            let genesis_hash: Vec<u8> = genesis.header.hash();

            tokio::task::spawn(handle_peer_connected_event(
                network,
                chain_store,
                *peer_id,
                genesis_hash, // <-- pass bytes, not Cid
            ));
        }
        NetworkEvent::PeerDisconnected(peer_id) => {
            handle_peer_disconnected_event(network, *peer_id);
        }
        _ => {}
    }
}

/// Send a "hello / version" message to brand-new peers and record the result.
async fn handle_peer_connected_event<DB: BlockStore + Sync + Send + 'static>(
    network: SyncNetworkContext<DB>,
    chain_store: Arc<ChainStore>,
    peer_id: PeerId,
    genesis_block_hash: Vec<u8>, // ← bytes, not CID
) {
    // Only run once per peer (brand-new according to the PeerManager).
    if !network.peer_manager().is_peer_new(&peer_id) {
        return;
    }

    // Gather local chain-state
    // Best block = whatever `ChainStore` currently thinks is the head.
    // Don't advertise genesis blocks to prevent genesis block gossip.
    let (best_block_hash, best_block_height) = match chain_store.get_best_block_hash() {
        Some(h) => {
            if let Some(b) = chain_store.get_block(&h) {
                if b.header.height == 0 {
                    // We only have genesis - don't advertise any blocks to prevent genesis block gossip
                    (Vec::new(), 0)
                } else {
                    // We have blocks beyond genesis - advertise our best
                    (h, b.header.height)
                }
            } else {
                // index inconsistency – don't advertise any blocks
                (Vec::new(), 0)
            }
        }
        None => {
            // Fresh node: don't advertise any blocks
            (Vec::new(), 0)
        }
    };

    // Build HelloRequest
    let request = HelloRequest {
        best_block_hash,
        best_block_height,

        genesis_block_hash: genesis_block_hash.clone(),

        // The rest are informational; keep them simple for now.
        chain_id: "blockchain-rs-devnet".into(),
        version: 1,
        local_services: 0, // no special service flags yet
        timestamp: Utc::now().timestamp(),
        addr_you: String::new(), // libp2p already knows multiaddrs
        addr_me: String::new(),
        subver: "/blockchain-rs:0.1.0/".into(),
        relay: true,
    };

    // Send, time, and update peer score
    // Sending hello request to peer
    let (peer_id, sent_at, response) = match network.hello_request(peer_id, request).await {
        Ok(res) => res,
        Err(e) => {
            debug!("Hello request failed: {e}");
            return;
        }
    };
    // Hello response received

    let round_trip = SystemTime::now()
        .duration_since(sent_at)
        .unwrap_or_default();

    if response.is_some() {
        network.peer_manager().log_success(&peer_id, round_trip);
    } else {
        network.peer_manager().log_failure(&peer_id, round_trip);
    }
}

fn handle_peer_disconnected_event<DB: BlockStore + Sync + Send + 'static>(
    network: SyncNetworkContext<DB>,
    peer_id: PeerId,
) {
    network.peer_manager().remove_peer(&peer_id);
    network.peer_manager().unmark_peer_bad(&peer_id);
}
