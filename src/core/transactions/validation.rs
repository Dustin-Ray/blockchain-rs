use std::collections::{HashMap, HashSet};

use crate::signatures::Signature;
use rayon::iter::{IntoParallelRefIterator, ParallelIterator};

use crate::config::ChainConfig;
use crate::core::utils::parallel_topological_sort;
use crate::core::utxo_set_lmdb::UTXOKey;
use crate::utxo_set_lmdb::UTXOSet;
use crate::vm::scripts::{check_script_limits, Opcode, ScriptContext, ScriptInterpreter};

use super::transaction::{Output, Transaction};

/// Type alias for multi-signature witness data parsing result
type MultisigWitnessData = (Vec<Opcode>, Vec<Vec<u8>>, Vec<Vec<u8>>);

/// Parse multi-signature witness data
/// Expected format: [script_length, script_bytes, signatures..., pubkeys...]
/// Returns (script_opcodes, signatures, pubkeys) as separate vectors
fn parse_multisig_witness<S: Signature>(
    witness_blob: &[u8],
) -> Result<MultisigWitnessData, String> {
    // For multi-signature scripts, the witness format is:
    // [script_length, script_bytes, signature1, signature2, ..., pubkey1, pubkey2, ...]

    if witness_blob.len() < 8 {
        // At least 4 bytes for length + 4 bytes minimum for script
        return Err("Witness too short for multi-signature".to_string());
    }

    // Extract script length (4 bytes, little-endian)
    let script_length = u32::from_le_bytes([
        witness_blob[0],
        witness_blob[1],
        witness_blob[2],
        witness_blob[3],
    ]) as usize;

    if script_length == 0 || script_length > witness_blob.len() - 4 {
        return Err("Invalid script length in witness".to_string());
    }

    // Extract script bytes
    let script_bytes = &witness_blob[4..4 + script_length];

    // Deserialize the script
    let script_opcodes: Vec<Opcode> = bincode::deserialize(script_bytes)
        .map_err(|_| "Failed to deserialize script from witness")?;

    // The remaining data should be signatures followed by public keys (as per tests)
    // Determine how many signatures/pubkeys to expect from the script itself
    let remaining_data = &witness_blob[4 + script_length..];
    let sig_size = S::SIGNATURE_SIZE;
    let pubkey_size = S::PUBLIC_KEY_SIZE;

    // Extract required signature count (M) from the first opcode
    let required_count = match script_opcodes.first() {
        Some(Opcode::PushBytes(bytes)) if bytes.len() == 1 => bytes[0] as usize,
        _ => return Err("Invalid multi-signature script: missing required count".to_string()),
    };

    if required_count == 0 {
        return Err("Invalid multi-signature script: required count is 0".to_string());
    }

    let needed_len = required_count * sig_size + required_count * pubkey_size;
    if remaining_data.len() < needed_len {
        return Err("Witness too short for declared signature/pubkey counts".to_string());
    }
    if remaining_data.len() != needed_len {
        return Err("Witness length mismatch: contains extra data".to_string());
    }

    let mut signatures = Vec::with_capacity(required_count);
    let mut pubkeys = Vec::with_capacity(required_count);

    // Parse signatures first
    let mut offset = 0;
    for _ in 0..required_count {
        let end = offset + sig_size;
        let signature = remaining_data[offset..end].to_vec();
        signatures.push(signature);
        offset = end;
    }

    // Then parse pubkeys
    for _ in 0..required_count {
        let end = offset + pubkey_size;
        let pubkey = remaining_data[offset..end].to_vec();
        pubkeys.push(pubkey);
        offset = end;
    }

    Ok((script_opcodes, signatures, pubkeys))
}

impl Transaction {
    pub fn is_valid<S: Signature>(
        &self,
        utxo_set: &UTXOSet,
        current_height: u64,
        config: &ChainConfig,
    ) -> Result<(), String> {
        if self.inputs.len() == 1
            && self.inputs[0].prev_txid == [0; 32]
            && self.inputs[0].vout_index == 0xffffffff
            && !self.outputs.is_empty()
        {
            self.validate_coinbase()
        } else if !self.inputs.is_empty() && !self.outputs.is_empty() {
            self.validate_normal_transaction::<S>(utxo_set, current_height, config)
        } else {
            Err("Invalid transaction structure: must have either inputs or outputs.".to_string())
        }
    }

    pub fn calculate_fee(&self, utxo_set: &UTXOSet) -> Result<u64, String> {
        let input_value: u64 = self
            .inputs
            .iter()
            .map(|input| {
                utxo_set
                    .get_output(&input.to_utxo_key())
                    .map_err(|e| format!("Error accessing UTXO: {:?}", e))?
                    .ok_or_else(|| format!("UTXO not found for input: {:?}", input.to_utxo_key()))
                    .map(|output| output.amount)
            })
            .collect::<Result<Vec<u64>, String>>()?
            .iter()
            .sum();

        let output_value: u64 = self.outputs.iter().map(|output| output.amount).sum();

        if input_value < output_value {
            Err("Input value is less than output value, transaction is invalid.".to_string())
        } else {
            Ok(input_value - output_value)
        }
    }

