use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{anyhow, Result};
use parking_lot::{Mutex, RwLock};
use tracing::{debug, info, warn};

use crate::config::NodeConfig;
use crate::core::blockchain::chain::Blockchain;
use crate::core::blockchain::store_lmdb::ChainStore;
use crate::core::mempool_lmdb::Mempool;
use crate::core::provider::MpoolRpcProvider;
use crate::core::utxo_set_lmdb::UTXOSet;
use crate::mining::ProofOfWork;
use crate::networking::chain_sync::chain_follower::ChainFollower;
use crate::networking::chain_sync::network_context::SyncNetworkContext;
use crate::networking::chain_sync::sync::state_manager::StateManager;
use crate::networking::libp2p::config::Libp2pConfig;
use crate::networking::libp2p::peer_manager::PeerManager;
use crate::networking::libp2p::service::Libp2pService;
use crate::networking::{NetworkEvent, NetworkMessage};
use crate::rpc::{start_rpc, RPCState};
use crate::signatures::Signature;

/// Launches and manages a blockchain node from a [`NodeConfig`].
///
/// The launcher is generic over `S` (signature scheme) and `P` (proof-of-work algorithm),
/// allowing callers to plug in their own cryptographic primitives.
///
/// # Example
///
/// ```rust,no_run
/// use blockchain_rs::{NodeLauncher, NodeConfig, ChainConfig, NodeRole};
/// use blockchain_rs::signatures::Signature;
/// use blockchain_rs::mining::ProofOfWork;
/// use std::sync::Arc;
///
/// async fn run_node<S: Signature + 'static, P: ProofOfWork>() {
///     let chain_config = Arc::new(make_my_chain_config());
///     let node_config = NodeConfig::bootstrap(chain_config, "/ip4/0.0.0.0/tcp/6009");
///     let launcher = NodeLauncher::<S, P>::new(node_config);
///     launcher.run().await.expect("node crashed");
/// }
/// # fn make_my_chain_config() -> ChainConfig { todo!() }
/// ```
pub struct NodeLauncher<S: Signature + Sync + Send + 'static, P: ProofOfWork> {
    config: NodeConfig,
    _phantom: std::marker::PhantomData<(S, P)>,
}

