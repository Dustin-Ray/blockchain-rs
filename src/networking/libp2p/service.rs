// Originally derived from ChainSafe Systems code (Apache-2.0/MIT):

// Adapted for the blockchain-rs project in 2025
//
// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

use std::{sync::Arc, time::Duration};

use crate::libp2p::metrics::default_registry;

use ahash::{HashMap, HashSet};
use anyhow::Context as _;
use flume::Sender;
use futures::{select, stream::StreamExt as _};

use crate::core::blockchain::store_lmdb::ChainStore;
use crate::core::blockchain::Block;
use crate::core::transactions::transaction::Transaction;
pub use libp2p::gossipsub::{IdentTopic, Topic};
use libp2p::{
    autonat::NatStatus,
    connection_limits::Exceeded,
    core::Multiaddr,
    gossipsub, identify,
    identity::Keypair,
    metrics::{Metrics, Recorder},
    multiaddr::Protocol,
    noise, ping, request_response,
    swarm::{DialError, SwarmEvent},
    tcp, yamux, PeerId, Swarm, SwarmBuilder,
};
use tokio_stream::wrappers::IntervalStream;
use tracing::{debug, error, trace, warn};

use super::{
    chain_exchange::{make_chain_exchange_response, ChainExchangeRequest, ChainExchangeResponse},
    discovery::{DerivedDiscoveryBehaviourEvent, PeerInfo},
    ChainBehaviour, ChainBehaviourEvent, Libp2pConfig,
};
use crate::libp2p::{
    chain_exchange::ChainExchangeBehaviour,
    discovery::DiscoveryEvent,
    hello::{HelloBehaviour, HelloRequest, HelloResponse},
    rpc::RequestResponseError,
    PeerManager, PeerOperation,
};

pub(in crate::networking::libp2p) mod metrics {
    use once_cell::sync::Lazy;
    use prometheus_client::metrics::{family::Family, gauge::Gauge};

    use crate::libp2p::metrics::{default_registry, KindLabel};

    pub static NETWORK_CONTAINER_CAPACITIES: Lazy<Family<KindLabel, Gauge>> = {
        Lazy::new(|| {
            let metric = Family::default();
            default_registry().register(
                "network_container_capacities",
                "Capacity for each container",
                metric.clone(),
            );
            metric
        })
    };

    pub mod values {
        use crate::libp2p::metrics::KindLabel;

        pub const HELLO_REQUEST_TABLE: KindLabel = KindLabel::new("hello_request_table");
        pub const CHAIN_EXCHANGE_REQUEST_TABLE: KindLabel = KindLabel::new("cx_request_table");
    }
}

/// `Gossipsub` blocks topic identifier.
pub const PUBSUB_BLOCK_STR: &str = "/blockchain-rs/blocks";
/// `Gossipsub` messages topic identifier.
pub const PUBSUB_MSG_STR: &str = "/blockchain-rs/msgs";

const PUBSUB_TOPICS: [&str; 2] = [PUBSUB_BLOCK_STR, PUBSUB_MSG_STR];

pub const BITSWAP_TIMEOUT: Duration = Duration::from_secs(30);

/// Events emitted by this Service.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum NetworkEvent {
    PubsubMessage {
        message: PubsubMessage,
    },
    HelloRequestInbound {
        peer: PeerId,
        request: HelloRequest,
    },
    HelloResponseOutbound {
        source: PeerId,
        request: HelloRequest,
    },
    HelloRequestOutbound,
    HelloResponseInbound {
        peer_id: PeerId,
    },
    ChainExchangeRequestOutbound,
    ChainExchangeResponseInbound,
    ChainExchangeRequestInbound,
    ChainExchangeResponseOutbound,
    PeerConnected(PeerId),
    PeerDisconnected(PeerId),
}

pub trait FlumeSenderExt<T> {
    fn send_or_warn(&self, item: T);
}

impl<T> FlumeSenderExt<T> for Sender<T> {
    fn send_or_warn(&self, item: T) {
        if let Err(e) = self.send(item) {
            warn!("Failed to send via flume: {e}");
        }
    }
}

/// Message types that can come over `GossipSub`
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum PubsubMessage {
    Block(Block),
    Tx(Transaction),
}
/// Messages into the service to handle.
#[derive(Debug)]
pub enum NetworkMessage {
    PubsubMessage {
        topic: IdentTopic,
        message: Vec<u8>,
    },
    ChainExchangeRequest {
        peer_id: PeerId,
        request: ChainExchangeRequest,
        response_channel: flume::Sender<Result<ChainExchangeResponse, RequestResponseError>>,
    },
    HelloRequest {
        peer_id: PeerId,
        request: HelloRequest,
        response_channel: flume::Sender<HelloResponse>,
    },
    JSONRPCRequest {
        method: NetRPCMethods,
    },
}

#[derive(Debug, Clone)]
pub struct NetInfoResult {
    pub local_peer_id: PeerId,
    /// Number of active connections in the libp2p swarm
    pub num_connections: u32,
    /// Number of connected peers (some might be ephemeral)
    pub num_peers: usize,
}

