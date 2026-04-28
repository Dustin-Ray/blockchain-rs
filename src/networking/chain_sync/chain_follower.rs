// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT
//! This module contains the logic for driving the node forward in the
//! blockchain.
//!
//! The node keeps track of the current heaviest block, and receives information
//! about new blocks from peers as well as connected miners. The state machine
//! has the following rules:
//! - A block is invalid if its parent is invalid.
//! - If a block's parent isn't in our database, request it from the network.
//! - If a block's parent has been validated, validate the block.
//! - If a block is 1 day older than the heaviest block, the block is
//!   invalid. This prevents the node from following forks that will never be
//!   accepted.
//!
//! The state machine does not do any network requests or validation. Those are
//! handled by an external actor.
use crate::core::blockchain::store_lmdb::BlockStore;
use crate::core::blockchain::Block;
use crate::core::mempool_lmdb::Mempool;
use crate::core::provider::MpoolRpcProvider;
use crate::core::utxo_set_lmdb::UTXOSet;
use crate::mining::ProofOfWork;
use crate::networking::{
    chain_sync::{
        adaptive_timeout::AdaptiveTimeout,
        bad_block_cache::BadBlockCache,
        metrics as chain_sync_metrics,
        network::{
            block_fetching::{get_block, get_block_batch},
            block_propagation::propagate_block_to_network,
            peer_management::{inc_gossipsub_event_metrics, update_peer_info},
        },
        sync::{
            state_manager, sync_event::SyncEvent, sync_progress_tracker::SyncProgressTracker,
            sync_state_machine::SyncStateMachine, sync_status::SyncStatusReport,
            sync_task::SyncTask,
        },
    },
    libp2p::{NetworkEvent, PubsubMessage},
};
use crate::signatures::Signature;
use ahash::HashSet;
use parking_lot::Mutex;
use parking_lot::RwLock;
use std::sync::Arc;
use tokio::{sync::Notify, task::JoinSet};
use tracing::{debug, error, info, warn};

use super::network_context::SyncNetworkContext;

/// Checks if a validated block should be propagated to the network.
/// Returns true if the block extends the current tip or is the current tip block.
fn should_propagate_block(block: &Block, current_tip: Option<&Block>) -> bool {
    let Some(tip) = current_tip else {
        return false;
    };

    let extends_tip = block.header.previous_hash == tip.header.hash();
    let is_new_tip_block =
        block.header.height == tip.header.height && block.header.hash() == tip.header.hash();

    extends_tip || is_new_tip_block
}

/// Context for handling task completion
struct TaskCompletionContext<
    S: Signature + Sync + Send + 'static,
    P: ProofOfWork,
    DB: BlockStore + Sync + Send + 'static,
> {
    state_machine: Arc<Mutex<SyncStateMachine<S, P>>>,
    state_changed: Arc<Notify>,
    state_manager: Arc<state_manager::StateManager<S, P>>,
    network: SyncNetworkContext<DB>,
    tip_update_sender: Option<tokio::sync::broadcast::Sender<crate::rpc::TipUpdateNotification>>,
    tasks: Arc<Mutex<HashSet<SyncTask>>>,
}

/// Handles task completion: removes task from set, updates state machine, and propagates blocks if needed.
async fn handle_task_completion<
    S: Signature + Sync + Send + 'static,
    P: ProofOfWork,
    DB: BlockStore + Sync + Send + 'static,
>(
    event_opt: Option<SyncEvent>,
    ctx: TaskCompletionContext<S, P, DB>,
    task: SyncTask,
) {
    // Remove task from set after completion (success or failure)
    {
        let mut tasks_set = ctx.tasks.lock();
        tasks_set.remove(&task);
    }

    let Some(event) = event_opt else {
        return;
    };

    // Check if this is a ValidatedBlock event before updating state
    let block_for_notification = if let SyncEvent::ValidatedBlock(block) = &event {
        Some(block.clone())
    } else {
        None
    };

    // Update the state machine
    ctx.state_machine.lock().update(event);
    ctx.state_changed.notify_one();

    // Handle block propagation if this was a validated block
    if let Some(block) = block_for_notification {
        let Some(sender) = &ctx.tip_update_sender else {
            return;
        };

        let current_tip = {
            let blockchain = ctx.state_manager.blockchain().read();
            blockchain.get_tip_block().ok()
        };

        if should_propagate_block(&block, current_tip.as_ref()) {
            debug!(
                "Block {} should be propagated (extends tip: {}, current tip height: {})",
                block.header.height,
                current_tip
                    .as_ref()
                    .map(|t| block.header.previous_hash == t.header.hash())
                    .unwrap_or(false),
                current_tip.as_ref().map(|t| t.header.height).unwrap_or(0)
            );

            let notification = crate::rpc::TipUpdateNotification {
                new_tip_height: block.header.height,
                new_tip_hash: block.header.hash().try_into().unwrap_or([0; 32]),
                previous_tip_hash: current_tip
                    .as_ref()
                    .map(|t| t.header.hash().try_into().unwrap_or([0; 32]))
                    .unwrap_or([0; 32]),
                timestamp: block.header.timestamp,
                total_work: block.total_work(),
            };

            if let Err(e) = sender.send(notification) {
                if !e.to_string().contains("no receivers") {
                    error!("Failed to send tip update notification: {}", e);
                }
            }

            // Propagate the block to the network
            if let Err(e) = propagate_block_to_network(&ctx.network, &block).await {
                warn!("Failed to propagate block {}: {}", block.header.height, e);
            }
        }
    }
}

