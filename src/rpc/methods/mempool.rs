use crate::core::blockchain::store_lmdb::BlockStore;
use crate::core::transactions::transaction::Transaction;
use crate::mining::ProofOfWork;
use crate::rpc::RPCState;
use crate::signatures::Signature;
use jsonrpsee::types::ErrorObjectOwned;
use jsonrpsee::RpcModule;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// Bitcoin-style transaction pool information
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TxPoolInfo {
    pub size: usize,             // Number of transactions in pool
    pub bytes: usize,            // Total size in bytes
    pub usage: usize,            // Memory usage in bytes
    pub maxmempool: usize,       // Maximum memory usage
    pub mempoolminfee: f64,      // Minimum fee rate for acceptance
    pub minrelaytxfee: f64,      // Minimum fee rate for relay
    pub unbroadcastcount: usize, // Number of unrelayed transactions
}

// Transaction information in the pool
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TxPoolEntry {
    pub txid: String,                     // Transaction hash (hex)
    pub size: usize,                      // Transaction size in bytes
    pub fee: u64,                         // Transaction fee in smallest units
    pub modified_fee: u64,                // Modified fee (for fee bumping)
    pub time: u64,                        // Time when transaction entered pool
    pub height: u64,                      // Block height when transaction was seen
    pub descendant_count: usize,          // Number of descendant transactions
    pub descendant_size: usize,           // Size of descendant transactions
    pub descendant_fees: u64,             // Fees of descendant transactions
    pub ancestor_count: usize,            // Number of ancestor transactions
    pub ancestor_size: usize,             // Size of ancestor transactions
    pub ancestor_fees: u64,               // Fees of ancestor transactions
    pub wtxid: String,                    // Witness transaction ID (hex)
    pub fees: TxPoolFees,                 // Fee breakdown
    pub depends: Vec<String>,             // Transaction dependencies (txids)
    pub spentby: Vec<String>,             // Transactions that spend this tx's outputs
    pub unbroadcast: bool,                // Whether transaction has been relayed
    pub replaced_by_txid: Option<String>, // If this tx was replaced by fee bumping
    pub replaces_txid: Option<String>,    // If this tx replaces another tx
}

// Fee breakdown for a transaction
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TxPoolFees {
    pub base: u64,       // Base fee
    pub modified: u64,   // Modified fee
    pub ancestor: u64,   // Ancestor fee
    pub descendant: u64, // Descendant fee
}

// Transaction pool statistics
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TxPoolStats {
    pub count: usize,                          // Number of transactions
    pub vsize: usize,                          // Virtual size in bytes
    pub total_fee: u64,                        // Total fees in smallest units
    pub fee_histogram: Vec<FeeHistogramEntry>, // Fee rate distribution
}

// Fee histogram entry
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct FeeHistogramEntry {
    pub fee_rate: f64, // Fee rate in sat/vB
    pub count: usize,  // Number of transactions
    pub vsize: usize,  // Virtual size in bytes
}

// Request parameters for getmempoolentry
#[derive(Debug, Deserialize)]
pub struct GetMempoolEntryParams {
    pub txid: String, // Transaction hash
    #[serde(default)]
    pub include_sensitive: bool, // Include sensitive data
}

// Request parameters for getmempoolancestors
#[derive(Debug, Deserialize)]
pub struct GetMempoolAncestorsParams {
    pub txid: String, // Transaction hash
    #[serde(default)]
    pub verbose: bool, // Return full transaction objects
    #[serde(default)]
    pub include_sensitive: bool, // Include sensitive data
}

// Request parameters for getmempooldescendants
#[derive(Debug, Deserialize)]
pub struct GetMempoolDescendantsParams {
    pub txid: String, // Transaction hash
    #[serde(default)]
    pub verbose: bool, // Return full transaction objects
    #[serde(default)]
    pub include_sensitive: bool, // Include sensitive data
}

