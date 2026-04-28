use bincode;
use lmdb::{
    Cursor, Database, DatabaseFlags, Environment, Error as LmdbError,
    Transaction as LmdbTransaction, WriteFlags,
};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;

use crate::core::lmdb_utils::{create_lmdb_env, with_adaptive_map_size};
use crate::core::transactions::transaction::{Output, Transaction};

#[derive(Debug)]
pub enum UTXOSetError {
    UTXONotFound(UTXOKey),
    SerializationError(String),
    DatabaseError(String),
}

impl std::fmt::Display for UTXOSetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UTXOSetError::UTXONotFound(key) => write!(f, "UTXO not found: {:?}", key),
            UTXOSetError::SerializationError(msg) => write!(f, "Serialization error: {}", msg),
            UTXOSetError::DatabaseError(msg) => write!(f, "Database error: {}", msg),
        }
    }
}

#[derive(Hash, Eq, PartialEq, Clone, Debug, Serialize, Deserialize)]
pub struct UTXOKey {
    pub txid: [u8; 32], // Fixed 32-byte transaction ID
    pub index: u32,     // Output index
}

/// UTXOSet backed by an LMDB database.
///
/// Note: set_max_dbs(1) is used; increase if you plan to use more named databases.
#[derive(Clone, Debug)]
pub struct UTXOSet {
    env: Arc<Environment>,
    db: Database,
}

impl UTXOSet {
    /// Get the underlying LMDB environment (Arc).
    pub fn env(&self) -> Arc<Environment> {
        self.env.clone()
    }

    /// Initialize the UTXO set with an existing LMDB environment and database handle.
    pub fn new_with_env(env: Arc<Environment>, db: Database) -> Self {
        Self { env, db }
    }

    /// Initialize the UTXO set with a new LMDB database at the given path.
    pub fn new(path: &str) -> Result<Self, UTXOSetError> {
        let path = Path::new(path);

        // For LMDB, we need to use the directory path, not the file path
        let db_dir = if path.extension().is_some() {
            // If it has an extension, treat it as a file path and use the parent directory
            path.parent().unwrap_or_else(|| Path::new("."))
        } else {
            // If no extension, treat it as a directory path
            path
        };

        // Create directory if it doesn't exist
        if !db_dir.exists() {
            std::fs::create_dir_all(db_dir).map_err(|e| {
                UTXOSetError::DatabaseError(format!("Failed to create LMDB directory: {}", e))
            })?;
        }
        let env = Arc::new(create_lmdb_env(db_dir, 1).map_err(|e| {
            UTXOSetError::DatabaseError(format!("Failed to open UTXO database: {}", e))
        })?);
        let db = env.create_db(None, DatabaseFlags::empty()).map_err(|e| {
            UTXOSetError::DatabaseError(format!("Failed to create UTXO database: {}", e))
        })?;
        Ok(Self::new_with_env(env, db))
    }

    /// Load UTXO set from a specific path
    pub fn load(path: &str) -> Result<Self, UTXOSetError> {
        Self::new(path)
    }

    /// Add outputs to the UTXO set.
    pub fn add_outputs(
        &self,
        txid: [u8; 32],
        outputs: Vec<(u32, Output)>,
    ) -> Result<(), UTXOSetError> {
        // Pre-serialize all data to avoid doing it inside the closure
        let mut serialized_data = Vec::new();
        for (index, output) in &outputs {
            let utxo_key = UTXOKey {
                txid,
                index: *index,
            };
            let serialized_key = bincode::serialize(&utxo_key)
                .map_err(|e| UTXOSetError::SerializationError(e.to_string()))?;
            let serialized_value = bincode::serialize(output)
                .map_err(|e| UTXOSetError::SerializationError(e.to_string()))?;
            serialized_data.push((serialized_key, serialized_value));
        }

        with_adaptive_map_size(&self.env, || {
            let mut txn = self.env.begin_rw_txn()?;
            for (serialized_key, serialized_value) in &serialized_data {
                txn.put(
                    self.db,
                    serialized_key,
                    serialized_value,
                    WriteFlags::empty(),
                )?;
            }
            txn.commit()?;
            Ok(())
        })
        .map_err(|e| UTXOSetError::DatabaseError(e.to_string()))
    }

    /// Remove inputs (spent UTXOs) from the UTXO set.
    pub fn remove_inputs(&self, inputs: &[UTXOKey]) -> Result<(), UTXOSetError> {
        let mut txn = self
            .env
            .begin_rw_txn()
            .map_err(|e| UTXOSetError::DatabaseError(e.to_string()))?;

        for input in inputs {
            // Skip coinbase inputs
            if input.txid == [0; 32] && input.index == 0xffffffff {
                continue;
            }

            let serialized_key = bincode::serialize(input)
                .map_err(|e| UTXOSetError::SerializationError(e.to_string()))?;

            match txn.del(self.db, &serialized_key, None) {
                Ok(_) => {}
                Err(LmdbError::NotFound) => {
                    return Err(UTXOSetError::UTXONotFound(input.clone()));
                }
                Err(e) => {
                    return Err(UTXOSetError::DatabaseError(e.to_string()));
                }
            }
        }

        txn.commit()
            .map_err(|e| UTXOSetError::DatabaseError(e.to_string()))?;
        Ok(())
    }