/// Network RPC API methods used to gather data from libp2p node.
#[derive(Debug)]
pub enum NetRPCMethods {
    AddrsListen(flume::Sender<(PeerId, HashSet<Multiaddr>)>),
    Peer(flume::Sender<Option<HashSet<Multiaddr>>>, PeerId),
    Peers(flume::Sender<HashMap<PeerId, HashSet<Multiaddr>>>),
    ProtectPeer(flume::Sender<()>, HashSet<PeerId>),
    UnprotectPeer(flume::Sender<()>, HashSet<PeerId>),
    ListProtectedPeers(flume::Sender<HashSet<PeerId>>),
    Info(flume::Sender<NetInfoResult>),
    Connect(flume::Sender<bool>, PeerId, HashSet<Multiaddr>),
    Disconnect(flume::Sender<()>, PeerId),
    AgentVersion(flume::Sender<Option<String>>, PeerId),
    AutoNATStatus(flume::Sender<NatStatus>),
}

/// The `Libp2pService` listens to events from the libp2p swarm.
pub struct Libp2pService {
    swarm: Swarm<ChainBehaviour>,
    bootstrap_peers: HashMap<PeerId, Multiaddr>,
    bootstrap_retry_state: HashMap<PeerId, BootstrapRetryState>,
    cs: Arc<ChainStore>,
    peer_manager: Arc<PeerManager>,
    network_receiver_in: flume::Receiver<NetworkMessage>,
    network_sender_in: Sender<NetworkMessage>,
    network_receiver_out: flume::Receiver<NetworkEvent>,
    network_sender_out: Sender<NetworkEvent>,
    network_name: String,
    genesis_cid: Vec<u8>,
    is_bootstrap: bool,
}

#[derive(Debug, Clone)]
struct BootstrapRetryState {
    retry_count: u32,
    next_retry_at: tokio::time::Instant,
}

impl Libp2pService {
    // A helper to get mutable access to the chain exchange behaviour
    pub fn chain_exchange_mut(&mut self) -> &mut ChainExchangeBehaviour {
        &mut self.swarm.behaviour_mut().chain_exchange
    }