impl<S: Signature + Sync + Send + 'static, P: ProofOfWork> NodeLauncher<S, P> {
    pub fn new(config: NodeConfig) -> Self {
        Self {
            config,
            _phantom: std::marker::PhantomData,
        }
    }

    /// Start the node and block until shutdown (Ctrl+C or fatal error).
    pub async fn run(self) -> Result<()> {
        let cfg = &self.config;
        let chain = &cfg.chain;

        info!(
            "Starting {} node on network '{}'",
            if cfg.role.is_bootstrap() {
                "bootstrap"
            } else {
                "participant"
            },
            chain.network_name
        );

        // -- Storage --
        let chain_db_path = PathBuf::from(&cfg.chain_db_path);
        let chain_store_db_path = chain_db_path.join("chain_store_db");
        let utxo_db_path = chain_db_path.join("utxo_db");
        let mempool_db_path = chain_db_path.join("mempool_db");

        std::fs::create_dir_all(&chain_store_db_path)?;
        std::fs::create_dir_all(&utxo_db_path)?;
        std::fs::create_dir_all(&mempool_db_path)?;

        let chain_store = Arc::new(
            ChainStore::open(
                chain_store_db_path
                    .to_str()
                    .ok_or_else(|| anyhow!("Invalid chain_store_db path"))?,
            )
            .map_err(|e| anyhow!("Failed to open chain store: {}", e))?,
        );

        let utxo_set = Arc::new(
            UTXOSet::load(
                utxo_db_path
                    .to_str()
                    .ok_or_else(|| anyhow!("Invalid utxo_db path"))?,
            )
            .map_err(|e| anyhow!("Failed to load UTXO set: {}", e))?,
        );

        let blockchain = Arc::new(RwLock::new(
            Blockchain::<S, P>::new_with_config(
                cfg.chain.clone(),
                chain_store.clone(),
                utxo_set.clone(),
            )
            .map_err(|e| anyhow!("Failed to create blockchain: {}", e))?,
        ));

        // Mempool
        let (head_change_sender, _) = tokio::sync::broadcast::channel(100);
        let _provider = Arc::new(MpoolRpcProvider::<S, P>::new(
            head_change_sender,
            blockchain.clone(),
        ));
        let mempool = Arc::new(Mutex::new(
            Mempool::load(
                mempool_db_path
                    .to_str()
                    .ok_or_else(|| anyhow!("Invalid mempool_db path"))?,
                chain.mempool_max_size,
                cfg.chain.clone(),
            )
            .map_err(|e| anyhow!("Failed to create mempool: {}", e))?,
        ));

        let peer_manager = Arc::new(PeerManager::default());
        let (tip_update_notifications, _) = tokio::sync::broadcast::channel(100);

        // -- Chain follower --
        let (network_sender, network_receiver) = flume::unbounded::<NetworkMessage>();
        let (event_sender, event_receiver) = flume::unbounded::<NetworkEvent>();

        let sync_network_context = SyncNetworkContext::new(
            network_sender.clone(),
            peer_manager.clone(),
            chain_store.clone(),
        );

        let state_manager = Arc::new(StateManager::new(blockchain.clone(), chain_store.clone()));

        let chain_follower = ChainFollower::<S, P, _>::with_tip_updates(
            state_manager,
            sync_network_context,
            Arc::new(chain.genesis_block.clone()),
            event_receiver,
            false,
            mempool.clone(),
            utxo_set.clone(),
            tip_update_notifications.clone(),
        );

        let block_sender = chain_follower.block_sender();

        // -- Libp2p --
        let is_bootstrap = cfg.role.is_bootstrap();

        let bootstrap_peers = if is_bootstrap {
            vec![]
        } else {
            cfg.bootstrap_peers
                .iter()
                .map(|p| {
                    p.parse()
                        .map_err(|e| anyhow!("Invalid bootstrap peer '{}': {}", p, e))
                })
                .collect::<Result<Vec<_>>>()?
        };

        let listen_addr = cfg
            .listen_addr
            .parse()
            .map_err(|e| anyhow!("Invalid listen multiaddr: {}", e))?;

        let libp2p_config = Libp2pConfig {
            listening_multiaddrs: vec![listen_addr],
            bootstrap_peers,
            kademlia: !is_bootstrap,
            target_peer_count: cfg.target_peer_count,
        };

        let keypair_path = if is_bootstrap {
            PathBuf::from("artifacts/.node_key")
        } else {
            chain_db_path.join(".node_key")
        };
        let net_keypair = crate::networking::libp2p::keypair::get_or_create_keypair(&keypair_path)?;

        let genesis_hash = chain.genesis_block.header.hash();

        let libp2p_service = Libp2pService::new_with_channels(
            libp2p_config,
            chain_store.clone(),
            peer_manager.clone(),
            net_keypair,
            &chain.network_name,
            genesis_hash,
            network_receiver,
            event_sender,
            is_bootstrap,
        )
        .await?;

        // -- RPC --
        let rpc_addr: std::net::SocketAddr = format!("127.0.0.1:{}", cfg.rpc_port)
            .parse()
            .map_err(|e| anyhow!("Invalid RPC address: {}", e))?;

        let (shutdown_tx, _shutdown_rx) = tokio::sync::mpsc::channel(1);
        let (miner_notifications, _) = tokio::sync::broadcast::channel(100);
        let (block_feedback_sender, mut block_feedback_receiver) = tokio::sync::mpsc::channel(100);

        let rpc_state = RPCState {
            store: chain_store.clone(),
            blockchain: blockchain.clone(),
            mempool: mempool.clone(),
            start_time: std::time::Instant::now(),
            shutdown_tx,
            block_sender: Some(block_sender.clone()),
            tip_update_notifications: tip_update_notifications.clone(),
            miner_notifications,
            block_feedback_sender,
            is_bootstrap,
            network_sender: Some(network_sender),
            peer_manager: peer_manager.clone(),
        };

        let block_sender_for_feedback = Some(block_sender);
        tokio::spawn(async move {
            while let Some((block, feedback_tx)) = block_feedback_receiver.recv().await {
                if let Some(bs) = &block_sender_for_feedback {
                    if let Err(e) = bs.try_send(block) {
                        let _ = feedback_tx
                            .send(Err(format!("Failed to send to chain follower: {}", e)));
                        continue;
                    }
                    let _ = feedback_tx.send(Ok(()));
                } else {
                    let _ = feedback_tx.send(Err("Chain follower not available".to_string()));
                }
            }
        });

        tokio::spawn(async move {
            if let Err(e) = start_rpc(rpc_state, rpc_addr).await {
                tracing::error!("RPC server failed: {e}");
            }
        });

        info!("Node ready - RPC on {}", rpc_addr);

        // -- Run services --
        let mut services = tokio::task::JoinSet::new();

        services.spawn(async move {
            debug!("Starting libp2p service");
            libp2p_service.run().await
        });

        services.spawn(async move {
            debug!("Starting chain follower (bootstrap: {})", is_bootstrap);
            chain_follower.run(is_bootstrap).await
        });

        tokio::select! {
            result = async {
                while let Some(join_result) = services.join_next().await {
                    match join_result {
                        Ok(Ok(())) => continue,
                        Ok(Err(e)) => {
                            warn!("Service failed: {}", e);
                            return Err(e);
                        }
                        Err(e) => {
                            warn!("Service task panicked: {}", e);
                            return Err(anyhow!("Service task panicked: {}", e));
                        }
                    }
                }
                Ok(())
            } => result,
            _ = tokio::signal::ctrl_c() => {
                info!("Received shutdown signal");
                services.shutdown().await;
                Ok(())
            }
        }
    }
}
