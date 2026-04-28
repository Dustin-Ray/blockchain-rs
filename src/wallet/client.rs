//! RPC client for wallet operations

use super::*;
use crate::core::transactions::transaction::{Input, Output, QDWScript, Transaction};
// We'll define our own ChainTip struct to avoid import issues
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone)]
pub struct ChainTip {
    pub height: u64,
    pub hash: [u8; 32],
    pub difficulty: u64,
    pub total_work: String,
    pub timestamp: u64,
}
use crate::signatures::Signature;
use jsonrpsee::{
    core::client::ClientT,
    http_client::{HttpClient, HttpClientBuilder},
    rpc_params,
};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::RwLock;

/// RPC-based wallet implementation, generic over the signature scheme.
pub struct RpcWallet<S: Signature + 'static> {
    client: HttpClient,
    config: WalletConfig,
    keystore: Arc<RwLock<Keystore<S>>>,
    utxo_manager: Arc<RwLock<UtxoManager>>,
    locked: bool,
    unlock_timeout: Option<std::time::Instant>,
}

impl<S: Signature + 'static> RpcWallet<S> {
    /// Create a new RPC wallet
    pub fn new() -> Self {
        let client = HttpClientBuilder::default()
            .build("http://127.0.0.1:2345")
            .expect("Failed to create HTTP client");

        Self {
            client,
            config: WalletConfig::default(),
            keystore: Arc::new(RwLock::new(Keystore::<S>::new())),
            utxo_manager: Arc::new(RwLock::new(UtxoManager::new())),
            locked: true,
            unlock_timeout: None,
        }
    }

    /// Create wallet with custom RPC URL
    pub fn with_rpc_url(rpc_url: &str) -> Result<Self, WalletError> {
        let client = HttpClientBuilder::default()
            .build(rpc_url)
            .map_err(WalletError::Rpc)?;

        let config = WalletConfig {
            rpc_url: rpc_url.to_string(),
            ..Default::default()
        };

        Ok(Self {
            client,
            config,
            keystore: Arc::new(RwLock::new(Keystore::<S>::new())),
            utxo_manager: Arc::new(RwLock::new(UtxoManager::new())),
            locked: true,
            unlock_timeout: None,
        })
    }

    /// Get chain tip information
    async fn get_chain_tip(&self) -> Result<ChainTip, WalletError> {
        let tip: ChainTip = self.client.request("chain_get_tip", rpc_params![]).await?;
        Ok(tip)
    }

    /// Get transaction from node
    async fn get_node_transaction(&self, txid: &str) -> Result<Option<Value>, WalletError> {
        match self
            .client
            .request::<Value, _>("chain_get_transaction", rpc_params![txid])
            .await
        {
            Ok(tx) => Ok(Some(tx)),
            Err(jsonrpsee::core::ClientError::Call(err)) if err.code() == -5 => {
                // Transaction not found
                Ok(None)
            }
            Err(e) => Err(WalletError::Rpc(e)),
        }
    }

    /// Submit transaction to mempool
    async fn submit_transaction(&self, tx_hex: &str) -> Result<String, WalletError> {
        let txid: String = self
            .client
            .request("submitrawtransaction", rpc_params![tx_hex])
            .await?;
        Ok(txid)
    }

    /// Scan for wallet transactions
    async fn scan_transactions(&self) -> Result<Vec<WalletTransaction>, WalletError> {
        let keystore = self.keystore.read().await;
        let addresses = keystore.get_all_addresses();
        let mut wallet_transactions = Vec::new();

        // Get current chain height
        let tip = self.get_chain_tip().await?;
        let current_height = tip.height;

        // Scan all blocks for transactions involving our addresses
        // For a full wallet scan, we need to check the entire chain
        let scan_depth = current_height; // Scan entire chain

        tracing::debug!(
            "Scanning {} blocks (from 0 to {})",
            current_height + 1,
            current_height
        );
        let mut blocks_scanned = 0;
        let mut blocks_failed = 0;

        for height in (current_height.saturating_sub(scan_depth)..=current_height).rev() {
            match self
                .client
                .request::<Value, _>("chain_get_block_by_height", rpc_params![height])
                .await
            {
                Ok(block) => {
                    blocks_scanned += 1;
                    if blocks_scanned % 100 == 0 {
                        tracing::debug!(
                            "Scanned {} blocks, found {} transactions so far...",
                            blocks_scanned,
                            wallet_transactions.len()
                        );
                    }
                    // Extract block timestamp (seconds since epoch)
                    let block_time = block["time"].as_u64().unwrap_or(0);

                    if let Some(transactions) = block["transactions"].as_array() {
                        for tx in transactions {
                            if let Some(wallet_tx) = self
                                .process_transaction_for_wallet(
                                    tx,
                                    &addresses,
                                    height,
                                    current_height,
                                    block_time,
                                )
                                .await?
                            {
                                wallet_transactions.push(wallet_tx);
                            }
                        }
                    }
                }
                Err(e) => {
                    blocks_failed += 1;
                    if blocks_failed <= 5 {
                        tracing::warn!("Failed to fetch block {}: {:?}", height, e);
                    }
                    continue; // Skip blocks we can't fetch
                }
            }
        }

        tracing::debug!(
            "Scan complete: {} blocks scanned, {} blocks failed, {} transactions found",
            blocks_scanned,
            blocks_failed,
            wallet_transactions.len()
        );

        // Also check mempool
        tracing::debug!("Checking mempool for pending transactions...");
        match self
            .client
            .request::<Value, _>("getrawmempool", rpc_params![true])
            .await
        {
            Ok(mempool) => {
                if let Some(mempool_txs) = mempool.as_object() {
                    tracing::debug!("Found {} transactions in mempool", mempool_txs.len());

                    // Fallback timestamp for any entries without stored time
                    let fallback_time = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs();

                    for (txid, tx_info) in mempool_txs {
                        tracing::trace!("Checking mempool transaction: {}", txid);

                        // Extract first_seen timestamp from verbose mempool response
                        let tx_time = tx_info["time"].as_u64().unwrap_or(fallback_time);

                        match self.get_node_transaction(txid).await {
                            Ok(Some(tx)) => {
                                if let Some(wallet_tx) = self
                                    .process_transaction_for_wallet(
                                        &tx,
                                        &addresses,
                                        0,
                                        current_height,
                                        tx_time,
                                    )
                                    .await?
                                {
                                    tracing::info!(
                                        "Found wallet transaction in mempool: {} (amount: {})",
                                        txid,
                                        wallet_tx.amount
                                    );
                                    wallet_transactions.push(wallet_tx);
                                } else {
                                    tracing::trace!(
                                        "Transaction {} does not involve wallet addresses",
                                        txid
                                    );
                                }
                            }
                            Ok(None) => {
                                tracing::trace!("Transaction {} not found", txid);
                            }
                            Err(e) => {
                                tracing::debug!("Failed to get transaction {}: {:?}", txid, e);
                            }
                        }
                    }
                }
            }
            Err(e) => {
                tracing::debug!("Failed to query mempool: {:?}", e);
            }
        }

        Ok(wallet_transactions)
    }

    /// Process a transaction to see if it involves wallet addresses
    async fn process_transaction_for_wallet(
        &self,
        tx: &Value,
        addresses: &[WalletAddress],
        block_height: u64,
        current_height: u64,
        block_time: u64,
    ) -> Result<Option<WalletTransaction>, WalletError> {
        let txid = tx["hash"]
            .as_array()
            .and_then(|arr| {
                let bytes: Result<Vec<u8>, _> = arr
                    .iter()
                    .map(|v| v.as_u64().map(|n| n as u8))
                    .collect::<Option<Vec<_>>>()
                    .ok_or(());
                bytes.ok()
            })
            .map(hex::encode)
            .unwrap_or_default();

        let mut involved_addresses = Vec::new();
        let mut net_amount = 0i64;
        let mut is_coinbase = false;

        // Check inputs (spending from our addresses)
        if let Some(inputs) = tx["inputs"].as_array() {
            for input in inputs {
                // Check if this is a coinbase input
                let prev_txid = input["prev_txid"]
                    .as_array()
                    .map(|arr| arr.iter().all(|v| v.as_u64().unwrap_or(1) == 0))
                    .unwrap_or(false);
                let vout_index = input["vout_index"].as_u64().unwrap_or(0);

                if prev_txid && vout_index == 0xffffffff {
                    is_coinbase = true;
                    continue;
                }

                // For regular inputs, we'd need to look up the previous output
                // to see if it was ours (this is complex, skipping for now)
            }
        }

        // Check outputs (receiving to our addresses)
        if let Some(outputs) = tx["outputs"].as_array() {
            for (vout, output) in outputs.iter().enumerate() {
                let amount = output["amount"].as_u64().unwrap_or(0);

                if let Some(script) = output["script"].as_object() {
                    if let Some(pubkey_hash_array) = script["pubkey_hash"].as_array() {
                        let pubkey_hash: Result<[u8; 20], _> = pubkey_hash_array
                            .iter()
                            .map(|v| v.as_u64().map(|n| n as u8))
                            .collect::<Option<Vec<_>>>()
                            .ok_or(())
                            .and_then(|bytes| bytes.try_into().map_err(|_| ()));

                        if let Ok(pubkey_hash) = pubkey_hash {
                            // Check if this pubkey hash matches any of our addresses
                            for addr in addresses {
                                if addr.pubkey_hash == pubkey_hash {
                                    involved_addresses.push(addr.address.clone());
                                    net_amount += amount as i64;

                                    // Update UTXO manager
                                    let mut utxo_manager = self.utxo_manager.write().await;
                                    let wallet_utxo = WalletUtxo {
                                        txid: hex::decode(&txid)
                                            .unwrap_or_default()
                                            .try_into()
                                            .unwrap_or([0; 32]),
                                        vout: vout as u32,
                                        amount,
                                        script: QDWScript::new(pubkey_hash),
                                        address: addr.address.clone(),
                                        confirmations: if block_height > 0 {
                                            current_height - block_height + 1
                                        } else {
                                            0
                                        },
                                        is_coinbase: output["is_coinbase"]
                                            .as_bool()
                                            .unwrap_or(false),
                                        block_height: if block_height > 0 {
                                            Some(block_height)
                                        } else {
                                            None
                                        },
                                        block_hash: None, // Would need to fetch block hash
                                        spendable: true,
                                    };
                                    utxo_manager.add_utxo(wallet_utxo);
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }

        if !involved_addresses.is_empty() {
            let category = if is_coinbase {
                if block_height > 0 && current_height - block_height < self.config.coinbase_maturity
                {
                    TransactionCategory::Immature
                } else {
                    TransactionCategory::Generate
                }
            } else if net_amount > 0 {
                TransactionCategory::Receive
            } else {
                TransactionCategory::Send
            };

            let confirmations = if block_height > 0 {
                current_height - block_height + 1
            } else {
                0
            };

            Ok(Some(WalletTransaction {
                txid,
                confirmations,
                block_height: if block_height > 0 {
                    Some(block_height)
                } else {
                    None
                },
                block_hash: None, // Would need to fetch
                time: block_time, // Already in seconds from chain
                amount: net_amount,
                fee: None, // Would need to calculate
                category,
                addresses: involved_addresses,
                label: None,
            }))
        } else {
            Ok(None)
        }
    }

    /// Get address pool status for GUI display
    pub async fn get_pool_status(&self) -> (u32, u32, bool, bool) {
        let keystore = self.keystore.read().await;
        (
            keystore.remaining_addresses(),
            keystore.pool_size,
            keystore.pool_is_low(),
            keystore.needs_backup(),
        )
    }

    /// Save UTXO state to disk
    fn save_utxo_state(&self) -> Result<(), WalletError> {
        let utxo_path = Path::new(&self.config.data_dir).join("utxos.json");
        // Use try_read to avoid deadlock - if we can't get lock, skip save
        // (it will be saved on next operation)
        if let Ok(utxo_manager) = self.utxo_manager.try_read() {
            utxo_manager.save(&utxo_path)?;
            tracing::debug!("Saved UTXO state to {:?}", utxo_path);
        }
        Ok(())
    }

    /// Mark wallet as backed up (clears backup requirement)
    pub async fn mark_backed_up(&mut self) -> Result<(), WalletError> {
        let mut keystore = self.keystore.write().await;
        keystore.mark_backed_up()?;

        // Save updated metadata
        let keystore_path = Path::new(&self.config.data_dir).join(&self.config.keystore_file);
        keystore.save(&keystore_path)?;

        Ok(())
    }

    /// Refill address pool after backup
    pub async fn refill_address_pool(&mut self) -> Result<(), WalletError> {
        let mut keystore = self.keystore.write().await;
        keystore.refill_pool(100)?; // Refill with 100 addresses

        // Save updated pool
        let keystore_path = Path::new(&self.config.data_dir).join(&self.config.keystore_file);
        keystore.save(&keystore_path)?;

        Ok(())
    }
}

#[async_trait::async_trait]
impl<S: Signature + 'static> Wallet for RpcWallet<S> {
    async fn init(&mut self, config: WalletConfig) -> Result<(), WalletError> {
        // Create RPC client with configured URL
        self.client = HttpClientBuilder::default()
            .build(&config.rpc_url)
            .map_err(WalletError::Rpc)?;

        // Create data directory if it doesn't exist
        std::fs::create_dir_all(&config.data_dir)?;

        // Load or create keystore
        let keystore_path = Path::new(&config.data_dir).join(&config.keystore_file);
        let mut keystore = self.keystore.write().await;

        if keystore_path.exists() {
            keystore.load(&keystore_path)?;
            tracing::info!(
                "Loaded keystore: {} keys, {} unused addresses remaining",
                keystore.keys.len(),
                keystore.remaining_addresses()
            );

            // Save immediately after load to persist v1->v2 migration if it occurred
            keystore.save(&keystore_path)?;
        } else {
            // Create new keystore with pre-generated address pool
            tracing::info!("Creating new wallet with address pool...");
            keystore.initialize_pool(10_000)?;
            keystore.save(&keystore_path)?;
            tracing::info!("New wallet created with 10,000 pre-generated addresses");
        }

        self.config = config.clone();

        // Load UTXO state if it exists
        let utxo_path = Path::new(&config.data_dir).join("utxos.json");
        let mut utxo_manager = self.utxo_manager.write().await;
        utxo_manager.load(&utxo_path)?;
        drop(utxo_manager);

        // Test RPC connection
        let _tip = self.get_chain_tip().await?;

        Ok(())
    }

    async fn get_balance(&self) -> Result<WalletBalance, WalletError> {
        let utxo_manager = self.utxo_manager.read().await;
        let utxos = utxo_manager.get_all_utxos();

        let mut confirmed = 0u64;
        let mut unconfirmed = 0u64;
        let mut immature = 0u64;

        for utxo in utxos {
            if utxo.is_coinbase && utxo.confirmations < self.config.coinbase_maturity {
                immature += utxo.amount;
            } else if utxo.confirmations >= self.config.min_confirmations as u64 {
                confirmed += utxo.amount;
            } else {
                unconfirmed += utxo.amount;
            }
        }

        let total = confirmed + unconfirmed;

        // Calculate locked balance: UTXOs that are reserved for pending transactions
        // These are UTXOs that have been selected for transaction inputs but the
        // transaction hasn't been broadcast yet, or UTXOs that are temporarily
        // reserved by the wallet for specific purposes.
        let locked = utxo_manager.get_locked_balance();

        tracing::debug!("Wallet balance calculated: confirmed={}, unconfirmed={}, immature={}, total={}, locked={}",
            confirmed, unconfirmed, immature, total, locked);

        Ok(WalletBalance {
            confirmed,
            unconfirmed,
            immature,
            total,
            locked,
        })
    }

    async fn get_new_address(
        &mut self,
        _label: Option<String>,
    ) -> Result<WalletAddress, WalletError> {
        if self.is_locked() {
            return Err(WalletError::KeyManagement("Wallet is locked".to_string()));
        }

        let mut keystore = self.keystore.write().await;

        // Get next unused address from pre-generated pool
        let key_info = keystore.get_next_unused_address()?.clone();

        // Save keystore to persist the updated next_unused_index
        let keystore_path = Path::new(&self.config.data_dir).join(&self.config.keystore_file);
        keystore.save(&keystore_path)?;

        let remaining = keystore.remaining_addresses();
        tracing::debug!(
            "Returned address from pool: {} ({} unused addresses remaining)",
            key_info.address,
            remaining
        );

        let address = WalletAddress {
            address: key_info.address.clone(),
            pubkey_hash: key_info.pubkey_hash,
            public_key: S::public_key_to_bytes(&key_info.public_key),
            label: None,
            is_change: false,
        };

        Ok(address)
    }

    async fn get_change_address(&mut self) -> Result<WalletAddress, WalletError> {
        if self.is_locked() {
            return Err(WalletError::KeyManagement("Wallet is locked".to_string()));
        }

        let mut keystore = self.keystore.write().await;

        // Get next unused address from pre-generated pool
        let key_info = keystore.get_next_unused_address()?.clone();

        // Save keystore to persist the updated next_unused_index
        let keystore_path = Path::new(&self.config.data_dir).join(&self.config.keystore_file);
        keystore.save(&keystore_path)?;

        let remaining = keystore.remaining_addresses();
        tracing::debug!(
            "Returned change address from pool: {} ({} unused addresses remaining)",
            key_info.address,
            remaining
        );

        let address = WalletAddress {
            address: key_info.address.clone(),
            pubkey_hash: key_info.pubkey_hash,
            public_key: S::public_key_to_bytes(&key_info.public_key),
            label: Some("change".to_string()),
            is_change: true,
        };

        Ok(address)
    }

    async fn list_addresses(&self) -> Result<Vec<WalletAddress>, WalletError> {
        let keystore = self.keystore.read().await;
        Ok(keystore.get_all_addresses())
    }

    async fn list_unspent(
        &self,
        min_confirmations: Option<u32>,
    ) -> Result<Vec<WalletUtxo>, WalletError> {
        let utxo_manager = self.utxo_manager.read().await;
        let min_conf = min_confirmations.unwrap_or(self.config.min_confirmations) as u64;

        let utxos = utxo_manager.get_spendable_utxos(min_conf, self.config.coinbase_maturity);
        Ok(utxos)
    }

    async fn create_transaction(
        &mut self,
        params: SendParams,
    ) -> Result<CreateTransactionResult, WalletError> {
        if self.is_locked() {
            return Err(WalletError::KeyManagement("Wallet is locked".to_string()));
        }

        // Validate destination address
        let to_pubkey_hash = params.to_address.pubkey_hash();

        // Get available UTXOs
        let utxos = self
            .list_unspent(Some(self.config.min_confirmations))
            .await?;

        // Calculate total available
        let total_available: u64 = utxos.iter().map(|u| u.amount).sum();

        // Estimate fee
        let fee_rate = params.fee_rate;
        let estimated_size = 250; // Rough estimate for a simple transaction
        let fee = (fee_rate * estimated_size as f64) as u64;

        let total_needed = if params.subtract_fee {
            params.amount
        } else {
            params.amount + fee
        };

        if total_available < total_needed {
            return Err(WalletError::InsufficientFunds {
                needed: total_needed,
                available: total_available,
            });
        }

        // Select UTXOs (simple: use all available for now)
        let mut selected_utxos = Vec::new();
        let mut selected_amount = 0u64;

        for utxo in utxos {
            selected_utxos.push(utxo.clone());
            selected_amount += utxo.amount;
            if selected_amount >= total_needed {
                break;
            }
        }

        // Lock the selected UTXOs to prevent double-spending in concurrent transactions
        let mut utxo_manager = self.utxo_manager.write().await;
        let utxo_keys: Vec<(Vec<u8>, u32)> = selected_utxos
            .iter()
            .map(|utxo| (utxo.txid.to_vec(), utxo.vout))
            .collect();
        utxo_manager.lock_utxos(&utxo_keys);
        drop(utxo_manager);

        // Create transaction inputs
        let mut inputs = Vec::new();
        for utxo in &selected_utxos {
            inputs.push(Input::new(
                utxo.txid,
                utxo.vout,
                Vec::new(), // Will be filled during signing
            ));
        }

        // Create outputs
        let mut outputs = Vec::new();

        // Main output to recipient
        let send_amount = if params.subtract_fee {
            params.amount - fee
        } else {
            params.amount
        };

        outputs.push(Output::new(
            send_amount,
            QDWScript::new(to_pubkey_hash),
            0, // Will be set when mined
            false,
        ));

        // Change output if needed
        let change_amount = selected_amount - total_needed;
        let mut change_address = None;

        if change_amount > 0 {
            let change_addr = self.get_change_address().await?;
            change_address = Some(change_addr.address.clone());

            outputs.push(Output::new(
                change_amount,
                QDWScript::new(change_addr.pubkey_hash),
                0,
                false,
            ));
        }

        // Create transaction
        let transaction = Transaction::new(
            1, // version
            inputs, outputs, 0, // lock_time
        );

        // Serialize to hex
        let tx_bytes = bincode::serialize(&transaction)
            .map_err(|e| WalletError::Serialization(e.to_string()))?;
        let hex = hex::encode(tx_bytes);

        Ok(CreateTransactionResult {
            transaction,
            hex,
            fee,
            change_address,
            inputs_used: selected_utxos,
        })
    }

    async fn sign_transaction(&self, transaction: &mut Transaction) -> Result<(), WalletError> {
        if self.is_locked() {
            return Err(WalletError::KeyManagement("Wallet is locked".to_string()));
        }

        // Collect all the data we need before modifying the transaction
        let keystore = self.keystore.read().await;
        let utxo_manager = self.utxo_manager.read().await;

        let mut signatures = Vec::new();

        for (input_index, input) in transaction.inputs.iter().enumerate() {
            // Skip coinbase inputs
            if input.prev_txid == [0; 32] && input.vout_index == 0xffffffff {
                signatures.push(None);
                continue;
            }

            // Get the UTXO being spent
            let utxo = utxo_manager
                .get_utxo(&input.prev_txid, input.vout_index)
                .ok_or_else(|| WalletError::Transaction("UTXO not found for input".to_string()))?;

            // Find the key for this UTXO
            let key_info = keystore
                .get_key_for_pubkey_hash(&utxo.script.pubkey_hash)
                .ok_or_else(|| {
                    WalletError::KeyManagement("Private key not found for UTXO".to_string())
                })?;

            // Create signature hash
            let sig_hash = transaction
                .preimage_hash(input_index)
                .map_err(WalletError::Signature)?;

            let signature = S::sign(&key_info.private_key, &key_info.public_key, &sig_hash);
            let sig_bytes = S::signature_to_bytes(&signature);
            let pubkey_bytes = S::public_key_to_bytes(&key_info.public_key);

            // Create witness (signature + public key)
            let mut witness = Vec::new();
            witness.extend_from_slice(&sig_bytes);
            witness.extend_from_slice(&pubkey_bytes);

            signatures.push(Some(witness));
        }

        // Drop the locks before modifying the transaction
        drop(keystore);
        drop(utxo_manager);

        // Now apply the signatures
        for (input_index, signature) in signatures.into_iter().enumerate() {
            if let Some(witness) = signature {
                transaction.inputs[input_index].witness_blob = witness;
            }
        }

        Ok(())
    }

    async fn send_transaction(&mut self, params: SendParams) -> Result<String, WalletError> {
        // Create transaction (this locks the UTXOs)
        let mut tx_result = self.create_transaction(params).await?;

        // Sign transaction
        if let Err(e) = self.sign_transaction(&mut tx_result.transaction).await {
            // If signing fails, unlock the UTXOs
            let mut utxo_manager = self.utxo_manager.write().await;
            for utxo in &tx_result.inputs_used {
                utxo_manager.unlock_utxo(&utxo.txid, utxo.vout);
            }
            return Err(e);
        }

        // Serialize signed transaction
        let tx_bytes = bincode::serialize(&tx_result.transaction).map_err(|e| {
            // Unlock UTXOs on serialization error
            let mut utxo_manager = futures::executor::block_on(self.utxo_manager.write());
            for utxo in &tx_result.inputs_used {
                utxo_manager.unlock_utxo(&utxo.txid, utxo.vout);
            }
            WalletError::Serialization(e.to_string())
        })?;
        let tx_hex = hex::encode(tx_bytes);

        // Submit to network
        let txid = match self.submit_transaction(&tx_hex).await {
            Ok(txid) => txid,
            Err(e) => {
                // If broadcast fails, unlock the UTXOs so they can be used again
                let mut utxo_manager = self.utxo_manager.write().await;
                for utxo in &tx_result.inputs_used {
                    utxo_manager.unlock_utxo(&utxo.txid, utxo.vout);
                }
                return Err(e);
            }
        };

        // Update UTXO manager (mark UTXOs as spent and unlock them)
        let mut utxo_manager = self.utxo_manager.write().await;
        for utxo in &tx_result.inputs_used {
            utxo_manager.mark_spent(&utxo.txid, utxo.vout);
            // Unlock the UTXO since it's now spent (no need to keep it locked)
            utxo_manager.unlock_utxo(&utxo.txid, utxo.vout);
        }
        drop(utxo_manager);

        // Save UTXO state after spending
        self.save_utxo_state()?;

        Ok(txid)
    }

    async fn list_transactions(
        &self,
        count: Option<usize>,
        skip: Option<usize>,
    ) -> Result<Vec<WalletTransaction>, WalletError> {
        let mut transactions = self.scan_transactions().await?;

        // Save UTXO state after scanning
        self.save_utxo_state()?;

        // Sort by time (newest first)
        transactions.sort_by(|a, b| b.time.cmp(&a.time));

        // Apply skip and count
        let skip = skip.unwrap_or(0);
        let count = count.unwrap_or(transactions.len());

        let end = (skip + count).min(transactions.len());
        if skip < transactions.len() {
            Ok(transactions[skip..end].to_vec())
        } else {
            Ok(Vec::new())
        }
    }

    async fn get_transaction(&self, txid: &str) -> Result<Option<WalletTransaction>, WalletError> {
        let transactions = self.scan_transactions().await?;
        Ok(transactions.into_iter().find(|tx| tx.txid == txid))
    }

    async fn estimate_fee(
        &self,
        target_blocks: u32,
        amount: u64,
    ) -> Result<FeeEstimate, WalletError> {
        // Simple fee estimation (in production, you'd query the node for fee estimates)
        let base_fee_rate = match target_blocks {
            1..=2 => 10.0, // High priority
            3..=6 => 5.0,  // Medium priority
            _ => 1.0,      // Low priority
        };

        // Estimate transaction size
        let utxos = self.list_unspent(Some(1)).await?;
        let inputs_needed = utxos
            .iter()
            .scan(0u64, |acc, utxo| {
                *acc += utxo.amount;
                Some(*acc)
            })
            .position(|total| total >= amount)
            .unwrap_or(utxos.len())
            + 1;

        let estimated_size = 180 + (inputs_needed * 148) + (2 * 34); // Base + inputs + outputs
        let total_fee = (base_fee_rate * estimated_size as f64) as u64;

        Ok(FeeEstimate {
            fee_rate: base_fee_rate,
            total_fee,
            target_blocks,
        })
    }

    async fn rescan(&mut self, _from_height: Option<u64>) -> Result<(), WalletError> {
        // Clear current UTXO state
        let mut utxo_manager = self.utxo_manager.write().await;
        utxo_manager.clear();
        drop(utxo_manager);

        // Rescan from specified height
        let _transactions = self.scan_transactions().await?;

        // Save UTXO state after rescan
        self.save_utxo_state()?;

        Ok(())
    }

    async fn backup(&self, backup_path: &str) -> Result<(), WalletError> {
        let keystore = self.keystore.read().await;
        keystore.save(Path::new(backup_path))?;
        Ok(())
    }

    async fn restore(&mut self, backup_path: &str) -> Result<(), WalletError> {
        let mut keystore = self.keystore.write().await;
        keystore.load(Path::new(backup_path))?;

        // Rescan after restore
        drop(keystore);
        self.rescan(None).await?;

        Ok(())
    }

    async fn lock(&mut self) -> Result<(), WalletError> {
        // NOTE: Wallet locking is in-memory only and does not persist between CLI command
        // invocations. Each wallet CLI command creates a new wallet instance, so lock state
        // is lost after the command completes. This feature is only useful for:
        // 1. Long-running wallet services (not yet implemented)
        // 2. Interactive wallet sessions (not yet implemented)
        // 3. Programmatic wallet usage within a single process
        self.locked = true;
        self.unlock_timeout = None;
        tracing::warn!(
            "Wallet lock is in-memory only. Lock state will not persist between CLI commands."
        );
        Ok(())
    }

    async fn unlock(&mut self, passphrase: &str, timeout: Option<u64>) -> Result<(), WalletError> {
        // NOTE: See note in lock() method about in-memory-only locking.
        // In a production implementation, this would:
        // 1. Decrypt the keystore file using the passphrase
        // 2. Keep decrypted keys in memory
        // 3. Re-encrypt on lock or timeout
        //
        // Current implementation accepts any non-empty passphrase for CLI compatibility.
        if passphrase.is_empty() {
            return Err(WalletError::KeyManagement("Invalid passphrase".to_string()));
        }

        self.locked = false;

        if let Some(timeout_secs) = timeout {
            self.unlock_timeout =
                Some(std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs));
            tracing::warn!(
                "Wallet unlocked for {} seconds. Note: timeout only applies to this process instance.",
                timeout_secs
            );
        } else {
            tracing::warn!(
                "Wallet unlocked. Note: lock state will not persist between CLI commands."
            );
        }

        Ok(())
    }

    fn is_locked(&self) -> bool {
        // NOTE: Wallet locking is in-memory only. For CLI usage, wallets are unlocked
        // by default since each command is a separate process. For long-running wallet
        // services or programmatic usage, locking would function within the process lifetime.
        //
        // Check if there's a timeout that has expired
        if let Some(timeout) = self.unlock_timeout {
            if std::time::Instant::now() > timeout {
                return true;
            }
        }

        self.locked
    }

    async fn get_info(&self) -> Result<serde_json::Value, WalletError> {
        let balance = self.get_balance().await?;
        let addresses = self.list_addresses().await?;
        let tip = self.get_chain_tip().await?;

        Ok(serde_json::json!({
            "wallet_name": self.config.name,
            "balance": {
                "confirmed": balance.confirmed,
                "unconfirmed": balance.unconfirmed,
                "immature": balance.immature,
                "total": balance.total
            },
            "address_count": addresses.len(),
            "locked": self.is_locked(),
            "chain_height": tip.height,
            "rpc_url": self.config.rpc_url
        }))
    }
}

impl<S: Signature + 'static> Default for RpcWallet<S> {
    fn default() -> Self {
        Self::new()
    }
}
