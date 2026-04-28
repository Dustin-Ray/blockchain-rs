use crate::core::blockchain::store_lmdb::BlockStore;
use crate::mining::ProofOfWork;
use crate::rpc::{RPCState, ServerError};
use crate::signatures::Signature;
use crate::wallet::address::Address;
use jsonrpsee::types::ErrorObjectOwned;
use jsonrpsee::RpcModule;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

// Request parameters for getblock
#[derive(Debug, Deserialize)]
pub struct GetBlockParams {
    pub height: Option<u64>,
    pub hash: Option<String>,
    #[serde(default)]
    pub verbosity: u8, // 0 = hex, 1 = json, 2 = json with tx details
}

// Request parameters for gettransaction
#[derive(Debug, Deserialize)]
pub struct GetTransactionParams {
    pub txid: String,
    #[serde(default)]
    pub include_watchonly: bool,
    #[serde(default)]
    pub verbose: bool,
}

// Block information response
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct BlockInfo {
    pub hash: String,
    pub height: u64,
    pub version: u64,
    pub merkleroot: String,
    pub time: u64,
    pub nonce: u64,
    pub difficulty: u64,
    pub previousblockhash: Option<String>,
    pub nextblockhash: Option<String>,
    pub size: usize,
    pub weight: usize,                                // For compatibility
    pub tx: Vec<String>,                              // Transaction IDs
    pub transactions: Option<Vec<serde_json::Value>>, // Full transactions if verbosity >= 2
}

// Transaction information response
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TransactionInfo {
    pub txid: String,
    pub hash: String, // Same as txid for now
    pub version: u64,
    pub size: usize,
    pub vsize: usize,  // Virtual size (same as size for now)
    pub weight: usize, // Weight (size * 4 for compatibility)
    pub locktime: u64,
    pub vin: Vec<TransactionInput>,
    pub vout: Vec<TransactionOutput>,
    pub hex: String,
    pub blockhash: Option<String>,
    pub confirmations: Option<u64>,
    pub time: Option<u64>,
    pub blocktime: Option<u64>,
    pub blockheight: Option<u64>,
}

// Transaction input information
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TransactionInput {
    pub txid: String,
    pub vout: u32,
    #[serde(rename = "scriptSig")]
    pub script_sig: ScriptSig,
    pub sequence: u64,        // For compatibility
    pub witness: Vec<String>, // Witness data as hex strings
}

// Script signature information
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ScriptSig {
    pub asm: String, // Assembly representation
    pub hex: String, // Hex representation
}

// Transaction output information
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TransactionOutput {
    pub value: f64, // Amount in coins (converted from smallest units)
    pub n: u32,     // Output index
    #[serde(rename = "scriptPubKey")]
    pub script_pub_key: ScriptPubKey,
}

// Script public key information
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ScriptPubKey {
    pub asm: String, // Assembly representation
    pub hex: String, // Hex representation
    #[serde(rename = "type")]
    pub script_type: String, // "qdw" for QDW scripts
    pub addresses: Vec<Address>, // Type-safe addresses
}

// Chain tip information
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ChainTip {
    pub height: u64,
    pub hash: Vec<u8>, // Raw hash bytes
    pub difficulty: u64,
    pub total_work: String, // As hex string
    pub timestamp: u64,
}