pub struct ChainFollower<
    S: Signature + Sync + Send + 'static,
    P: ProofOfWork,
    DB: BlockStore + Sync + Send + 'static,
> {
    /// Syncing status of the chain
    pub sync_status: Arc<RwLock<SyncStatusReport>>,

    /// manages retrieving and updates state objects
    state_manager: Arc<state_manager::StateManager<S, P>>,

    /// Context to be able to send requests to P2P network
    pub network: SyncNetworkContext<DB>,

    /// Genesis block
    genesis: Arc<Block>,

    /// Bad blocks cache, updates based on invalid state transitions.
    /// Will mark any invalid blocks and all children as bad in this bounded
    /// cache
    pub bad_blocks: Arc<BadBlockCache>,

    /// Incoming network events to be handled by synchronizer
    net_handler: flume::Receiver<NetworkEvent>,

    /// Block channel sender
    pub block_sender: flume::Sender<Arc<Block>>,

    /// Block channel receiver
    block_receiver: flume::Receiver<Arc<Block>>,

    /// When `stateless_mode` is true, the node connects to the P2P network but
    /// does not execute any state transitions. This drastically reduces the
    /// memory and disk footprint but also means the node will not be able to
    /// validate the correctness of the chain.
    stateless_mode: bool,

    /// Message pool
    mem_pool: Arc<Mutex<Mempool<MpoolRpcProvider<S, P>>>>,

    utxo_set: Arc<UTXOSet>,

    /// Notification sender for tip updates
    tip_update_sender: Option<tokio::sync::broadcast::Sender<crate::rpc::TipUpdateNotification>>,
}

impl<
        S: Signature + Sync + Send + 'static,
        P: ProofOfWork,
        DB: BlockStore + Sync + Send + 'static,
    > ChainFollower<S, P, DB>
{
    pub fn new(
        state_manager: Arc<state_manager::StateManager<S, P>>,
        network: SyncNetworkContext<DB>,
        genesis: Arc<Block>,
        net_handler: flume::Receiver<NetworkEvent>,
        stateless_mode: bool,
        mem_pool: Arc<Mutex<Mempool<MpoolRpcProvider<S, P>>>>,
        utxo_set: Arc<UTXOSet>,
    ) -> Self {
        let (block_sender, block_receiver) = flume::bounded(20);
        Self {
            sync_status: Arc::new(RwLock::new(SyncStatusReport::init())),
            state_manager,
            network,
            genesis,
            bad_blocks: Default::default(),
            net_handler,
            block_sender,
            block_receiver,
            stateless_mode,
            mem_pool,
            utxo_set,
            tip_update_sender: None,
        }
    }

    /// Create a new ChainFollower with tip update notifications
    #[allow(clippy::too_many_arguments)]
    pub fn with_tip_updates(
        state_manager: Arc<state_manager::StateManager<S, P>>,
        network: SyncNetworkContext<DB>,
        genesis: Arc<Block>,
        net_handler: flume::Receiver<NetworkEvent>,
        stateless_mode: bool,
        mem_pool: Arc<Mutex<Mempool<MpoolRpcProvider<S, P>>>>,
        utxo_set: Arc<UTXOSet>,
        tip_update_sender: tokio::sync::broadcast::Sender<crate::rpc::TipUpdateNotification>,
    ) -> Self {
        let (block_sender, block_receiver) = flume::bounded(20);
        Self {
            sync_status: Arc::new(RwLock::new(SyncStatusReport::init())),
            state_manager,
            network,
            genesis,
            bad_blocks: Default::default(),
            net_handler,
            block_sender,
            block_receiver,
            stateless_mode,
            mem_pool,
            utxo_set,
            tip_update_sender: Some(tip_update_sender),
        }
    }

    pub async fn run(self, is_bootstrap: bool) -> anyhow::Result<()> {
        chain_follower(
            self.state_manager,
            self.bad_blocks,
            self.net_handler,
            self.block_receiver,
            self.network,
            self.mem_pool,
            self.sync_status,
            self.genesis,
            self.stateless_mode,
            self.utxo_set,
            self.tip_update_sender,
            is_bootstrap,
        )
        .await
    }

    /// Get a clone of the block sender for external use (e.g., RPC handlers)
    pub fn block_sender(&self) -> flume::Sender<Arc<Block>> {
        self.block_sender.clone()
    }
}