    pub async fn new(
        config: Libp2pConfig,
        cs: Arc<ChainStore>,
        peer_manager: Arc<PeerManager>,
        net_keypair: Keypair,
        network_name: &str,
        genesis_cid: Vec<u8>,
    ) -> anyhow::Result<Self> {
        let (_network_sender_in, network_receiver_in) = flume::unbounded();
        let (network_sender_out, _network_receiver_out) = flume::unbounded();

        Self::new_with_channels(
            config,
            cs,
            peer_manager,
            net_keypair,
            network_name,
            genesis_cid,
            network_receiver_in,
            network_sender_out,
            false, // Default to non-bootstrap
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn new_with_channels(
        config: Libp2pConfig,
        cs: Arc<ChainStore>,
        peer_manager: Arc<PeerManager>,
        net_keypair: Keypair,
        network_name: &str,
        genesis_cid: Vec<u8>,
        network_receiver_in: flume::Receiver<NetworkMessage>,
        network_sender_out: Sender<NetworkEvent>,
        is_bootstrap: bool,
    ) -> anyhow::Result<Self> {
        let behaviour =
            ChainBehaviour::new(&net_keypair, &config, network_name, peer_manager.clone()).await?;
        let mut swarm = SwarmBuilder::with_existing_identity(net_keypair)
            .with_tokio()
            .with_tcp(
                tcp::Config::default().nodelay(true),
                noise::Config::new,
                yamux::Config::default,
            )?
            .with_quic()
            .with_dns()?
            .with_bandwidth_metrics(&mut default_registry())
            .with_behaviour(|_| behaviour)?
            .with_swarm_config(|config| {
                config
                    .with_notify_handler_buffer_size(
                        std::num::NonZeroUsize::new(20).expect("Not zero"),
                    )
                    .with_per_connection_event_buffer_size(64)
                    .with_idle_connection_timeout(Duration::from_secs(60 * 10))
            })
            .build();

        // Subscribe to gossipsub topics with the network name suffix
        // Bootstrap nodes need to subscribe to topics for peer discovery, but won't process content
        for topic in PUBSUB_TOPICS.iter() {
            let t = Topic::new(format!("{topic}/{network_name}"));
            if is_bootstrap {
                debug!(
                    "Bootstrap node: Subscribing to gossipsub topic for peer discovery: {}",
                    t
                );
            } else {
                debug!("Subscribing to gossipsub topic: {}", t);
            }
            swarm
                .behaviour_mut()
                .subscribe(&t)
                .with_context(|| format!("Failed to subscribe gossipsub topic {t}"))?;
            debug!("Successfully subscribed to topic: {}", t);
        }

        debug!("Network name for pubsub: {}", network_name);

        // Use the provided network channels instead of creating new ones
        // network_receiver_in and network_sender_out are passed as parameters

        // Hint at the multihash which has to go in the `/p2p/<multihash>` part of the
        // peer's multiaddress. Useful if others want to use this node to bootstrap
        // from.
        debug!("p2p network peer id: {}", swarm.local_peer_id());

        // Listen on network endpoints before being detached and connecting to any peers.
        for addr in &config.listening_multiaddrs {
            match swarm.listen_on(addr.clone()) {
                Ok(id) => loop {
                    if let SwarmEvent::NewListenAddr {
                        address,
                        listener_id,
                    } = swarm.select_next_some().await
                    {
                        if id == listener_id {
                            debug!("p2p peer is now listening on: {address}");
                            break;
                        }
                    }
                },
                Err(err) => error!("Fail to listen on {addr}: {err}"),
            }
        }

        if swarm.listeners().count() == 0 {
            anyhow::bail!("p2p peer failed to listen on any network endpoints");
        }

        let bootstrap_peers: HashMap<PeerId, Multiaddr> = config
            .bootstrap_peers
            .iter()
            .filter_map(|ma| match ma.iter().last() {
                Some(Protocol::P2p(peer)) => Some((peer, ma.clone())),
                _ => None,
            })
            .collect();

        // Inform the peer manager about bootstrap peers so they are excluded from chain exchange
        let bootstrap_peer_ids: ahash::HashSet<PeerId> = bootstrap_peers.keys().copied().collect();
        peer_manager.set_bootstrap_peers(bootstrap_peer_ids);

        Ok(Libp2pService {
            swarm,
            bootstrap_peers,
            bootstrap_retry_state: HashMap::default(),
            cs,
            peer_manager,
            network_receiver_in,
            network_sender_in: flume::unbounded().0, // Dummy sender since we don't use it with external channels
            network_receiver_out: flume::unbounded().1, // Dummy receiver since we don't use it
            network_sender_out,
            network_name: network_name.into(),
            genesis_cid,
            is_bootstrap,
        })
    }

    /// Starts the libp2p service networking stack. This Future resolves when
    /// shutdown occurs.
    pub async fn run(mut self) -> anyhow::Result<()> {
        debug!("Running libp2p service");

        // Bootstrap with Kademlia - but only for non-bootstrap nodes
        if !self.is_bootstrap {
            // Immediately try to dial all bootstrap peers for faster initial connections
            for (peer, ma) in &self.bootstrap_peers {
                debug!("Initial dial to bootstrap peer {} at {}", peer, ma);
                if let Err(e) = self.swarm.dial(ma.clone()) {
                    warn!("Failed initial dial to bootstrap peer {}: {}", peer, e);
                    // The periodic retry mechanism will handle retries
                }
            }

            // Also trigger Kademlia bootstrap
            if let Err(e) = self.swarm.behaviour_mut().bootstrap() {
                warn!("Failed to bootstrap with Kademlia: {e}");
            }
        } else {
            debug!("Bootstrap node: Skipping Kademlia bootstrap - only providing peer discovery");
        }

        let mut swarm_stream = self.swarm.fuse();
        let mut network_stream = self.network_receiver_in.stream().fuse();
        let mut interval =
            IntervalStream::new(tokio::time::interval(Duration::from_secs(30))).fuse();
        let pubsub_block_str = format!("{}/{}", PUBSUB_BLOCK_STR, self.network_name);
        let pubsub_msg_str = format!("{}/{}", PUBSUB_MSG_STR, self.network_name);

        debug!(
            "Constructed pubsub topics - blocks: {}, messages: {}",
            pubsub_block_str, pubsub_msg_str
        );

        let (cx_response_tx, cx_response_rx) = flume::unbounded();

        let mut cx_response_rx_stream = cx_response_rx.stream().fuse();

        let mut peer_ops_rx_stream = self.peer_manager.peer_ops_rx().stream().fuse();
        let metrics = Metrics::new(&mut default_registry());

        // Check for bootstrap peer reconnections every 5 seconds
        // This works with exponential backoff to retry connections at appropriate intervals
        const BOOTSTRAP_PEER_DIALER_INTERVAL: tokio::time::Duration =
            tokio::time::Duration::from_secs(5);
        let mut bootstrap_peer_dialer_interval_stream =
            IntervalStream::new(tokio::time::interval(BOOTSTRAP_PEER_DIALER_INTERVAL)).fuse();
        loop {
            select! {
                swarm_event = swarm_stream.next() => match swarm_event {
                    // outbound events
                    Some(SwarmEvent::Behaviour(event)) => {
                        metrics.record(&event);
                        handle_chain_behaviour_event(
                            swarm_stream.get_mut(),
                            &self.peer_manager,
                            event,
                            &self.cs,
                            &self.genesis_cid,
                            &self.network_sender_out,
                            cx_response_tx.clone(),
                            &pubsub_block_str,
                            &pubsub_msg_str,
                            self.is_bootstrap,).await;
                    },
                    Some(SwarmEvent::ConnectionEstablished { peer_id, .. }) => {
                        // Send Hello request immediately when connection is established
                        debug!("Connection established with peer {} - sending Hello request", peer_id);
                        let chain_store = self.cs.clone();
                        let best_block = chain_store.get_best_block();
                        let best_block_hash = best_block.as_ref().map(|b| b.header.hash()).unwrap_or_default();
                        let best_block_height = best_block.as_ref().map(|b| b.header.height).unwrap_or(0);
                        let genesis_block = chain_store.genesis_block().unwrap();

                        let hello_request = HelloRequest {
                            best_block_hash,
                            best_block_height,
                            genesis_block_hash: genesis_block.header.hash(),
                            chain_id: self.network_name.clone(),
                            version: 1,
                            local_services: 0,
                            timestamp: std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap()
                                .as_secs() as i64,
                            addr_you: "".to_string(),
                            addr_me: "".to_string(),
                            subver: "/blockchain-rs:0.1.0/".to_string(),
                            relay: true,
                        };

                        let (response_tx, response_rx) = flume::bounded(1);
                        swarm_stream.get_mut()
                            .behaviour_mut()
                            .hello
                            .send_request(&peer_id, hello_request, response_tx);

                        // Handle the response asynchronously
                        tokio::spawn(async move {
                            if let Ok(response) = response_rx.recv_async().await {
                                debug!("Received Hello response from peer {}: {:?}", peer_id, response);
                            }
                        });
                    },
                    Some(SwarmEvent::ConnectionClosed { peer_id, .. }) => {
                        // If a bootstrap peer disconnects, schedule a retry
                        if self.bootstrap_peers.contains_key(&peer_id) {
                            debug!("Bootstrap peer {} disconnected, will retry", peer_id);
                            let now = tokio::time::Instant::now();
                            self.bootstrap_retry_state.entry(peer_id).or_insert(BootstrapRetryState {
                                retry_count: 0,
                                next_retry_at: now + tokio::time::Duration::from_secs(2),
                            });
                        }
                    },
                    Some(SwarmEvent::IncomingConnection { .. }) => {
                        // Connection events removed for cleaner logs
                    },
                    Some(SwarmEvent::OutgoingConnectionError { peer_id: Some(peer), error, .. }) => {
                        // If this is a bootstrap peer, schedule retry with backoff
                        if self.bootstrap_peers.contains_key(&peer) {
                            warn!("Failed to connect to bootstrap peer {}: {}", peer, error);
                            let now = tokio::time::Instant::now();
                            let state = self.bootstrap_retry_state.entry(peer).or_insert(BootstrapRetryState {
                                retry_count: 0,
                                next_retry_at: now,
                            });
                            state.retry_count += 1;
                            let backoff_secs = 2u64.pow(state.retry_count.min(6));
                            state.next_retry_at = now + tokio::time::Duration::from_secs(backoff_secs);
                            debug!("Will retry bootstrap peer {} in {}s (attempt #{})", peer, backoff_secs, state.retry_count);
                        }
                    },
                    None => { break; },
                    _ => { },
                },
                rpc_message = network_stream.next() => match rpc_message {
                    // Inbound messages
                    Some(message) => {
                        handle_network_message(
                            swarm_stream.get_mut(),
                            message,
                            &self.network_sender_out,
                            &self.peer_manager).await;
                    }
                    None => { break; }
                },
                interval_event = interval.next() => if interval_event.is_some() {
                    // Update known peers metric with discovery behavior's peer count
                    let known_peers_count = swarm_stream.get_mut().behaviour().discovery.peers().len();
                    self.peer_manager.update_known_peers_metric(known_peers_count);

                    // Bootstrap nodes should not send Hello requests - they only respond
                    if !self.is_bootstrap {
                        debug!("Periodic interval triggered - sending Hello requests to peers");
                        // Send Hello requests to connected peers to discover network state
                        let peers = swarm_stream.get_mut().behaviour().peers().clone();
                        let chain_store = self.cs.clone();
                    for peer_id in peers {
                        let best_block = chain_store.get_best_block();
                        let best_block_hash = best_block.as_ref().map(|b| b.header.hash()).unwrap_or_default();
                        let best_block_height = best_block.as_ref().map(|b| b.header.height).unwrap_or(0);
                        let genesis_block = chain_store.genesis_block().unwrap();

                        let hello_request = HelloRequest {
                            best_block_hash,
                            best_block_height,
                            genesis_block_hash: genesis_block.header.hash(),
                            chain_id: self.network_name.clone(),
                            version: 1,
                            local_services: 0,
                            timestamp: std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap()
                                .as_secs() as i64,
                            addr_you: "".to_string(),
                            addr_me: "".to_string(),
                            subver: "/blockchain-rs:0.1.0/".to_string(),
                            relay: true,
                        };

                        let (response_tx, response_rx) = flume::bounded(1);
                        swarm_stream.get_mut()
                            .behaviour_mut()
                            .hello
                            .send_request(&peer_id, hello_request, response_tx);

                        // Handle the response asynchronously
                        tokio::spawn(async move {
                            if let Ok(response) = response_rx.recv_async().await {
                                debug!("Received Hello response from peer {}: {:?}", peer_id, response);
                            }
                        });
                    }
                    } else {
                        debug!("Bootstrap node: Skipping Hello requests - only responding to incoming requests");
                    }
                },
                cs_pair_opt = cx_response_rx_stream.next() => {
                    if let Some((_request_id, channel, cx_response)) = cs_pair_opt {
                        // Bootstrap nodes should not respond to chain exchange requests
                        if !self.is_bootstrap {
                            let behaviour = swarm_stream.get_mut().behaviour_mut();
                            if let Err(e) = behaviour.chain_exchange.send_response(channel, cx_response) {
                                debug!("Error sending chain exchange response: {e:?}");
                            }
                        } else {
                            debug!("Bootstrap node: Ignoring chain exchange response request");
                        }
                    }
                },
                peer_ops_opt = peer_ops_rx_stream.next() => {
                    if let Some(peer_ops) = peer_ops_opt {
                        handle_peer_ops(swarm_stream.get_mut(), peer_ops, &self.bootstrap_peers);
                    }
                },
                _ = bootstrap_peer_dialer_interval_stream.next() => {
                    // Bootstrap nodes should not dial to other peers - they only listen
                    if !self.is_bootstrap {
                        dial_to_bootstrap_peers_with_backoff(
                            swarm_stream.get_mut(),
                            &self.bootstrap_peers,
                            &mut self.bootstrap_retry_state
                        );
                    }
                }
            };
        }
        Ok(())
    }

    /// Returns a sender which allows sending messages to the libp2p service.
    pub fn network_sender(&self) -> Sender<NetworkMessage> {
        self.network_sender_in.clone()
    }

    /// Returns a receiver to listen to network events emitted from the service.
    pub fn network_receiver(&self) -> flume::Receiver<NetworkEvent> {
        self.network_receiver_out.clone()
    }
}

fn dial_to_bootstrap_peers_with_backoff(
    swarm: &mut Swarm<ChainBehaviour>,
    bootstrap_peers: &HashMap<PeerId, Multiaddr>,
    retry_state: &mut HashMap<PeerId, BootstrapRetryState>,
) {
    let now = tokio::time::Instant::now();

    for (peer, ma) in bootstrap_peers {
        // Skip if already connected
        if swarm.behaviour().peers().contains(peer) {
            // Reset retry state on successful connection
            retry_state.remove(peer);
            continue;
        }

        // Check if we should retry based on backoff
        if let Some(state) = retry_state.get(peer) {
            if now < state.next_retry_at {
                // Too soon to retry
                continue;
            }
        }

        // Attempt to dial
        debug!("Attempting to dial bootstrap peer {} at {}", peer, ma);
        match swarm.dial(ma.clone()) {
            Ok(_) => {
                debug!("Dial initiated for bootstrap peer {}", peer);
                // Don't update retry state here - let connection events handle it
            }
            Err(e) => {
                warn!("Failed to dial bootstrap peer {}: {}", peer, e);
                // Immediate dial failure - schedule retry with backoff
                let state = retry_state.entry(*peer).or_insert(BootstrapRetryState {
                    retry_count: 0,
                    next_retry_at: now,
                });
                state.retry_count += 1;
                let backoff_secs = 2u64.pow(state.retry_count.min(6));
                state.next_retry_at = now + tokio::time::Duration::from_secs(backoff_secs);
                debug!("Scheduling retry for {} in {}s", peer, backoff_secs);
            }
        }
    }
}

fn handle_peer_ops(
    swarm: &mut Swarm<ChainBehaviour>,
    peer_ops: PeerOperation,
    bootstrap_peers: &HashMap<PeerId, Multiaddr>,
) {
    use PeerOperation::*;
    match peer_ops {
        Ban {
            peer,
            user_agent,
            reason,
        } => {
            // Do not ban bootstrap nodes
            if !bootstrap_peers.contains_key(&peer) {
                let user_agent = user_agent.unwrap_or_default();
                debug!(%peer, %user_agent, %reason, "Banning peer");
                swarm.behaviour_mut().blocked_peers.block_peer(peer);
            }
        }
        Unban(peer) => {
            debug!(%peer, "Unbanning peer");
            swarm.behaviour_mut().blocked_peers.unblock_peer(peer);
        }
    }
}

async fn handle_network_message(
    swarm: &mut Swarm<ChainBehaviour>,
    message: NetworkMessage,
    network_sender_out: &Sender<NetworkEvent>,
    peer_manager: &Arc<PeerManager>,
) {
    match message {
        NetworkMessage::PubsubMessage { topic, message } => {
            let topic_str = topic.to_string();
            let peer_count = swarm.behaviour().peers().len();
            debug!(
                "Publishing message to topic: {} (size: {} bytes, {} peers connected)",
                topic_str,
                message.len(),
                peer_count
            );
            if let Err(e) = swarm.behaviour_mut().publish(topic, message) {
                warn!(
                    "Failed to send gossipsub message: {:?} (peer count: {})",
                    e, peer_count
                );
            } else {
                debug!("Successfully published message to topic: {}", topic_str);
            }
        }
        NetworkMessage::HelloRequest {
            peer_id,
            request,
            response_channel,
        } => {
            swarm
                .behaviour_mut()
                .hello
                .send_request(&peer_id, request, response_channel);

            emit_event(network_sender_out, NetworkEvent::HelloRequestOutbound).await;
        }
        NetworkMessage::ChainExchangeRequest {
            peer_id,
            request,
            response_channel,
        } => {
            swarm
                .behaviour_mut()
                .chain_exchange
                .send_request(&peer_id, request, response_channel);
            emit_event(
                network_sender_out,
                NetworkEvent::ChainExchangeRequestOutbound,
            )
            .await;
        }

        NetworkMessage::JSONRPCRequest { method } => {
            match method {
                NetRPCMethods::AddrsListen(response_channel) => {
                    let listeners = Swarm::listeners(swarm).cloned().collect();
                    let peer_id = Swarm::local_peer_id(swarm);
                    response_channel.send_or_warn((*peer_id, listeners));
                }
                NetRPCMethods::Peer(response_channel, peer) => {
                    let addresses = swarm.behaviour().peer_addresses().get(&peer).cloned();
                    response_channel.send_or_warn(addresses);
                }
                NetRPCMethods::Peers(response_channel) => {
                    let peer_addresses = swarm.behaviour().peer_addresses();
                    response_channel.send_or_warn(peer_addresses);
                }
                NetRPCMethods::ProtectPeer(tx, peer_ids) => {
                    peer_ids.into_iter().for_each(|peer_id| {
                        peer_manager.protect_peer(peer_id);
                    });
                    tx.send_or_warn(());
                }
                NetRPCMethods::ListProtectedPeers(tx) => {
                    tx.send_or_warn(peer_manager.list_protected_peers());
                }
                NetRPCMethods::UnprotectPeer(tx, peer_ids) => {
                    peer_ids.iter().for_each(|peer_id| {
                        peer_manager.unprotect_peer(peer_id);
                    });
                    tx.send_or_warn(());
                }
                NetRPCMethods::Info(response_channel) => {
                    let swarm_info = swarm.network_info();
                    let result = NetInfoResult {
                        local_peer_id: *Swarm::local_peer_id(swarm),
                        num_connections: swarm_info.connection_counters().num_connections(),
                        num_peers: swarm.behaviour().peers().len(),
                    };
                    response_channel.send_or_warn(result);
                }

                NetRPCMethods::Connect(response_channel, peer_id, addresses) => {
                    let mut success = false;
                    for mut multiaddr in addresses {
                        multiaddr.push(Protocol::P2p(peer_id));

                        match Swarm::dial(swarm, multiaddr.clone()) {
                            Ok(_) => {
                                debug!("Dialed {multiaddr}");
                                success = true;
                                break;
                            }
                            Err(e) => {
                                match e {
                                    DialError::Denied { cause } => {
                                        // try to get a more specific error cause
                                        if let Some(cause) = cause.downcast_ref::<Exceeded>() {
                                            error!("Denied dialing (limits exceeded) {multiaddr}: {cause}");
                                        } else {
                                            error!("Denied dialing {multiaddr}: {cause}")
                                        }
                                    }
                                    e => {
                                        error!("Failed to dial {multiaddr}: {e}");
                                    }
                                };
                            }
                        };
                    }

                    response_channel.send_or_warn(success);
                }
                NetRPCMethods::Disconnect(response_channel, peer_id) => {
                    let _ = Swarm::disconnect_peer_id(swarm, peer_id);
                    response_channel.send_or_warn(());
                }
                NetRPCMethods::AgentVersion(response_channel, peer_id) => {
                    let agent_version = swarm.behaviour().peer_info(&peer_id).and_then(|info| {
                        info.identify_info
                            .as_ref()
                            .map(|id| id.agent_version.clone())
                    });
                    response_channel.send_or_warn(agent_version);
                }
                NetRPCMethods::AutoNATStatus(response_channel) => {
                    let nat_status = swarm.behaviour().discovery.nat_status();
                    response_channel.send_or_warn(nat_status);
                }
            }
        }
    }
}

async fn handle_discovery_event(
    peer_info_map: &HashMap<PeerId, PeerInfo>,
    discovery_out: DiscoveryEvent,
    network_sender_out: &Sender<NetworkEvent>,
    peer_manager: &PeerManager,
) {
    // Removed verbose discovery logging to focus on chain exchange
    match discovery_out {
        DiscoveryEvent::PeerConnected(peer_id) => {
            emit_event(network_sender_out, NetworkEvent::PeerConnected(peer_id)).await;
        }
        DiscoveryEvent::PeerDisconnected(peer_id) => {
            trace!("Peer disconnected, {peer_id}");
            emit_event(network_sender_out, NetworkEvent::PeerDisconnected(peer_id)).await;
        }
        DiscoveryEvent::Discovery(discovery_event) => match &*discovery_event {
            DerivedDiscoveryBehaviourEvent::Identify(identify::Event::Received {
                peer_id,
                info,
                ..
            }) => {
                let protocols = HashSet::from_iter(info.protocols.iter().map(|p| p.to_string()));
                if !protocols.contains(super::hello::HELLO_PROTOCOL_NAME) {
                    peer_manager
                        .ban_peer_with_default_duration(
                            *peer_id,
                            "hello protocol unsupported",
                            |p| get_user_agent(peer_info_map, p),
                        )
                        .await;
                } else if !protocols.contains(super::chain_exchange::CHAIN_EXCHANGE_PROTOCOL_NAME) {
                    peer_manager
                        .ban_peer_with_default_duration(
                            *peer_id,
                            "chain exchange protocol unsupported",
                            |p| get_user_agent(peer_info_map, p),
                        )
                        .await;
                }
            }
            DerivedDiscoveryBehaviourEvent::Identify(_) => {}
            _ => {}
        },
    }
}

async fn handle_gossip_event(
    e: gossipsub::Event,
    network_sender_out: &Sender<NetworkEvent>,
    pubsub_block_str: &str,
    pubsub_msg_str: &str,
) {
    trace!("Gossipsub event: {:?}", e);

    if let gossipsub::Event::Message {
        propagation_source: source,
        message,
        ..
    } = e
    {
        let topic = message.topic.as_str();
        let message_data = message.data;
        trace!(
            "Gossip message from {:?} on topic: {} ({} bytes)",
            source,
            topic,
            message_data.len()
        );
        if topic == pubsub_block_str {
            match bincode::deserialize::<Block>(&message_data) {
                Ok(b) => {
                    debug!(
                        "Received block via gossip: height {}, hash {:x?}",
                        b.header.height,
                        &b.header.hash()[..8]
                    );
                    emit_event(
                        network_sender_out,
                        NetworkEvent::PubsubMessage {
                            message: PubsubMessage::Block(b),
                        },
                    )
                    .await;
                }
                Err(e) => {
                    warn!("Gossip Block from peer {source:?} could not be deserialized: {e}",);
                }
            }
        } else if topic == pubsub_msg_str {
            match bincode::deserialize::<Transaction>(&message_data) {
                Ok(m) => {
                    trace!("Received transaction via gossip");
                    emit_event(
                        network_sender_out,
                        NetworkEvent::PubsubMessage {
                            message: PubsubMessage::Tx(m),
                        },
                    )
                    .await;
                }
                Err(e) => {
                    warn!("Gossip Message from peer {source:?} could not be deserialized: {e}");
                }
            }
        } else {
            warn!("Getting gossip messages from unknown topic: {topic}");
        }
    }
}

async fn handle_hello_event(
    peer_info_map: &HashMap<PeerId, PeerInfo>,
    hello: &mut HelloBehaviour,
    event: request_response::Event<HelloRequest, HelloResponse, HelloResponse>,
    peer_manager: &PeerManager,
    genesis_cid: &Vec<u8>,
    network_sender_out: &Sender<NetworkEvent>,
) {
    match event {
        request_response::Event::Message { peer, message, .. } => match message {
            request_response::Message::Request {
                request, channel, ..
            } => {
                emit_event(
                    network_sender_out,
                    NetworkEvent::HelloRequestInbound {
                        peer,
                        request: request.clone(),
                    },
                )
                .await;

                // We have received the HelloRequest with all the new fields (version, chain_id, etc.)

                // 1. Check if their genesis hash matches ours

                if &request.genesis_block_hash != genesis_cid {
                    warn!(
                        "Hello validation failed: Genesis hash mismatch for peer {}",
                        peer
                    );
                    peer_manager
                        .ban_peer_with_default_duration(
                            peer,
                            format!(
                                "Genesis hash mismatch: {:?} received, {:?} expected",
                                request.genesis_block_hash, genesis_cid
                            ),
                            |p| get_user_agent(peer_info_map, p),
                        )
                        .await;
                    return;
                }

                // 2. Check chain_id matches our network

                if request.chain_id != "blockchain-rs-devnet" {
                    warn!(
                        "Hello validation failed: Mismatched chain_id for peer {}",
                        peer
                    );
                    peer_manager
                        .ban_peer_with_default_duration(
                            peer,
                            format!("Mismatched chain_id: {}", request.chain_id),
                            |p| get_user_agent(peer_info_map, p),
                        )
                        .await;
                    return;
                }

                // 3. Check version

                let min_version = 1; // Accept version 1 and above
                if request.version < min_version {
                    peer_manager
                        .ban_peer_with_default_duration(
                            peer,
                            format!("Version too low: {}", request.version),
                            |p| get_user_agent(peer_info_map, p),
                        )
                        .await;
                    return;
                }

                // 4. Check timestamp
                let now_secs =
                    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
                        Ok(dur) => dur.as_secs() as i64,
                        Err(e) => {
                            error!("Local system clock error: {}", e);
                            return;
                        }
                    };
                // For example, if the remote's timestamp is out of whack by more than 2 hours, ban them:
                if (request.timestamp - now_secs).abs() > 7200 {
                    peer_manager
                        .ban_peer_with_default_duration(
                            peer,
                            format!(
                                "Remote clock too far off: remote {} vs local {}",
                                request.timestamp, now_secs
                            ),
                            |p| get_user_agent(peer_info_map, p),
                        )
                        .await;
                    return;
                }

                // If we get here, we allow them to continue.

                let arrival = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |dur| dur.as_nanos() as u64);
                let sent = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |dur| dur.as_nanos() as u64);

                // Send a HelloResponse back to them
                if let Err(e) = hello.send_response(channel, HelloResponse { arrival, sent }) {
                    warn!("Failed to send HelloResponse: {e:?}");
                } else {
                    emit_event(
                        network_sender_out,
                        NetworkEvent::HelloResponseOutbound {
                            source: peer,
                            request,
                        },
                    )
                    .await;
                }
            }
            request_response::Message::Response {
                request_id,
                response,
            } => {
                emit_event(
                    network_sender_out,
                    NetworkEvent::HelloResponseInbound { peer_id: peer },
                )
                .await;
                hello.handle_response(&request_id, response).await;
            }
        },
        request_response::Event::OutboundFailure {
            request_id,
            peer,
            error,
            ..
        } => {
            hello.on_outbound_failure(&request_id);
            match error {
                request_response::OutboundFailure::UnsupportedProtocols => {
                    peer_manager
                        .ban_peer_with_default_duration(peer, "Hello protocol unsupported", |p| {
                            get_user_agent(peer_info_map, p)
                        })
                        .await;
                }
                _ => {
                    peer_manager.mark_peer_bad(peer, format!("Hello outbound failure {error}"));
                }
            }
        }
        request_response::Event::InboundFailure { .. } => {}
        request_response::Event::ResponseSent { .. } => (),
    }
}