    /// Validates a coinbase transaction
    pub fn validate_coinbase(&self) -> Result<(), String> {
        if self.inputs.len() == 1
            && self.inputs[0].prev_txid == [0; 32]
            && self.inputs[0].vout_index == 0xffffffff
        {
            if self.outputs.is_empty() {
                return Err("Coinbase transaction must have at least one output.".to_string());
            }
            if self.outputs.iter().any(|output| output.amount == 0) {
                return Err("Coinbase transaction outputs must have non-zero amounts.".to_string());
            }
        } else {
            return Err("First transaction must be a valid coinbase transaction.".to_string());
        }
        Ok(())
    }

    /// Validates a normal transaction
    pub fn validate_normal_transaction<S: Signature>(
        &self,
        utxo_set: &UTXOSet,
        current_height: u64,
        config: &ChainConfig,
    ) -> Result<(), String> {
        let input_value: u64 = self
            .inputs
            .iter()
            .enumerate()
            .map(|(i, input)| {
                let utxo = utxo_set
                    .get_output(&input.to_utxo_key())
                    .map_err(|e| format!("Error accessing UTXO: {:?}", e))?
                    .ok_or_else(|| {
                        format!("UTXO not found for input: {:?}", input.to_utxo_key())
                    })?;

                // Check coinbase maturity by referencing `utxo.is_coinbase`
                if utxo.is_coinbase {
                    let confirmations = current_height.saturating_sub(utxo.created_height);
                    if confirmations < config.coinbase_maturity {
                        return Err("Coinbase output is not mature yet".to_string());
                    }
                }

                // Validate the unlocking script for this input
                Self::validate_input::<S>(&utxo, self, i, config)?;

                Ok(utxo.amount)
            })
            .collect::<Result<Vec<u64>, String>>()?
            .iter()
            .sum();

        let output_value: u64 = self.outputs.iter().map(|o| o.amount).sum();

        if input_value < output_value {
            Err("Input value is less than output value.".to_string())
        } else if output_value == 0 {
            Err("Transaction has an output with zero value.".to_string())
        } else {
            Ok(())
        }
    }

    /// Validates an input using its corresponding UTXO
    pub fn validate_input<S: Signature>(
        utxo: &Output,
        transaction: &Transaction,
        input_index: usize,
        config: &ChainConfig,
    ) -> Result<(), String> {
        // Prepare the script interpreter and context
        let mut interpreter = ScriptInterpreter::new();
        let preimage_hash = transaction.preimage_hash(input_index)?;
        let context = ScriptContext {
            tx_hash: preimage_hash,
        };

        // Get the locking script
        let locking_script = utxo.locking_script();

        // Check if this is a multi-signature script by looking at the witness size
        // QDWPKH witnesses are exactly SIGNATURE_SIZE + PUBLIC_KEY_SIZE bytes
        // Multi-signature witnesses are larger and contain the script + signatures + pubkeys
        let input = &transaction.inputs[input_index];
        let expected_qdwpkh_size = S::SIGNATURE_SIZE + S::PUBLIC_KEY_SIZE;
        let is_multisig = input.witness_blob.len() > expected_qdwpkh_size;

        if is_multisig {
            // Multi-signature script validation
            // For multi-signature scripts, we need to access the raw witness blob
            let input = &transaction.inputs[input_index];
            let witness_blob = &input.witness_blob;

            // Parse the multi-signature witness data
            // Expected format: [script_bytes, signature1, signature2, ..., pubkey1, pubkey2, ...]
            if let Ok((script_opcodes, signatures, pubkeys)) =
                parse_multisig_witness::<S>(witness_blob)
            {
                // Enforce that the witness-provided script matches the UTXO's committed script hash (P2WSH-like)
                let script_bytes = bincode::serialize(&script_opcodes).map_err(|_| {
                    "Failed to serialize multi-signature script from witness".to_string()
                })?;
                let computed_script_hash = crate::vm::scripts::hash160(&script_bytes);
                if computed_script_hash.as_slice() != utxo.script.pubkey_hash {
                    return Err(
                        "Witness script hash does not match UTXO locking script".to_string()
                    );
                }

                // Enforce script size/opcode/structure limits for anti-NFT protection
                check_script_limits(
                    &script_opcodes,
                    config.max_script_size,
                    config.max_opcode_count,
                )?;

                // For multi-signature scripts, the witness data should be:
                // [signature1, signature2, ..., pubkey1, pubkey2, ...]
                let mut witness_data: Vec<Vec<u8>> = Vec::new();
                for sig in signatures {
                    witness_data.push(sig);
                }
                for pk in pubkeys {
                    witness_data.push(pk);
                }

                // Execute the multi-signature script (extracted from witness)
                interpreter.execute::<S>(&script_opcodes, &witness_data, &context)?;
                return Ok(());
            }

            Err("Failed to parse multi-signature witness data".to_string())
        } else {
            // Standard QDWPKH validation
            // Ensure the UTXO's locking script is within size/opcode limits
            check_script_limits(
                &locking_script,
                config.max_script_size,
                config.max_opcode_count,
            )?;

            // Retrieve the witness data from the transaction input
            let input = &transaction.inputs[input_index];
            let (sig_bytes, pubkey_bytes) = input
                .extract_witness::<S>()
                .map_err(|e| format!("Failed to extract witness: {}", e))?;

            interpreter.verify_qdwpkh::<S>(&locking_script, &[sig_bytes, pubkey_bytes], &context)
        }
    }