// Request parameters for submitrawtransaction
#[derive(Debug, Deserialize)]
pub struct SubmitRawTransactionParams {
    pub hexstring: String, // Raw transaction hex
    #[serde(default)]
    pub maxfeerate: Option<f64>, // Maximum fee rate to accept
    #[serde(default)]
    pub allowhighfees: bool, // Allow high fees
}

// Request parameters for testmempoolaccept
#[derive(Debug, Deserialize)]
pub struct TestMempoolAcceptParams {
    pub rawtxs: Vec<String>, // Raw transaction hex strings
    #[serde(default)]
    pub maxfeerate: Option<f64>, // Maximum fee rate to accept
}

// Response for testmempoolaccept
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TestMempoolAcceptResult {
    pub txid: String,                  // Transaction hash
    pub allowed: bool,                 // Whether transaction would be accepted
    pub vsize: Option<usize>,          // Virtual size
    pub fees: Option<u64>,             // Fees
    pub reject_reason: Option<String>, // Reason for rejection if not allowed
}

// Request parameters for getrawmempool
#[derive(Debug, Deserialize)]
pub struct GetRawMempoolParams {
    #[serde(default)]
    pub verbose: bool, // Return full transaction objects
    #[serde(default)]
    pub mempool_sequence: Option<u64>, // Return mempool sequence number
    #[serde(default)]
    pub include_sensitive: bool, // Include unrelayed transactions
}

// Request parameters for getmempoolinfo
#[derive(Debug, Deserialize)]
pub struct GetMempoolInfoParams {
    #[serde(default)]
    pub include_sensitive: bool, // Include unrelayed transactions
}