async fn handle_ping_event(ping_event: ping::Event) {
    match ping_event.result {
        Ok(rtt) => {
            trace!(
                "PingSuccess::Ping rtt to {} is {} ms",
                ping_event.peer,
                rtt.as_millis()
            );
        }
        Err(ping::Failure::Unsupported) => {
            debug!(peer=%ping_event.peer, "Ping protocol unsupported");
        }
        Err(ping::Failure::Timeout) => {
            debug!("Ping timeout: {}", ping_event.peer);
        }
        Err(ping::Failure::Other { error }) => {
            debug!("Ping failure: {error}");
        }
    }
}

async fn handle_chain_exchange_event(
    chain_exchange: &mut ChainExchangeBehaviour,
    ce_event: request_response::Event<ChainExchangeRequest, ChainExchangeResponse>,
    db: &Arc<ChainStore>,
    network_sender_out: &Sender<NetworkEvent>,
    cx_response_tx: Sender<(
        request_response::InboundRequestId,
        request_response::ResponseChannel<ChainExchangeResponse>,
        ChainExchangeResponse,
    )>,
    is_bootstrap: bool,
) {
    match ce_event {
        request_response::Event::Message { peer, message, .. } => match message {
            request_response::Message::Request {
                request,
                channel,
                request_id,
            } => {
                trace!(
                    "Received chain_exchange request (request_id:{request_id}, peer_id: {peer:?})",
                );
                emit_event(
                    network_sender_out,
                    NetworkEvent::ChainExchangeRequestInbound,
                )
                .await;

                let db = db.clone();

                // Check if this is a bootstrap node - if so, don't respond to chain exchange
                if is_bootstrap {
                    debug!(
                        "Bootstrap node: Ignoring chain exchange request from peer {}",
                        peer
                    );
                    // Don't spawn the response task for bootstrap nodes
                } else {
                    tokio::task::spawn(async move {
                        let response = make_chain_exchange_response(&db, &request);

                        if let Err(e) = cx_response_tx.send((request_id, channel, response)) {
                            debug!("Failed to send ChainExchangeResponse: {e:?}");
                        }
                    });
                }
            }
            request_response::Message::Response {
                request_id,
                response,
            } => {
                emit_event(
                    network_sender_out,
                    NetworkEvent::ChainExchangeResponseInbound,
                )
                .await;
                chain_exchange
                    .handle_inbound_response(&request_id, response)
                    .await;
            }
        },
        request_response::Event::OutboundFailure {
            request_id, error, ..
        } => {
            chain_exchange.on_outbound_error(&request_id, error);
        }
        request_response::Event::InboundFailure { peer, error, .. } => {
            debug!(
                "ChainExchange inbound error (peer: {:?}): {:?}",
                peer, error
            );
        }
        request_response::Event::ResponseSent { .. } => {
            emit_event(
                network_sender_out,
                NetworkEvent::ChainExchangeResponseOutbound,
            )
            .await;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_chain_behaviour_event(
    swarm: &mut Swarm<ChainBehaviour>,
    peer_manager: &Arc<PeerManager>,
    event: ChainBehaviourEvent,
    db: &Arc<ChainStore>,
    genesis_cid: &Vec<u8>,
    network_sender_out: &Sender<NetworkEvent>,
    cx_response_tx: Sender<(
        request_response::InboundRequestId,
        request_response::ResponseChannel<ChainExchangeResponse>,
        ChainExchangeResponse,
    )>,
    pubsub_block_str: &str,
    pubsub_msg_str: &str,
    is_bootstrap: bool,
) {
    match event {
        ChainBehaviourEvent::Discovery(discovery_out) => {
            handle_discovery_event(
                &swarm.behaviour().discovery.peer_info,
                discovery_out,
                network_sender_out,
                peer_manager,
            )
            .await
        }
        ChainBehaviourEvent::Gossipsub(e) => {
            handle_gossip_event(e, network_sender_out, pubsub_block_str, pubsub_msg_str).await
        }
        ChainBehaviourEvent::Hello(rr_event) => {
            trace!("ChainBehaviourEvent::Hello received: {:?}", rr_event);
            let behaviour_mut = swarm.behaviour_mut();
            handle_hello_event(
                &behaviour_mut.discovery.peer_info,
                &mut behaviour_mut.hello,
                rr_event,
                peer_manager,
                genesis_cid,
                network_sender_out,
            )
            .await
        }

        ChainBehaviourEvent::Ping(ping_event) => handle_ping_event(ping_event).await,
        ChainBehaviourEvent::ConnectionLimits(_) => {}
        ChainBehaviourEvent::BlockedPeers(_) => {}
        ChainBehaviourEvent::ChainExchange(ce_event) => {
            // Log chain exchange events at appropriate levels
            match &ce_event {
                request_response::Event::Message { peer, message, .. } => {
                    match message {
                        request_response::Message::Request {
                            request_id: _,
                            request,
                            ..
                        } => {
                            debug!("Chain exchange request from peer {}: start_hash={:x?}, request_len={}", 
                                  peer, &request.start[..8], request.request_len);
                        }
                        request_response::Message::Response {
                            request_id: _,
                            response,
                        } => {
                            let ChainExchangeResponse {
                                status,
                                message,
                                chain,
                            } = response;
                            debug!("Chain exchange response: status={:?}, message=\"{}\", blocks_count={}", 
                                  status, message, chain.len());
                        }
                    }
                }
                request_response::Event::ResponseSent {
                    peer, request_id, ..
                } => {
                    trace!(
                        "Chain exchange response sent to peer {} for request {}",
                        peer,
                        request_id
                    );
                }
                request_response::Event::OutboundFailure {
                    peer,
                    request_id,
                    error,
                    ..
                } => {
                    warn!(
                        "Chain exchange outbound failure to peer {} for request {}: {:?}",
                        peer, request_id, error
                    );
                }
                request_response::Event::InboundFailure { peer, error, .. } => {
                    warn!(
                        "Chain exchange inbound failure from peer {}: {:?}",
                        peer, error
                    );
                }
            }
            handle_chain_exchange_event(
                &mut swarm.behaviour_mut().chain_exchange,
                ce_event,
                db,
                network_sender_out,
                cx_response_tx,
                is_bootstrap,
            )
            .await
        }
    }
}

async fn emit_event(sender: &Sender<NetworkEvent>, event: NetworkEvent) {
    trace!("Emitting network event: {:?}", event);
    if sender.send_async(event).await.is_err() {
        error!("Failed to emit event: Network channel receiver has been dropped");
    }
}

fn get_user_agent(peer_info_map: &HashMap<PeerId, PeerInfo>, peer: &PeerId) -> Option<String> {
    peer_info_map
        .get(peer)
        .and_then(|i| i.identify_info.as_ref())
        .map(|i| i.agent_version.clone())
}
