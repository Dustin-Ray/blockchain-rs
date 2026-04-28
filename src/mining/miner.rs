use crate::core::blockchain::Block;

/// Trait for RPC-based mining operations
/// All mining should happen through RPC, not embedded in the node
#[allow(async_fn_in_trait)]
pub trait RpcMiner: Send + Sync {
    /// Get mining work from the RPC server
    async fn get_work(&self) -> anyhow::Result<crate::rpc::MiningWork>;

    /// Submit a mined block to the RPC server
    async fn submit_block(&self, block: &Block) -> anyhow::Result<String>;

    /// Mine a block with the given work, monitoring for work changes
    async fn mine_block_with_monitoring(
        &self,
        work: &crate::rpc::MiningWork,
        work_change_rx: tokio::sync::oneshot::Receiver<()>,
    ) -> anyhow::Result<Block>;
}