    /// Parallel validate a batch of transactions
    pub fn parallel_validate<S: Signature>(
        transactions: &[Transaction],
        utxo_set: &UTXOSet,
        current_height: u64,
        config: &ChainConfig,
    ) -> Result<(), String> {
        let sorted_indices = Self::validate_dependencies(transactions)?;
        sorted_indices.par_iter().try_for_each(|&idx| {
            transactions[idx].is_valid::<S>(utxo_set, current_height, config)
        })?;

        Ok(())
    }

    /// Validate dependencies among normal transactions.
    pub fn validate_dependencies(transactions: &[Transaction]) -> Result<Vec<usize>, String> {
        let tx_map = transactions
            .iter()
            .enumerate()
            .map(|(i, tx)| (tx.hash(), i))
            .collect::<std::collections::HashMap<_, _>>();

        let mut graph = vec![vec![]; transactions.len()];
        for (i, tx) in transactions.iter().enumerate() {
            for input in &tx.inputs {
                let txid_vec = input.prev_txid.to_vec();
                if let Some(&dep_index) = tx_map.get(&txid_vec) {
                    graph[dep_index].push(i);
                }
            }
        }

        parallel_topological_sort(&graph)
    }

    /// Calculate transaction fees for the block, handling double-spends by selecting higher-fee transactions.
    pub fn calculate_fees(
        transactions: &[Transaction],
        sorted_indices: &[usize],
        utxo_snapshot: &UTXOSet,
    ) -> Result<u64, String> {
        let mut total_fees: u64 = 0;
        let mut utxo_to_tx: HashMap<UTXOKey, (usize, u64)> = HashMap::new(); // UTXO -> (tx_index, fee_rate)

        // First pass: identify conflicts and select higher-fee transactions
        let mut selected_transactions = HashSet::new();

        for &index in sorted_indices {
            let tx = &transactions[index];
            let tx_fee = tx.calculate_fee(utxo_snapshot).unwrap_or(0);
            let tx_size = tx.size() as u64;
            let fee_rate = if tx_size > 0 { tx_fee / tx_size } else { 0 };

            let mut can_include = true;
            let mut conflicting_utxos = Vec::new();

            for input in &tx.inputs {
                let utxo_key = input.to_utxo_key();

                // Validate UTXO existence
                utxo_snapshot.validate_utxo(&utxo_key)?;

                if let Some((existing_tx_index, existing_fee_rate)) = utxo_to_tx.get(&utxo_key) {
                    // Double-spend detected - compare fee rates
                    if fee_rate > *existing_fee_rate {
                        // This transaction has higher fee, remove the existing one
                        selected_transactions.remove(existing_tx_index);
                        conflicting_utxos.push(utxo_key.clone());
                    } else if fee_rate == *existing_fee_rate {
                        // Same fee rate - select the earlier transaction (lower index)
                        if index < *existing_tx_index {
                            selected_transactions.remove(existing_tx_index);
                            conflicting_utxos.push(utxo_key.clone());
                        } else {
                            can_include = false;
                            break;
                        }
                    } else {
                        // Existing transaction has higher fee, skip this one
                        can_include = false;
                        break;
                    }
                }
            }

            if can_include {
                // Remove conflicting UTXOs from the map and add this transaction's UTXOs
                for utxo_key in conflicting_utxos {
                    utxo_to_tx.remove(&utxo_key);
                }

                for input in &tx.inputs {
                    utxo_to_tx.insert(input.to_utxo_key(), (index, fee_rate));
                }

                selected_transactions.insert(index);
            }
        }

        // Second pass: calculate fees for selected transactions
        for &index in sorted_indices {
            if selected_transactions.contains(&index) {
                let tx = &transactions[index];
                total_fees += tx.calculate_fee(utxo_snapshot)?;
            }
        }

        Ok(total_fees)
    }
}