/// Registers the mempool RPC methods.
pub fn register_mempool_methods<S, P, DB>(module: &mut RpcModule<Arc<RPCState<S, P, DB>>>)
where
    S: Signature + Send + Sync + 'static,
    P: ProofOfWork,
    DB: BlockStore + Send + Sync + 'static,
{
    // getmempoolinfo - Get mempool information
    module
        .register_async_method("getmempoolinfo", |_params, ctx, _extensions| async move {
            let mempool = ctx.mempool.lock();

            let size = mempool.size();
            let bytes = mempool.get_total_size();
            let usage = bytes; // For now, assume usage equals bytes
            let maxmempool = mempool.max_size() * 1024; // Rough estimate

            // Calculate minimum fee rates
            let mempoolminfee = if size > 0 {
                let lowest_fee_rate = mempool.get_lowest_fee_rate().unwrap_or(0);
                lowest_fee_rate as f64 / 1000.0 // Convert to sat/vB
            } else {
                0.0
            };

            let minrelaytxfee = 0.00001; // 1 sat/vB minimum relay fee

            // Count unrelayed transactions (for now, assume all are relayed)
            let unbroadcastcount = 0;

            let info = TxPoolInfo {
                size,
                bytes,
                usage,
                maxmempool,
                mempoolminfee,
                minrelaytxfee,
                unbroadcastcount,
            };

            Ok::<TxPoolInfo, ErrorObjectOwned>(info)
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register getmempoolinfo method: {}", e);
            panic!("Critical error: failed to register getmempoolinfo method")
        });

    // getrawmempool - Get all transaction IDs in mempool
    module
        .register_async_method("getrawmempool", |params, ctx, _extensions| async move {
            let verbose: bool = params.one().unwrap_or(false);
            let mempool = ctx.mempool.lock();

            if verbose {
                // Return detailed transaction information
                let entries = mempool
                    .get_all_transactions()
                    .into_iter()
                    .map(|tx| {
                        let tx_hash = tx.hash();
                        let txid = hex::encode(&tx_hash);
                        let size = tx.size();
                        let fee = tx
                            .calculate_fee(&ctx.blockchain.read().utxo_set)
                            .unwrap_or(0);
                        // Use stored first_seen timestamp, fallback to current time for old entries
                        let time = mempool.get_first_seen(&tx_hash).unwrap_or_else(|| {
                            SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .unwrap_or_else(|_| Duration::from_secs(0))
                                .as_secs()
                        });

                        // Use the dependency graph to calculate ancestor and descendant information
                        let tx_hash = tx.hash();
                        let (ancestor_count, ancestor_size, ancestor_fees) =
                            mempool.get_ancestors(&tx_hash);
                        let (descendant_count, descendant_size, descendant_fees) =
                            mempool.get_descendants(&tx_hash);

                        // Get parent and child transaction lists
                        let depends: Vec<String> = mempool
                            .get_depends(&tx_hash)
                            .iter()
                            .map(hex::encode)
                            .collect();

                        let spentby: Vec<String> = mempool
                            .get_spentby(&tx_hash)
                            .iter()
                            .map(hex::encode)
                            .collect();

                        // Calculate fee rates (smallest units per byte)
                        let base_fee_rate = if size > 0 { fee / size as u64 } else { 0 };
                        let ancestor_fee_rate = {
                            let total_size = size + ancestor_size;
                            let total_fees = fee + ancestor_fees;
                            if total_size > 0 {
                                total_fees / total_size as u64
                            } else {
                                0
                            }
                        };
                        let descendant_fee_rate = {
                            let total_size = size + descendant_size;
                            let total_fees = fee + descendant_fees;
                            if total_size > 0 {
                                total_fees / total_size as u64
                            } else {
                                0
                            }
                        };

                        let entry = TxPoolEntry {
                            txid,
                            size,
                            fee,
                            modified_fee: fee,
                            time,
                            height: ctx.blockchain.read().tip_height,
                            descendant_count,
                            descendant_size,
                            descendant_fees,
                            ancestor_count,
                            ancestor_size,
                            ancestor_fees,
                            wtxid: hex::encode(tx.hash()), // For now, same as txid (no witness commitment)
                            fees: TxPoolFees {
                                base: base_fee_rate,
                                modified: base_fee_rate,
                                ancestor: ancestor_fee_rate,
                                descendant: descendant_fee_rate,
                            },
                            depends,
                            spentby,
                            unbroadcast: false, // Track if transaction has been broadcast to network
                            replaced_by_txid: None, // If replaced by RBF, store replacement TXID
                            replaces_txid: None, // If this replaces another tx, store original TXID
                        };
                        (entry.txid.clone(), entry)
                    })
                    .collect::<std::collections::HashMap<String, TxPoolEntry>>();

                Ok::<serde_json::Value, ErrorObjectOwned>(serde_json::to_value(entries).map_err(
                    |e| {
                        ErrorObjectOwned::owned(
                            500,
                            "Failed to serialize entries",
                            Some(e.to_string()),
                        )
                    },
                )?)
            } else {
                // Return just transaction IDs
                let txids = mempool
                    .get_all_transaction_ids()
                    .into_iter()
                    .map(|txid| hex::encode(&txid))
                    .collect::<Vec<String>>();

                Ok::<serde_json::Value, ErrorObjectOwned>(serde_json::to_value(txids).map_err(
                    |e| {
                        ErrorObjectOwned::owned(
                            500,
                            "Failed to serialize txids",
                            Some(e.to_string()),
                        )
                    },
                )?)
            }
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register getrawmempool method: {}", e);
            panic!("Critical error: failed to register getrawmempool method")
        });

    // getmempoolentry - Get specific transaction from mempool
    module
        .register_async_method("getmempoolentry", |params, ctx, _extensions| async move {
            let txid: String = match params.one() {
                Ok(val) => val,
                Err(_) => {
                    return Err(ErrorObjectOwned::owned(
                        -8,
                        "Invalid params: expected transaction hash",
                        None::<()>,
                    ))
                }
            };
            let mempool = ctx.mempool.lock();

            let txid_bytes = match hex::decode(&txid) {
                Ok(bytes) => bytes,
                Err(_) => {
                    return Err(ErrorObjectOwned::owned(
                        -8,
                        "Invalid transaction hash",
                        None::<()>,
                    ))
                }
            };

            let tx = match mempool.get_transaction(&txid_bytes) {
                Some(tx) => tx,
                None => {
                    return Err(ErrorObjectOwned::owned(
                        -5,
                        "Transaction not in mempool",
                        None::<()>,
                    ))
                }
            };

            let size = tx.size();
            let fee = tx
                .calculate_fee(&ctx.blockchain.read().utxo_set)
                .unwrap_or(0);
            let time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_else(|_| Duration::from_secs(0))
                .as_secs();

            let entry = TxPoolEntry {
                txid,
                size,
                fee,
                modified_fee: fee,
                time,
                height: ctx.blockchain.read().tip_height,
                descendant_count: 0,
                descendant_size: 0,
                descendant_fees: 0,
                ancestor_count: 0,
                ancestor_size: 0,
                ancestor_fees: 0,
                wtxid: hex::encode(tx.hash()),
                fees: TxPoolFees {
                    base: fee,
                    modified: fee,
                    ancestor: fee,
                    descendant: 0,
                },
                depends: vec![],
                spentby: vec![],
                unbroadcast: false,
                replaced_by_txid: None,
                replaces_txid: None,
            };

            Ok::<TxPoolEntry, ErrorObjectOwned>(entry)
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register getmempoolentry method: {}", e);
            panic!("Critical error: failed to register getmempoolentry method")
        });

    // submitrawtransaction - Submit a raw transaction to mempool
    module
        .register_async_method(
            "submitrawtransaction",
            |params, ctx, _extensions| async move {
                let hexstring: String = match params.one() {
                    Ok(val) => val,
                    Err(_) => {
                        return Err(ErrorObjectOwned::owned(
                            -22,
                            "Invalid params: expected hex string",
                            None::<()>,
                        ))
                    }
                };
                let tx_bytes = match hex::decode(&hexstring) {
                    Ok(bytes) => bytes,
                    Err(_) => {
                        return Err(ErrorObjectOwned::owned(
                            -22,
                            "Invalid hex string",
                            None::<()>,
                        ))
                    }
                };

                let tx: Transaction = match bincode::deserialize(&tx_bytes) {
                    Ok(tx) => tx,
                    Err(_) => {
                        return Err(ErrorObjectOwned::owned(
                            -22,
                            "Invalid transaction format",
                            None::<()>,
                        ))
                    }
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

                    // Check fee rate limits (for now, skip maxfeerate check)
                    let max_feerate: Option<f64> = None;
                    if let Some(max_feerate) = max_feerate {
                        if fee_rate > max_feerate {
                            return Err(ErrorObjectOwned::owned(
                                -26,
                                format!("Fee rate {} exceeds maximum {}", fee_rate, max_feerate),
                                None::<()>,
                            ));
                        }
                    }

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
                    tracing::info!("Transaction added to mempool successfully, attempting broadcast...");
                    // Broadcast transaction to network peers using the same pattern as blocks
                    if let Some(network_sender) = &ctx.network_sender {
                        tracing::info!("Network sender available, broadcasting transaction...");
                        let network_context = crate::networking::chain_sync::network_context::SyncNetworkContext::new(
                            network_sender.clone(),
                            ctx.peer_manager.clone(),
                            ctx.store.clone(),
                        );

                        if let Err(e) = crate::networking::chain_sync::network::block_propagation::propagate_transaction_to_network(&network_context, &tx).await {
                            tracing::warn!("Failed to propagate transaction {:x?}: {}", &tx.hash()[..8], e);
                        }
                    } else {
                        tracing::warn!("No network sender available, transaction not broadcasted");
                    }

                        let txid = hex::encode(tx.hash());
                        Ok::<String, ErrorObjectOwned>(txid)
                    }
                    Err(e) => Err(ErrorObjectOwned::owned(
                        -26,
                        format!("Transaction rejected: {:?}", e),
                        None::<()>,
                    )),
                }
            },
        )
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register submitrawtransaction method: {}", e);
            panic!("Critical error: failed to register submitrawtransaction method")
        });

    // testmempoolaccept - Test if transactions would be accepted
    module
        .register_async_method("testmempoolaccept", |params, ctx, _extensions| async move {
            let rawtxs: Vec<String> = match params.one() {
                Ok(val) => val,
                Err(_) => {
                    return Err(ErrorObjectOwned::owned(
                        -22,
                        "Invalid params: expected array of hex strings",
                        None::<()>,
                    ))
                }
            };
            let blockchain = ctx.blockchain.read();
            let mut results = Vec::new();

            for raw_tx in rawtxs {
                let tx_bytes = match hex::decode(&raw_tx) {
                    Ok(bytes) => bytes,
                    Err(_) => {
                        results.push(TestMempoolAcceptResult {
                            txid: "invalid".to_string(),
                            allowed: false,
                            vsize: None,
                            fees: None,
                            reject_reason: Some("Invalid hex string".to_string()),
                        });
                        continue;
                    }
                };

                let tx: Transaction = match bincode::deserialize(&tx_bytes) {
                    Ok(tx) => tx,
                    Err(_) => {
                        results.push(TestMempoolAcceptResult {
                            txid: "invalid".to_string(),
                            allowed: false,
                            vsize: None,
                            fees: None,
                            reject_reason: Some("Invalid transaction format".to_string()),
                        });
                        continue;
                    }
                };

                let txid = hex::encode(tx.hash());
                let fee = tx.calculate_fee(&blockchain.utxo_set).unwrap_or(0);
                let fee_rate = if tx.size() > 0 {
                    fee as f64 / tx.size() as f64
                } else {
                    0.0
                };

                // Check fee rate limits (for now, skip maxfeerate check)
                let max_feerate: Option<f64> = None;
                let allowed = if let Some(max_feerate) = max_feerate {
                    fee_rate <= max_feerate
                } else {
                    true
                };

                // Validate transaction
                let valid = tx
                    .is_valid::<S>(
                        &blockchain.utxo_set,
                        blockchain.tip_height,
                        &blockchain.chain_config,
                    )
                    .is_ok();

                let final_allowed = allowed && valid;

                results.push(TestMempoolAcceptResult {
                    txid,
                    allowed: final_allowed,
                    vsize: Some(tx.size()),
                    fees: Some(fee),
                    reject_reason: if final_allowed {
                        None
                    } else {
                        Some(if !valid {
                            "Transaction validation failed".to_string()
                        } else {
                            "Fee rate too high".to_string()
                        })
                    },
                });
            }

            Ok::<Vec<TestMempoolAcceptResult>, ErrorObjectOwned>(results)
        })
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register testmempoolaccept method: {}", e);
            panic!("Critical error: failed to register testmempoolaccept method")
        });

    // getmempoolancestors - Get ancestor transactions
    module
        .register_async_method(
            "getmempoolancestors",
            |params, _ctx, _extensions| async move {
                let verbose: bool = params.one().unwrap_or(false);
                // For now, return empty since we don't track dependencies yet
                if verbose {
                    let empty_map: std::collections::HashMap<String, TxPoolEntry> =
                        std::collections::HashMap::new();
                    Ok::<serde_json::Value, ErrorObjectOwned>(
                        serde_json::to_value(empty_map).map_err(|e| {
                            ErrorObjectOwned::owned(
                                500,
                                "Failed to serialize empty map",
                                Some(e.to_string()),
                            )
                        })?,
                    )
                } else {
                    let empty_vec: Vec<String> = Vec::new();
                    Ok::<serde_json::Value, ErrorObjectOwned>(
                        serde_json::to_value(empty_vec).map_err(|e| {
                            ErrorObjectOwned::owned(
                                500,
                                "Failed to serialize empty vec",
                                Some(e.to_string()),
                            )
                        })?,
                    )
                }
            },
        )
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register getmempoolancestors method: {}", e);
            panic!("Critical error: failed to register getmempoolancestors method")
        });

    // getmempooldescendants - Get descendant transactions
    module
        .register_async_method(
            "getmempooldescendants",
            |params, _ctx, _extensions| async move {
                let verbose: bool = params.one().unwrap_or(false);
                // For now, return empty since we don't track dependencies yet
                if verbose {
                    let empty_map: std::collections::HashMap<String, TxPoolEntry> =
                        std::collections::HashMap::new();
                    Ok::<serde_json::Value, ErrorObjectOwned>(
                        serde_json::to_value(empty_map).map_err(|e| {
                            ErrorObjectOwned::owned(
                                500,
                                "Failed to serialize empty map",
                                Some(e.to_string()),
                            )
                        })?,
                    )
                } else {
                    let empty_vec: Vec<String> = Vec::new();
                    Ok::<serde_json::Value, ErrorObjectOwned>(
                        serde_json::to_value(empty_vec).map_err(|e| {
                            ErrorObjectOwned::owned(
                                500,
                                "Failed to serialize empty vec",
                                Some(e.to_string()),
                            )
                        })?,
                    )
                }
            },
        )
        .unwrap_or_else(|e| {
            tracing::error!("Failed to register getmempooldescendants method: {}", e);
            panic!("Critical error: failed to register getmempooldescendants method")
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tx_pool_info_creation() {
        let info = TxPoolInfo {
            size: 5,
            bytes: 1024,
            usage: 1024,
            maxmempool: 100 * 1024 * 1024,
            mempoolminfee: 1.0,
            minrelaytxfee: 0.00001,
            unbroadcastcount: 0,
        };

        assert_eq!(info.size, 5);
        assert_eq!(info.bytes, 1024);
        assert_eq!(info.mempoolminfee, 1.0);
        assert_eq!(info.minrelaytxfee, 0.00001);
    }

    #[test]
    fn test_tx_pool_entry_creation() {
        let entry = TxPoolEntry {
            txid: "1234567890abcdef".to_string(),
            size: 256,
            fee: 1000,
            modified_fee: 1000,
            time: 1234567890,
            height: 100,
            descendant_count: 0,
            descendant_size: 0,
            descendant_fees: 0,
            ancestor_count: 0,
            ancestor_size: 0,
            ancestor_fees: 0,
            wtxid: "abcdef1234567890".to_string(),
            fees: TxPoolFees {
                base: 1000,
                modified: 1000,
                ancestor: 1000,
                descendant: 0,
            },
            depends: vec![],
            spentby: vec![],
            unbroadcast: false,
            replaced_by_txid: None,
            replaces_txid: None,
        };

        assert_eq!(entry.txid, "1234567890abcdef");
        assert_eq!(entry.size, 256);
        assert_eq!(entry.fee, 1000);
        assert_eq!(entry.height, 100);
    }

    #[test]
    fn test_tx_pool_fees_creation() {
        let fees = TxPoolFees {
            base: 1000,
            modified: 1200,
            ancestor: 1500,
            descendant: 500,
        };

        assert_eq!(fees.base, 1000);
        assert_eq!(fees.modified, 1200);
        assert_eq!(fees.ancestor, 1500);
        assert_eq!(fees.descendant, 500);
    }

    #[test]
    fn test_tx_pool_stats_creation() {
        let stats = TxPoolStats {
            count: 10,
            vsize: 2048,
            total_fee: 5000,
            fee_histogram: vec![
                FeeHistogramEntry {
                    fee_rate: 1.0,
                    count: 5,
                    vsize: 1024,
                },
                FeeHistogramEntry {
                    fee_rate: 2.0,
                    count: 3,
                    vsize: 512,
                },
            ],
        };

        assert_eq!(stats.count, 10);
        assert_eq!(stats.vsize, 2048);
        assert_eq!(stats.total_fee, 5000);
        assert_eq!(stats.fee_histogram.len(), 2);
    }

    #[test]
    fn test_fee_histogram_entry_creation() {
        let entry = FeeHistogramEntry {
            fee_rate: 1.5,
            count: 3,
            vsize: 768,
        };

        assert_eq!(entry.fee_rate, 1.5);
        assert_eq!(entry.count, 3);
        assert_eq!(entry.vsize, 768);
    }
}
