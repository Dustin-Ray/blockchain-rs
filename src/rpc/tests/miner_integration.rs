#![cfg(test)]

use parking_lot::{Mutex, RwLock};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::mpsc;

use crate::core::blockchain::chain::Blockchain;
use crate::core::blockchain::store_lmdb::ChainStore;
use crate::core::blockchain::Block;
use crate::core::mempool_lmdb::Mempool;
use crate::core::provider::MpoolRpcProvider;
use crate::mining::TestProofOfWork;
use crate::rpc::{start_rpc, MiningWork, RPCState};
use crate::signatures::TestSignature;
use crate::test_utils::blockchain::test_chain_config;

use jsonrpsee::core::client::ClientT;

fn setup_test_state(tmpdir: &TempDir) -> RPCState<TestSignature, TestProofOfWork, Arc<ChainStore>> {
    let config = Arc::new(test_chain_config());

    let chain_store =
        Arc::new(ChainStore::open(tmpdir.path().join("chain_store").to_str().unwrap()).unwrap());
    let utxo_set = Arc::new(
        crate::core::utxo_set_lmdb::UTXOSet::load(tmpdir.path().join("utxo").to_str().unwrap())
            .expect("Failed to create UTXO set"),
    );
    let blockchain = Arc::new(RwLock::new(
        Blockchain::<TestSignature, TestProofOfWork>::new_with_config(
            config.clone(),
            chain_store.clone(),
            utxo_set,
        )
        .unwrap(),
    ));
    let (head_change_sender, _) = tokio::sync::broadcast::channel(100);
    let _provider = Arc::new(MpoolRpcProvider::new(
        head_change_sender,
        blockchain.clone(),
    ));
    let mempool = Arc::new(Mutex::new(
        Mempool::new(
            tmpdir.path().join("mempool").to_str().unwrap(),
            100,
            config,
        )
        .unwrap(),
    ));
    let (shutdown_tx, _shutdown_rx) = mpsc::channel(1);
    let (miner_notifications, _) = tokio::sync::broadcast::channel(100);

    RPCState {
        store: chain_store.into(),
        blockchain,
        mempool,
        start_time: std::time::Instant::now(),
        shutdown_tx,
        block_sender: None,
        miner_notifications,
        tip_update_notifications: tokio::sync::broadcast::channel(100).0,
        block_feedback_sender: tokio::sync::mpsc::channel(100).0,
        is_bootstrap: false,
        network_sender: None,
        peer_manager: Arc::new(crate::networking::libp2p::peer_manager::PeerManager::default()),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore]
async fn test_mining_rpc_endpoints() {
    let tmpdir = TempDir::new().unwrap();
    let rpc_state = setup_test_state(&tmpdir);
    let addr: SocketAddr = "127.0.0.1:3456".parse().unwrap();
    tokio::spawn(start_rpc(rpc_state, addr));
    tokio::time::sleep(Duration::from_millis(500)).await;

    let client = jsonrpsee::http_client::HttpClientBuilder::default()
        .build(format!("http://{}/rpc/v0", addr))
        .unwrap();

    let work: MiningWork = client
        .request::<MiningWork, (&[(); 0],)>("mining_getWork", (&[],))
        .await
        .expect("mining_getWork should succeed");
    assert_eq!(work.transactions.len(), 0);
    assert_eq!(work.coinbase_data, b"Mining Reward");

    let bad_block = vec![1, 2, 3, 4, 5];
    let res: Result<String, _> = client.request("mining_submitBlock", (&bad_block,)).await;
    assert!(res.is_err(), "Invalid block should be rejected");

    let config = test_chain_config();
    let block = config.genesis_block.clone();
    let block_bytes = bincode::serialize(&block).unwrap();
    let res: Result<String, _> = client.request("mining_submitBlock", (&block_bytes,)).await;
    assert!(res.is_err());
}