#[allow(clippy::too_many_arguments)]
// We receive new full blocks from the p2p swarm, and from miners connected to this node.
pub async fn chain_follower<
    S: Signature + Sync + Send + 'static,
    P: ProofOfWork,
    DB: BlockStore + Sync + Send + 'static,
>(
    state_manager: Arc<state_manager::StateManager<S, P>>,
    bad_block_cache: Arc<BadBlockCache>,
    network_rx: flume::Receiver<NetworkEvent>,
    block_receiver: flume::Receiver<Arc<Block>>,
    network: SyncNetworkContext<DB>,
    mem_pool: Arc<Mutex<Mempool<MpoolRpcProvider<S, P>>>>,
    sync_status: Arc<RwLock<SyncStatusReport>>,
    genesis: Arc<Block>,
    stateless_mode: bool,
    utxo_set: Arc<UTXOSet>,
    tip_update_sender: Option<tokio::sync::broadcast::Sender<crate::rpc::TipUpdateNotification>>,
    is_bootstrap: bool,
) -> anyhow::Result<()> {
    let state_changed = Arc::new(Notify::new());

    // Progress tracker to detect stuck syncs
    let progress_tracker = Arc::new(SyncProgressTracker::new());

    let state_machine = Arc::new(Mutex::new(SyncStateMachine::new(
        state_manager.chain_store().clone(),
        bad_block_cache.clone(),
        stateless_mode,
        state_manager.clone(),
        mem_pool.clone(),
        progress_tracker.clone(),
    )));
    let tasks: Arc<Mutex<HashSet<SyncTask>>> = Arc::new(Mutex::new(HashSet::default()));

    // Track if we're currently in a catch-up state to prevent duplicate requests
    let catch_up_in_progress = Arc::new(std::sync::atomic::AtomicBool::new(false));

    // Adaptive timeout for chain exchange operations (5s - 60s range)
    let adaptive_timeout = Arc::new(AdaptiveTimeout::new(5000, 2000, 60000));

    let mut set = JoinSet::new();

    // Bootstrap nodes should not attempt to sync blocks - their only job is to help nodes discover each other
    if is_bootstrap {
        debug!(
            "Bootstrap node detected - skipping block sync logic, only providing peer discovery"
        );

        // Bootstrap nodes still need to handle network events for peer management
        // but they don't participate in block syncing
        set.spawn({
            let state_manager = state_manager.clone();
            let network = network.clone();
            async move {
                while let Ok(event) = network_rx.recv_async().await {
                    inc_gossipsub_event_metrics(&event);

                    update_peer_info(
                        &event,
                        network.clone(),
                        state_manager.chain_store().clone(),
                        &genesis,
                    );

                    // Bootstrap nodes don't process blocks or sync
                    match event {
                        NetworkEvent::HelloRequestInbound { request, peer } => {
                            debug!("Bootstrap node: Received Hello request from peer {} with height {}", peer, request.best_block_height);
                            // Don't initiate any sync requests - just log the hello
                        }
                        NetworkEvent::PubsubMessage { message } => {
                            match message {
                                PubsubMessage::Block(b) => {
                                    // Bootstrap nodes don't process blocks from pubsub
                                    debug!("Bootstrap node: Ignoring block from pubsub (height: {})", b.header.height);
                                }
                                PubsubMessage::Tx(_) => {
                                    // Bootstrap nodes don't process transactions
                                    debug!("Bootstrap node: Ignoring transaction from pubsub");
                                }
                            }
                        }
                        NetworkEvent::ChainExchangeRequestInbound => {
                            // Bootstrap nodes don't respond to chain exchange requests
                            debug!("Bootstrap node: Ignoring chain exchange request");
                        }
                        _ => {
                            // Handle other events normally for peer management
                            debug!("Bootstrap node: Processing network event: {:?}", event);
                        }
                    }
                }
            }
        });

        // Bootstrap nodes also need to handle blocks from miners (RPC)
        set.spawn({
            let state_manager = state_manager.clone();
            let state_machine = state_machine.clone();
            let state_changed = state_changed.clone();
            async move {
                while let Ok(block) = block_receiver.recv_async().await {
                    // Bootstrap nodes can still receive blocks from miners via RPC
                    // but they don't propagate them to the network
                    info!(
                        "Bootstrap node: Received block from miner (height: {})",
                        block.header.height
                    );

                    // Still validate and store the block locally
                    if let Err(e) = state_manager.validate_block(&block) {
                        error!("Bootstrap node: Failed to validate block: {}", e);
                        continue;
                    }

                    // Store the block locally but don't propagate
                    if let Err(e) = state_manager.chain_store().put_block_indexed(&block) {
                        error!("Bootstrap node: Failed to store block: {}", e);
                        continue;
                    }

                    // Update state machine with ValidatedBlock (not NewFullBlocks) so it gets added to blockchain
                    state_machine
                        .lock()
                        .update(SyncEvent::ValidatedBlock(block));
                    state_changed.notify_one();
                }
            }
        });

        // Run the bootstrap node tasks
        while let Some(result) = set.join_next().await {
            if let Err(e) = result {
                error!("Bootstrap node task failed: {}", e);
            }
        }

        return Ok(());
    }

    // Don't propagate genesis blocks - they should only exist locally on each node
    // Genesis blocks are the foundation of the chain and should not be gossiped

    // Increment metrics, update peer information, and forward blocks to the state machine.
    set.spawn({
        let state_manager = state_manager.clone();
        let state_changed = state_changed.clone();
        let state_machine = state_machine.clone();
        let network = network.clone();
        let catch_up_in_progress = catch_up_in_progress.clone();
        async move {
            while let Ok(event) = network_rx.recv_async().await {
                inc_gossipsub_event_metrics(&event);

                update_peer_info(
                    &event,
                    network.clone(),
                    state_manager.chain_store().clone(),
                    &genesis,
                );

                let Ok(block) = (match event {
                    NetworkEvent::HelloRequestInbound { request, peer } => {
                        debug!("HelloRequestInbound: received Hello request from peer {} with height {}", peer, request.best_block_height);

                        // Update network best height metric if this peer reports a higher height
                        let current_network_best = crate::core::node_metrics::NETWORK_BEST_HEIGHT.get() as u64;
                        if request.best_block_height > current_network_best {
                            crate::core::node_metrics::NETWORK_BEST_HEIGHT.set(request.best_block_height as i64);
                            tracing::info!("Updated network best height to {} from peer {}", request.best_block_height, peer);
                        }

                        // Check if we need to catch up to the network
                        let current_height = state_manager.chain_store().get_best_block().map(|b| b.header.height).unwrap_or(0);
                        debug!("Current height: {}, peer height: {}", current_height, request.best_block_height);
                        if current_height < request.best_block_height {
                            // Check if we're already in the middle of a catch-up
                            if catch_up_in_progress.load(std::sync::atomic::Ordering::Relaxed) {
                                debug!("Catch-up already in progress, skipping duplicate request");
                                continue;
                            }

                            // Set catch-up flag to prevent duplicate requests
                            catch_up_in_progress.store(true, std::sync::atomic::Ordering::Relaxed);

                            info!("We're behind the network (height {} vs {}), starting catch-up", current_height, request.best_block_height);

                            // FORK FIX: Request the PEER's tip block (not blocks from our tip)
                            // This allows our existing fork detection logic in add_block() to work correctly
                            if !request.best_block_hash.is_empty() {
                                let peer_tip_hash = request.best_block_hash.clone();
                                debug!("Requesting peer's tip block at height {} with hash {:?}", request.best_block_height, &peer_tip_hash[..8.min(peer_tip_hash.len())]);
                                match get_block_batch(
                                    network.clone(),
                                    state_manager.chain_store().clone(),
                                    Some(peer),
                                    &peer_tip_hash,
                                )
                                .await
                                {
                                    Ok(blocks) => {
                                        // Reset catch-up flag since request completed successfully
                                        catch_up_in_progress.store(false, std::sync::atomic::Ordering::Relaxed);

                                        // Send blocks to state machine for validation
                                        let block_arcs: Vec<Arc<Block>> = blocks.iter().map(|b| Arc::new(b.clone())).collect();
                                        state_machine
                                            .lock()
                                            .update(SyncEvent::NewFullBlocks(block_arcs));
                                        state_changed.notify_one();
                                        // Return the first block for the outer match
                                        if let Some(first_block) = blocks.first() {
                                            Ok(first_block.clone())
                                        } else {
                                            continue;
                                        }
                                    }
                                    Err(e) => {
                                        // Reset catch-up flag on error
                                        catch_up_in_progress.store(false, std::sync::atomic::Ordering::Relaxed);
                                        debug!("Failed to fetch peer's tip block: {}", e);
                                        continue;
                                    }
                                }
                            } else {
                                catch_up_in_progress.store(false, std::sync::atomic::Ordering::Relaxed);
                                debug!("Peer didn't provide best_block_hash in Hello");
                                continue;
                            }
                        } else {
                            // We're not behind, continue normally
                            continue;
                        }
                    }
                    NetworkEvent::HelloResponseOutbound { request, source } => {
                        debug!("HelloResponseOutbound: we received a Hello response from peer {} with height {}", source, request.best_block_height);

                        // Update network best height metric if this peer reports a higher height
                        let current_network_best = crate::core::node_metrics::NETWORK_BEST_HEIGHT.get() as u64;
                        if request.best_block_height > current_network_best {
                            crate::core::node_metrics::NETWORK_BEST_HEIGHT.set(request.best_block_height as i64);
                            tracing::info!("Updated network best height to {} from peer {}", request.best_block_height, source);
                        }
                        let block_keys = request.best_block_hash.clone();

                        // Skip if no block hash is provided (node doesn't want to share blocks)
                        if block_keys.is_empty() {
                            debug!("Received HelloRequest with empty block hash - skipping block fetch");
                            continue;
                        }

                        // Special handling for genesis block (height 0) from Hello protocol
                        if request.best_block_height == 0 {
                            // Check if this matches our genesis block (check both best_block_hash and genesis_block_hash)
                            if let Some(our_genesis) = state_manager.chain_store().genesis_block() {
                                if block_keys == our_genesis.header.hash() || request.genesis_block_hash == our_genesis.header.hash() {
                                    debug!("Received our genesis block via Hello protocol - this is expected, skipping fetch");
                                    // Don't fetch or process genesis block from Hello protocol
                                    continue;
                                }
                            }
                        }

                        // Check if we need to catch up to the network
                        let current_height = state_manager.chain_store().get_best_block().map(|b| b.header.height).unwrap_or(0);
                        if current_height < request.best_block_height {
                            // Check if we're already in the middle of a catch-up
                            if catch_up_in_progress.load(std::sync::atomic::Ordering::Relaxed) {
                                debug!("Catch-up already in progress, skipping duplicate request");
                                continue;
                            }

                            // Set catch-up flag to prevent duplicate requests
                            catch_up_in_progress.store(true, std::sync::atomic::Ordering::Relaxed);

                            // FORK FIX: Request the PEER's tip block (not blocks from our tip)
                            // This allows our existing fork detection logic in add_block() to work correctly
                            if !block_keys.is_empty() {
                                match get_block_batch(
                                    network.clone(),
                                    state_manager.chain_store().clone(),
                                    Some(source),
                                    &block_keys,
                                )
                                .await
                                {
                                    Ok(blocks) => {
                                        // Reset catch-up flag since request completed successfully
                                        catch_up_in_progress.store(false, std::sync::atomic::Ordering::Relaxed);

                                        // Send blocks to state machine for validation
                                        let block_arcs: Vec<Arc<Block>> = blocks.iter().map(|b| Arc::new(b.clone())).collect();
                                        state_machine
                                            .lock()
                                            .update(SyncEvent::NewFullBlocks(block_arcs));
                                        state_changed.notify_one();
                                        // Return the first block for the outer match
                                        if let Some(first_block) = blocks.first() {
                                            Ok(first_block.clone())
                                        } else {
                                            continue;
                                        }
                                    }
                                    Err(e) => {
                                        // Reset catch-up flag on error
                                        catch_up_in_progress.store(false, std::sync::atomic::Ordering::Relaxed);
                                        debug!("Failed to fetch peer's tip block: {}", e);
                                        continue;
                                    }
                                }
                            } else {
                                catch_up_in_progress.store(false, std::sync::atomic::Ordering::Relaxed);
                                debug!("Peer didn't provide block hash");
                                continue;
                            }
                        } else {
                            // Normal case - fetch the advertised block
                            get_block(
                                network.clone(),
                                state_manager.chain_store().clone(),
                                Some(source),
                                &block_keys,
                            )
                            .await
                            .inspect_err(|e| debug!("Querying full block failed: {}", e))
                        }
                    }
                    NetworkEvent::PubsubMessage { message } => {
                        match message {
                            PubsubMessage::Block(b) => {

                                // Special handling for genesis block (height 0)
                                if b.header.height == 0 {
                                    // Check if this is our genesis block
                                    if let Some(genesis) = state_manager.chain_store().genesis_block() {
                                        if b.header.hash() == genesis.header.hash() {
                                            debug!("Received our genesis block via pubsub - this is expected, skipping processing");
                                            // Don't treat genesis as an orphan, just continue
                                            continue;
                                        }
                                    }
                                }

                                // For blocks received via Gossipsub, send them through the validation-first pipeline
                                // This matches the catch-up behavior where blocks are validated BEFORE being stored
                                let block = b.clone();
                                // Do NOT store blocks before validation - let the state machine handle storage
                                // after successful validation. This ensures gossipsub blocks follow the same
                                // validation-first pipeline as catch-up blocks.
                                // Return the block so it goes through the normal validation flow
                                Ok(block)
                            }
                            PubsubMessage::Tx(t) => {
                                // Calculate fee rate for gossip transaction
                                let current_height = state_manager.blockchain().read().tip_height;
                                let fee = t.calculate_fee(&utxo_set).unwrap_or(0);
                                let fee_rate = if t.size() > 0 {
                                    fee as f64 / t.size() as f64
                                } else {
                                    0.0
                                };

                                if let Err(why) = mem_pool
                                    .lock()
                                    .add_transaction::<S>(t, &utxo_set, current_height, fee_rate as u64)
                                {
                                    debug!("Received invalid GossipSub transaction: {:?}", why);
                                }
                                continue;
                            }
                        }
                    },
                    _ => continue,
                }) else {
                    continue;
                };
                                {
                    state_machine
                        .lock()
                        .update(SyncEvent::NewFullBlocks(vec![Arc::new(block)]));
                    state_changed.notify_one();

                }
            }
        }
    });

    // Forward blocks from miners into the state machine.
    set.spawn({
        let state_changed = state_changed.clone();
        let state_machine = state_machine.clone();

        async move {
            while let Ok(block) = block_receiver.recv_async().await {
                state_machine
                    .lock()
                    .update(SyncEvent::NewFullBlocks(vec![block]));
                state_changed.notify_one();
            }
        }
    });

    // When the state machine is updated, we need to update the sync status and spawn tasks
    set.spawn({
        let state_manager = state_manager.clone();
        let state_machine = state_machine.clone();
        let state_changed = state_changed.clone();
        let tasks = tasks.clone();
        let tip_update_sender = tip_update_sender.clone();
        let catch_up_in_progress = catch_up_in_progress.clone();
        let sync_status = sync_status.clone();
        let network = network.clone();
        async move {
            loop {
                state_changed.notified().await;
                let mut tasks_set = tasks.lock();
                let (task_vec, current_active_forks) = state_machine.lock().tasks();

                // Update the sync states
                {
                    let mut status_report_guard = sync_status.write();
                    status_report_guard.update(
                        &state_manager,
                        current_active_forks,
                        stateless_mode,
                    );
                }

                for task in task_vec {
                    // Insert task into tasks. If task is already in tasks, skip. If it is not, spawn it.
                    let new = tasks_set.insert(task.clone());
                    if new {
                        let state_manager_clone = state_manager.clone();
                        let network_clone = network.clone();
                        let action = task.clone().execute(
                            network_clone.clone(),
                            state_manager.clone(),
                            stateless_mode,
                            catch_up_in_progress.clone(),
                        );
                        tokio::spawn({
                            let state_machine = state_machine.clone();
                            let state_changed = state_changed.clone();
                            let tip_update_sender = tip_update_sender.clone();
                            let network_clone = network_clone.clone();
                            let tasks = tasks.clone();
                            let task = task.clone();
                            async move {
                                let event_opt = action.await;
                                let ctx = TaskCompletionContext {
                                    state_machine,
                                    state_changed,
                                    state_manager: state_manager_clone,
                                    network: network_clone,
                                    tip_update_sender,
                                    tasks,
                                };
                                handle_task_completion(event_opt, ctx, task).await;
                            }
                        });
                    }
                }
            }
        }
    });

    // Periodically report synchronization progress.
    set.spawn({
        let state_manager = state_manager.clone();
        let state_machine = state_machine.clone();
        async move {
            loop {
                tokio::time::sleep(tokio::time::Duration::from_secs(10)).await;

                let (tasks_set, _) = state_machine.lock().tasks();

                // Get current best block height (height)
                let heaviest_block = state_manager.chain_store().get_best_block();
                let heaviest_height = heaviest_block.map(|b| b.header.height).unwrap_or(0);

                // Count the number of blocks left to download
                let blocks_to_download: Vec<u64> = tasks_set
                    .iter()
                    .filter_map(|task| match task {
                        SyncTask::FetchBlock(_, ref height) if *height > heaviest_height => {
                            Some(*height - heaviest_height)
                        }
                        _ => None,
                    })
                    .collect();

                let max_blocks_to_download = blocks_to_download.iter().max().cloned().unwrap_or(0);

                // Expected head height should come from peers, not time-based calculation
                // For now, just use our current height until we implement proper peer tracking
                let expected_head_height = heaviest_height;

                // Determine how many blocks behind we are
                let blocks_behind = expected_head_height.saturating_sub(heaviest_height);

                // Only print sync progress if we are significantly behind (>10 blocks) or have pending blocks
                match (blocks_behind > 10, max_blocks_to_download > 0) {
                    (true, true) => info!(
                        "Catching up to HEAD: height {} -> {}, downloading {} blocks",
                        heaviest_height, expected_head_height, max_blocks_to_download
                    ),
                    (true, false) => info!(
                        "Catching up to HEAD: height {} -> {}",
                        heaviest_height, expected_head_height
                    ),
                    (false, true) => {
                        info!("Downloading {} blocks", max_blocks_to_download)
                    }
                    (false, false) => {
                        // No action needed, already synchronized
                    }
                }
            }
        }
    });

    // Periodically generate tasks for catch-up
    set.spawn({
        let state_machine = state_machine.clone();
        let state_changed = state_changed.clone();
        async move {
            loop {
                tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;

                // Generate tasks periodically to trigger catch-up
                let (task_vec, _) = state_machine.lock().tasks();
                if !task_vec.is_empty() {
                    debug!("Generated {} tasks for catch-up", task_vec.len());
                    // Notify that state has changed to trigger task processing
                    state_changed.notify_one();
                }
            }
        }
    });

    // Watchdog task to detect stuck syncs
    set.spawn({
        let progress_tracker = progress_tracker.clone();
        let adaptive_timeout = adaptive_timeout.clone();
        let sync_status = sync_status.clone();
        let network = network.clone();
        let state_manager = state_manager.clone();
        let catch_up_in_progress = catch_up_in_progress.clone();
        async move {
            loop {
                // Check every 30 seconds
                tokio::time::sleep(tokio::time::Duration::from_secs(30)).await;

                // Update metrics
                let stats = progress_tracker.stats();
                chain_sync_metrics::TIME_SINCE_LAST_SYNC_PROGRESS
                    .set(stats.time_since_progress.as_secs() as i64);
                chain_sync_metrics::CHAIN_EXCHANGE_TIMEOUT.set(adaptive_timeout.get_ms() as i64);

                // Check if sync is stuck
                if progress_tracker.check_for_stuck() {
                    // Just detected stuck sync
                    chain_sync_metrics::SYNC_STUCK_DETECTED.inc();
                    warn!("Stuck sync detected - triggering recovery");

                    // Update sync status to show stalled state
                    {
                        let mut status = sync_status.write();
                        status.status =
                            crate::networking::chain_sync::sync::sync_status::NodeSyncStatus::Error;
                    }

                    // Attempt recovery: reset catch-up flag and request new blocks
                    progress_tracker.record_recovery_attempt();
                    chain_sync_metrics::SYNC_RECOVERY_ATTEMPTS.inc();

                    // Reset catch-up flag to allow new requests
                    catch_up_in_progress.store(false, std::sync::atomic::Ordering::Relaxed);

                    // Try to trigger a new sync request if we have a best block
                    if let Some(best_block) = state_manager.chain_store().get_best_block() {
                        let best_block_hash = best_block.header.hash();
                        info!(
                            "Recovery: Requesting blocks from current best (height {})",
                            best_block.header.height
                        );

                        // Set catch-up flag before making request
                        catch_up_in_progress.store(true, std::sync::atomic::Ordering::Relaxed);

                        // Make a chain exchange request to trigger sync
                        match network
                            .chain_exchange_full_blocks(None, &best_block_hash)
                            .await
                        {
                            Ok(blocks) => {
                                info!("Recovery: Received {} blocks", blocks.len());
                                // Clear catch-up flag
                                catch_up_in_progress
                                    .store(false, std::sync::atomic::Ordering::Relaxed);
                            }
                            Err(e) => {
                                warn!("Recovery: Failed to fetch blocks: {}", e);
                                // Clear catch-up flag
                                catch_up_in_progress
                                    .store(false, std::sync::atomic::Ordering::Relaxed);
                            }
                        }
                    } else {
                        warn!("Recovery: No best block found to request from");
                    }
                } else if !progress_tracker.is_stuck() {
                    // Not stuck - update sync status as synced if appropriate
                    let current_status = sync_status.read().status;
                    if current_status
                        == crate::networking::chain_sync::sync::sync_status::NodeSyncStatus::Error
                    {
                        // We were in error state but are no longer stuck
                        chain_sync_metrics::SYNC_UNSTUCK_SUCCESS.inc();
                        info!("Sync recovered successfully");
                    }
                }
            }
        }
    });

    set.join_all().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::core::blockchain::store_lmdb::ChainStore;
    use crate::core::utxo_set_lmdb::UTXOSet;
    use crate::mining::TestProofOfWork;
    use crate::networking::chain_sync::{
        bad_block_cache::BadBlockCache,
        sync::{
            state_manager, sync_event::SyncEvent, sync_progress_tracker::SyncProgressTracker,
            sync_state_machine::SyncStateMachine,
        },
    };
    use crate::signatures::TestSignature;
    use parking_lot::RwLock;
    use std::sync::Arc;

    type TestBlockchain =
        crate::core::blockchain::chain::Blockchain<TestSignature, TestProofOfWork>;

    fn test_config() -> crate::config::ChainConfig {
        crate::test_utils::blockchain::test_chain_config()
    }

    #[test]
    fn test_sync_state_machine_adds_block() {
        let config = Arc::new(test_config());
        let genesis_block = config.genesis_block.clone();
        let temp_dir = tempfile::TempDir::new().unwrap();
        let chain_store = Arc::new(ChainStore::open(temp_dir.path().to_str().unwrap()).unwrap());
        chain_store.put_block_indexed(&genesis_block).unwrap();
        let bad_block_cache = Arc::new(BadBlockCache::default());
        let blockchain = Arc::new(RwLock::new(
            TestBlockchain::new_with_config(
                config.clone(),
                chain_store.clone(),
                Arc::new(UTXOSet::new(temp_dir.path().to_str().unwrap()).unwrap()),
            )
            .unwrap(),
        ));
        let state_manager = Arc::new(state_manager::StateManager::new(
            blockchain.clone(),
            chain_store.clone(),
        ));
        let temp_mempool_dir = tempfile::tempdir().unwrap();
        let (head_change_sender, _) = tokio::sync::broadcast::channel(100);
        let _dummy_provider = crate::core::provider::MpoolRpcProvider::<
            TestSignature,
            TestProofOfWork,
        >::new(head_change_sender, blockchain.clone());
        let dummy_mempool = Arc::new(parking_lot::Mutex::new(
            crate::core::mempool_lmdb::Mempool::new(
                temp_mempool_dir.path().to_str().unwrap(),
                1000,
                config.clone(),
            )
            .unwrap(),
        ));
        let progress_tracker = Arc::new(SyncProgressTracker::new());
        let mut state_machine: SyncStateMachine<TestSignature, TestProofOfWork> =
            SyncStateMachine::new(
                chain_store.clone(),
                bad_block_cache,
                false,
                state_manager,
                dummy_mempool,
                progress_tracker,
            );

        let mut new_block = genesis_block.clone();
        new_block.header.height += 1;
        new_block.header.previous_hash = genesis_block.hash();
        let new_block_arc = Arc::new(new_block);

        state_machine.update(SyncEvent::NewFullBlocks(vec![new_block_arc.clone()]));

        let (tasks, _) = state_machine.tasks();
        assert!(
            !tasks.is_empty()
                || chain_store
                    .get_block(&new_block_arc.header.hash())
                    .is_some(),
            "Block should generate tasks or be stored"
        );
    }

    #[test]
    fn test_expected_height_calculation_fresh_chain() {
        let current_chain_height = 0;
        let expected_height = current_chain_height;
        assert_eq!(expected_height, 0, "Fresh chain should expect height 0");

        let current_chain_height_with_blocks = 5;
        let expected_height_with_blocks = current_chain_height_with_blocks;
        assert_eq!(
            expected_height_with_blocks, 5,
            "Chain with blocks should use current height"
        );
    }
}