    /// Remove outputs from the UTXO set (for reorg support).
    pub fn remove_outputs(&self, outputs: &[UTXOKey]) -> Result<(), UTXOSetError> {
        let mut txn = self
            .env
            .begin_rw_txn()
            .map_err(|e| UTXOSetError::DatabaseError(e.to_string()))?;

        for output in outputs {
            let serialized_key = bincode::serialize(output)
                .map_err(|e| UTXOSetError::SerializationError(e.to_string()))?;

            match txn.del(self.db, &serialized_key, None) {
                Ok(_) => {}
                Err(LmdbError::NotFound) => {
                    return Err(UTXOSetError::UTXONotFound(output.clone()));
                }
                Err(e) => {
                    return Err(UTXOSetError::DatabaseError(e.to_string()));
                }
            }
        }

        txn.commit()
            .map_err(|e| UTXOSetError::DatabaseError(e.to_string()))?;
        Ok(())
    }

    /// Retrieve an output by UTXO key.
    pub fn get_output(&self, key: &UTXOKey) -> Result<Option<Output>, UTXOSetError> {
        let txn = self
            .env
            .begin_ro_txn()
            .map_err(|e| UTXOSetError::DatabaseError(e.to_string()))?;

        let serialized_key =
            bincode::serialize(key).map_err(|e| UTXOSetError::SerializationError(e.to_string()))?;

        match txn.get(self.db, &serialized_key) {
            Ok(value) => {
                let output: Output = bincode::deserialize(value)
                    .map_err(|e| UTXOSetError::SerializationError(e.to_string()))?;
                Ok(Some(output))
            }
            Err(LmdbError::NotFound) => Ok(None),
            Err(e) => Err(UTXOSetError::DatabaseError(e.to_string())),
        }
    }

    /// Validate if a UTXO exists.
    pub fn validate_input(&self, input: &UTXOKey) -> Result<(), UTXOSetError> {
        if self.get_output(input)?.is_some() {
            Ok(())
        } else {
            Err(UTXOSetError::UTXONotFound(input.clone()))
        }
    }

    /// Retrieve all keys (UTXOKey) in the UTXO set.
    pub fn get_all_keys(&self) -> Result<Vec<UTXOKey>, UTXOSetError> {
        let txn = self
            .env
            .begin_ro_txn()
            .map_err(|e| UTXOSetError::DatabaseError(e.to_string()))?;

        let mut keys = Vec::new();
        let mut cursor = txn
            .open_ro_cursor(self.db)
            .map_err(|e| UTXOSetError::DatabaseError(e.to_string()))?;

        for result in cursor.iter_dup().flatten() {
            match result {
                Ok((key_bytes, _)) => {
                    let key: UTXOKey = bincode::deserialize(key_bytes)
                        .map_err(|e| UTXOSetError::SerializationError(e.to_string()))?;
                    keys.push(key);
                }
                Err(e) => return Err(UTXOSetError::DatabaseError(e.to_string())),
            }
        }

        Ok(keys)
    }

    /// Calculate the total sum of all unspent outputs.
    pub fn get_total_unspent(&self) -> Result<u64, UTXOSetError> {
        let txn = self
            .env
            .begin_ro_txn()
            .map_err(|e| UTXOSetError::DatabaseError(e.to_string()))?;

        let mut total_unspent: u64 = 0;
        let mut cursor = txn
            .open_ro_cursor(self.db)
            .map_err(|e| UTXOSetError::DatabaseError(e.to_string()))?;

        for result in cursor.iter_dup().flatten() {
            match result {
                Ok((_, value)) => {
                    let output: Output = bincode::deserialize(value)
                        .map_err(|e| UTXOSetError::SerializationError(e.to_string()))?;
                    total_unspent += output.amount;
                }
                Err(e) => return Err(UTXOSetError::DatabaseError(e.to_string())),
            }
        }

        Ok(total_unspent)
    }

    /// Validate a UTXO and return the output if it exists.
    pub fn validate_utxo(&self, utxo_key: &UTXOKey) -> Result<Output, String> {
        self.get_output(utxo_key)
            .map_err(|_| "UTXO set error occurred.".to_string())?
            .ok_or_else(|| "Referenced UTXO does not exist.".to_string())
    }

    /// Validate a set of transactions, ensuring their structure, dependencies, and fees.
    pub fn validate_deps_and_get_fees(&self, transactions: &[Transaction]) -> Result<u64, String> {
        let (_, normal_transactions) = transactions
            .split_first()
            .ok_or("Block must contain at least one transaction.")?;

        let sorted_indices = Transaction::validate_dependencies(normal_transactions)?;

        let total_fees = Transaction::calculate_fees(normal_transactions, &sorted_indices, self)?;

        Ok(total_fees)
    }
}