/// Registers the chain RPC methods.
pub fn register_chain_methods<S, P, DB>(module: &mut RpcModule<Arc<RPCState<S, P, DB>>>)
where
    S: Signature + Send + Sync + 'static,
    P: ProofOfWork,
    DB: BlockStore + Send + Sync + 'static,
{
    // chain_get_block_by_height - Get block by height
    module
        .register_async_method(
            "chain_get_block_by_height",
            |params, ctx, _extensions| async move {
                let height: u64 = match params.one() {
                    Ok(val) => val,
                    Err(_) => {
                        return Err(ServerError::invalid_params(
                            "Invalid params: expected block height",
                            None,
                        )
                        .into())
                    }
                };

                let blockchain = ctx.blockchain.read();
                let block = blockchain.get_block_by_height(height).map_err(|e| {
                    ServerError::internal_error(
                        format!("Block not found at height {}: {}", height, e),
                        None,
                    )
                })?;

                // Convert block to JSON format
                let block_hash = hex::encode(block.header.hash());
                let previous_hash = if block.header.height > 0 {
                    Some(hex::encode(&block.header.previous_hash))
                } else {
                    None
                };

                let _tx_ids: Vec<String> = block
                    .transactions
                    .iter()
                    .map(|tx| hex::encode(tx.hash()))
                    .collect();

                let transactions: Vec<serde_json::Value> = block
                    .transactions
                    .iter()
                    .map(|tx| {
                        let inputs: Vec<serde_json::Value> = tx
                            .inputs
                            .iter()
                            .map(|input| {
                                serde_json::json!({
                                    "prev_txid": input.prev_txid,
                                    "vout_index": input.vout_index,
                                    "witness_blob": input.witness_blob
                                })
                            })
                            .collect();

                        let outputs: Vec<serde_json::Value> = tx
                            .outputs
                            .iter()
                            .map(|output| {
                                serde_json::json!({
                                    "amount": output.amount,
                                    "script": {
                                        "op_qdw": output.script.op_qdw,
                                        "pubkey_hash": output.script.pubkey_hash
                                    },
                                    "created_height": output.created_height,
                                    "is_coinbase": output.is_coinbase
                                })
                            })
                            .collect();

                        serde_json::json!({
                            "hash": tx.hash(),
                            "version": tx.version,
                            "inputs": inputs,
                            "outputs": outputs,
                            "lock_time": tx.lock_time
                        })
                    })
                    .collect();

                let block_info = serde_json::json!({
                    "hash": block_hash,
                    "height": block.header.height,
                    "version": block.header.version,
                    "merkleroot": hex::encode(&block.header.merkle_root),
                    "time": block.header.timestamp,
                    "nonce": block.header.nonce,
                    "difficulty": block.header.difficulty,
                    "total_work": format!("{}", block.header.total_work),
                    "previousblockhash": previous_hash,
                    "size": bincode::serialize(&block).map(|b| b.len()).unwrap_or(0),
                    "transactions": transactions
                });

                Ok::<serde_json::Value, ErrorObjectOwned>(block_info)
            },
        )
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register chain_get_block_by_height method: {}", e);
            panic!("Critical error: failed to register chain_get_block_by_height method")
        });

    // chain_get_block_by_hash - Get block by hash
    module
        .register_async_method(
            "chain_get_block_by_hash",
            |params, ctx, _extensions| async move {
                let block_hash_hex: String = match params.one() {
                    Ok(val) => val,
                    Err(_) => {
                        return Err(ServerError::invalid_params(
                            "Invalid params: expected block hash",
                            None,
                        )
                        .into())
                    }
                };

                let block_hash = hex::decode(&block_hash_hex)
                    .map_err(|_| ServerError::invalid_params("Invalid block hash format", None))?;

                let blockchain = ctx.blockchain.read();
                // Use the chain store to get block by hash
                let block = if let Some(chain_store) = &blockchain.chain_store {
                    chain_store
                        .get_block(&block_hash)
                        .ok_or_else(|| ServerError::internal_error("Block not found", None))?
                } else {
                    return Err(
                        ServerError::internal_error("Chain store not available", None).into(),
                    );
                };

                // Convert to same format as chain_get_block_by_height
                let previous_hash = if block.header.height > 0 {
                    Some(hex::encode(&block.header.previous_hash))
                } else {
                    None
                };

                let transactions: Vec<serde_json::Value> = block
                    .transactions
                    .iter()
                    .map(|tx| {
                        let inputs: Vec<serde_json::Value> = tx
                            .inputs
                            .iter()
                            .map(|input| {
                                serde_json::json!({
                                    "prev_txid": input.prev_txid,
                                    "vout_index": input.vout_index,
                                    "witness_blob": input.witness_blob
                                })
                            })
                            .collect();

                        let outputs: Vec<serde_json::Value> = tx
                            .outputs
                            .iter()
                            .map(|output| {
                                serde_json::json!({
                                    "amount": output.amount,
                                    "script": {
                                        "op_qdw": output.script.op_qdw,
                                        "pubkey_hash": output.script.pubkey_hash
                                    },
                                    "created_height": output.created_height,
                                    "is_coinbase": output.is_coinbase
                                })
                            })
                            .collect();

                        serde_json::json!({
                            "hash": tx.hash(),
                            "version": tx.version,
                            "inputs": inputs,
                            "outputs": outputs,
                            "lock_time": tx.lock_time
                        })
                    })
                    .collect();

                let block_info = serde_json::json!({
                    "hash": hex::encode(block.header.hash()),
                    "height": block.header.height,
                    "version": block.header.version,
                    "merkleroot": hex::encode(&block.header.merkle_root),
                    "time": block.header.timestamp,
                    "nonce": block.header.nonce,
                    "difficulty": block.header.difficulty,
                    "total_work": format!("{}", block.header.total_work),
                    "previousblockhash": previous_hash,
                    "size": bincode::serialize(&block).map(|b| b.len()).unwrap_or(0),
                    "transactions": transactions
                });

                Ok::<serde_json::Value, ErrorObjectOwned>(block_info)
            },
        )
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register chain_get_block_by_hash method: {}", e);
            panic!("Critical error: failed to register chain_get_block_by_hash method")
        });

    // get_total_utxo_value - Get total unspent value
    module
        .register_async_method(
            "get_total_utxo_value",
            |_params, ctx, _extensions| async move {
                let blockchain = ctx.blockchain.read();
                let total_value = blockchain.utxo_set.get_total_unspent().map_err(|e| {
                    ServerError::internal_error(
                        format!("Failed to get total UTXO value: {}", e),
                        None,
                    )
                })?;

                Ok::<u64, ErrorObjectOwned>(total_value)
            },
        )
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register get_total_utxo_value method: {}", e);
            panic!("Critical error: failed to register get_total_utxo_value method")
        });

    // chain_get_transaction - Get transaction by hash
    module
        .register_async_method(
            "chain_get_transaction",
            |params, ctx, _extensions| async move {
                let tx_hash_hex: String = match params.one() {
                    Ok(val) => val,
                    Err(_) => {
                        return Err(ServerError::invalid_params(
                            "Invalid params: expected transaction hash",
                            None,
                        )
                        .into())
                    }
                };

                let tx_hash = hex::decode(&tx_hash_hex).map_err(|_| {
                    ServerError::invalid_params("Invalid transaction hash format", None)
                })?;

                // First check mempool
                let mempool = ctx.mempool.lock();
                if let Some(tx) = mempool.get_transaction(&tx_hash) {
                    // Transaction is in mempool
                    let tx_info = serde_json::json!({
                        "txid": hex::encode(tx.hash()),
                        "version": tx.version,
                        "inputs": tx.inputs.iter().map(|input| serde_json::json!({
                            "prev_txid": input.prev_txid,
                            "vout_index": input.vout_index,
                            "witness_blob": input.witness_blob
                        })).collect::<Vec<_>>(),
                        "outputs": tx.outputs.iter().map(|output| serde_json::json!({
                            "amount": output.amount,
                            "script": {
                                "op_qdw": output.script.op_qdw,
                                "pubkey_hash": output.script.pubkey_hash
                            },
                            "created_height": output.created_height,
                            "is_coinbase": output.is_coinbase
                        })).collect::<Vec<_>>(),
                        "lock_time": tx.lock_time,
                        "confirmations": 0,
                        "in_mempool": true
                    });

                    return Ok::<serde_json::Value, ErrorObjectOwned>(tx_info);
                }
                drop(mempool);

                // Search in blockchain using the transaction index
                let blockchain = ctx.blockchain.read();
                let tip_height = blockchain.tip_height;

                // Try to use the transaction index for O(1) lookup
                if let Some(ref chain_store) = blockchain.chain_store {
                    if let Some((block, tx_index)) = chain_store.get_transaction_by_hash(&tx_hash) {
                        let height = block.header.height;
                        let tx = &block.transactions[tx_index as usize];
                        let confirmations = tip_height - height + 1;
                        let tx_info = serde_json::json!({
                            "txid": hex::encode(tx.hash()),
                            "version": tx.version,
                            "inputs": tx.inputs.iter().map(|input| serde_json::json!({
                                "prev_txid": input.prev_txid,
                                "vout_index": input.vout_index,
                                "witness_blob": input.witness_blob
                            })).collect::<Vec<_>>(),
                            "outputs": tx.outputs.iter().map(|output| serde_json::json!({
                                "amount": output.amount,
                                "script": {
                                    "op_qdw": output.script.op_qdw,
                                    "pubkey_hash": output.script.pubkey_hash
                                },
                                "created_height": output.created_height,
                                "is_coinbase": output.is_coinbase
                            })).collect::<Vec<_>>(),
                            "lock_time": tx.lock_time,
                            "confirmations": confirmations,
                            "block_height": height,
                            "block_hash": hex::encode(block.header.hash()),
                            "in_mempool": false
                        });

                        return Ok::<serde_json::Value, ErrorObjectOwned>(tx_info);
                    }
                }

                Err(ServerError::internal_error("Transaction not found", None).into())
            },
        )
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register chain_get_transaction method: {}", e);
            panic!("Critical error: failed to register chain_get_transaction method")
        });

    // mempool_submit_transaction - Submit transaction (alias for submitrawtransaction)
    module
        .register_async_method(
            "mempool_submit_transaction",
            |params, ctx, _extensions| async move {
                // This is an alias for the existing submitrawtransaction method
                // We'll accept a JSON transaction and convert it to hex format

                let tx_json: serde_json::Value = match params.one() {
                    Ok(val) => val,
                    Err(_) => {
                        return Err(ServerError::invalid_params(
                            "Invalid params: expected transaction JSON",
                            None,
                        ).into())
                    }
                };

                // Convert JSON to Transaction struct
                let tx = crate::core::transactions::transaction::Transaction {
                    version: tx_json["version"].as_u64().unwrap_or(1) as u32,
                    inputs: tx_json["inputs"]
                        .as_array()
                        .unwrap_or(&vec![])
                        .iter()
                        .map(|input| {
                            let prev_txid_array = input["prev_txid"]
                                .as_array()
                                .map(|arr| {
                                    let mut txid = [0u8; 32];
                                    for (i, byte_val) in arr.iter().enumerate() {
                                        if i < 32 {
                                            txid[i] = byte_val.as_u64().unwrap_or(0) as u8;
                                        }
                                    }
                                    txid
                                })
                                .unwrap_or([0u8; 32]);

                            crate::core::transactions::transaction::Input::new(
                                prev_txid_array,
                                input["vout_index"].as_u64().unwrap_or(0) as u32,
                                input["witness_blob"]
                                    .as_array()
                                    .map(|arr| {
                                        arr.iter().map(|b| b.as_u64().unwrap_or(0) as u8).collect()
                                    })
                                    .unwrap_or_default(),
                            )
                        })
                        .collect(),
                    outputs: tx_json["outputs"]
                        .as_array()
                        .unwrap_or(&vec![])
                        .iter()
                        .map(|output| {
                            let script = output["script"]
                                .as_object()
                                .map(|script_obj| {
                                    let pubkey_hash_array = script_obj["pubkey_hash"]
                                        .as_array()
                                        .map(|arr| {
                                            let mut hash = [0u8; 20];
                                            for (i, byte_val) in arr.iter().enumerate() {
                                                if i < 20 {
                                                    hash[i] = byte_val.as_u64().unwrap_or(0) as u8;
                                                }
                                            }
                                            hash
                                        })
                                        .unwrap_or([0u8; 20]);

                                    crate::core::transactions::transaction::QDWScript::new(
                                        pubkey_hash_array,
                                    )
                                })
                                .unwrap_or_else(|| {
                                    crate::core::transactions::transaction::QDWScript::new(
                                        [0u8; 20],
                                    )
                                });

                            crate::core::transactions::transaction::Output::new(
                                output["amount"].as_u64().unwrap_or(0),
                                script,
                                output["created_height"].as_u64().unwrap_or(0),
                                output["is_coinbase"].as_bool().unwrap_or(false),
                            )
                        })
                        .collect(),
                    lock_time: tx_json["lock_time"].as_u64().unwrap_or(0) as u32,
                    inputs_len: crate::core::transactions::transaction::VarInt::new(
                        tx_json["inputs"]
                            .as_array()
                            .map(|a| a.len() as u64)
                            .unwrap_or(0),
                    ),
                    outputs_len: crate::core::transactions::transaction::VarInt::new(
                        tx_json["outputs"]
                            .as_array()
                            .map(|a| a.len() as u64)
                            .unwrap_or(0),
                    ),
                };

                // Add transaction to mempool (scoped to drop locks before async operations)
                let result = {
                    let blockchain = ctx.blockchain.read();
                    let mut mempool = ctx.mempool.lock();

                    // Calculate fee rate
                    let fee = tx.calculate_fee(&blockchain.utxo_set).unwrap_or(0);
                    let fee_rate = if tx.size() > 0 {
                        fee as f64 / tx.size() as f64
                    } else {
                        0.0
                    };

                    // Add transaction to mempool
                    mempool.add_transaction::<S>(
                        tx.clone(),
                        &blockchain.utxo_set,
                        blockchain.tip_height,
                        fee_rate as u64,
                    )
                };
                match result {
                    Ok(_) => {
                        // Broadcast transaction to network peers using the same pattern as blocks
                        if let Some(network_sender) = &ctx.network_sender {
                            let network_context = crate::networking::chain_sync::network_context::SyncNetworkContext::new(
                                network_sender.clone(),
                                ctx.peer_manager.clone(),
                                ctx.store.clone(),
                            );
                            if let Err(e) = crate::networking::chain_sync::network::block_propagation::propagate_transaction_to_network(&network_context, &tx).await {
                                tracing::warn!("Failed to propagate transaction {:x?}: {}", &tx.hash()[..8], e);
                            }
                        } else {
                            tracing::debug!("No network sender available, transaction not broadcasted");
                        }
                        let tx_hash = hex::encode(tx.hash());
                        Ok::<serde_json::Value, ErrorObjectOwned>(serde_json::json!({
                            "tx_hash": tx_hash
                        }))
                    }
                    Err(e) => Err(ServerError::internal_error(
                        format!("Transaction rejected: {:?}", e),
                        None,
                    ).into()),
                }
            },
        )
        .unwrap_or_else(|e| {
            tracing::error!(
                "Failed to register mempool_submit_transaction method: {}",
                e
            );
            panic!("Critical error: failed to register mempool_submit_transaction method")
        });

    // get_utxo_count - Get number of UTXOs in the set
    tracing::debug!("Registering get_utxo_count method");
    module
        .register_async_method("get_utxo_count", |_params, ctx, _extensions| async move {
            let blockchain = ctx.blockchain.read();
            let utxo_keys = blockchain.utxo_set.get_all_keys().map_err(|e| {
                ServerError::internal_error(format!("Failed to get UTXO keys: {}", e), None)
            })?;
            Ok::<usize, ErrorObjectOwned>(utxo_keys.len())
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register get_utxo_count method: {}", e);
            panic!("Critical error: failed to register get_utxo_count method")
        });
    tracing::debug!("get_utxo_count method registered successfully");

    // get_utxo_keys - Get all UTXO keys for integrity checking
    tracing::debug!("Registering get_utxo_keys method");
    module
        .register_async_method("get_utxo_keys", |_params, ctx, _extensions| async move {
            let blockchain = ctx.blockchain.read();
            let utxo_keys = blockchain.utxo_set.get_all_keys().map_err(|e| {
                ErrorObjectOwned::owned(500, "Failed to get UTXO keys", Some(e.to_string()))
            })?;

            // Convert UTXOKey to a serializable format
            let keys_json: Vec<serde_json::Value> = utxo_keys
                .into_iter()
                .map(|key| {
                    serde_json::json!({
                        "txid": hex::encode(key.txid),
                        "index": key.index
                    })
                })
                .collect();

            Ok::<Vec<serde_json::Value>, ErrorObjectOwned>(keys_json)
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register get_utxo_keys method: {}", e);
            panic!("Critical error: failed to register get_utxo_keys method")
        });
    tracing::debug!("get_utxo_keys method registered successfully");

    // verify_utxo - Check if a specific UTXO exists
    tracing::debug!("Registering verify_utxo method");
    module
        .register_async_method("verify_utxo", |params, ctx, _extensions| async move {
            let (txid_hex, index): (String, u32) = params.parse()?;

            // Parse hex txid to bytes
            let txid_bytes = hex::decode(&txid_hex).map_err(|e| {
                ServerError::invalid_params(format!("Invalid txid hex: {}", e), None)
            })?;

            if txid_bytes.len() != 32 {
                return Err(ServerError::invalid_params(
                    "Invalid txid length: expected 32 bytes",
                    None,
                )
                .into());
            }

            let mut txid = [0u8; 32];
            txid.copy_from_slice(&txid_bytes);

            let utxo_key = crate::core::utxo_set_lmdb::UTXOKey { txid, index };

            let blockchain = ctx.blockchain.read();
            let output = blockchain.utxo_set.get_output(&utxo_key).map_err(|e| {
                ServerError::internal_error(format!("Failed to check UTXO: {}", e), None)
            })?;

            match output {
                Some(output) => Ok::<serde_json::Value, ErrorObjectOwned>(serde_json::json!({
                    "exists": true,
                    "amount": output.amount,
                    "script": {
                        "op_qdw": output.script.op_qdw,
                        "pubkey_hash": hex::encode(output.script.pubkey_hash)
                    },
                    "created_height": output.created_height,
                    "is_coinbase": output.is_coinbase
                })),
                None => Ok(serde_json::json!({
                    "exists": false
                })),
            }
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register verify_utxo method: {}", e);
            panic!("Critical error: failed to register verify_utxo method")
        });
    tracing::debug!("verify_utxo method registered successfully");

    // get_utxos_by_pubkey_hash - Get all UTXOs for a specific pubkey hash
    tracing::debug!("Registering get_utxos_by_pubkey_hash method");
    module
        .register_async_method(
            "get_utxos_by_pubkey_hash",
            |params, ctx, _extensions| async move {
                let pubkey_hash_hex: String = params.one()?;

                // Parse hex pubkey_hash to bytes
                let pubkey_hash_bytes = hex::decode(&pubkey_hash_hex).map_err(|e| {
                    ServerError::invalid_params(format!("Invalid pubkey_hash hex: {}", e), None)
                })?;

                if pubkey_hash_bytes.len() != 20 {
                    return Err(ServerError::invalid_params(
                        "Invalid pubkey_hash length: expected 20 bytes",
                        None,
                    )
                    .into());
                }

                let mut pubkey_hash = [0u8; 20];
                pubkey_hash.copy_from_slice(&pubkey_hash_bytes);

                let blockchain = ctx.blockchain.read();

                // Get all UTXO keys and filter for this pubkey_hash
                let all_keys = blockchain.utxo_set.get_all_keys().map_err(|e| {
                    ServerError::internal_error(format!("Failed to get UTXO keys: {}", e), None)
                })?;

                let mut matching_utxos = Vec::new();

                for key in all_keys {
                    if let Some(output) = blockchain.utxo_set.get_output(&key).map_err(|e| {
                        ServerError::internal_error(format!("Failed to get output: {}", e), None)
                    })? {
                        // Check if this UTXO belongs to the requested pubkey_hash
                        if output.script.pubkey_hash == pubkey_hash {
                            matching_utxos.push(serde_json::json!({
                                "txid": hex::encode(key.txid),
                                "index": key.index,
                                "amount": output.amount,
                                "created_height": output.created_height,
                                "is_coinbase": output.is_coinbase,
                                "script": {
                                    "op_qdw": output.script.op_qdw,
                                    "pubkey_hash": hex::encode(output.script.pubkey_hash)
                                }
                            }));
                        }
                    }
                }

                Ok::<Vec<serde_json::Value>, ErrorObjectOwned>(matching_utxos)
            },
        )
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register get_utxos_by_pubkey_hash method: {}", e);
            panic!("Critical error: failed to register get_utxos_by_pubkey_hash method")
        });
    tracing::debug!("get_utxos_by_pubkey_hash method registered successfully");

    // chain_get_tip - Get chain tip information (moved here from miner.rs where it didn't belong)
    module
        .register_async_method("chain_get_tip", |_params, ctx, _extensions| async move {
            let blockchain = ctx.blockchain.read();
            let tip_block = blockchain.get_tip_block().map_err(|e| {
                ServerError::internal_error(format!("Failed to get tip block: {}", e), None)
            })?;

            let tip_hash = tip_block.header.hash();

            // Get network's best known height from peer reports
            let network_best_height = crate::core::node_metrics::NETWORK_BEST_HEIGHT.get() as u64;

            // Create extended response with both current height and network best height
            let tip_response = serde_json::json!({
                "height": tip_block.header.height,
                "hash": tip_hash,
                "difficulty": tip_block.header.difficulty,
                "total_work": format!("{}", tip_block.header.total_work),
                "timestamp": tip_block.header.timestamp,
                "network_best_height": network_best_height.max(tip_block.header.height)
            });

            Ok::<serde_json::Value, ErrorObjectOwned>(tip_response)
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register chain_get_tip method: {}", e);
            panic!("Critical error: failed to register chain_get_tip method")
        });

    // mempool_get_stats - Get mempool statistics (alias for getmempoolinfo)
    module
        .register_async_method(
            "mempool_get_stats",
            |_params, ctx, _extensions| async move {
                let mempool = ctx.mempool.lock();
                let size = mempool.size();
                let stats = serde_json::json!({
                    "transaction_count": size,
                    "total_size": mempool.get_total_size(),
                    "max_size": mempool.max_size()
                });
                Ok::<serde_json::Value, ErrorObjectOwned>(stats)
            },
        )
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register mempool_get_stats method: {}", e);
            panic!("Critical error: failed to register mempool_get_stats method")
        });
}
