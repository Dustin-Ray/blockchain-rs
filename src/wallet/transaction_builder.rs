//! Transaction builder for creating and signing transactions

use super::*;
use crate::core::transactions::transaction::{Input, Output, QDWScript, Transaction};
use crate::signatures::Signature;
use crate::wallet::address::Address;
use std::marker::PhantomData;

/// Transaction builder for creating wallet transactions
pub struct TransactionBuilder<S: Signature> {
    inputs: Vec<TransactionInput>,
    outputs: Vec<TransactionOutput>,
    fee_rate: f64,
    lock_time: u32,
    version: u32,
    _phantom: PhantomData<S>,
}

/// Input for transaction building
#[derive(Debug, Clone)]
pub struct TransactionInput {
    pub utxo: WalletUtxo,
    pub sequence: u32,
}

/// Output for transaction building
#[derive(Debug, Clone)]
pub struct TransactionOutput {
    pub address: Address,
    pub amount: u64,
    pub label: Option<String>,
}

/// Transaction building result
#[derive(Debug, Clone)]
pub struct BuildResult {
    pub transaction: Transaction,
    pub fee: u64,
    pub change_amount: u64,
    pub change_address: Option<Address>,
    pub total_input: u64,
    pub total_output: u64,
    pub size_estimate: usize,
}

impl<S: Signature> TransactionBuilder<S> {
    /// Create a new transaction builder
    pub fn new() -> Self {
        Self {
            inputs: Vec::new(),
            outputs: Vec::new(),
            fee_rate: 1.0, // Default 1 sat/vB
            lock_time: 0,
            version: 1,
            _phantom: PhantomData,
        }
    }

    /// Set fee rate (sat/vB)
    pub fn fee_rate(mut self, fee_rate: f64) -> Self {
        self.fee_rate = fee_rate;
        self
    }

    /// Set lock time
    pub fn lock_time(mut self, lock_time: u32) -> Self {
        self.lock_time = lock_time;
        self
    }

    /// Set version
    pub fn version(mut self, version: u32) -> Self {
        self.version = version;
        self
    }

    /// Add an input UTXO
    pub fn add_input(mut self, utxo: WalletUtxo) -> Self {
        self.inputs.push(TransactionInput {
            utxo,
            sequence: 0xffffffff,
        });
        self
    }

    /// Add multiple input UTXOs
    pub fn add_inputs(mut self, utxos: Vec<WalletUtxo>) -> Self {
        for utxo in utxos {
            self.inputs.push(TransactionInput {
                utxo,
                sequence: 0xffffffff,
            });
        }
        self
    }

    /// Add an output
    pub fn add_output(mut self, address: crate::wallet::address::Address, amount: u64) -> Self {
        self.outputs.push(TransactionOutput {
            address,
            amount,
            label: None,
        });
        self
    }

    /// Add an output with label
    pub fn add_output_with_label(mut self, address: Address, amount: u64, label: String) -> Self {
        self.outputs.push(TransactionOutput {
            address,
            amount,
            label: Some(label),
        });
        self
    }

    /// Add multiple outputs
    pub fn add_outputs(mut self, outputs: Vec<(Address, u64)>) -> Self {
        for (address, amount) in outputs {
            self.outputs.push(TransactionOutput {
                address,
                amount,
                label: None,
            });
        }
        self
    }

    /// Estimate transaction size
    pub fn estimate_size(&self) -> usize {
        // Base transaction overhead
        let mut size = 4 + 4 + 1 + 1; // version + lock_time + input_count + output_count

        // Input sizes (approximate)
        size += self.inputs.len()
            * (
                32 + // prev_txid
            4 +  // vout
            1 +  // witness_length
            S::SIGNATURE_SIZE +
            S::PUBLIC_KEY_SIZE +
            4
                // sequence
            );

        // Output sizes
        size += self.outputs.len()
            * (
                8 +  // amount
            1 +  // script_length
            25
                // QDW script (1 + 20 + 4)
            );

        size
    }

    /// Calculate required fee
    pub fn calculate_fee(&self) -> u64 {
        let size = self.estimate_size();
        (size as f64 * self.fee_rate).ceil() as u64
    }

    /// Get total input amount
    pub fn total_input(&self) -> u64 {
        self.inputs.iter().map(|input| input.utxo.amount).sum()
    }

    /// Get total output amount
    pub fn total_output(&self) -> u64 {
        self.outputs.iter().map(|output| output.amount).sum()
    }

    /// Check if inputs are sufficient for outputs + fee
    pub fn is_sufficient(&self) -> bool {
        let total_in = self.total_input();
        let total_out = self.total_output();
        let fee = self.calculate_fee();

        total_in >= total_out + fee
    }

    /// Calculate change amount
    pub fn calculate_change(&self) -> u64 {
        let total_in = self.total_input();
        let total_out = self.total_output();
        let fee = self.calculate_fee();

        if total_in >= total_out + fee {
            total_in - total_out - fee
        } else {
            0
        }
    }

    /// Add change output if needed
    pub fn add_change_if_needed(mut self, change_address: Address, dust_threshold: u64) -> Self {
        let change = self.calculate_change();

        if change > dust_threshold {
            self.outputs.push(TransactionOutput {
                address: change_address,
                amount: change,
                label: Some("change".to_string()),
            });
        }

        self
    }

    /// Build the transaction (unsigned)
    pub fn build(self) -> Result<BuildResult, WalletError> {
        if self.inputs.is_empty() {
            return Err(WalletError::Transaction("No inputs provided".to_string()));
        }

        if self.outputs.is_empty() {
            return Err(WalletError::Transaction("No outputs provided".to_string()));
        }

        let total_input = self.total_input();
        let total_output = self.total_output();
        let fee = self.calculate_fee();

        if total_input < total_output + fee {
            return Err(WalletError::InsufficientFunds {
                needed: total_output + fee,
                available: total_input,
            });
        }

        // Create transaction inputs
        let mut tx_inputs = Vec::new();
        for input in &self.inputs {
            tx_inputs.push(Input::new(
                input.utxo.txid,
                input.utxo.vout,
                Vec::new(), // Will be filled during signing
            ));
        }

        // Create transaction outputs
        let mut tx_outputs = Vec::new();
        let mut change_address = None;
        let mut change_amount = 0u64;

        for output in &self.outputs {
            let pubkey_hash = output.address.pubkey_hash();

            tx_outputs.push(Output::new(
                output.amount,
                QDWScript::new(pubkey_hash),
                0, // Will be set when mined
                false,
            ));

            // Track change output
            if output.label.as_deref() == Some("change") {
                change_address = Some(output.address.clone());
                change_amount = output.amount;
            }
        }

        // Create transaction
        let transaction = Transaction::new(self.version, tx_inputs, tx_outputs, self.lock_time);

        Ok(BuildResult {
            transaction,
            fee,
            change_amount,
            change_address,
            total_input,
            total_output,
            size_estimate: self.estimate_size(),
        })
    }

    /// Build and sign transaction
    pub fn build_and_sign(self, keystore: &Keystore<S>) -> Result<BuildResult, WalletError> {
        // Store inputs before consuming self
        let inputs = self.inputs.clone();
        let mut result = self.build()?;

        // Sign each input
        for (input_index, builder_input) in inputs.iter().enumerate() {
            let utxo = &builder_input.utxo;

            // Find the key for this UTXO
            let key_info = keystore
                .get_key_for_pubkey_hash(&utxo.script.pubkey_hash)
                .ok_or_else(|| {
                    WalletError::KeyManagement("Private key not found for UTXO".to_string())
                })?;

            // Create signature hash
            let sig_hash = result
                .transaction
                .preimage_hash(input_index)
                .map_err(WalletError::Signature)?;

            let signature = S::sign(&key_info.private_key, &key_info.public_key, &sig_hash);
            let sig_bytes = S::signature_to_bytes(&signature);
            let pubkey_bytes = S::public_key_to_bytes(&key_info.public_key);

            // Create witness (signature + public key)
            let mut witness = Vec::new();
            witness.extend_from_slice(&sig_bytes);
            witness.extend_from_slice(&pubkey_bytes);

            result.transaction.inputs[input_index].witness_blob = witness;
        }

        Ok(result)
    }
}

/// Advanced transaction builder with coin selection
pub struct AdvancedTransactionBuilder<'a, S: Signature> {
    utxo_manager: &'a UtxoManager,
    keystore: &'a Keystore<S>,
    outputs: Vec<TransactionOutput>,
    fee_rate: f64,
    min_confirmations: u64,
    coinbase_maturity: u64,
    subtract_fee_from_output: Option<usize>, // Index of output to subtract fee from
    lock_time: u32,
    version: u32,
    dust_threshold: u64,
}

impl<'a, S: Signature> AdvancedTransactionBuilder<'a, S> {
    /// Create a new advanced transaction builder
    pub fn new(
        utxo_manager: &'a UtxoManager,
        keystore: &'a Keystore<S>,
        coinbase_maturity: u64,
    ) -> Self {
        Self {
            utxo_manager,
            keystore,
            outputs: Vec::new(),
            fee_rate: 1.0,
            min_confirmations: 1,
            coinbase_maturity,
            subtract_fee_from_output: None,
            lock_time: 0,
            version: 1,
            dust_threshold: 546,
        }
    }

    /// Set fee rate
    pub fn fee_rate(mut self, fee_rate: f64) -> Self {
        self.fee_rate = fee_rate;
        self
    }

    /// Set minimum confirmations for UTXO selection
    pub fn min_confirmations(mut self, min_confirmations: u64) -> Self {
        self.min_confirmations = min_confirmations;
        self
    }

    /// Subtract fee from specific output
    pub fn subtract_fee_from_output(mut self, output_index: usize) -> Self {
        self.subtract_fee_from_output = Some(output_index);
        self
    }

    /// Set dust threshold
    pub fn dust_threshold(mut self, dust_threshold: u64) -> Self {
        self.dust_threshold = dust_threshold;
        self
    }

    /// Add an output
    pub fn add_output(mut self, address: Address, amount: u64) -> Self {
        self.outputs.push(TransactionOutput {
            address,
            amount,
            label: None,
        });
        self
    }

    /// Build transaction with automatic coin selection
    pub fn build_with_coin_selection(
        self,
        change_address: Address,
    ) -> Result<BuildResult, WalletError> {
        if self.outputs.is_empty() {
            return Err(WalletError::Transaction("No outputs provided".to_string()));
        }

        let target_amount: u64 = self.outputs.iter().map(|o| o.amount).sum();

        let selection = self.utxo_manager.select_utxos_with_fee(
            target_amount,
            self.fee_rate,
            self.min_confirmations,
            self.coinbase_maturity,
        )?;

        // Create transaction builder
        let mut builder = TransactionBuilder::<S>::new()
            .fee_rate(self.fee_rate)
            .lock_time(self.lock_time)
            .version(self.version);

        // Add selected inputs
        for utxo in selection.utxos {
            builder = builder.add_input(utxo);
        }

        // Add outputs
        for output in self.outputs {
            builder = builder.add_output(output.address, output.amount);
        }

        // Add change if needed
        if selection.change > self.dust_threshold {
            builder = builder.add_output(change_address, selection.change);
        }

        // Handle fee subtraction
        if let Some(output_index) = self.subtract_fee_from_output {
            if output_index < builder.outputs.len() {
                let fee = builder.calculate_fee();
                if builder.outputs[output_index].amount > fee {
                    builder.outputs[output_index].amount -= fee;
                } else {
                    return Err(WalletError::Transaction(
                        "Cannot subtract fee: output amount too small".to_string(),
                    ));
                }
            }
        }

        // Build and sign
        builder.build_and_sign(self.keystore)
    }

    /// Build transaction for sending all funds (sweep)
    pub fn build_sweep_transaction(
        self,
        destination_address: Address,
    ) -> Result<BuildResult, WalletError> {
        let available_utxos = self
            .utxo_manager
            .get_spendable_utxos(self.min_confirmations, self.coinbase_maturity);

        if available_utxos.is_empty() {
            return Err(WalletError::InsufficientFunds {
                needed: 1,
                available: 0,
            });
        }

        let total_amount: u64 = available_utxos.iter().map(|u| u.amount).sum();

        // Create transaction builder
        let mut builder = TransactionBuilder::<S>::new()
            .fee_rate(self.fee_rate)
            .lock_time(self.lock_time)
            .version(self.version);

        // Add all available inputs
        for utxo in available_utxos {
            builder = builder.add_input(utxo);
        }

        // Calculate fee
        let fee = builder.calculate_fee();

        if total_amount <= fee {
            return Err(WalletError::InsufficientFunds {
                needed: fee + 1,
                available: total_amount,
            });
        }

        // Add single output with amount minus fee
        let output_amount = total_amount - fee;
        builder = builder.add_output(destination_address, output_amount);

        // Build and sign
        builder.build_and_sign(self.keystore)
    }
}

impl<S: Signature> Default for TransactionBuilder<S> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::transactions::transaction::QDWScript;
    use crate::signatures::TestSignature;

    fn test_address(seed: u8) -> Address {
        let mut pubkey = vec![seed; 65];
        pubkey[0] = 0x04;
        Address::from_pubkey(&pubkey).unwrap()
    }

    fn create_test_utxo(txid: [u8; 32], vout: u32, amount: u64) -> WalletUtxo {
        WalletUtxo {
            txid,
            vout,
            amount,
            script: QDWScript::new([0; 20]),
            address: {
                let test_pubkey = vec![1u8; 65];
                Address::from_pubkey(&test_pubkey).unwrap()
            },
            confirmations: 6,
            is_coinbase: false,
            block_height: Some(100),
            block_hash: None,
            spendable: true,
        }
    }

    #[test]
    fn test_transaction_builder_creation() {
        let builder = TransactionBuilder::<TestSignature>::new();
        assert_eq!(builder.inputs.len(), 0);
        assert_eq!(builder.outputs.len(), 0);
        assert_eq!(builder.fee_rate, 1.0);
        assert_eq!(builder.version, 1);
    }

    #[test]
    fn test_add_inputs_outputs() {
        let utxo = create_test_utxo([1; 32], 0, 100000);

        let builder = TransactionBuilder::<TestSignature>::new()
            .add_input(utxo)
            .add_output(test_address(1), 50000);

        assert_eq!(builder.inputs.len(), 1);
        assert_eq!(builder.outputs.len(), 1);
        assert_eq!(builder.total_input(), 100000);
        assert_eq!(builder.total_output(), 50000);
    }

    #[test]
    fn test_fee_calculation() {
        let utxo = create_test_utxo([1; 32], 0, 100000);

        let builder = TransactionBuilder::<TestSignature>::new()
            .fee_rate(2.0)
            .add_input(utxo)
            .add_output(test_address(1), 50000);

        let fee = builder.calculate_fee();
        assert!(fee > 0);

        let estimated_size = builder.estimate_size();
        let expected_fee = (estimated_size as f64 * 2.0).ceil() as u64;
        assert_eq!(fee, expected_fee);
    }

    #[test]
    fn test_change_calculation() {
        let utxo = create_test_utxo([1; 32], 0, 100000);

        let builder = TransactionBuilder::<TestSignature>::new()
            .add_input(utxo)
            .add_output(test_address(1), 50000);

        let change = builder.calculate_change();
        let expected_change = 100000 - 50000 - builder.calculate_fee();
        assert_eq!(change, expected_change);
    }

    #[test]
    fn test_insufficient_funds() {
        let utxo = create_test_utxo([1; 32], 0, 1000);

        let builder = TransactionBuilder::<TestSignature>::new()
            .add_input(utxo)
            .add_output(test_address(1), 50000);

        assert!(!builder.is_sufficient());

        let result = builder.build();
        assert!(matches!(result, Err(WalletError::InsufficientFunds { .. })));
    }

    #[test]
    fn test_build_transaction() {
        let utxo = create_test_utxo([1; 32], 0, 100000);

        let test_pubkey = vec![1u8; 65];
        let test_address = Address::from_pubkey(&test_pubkey).unwrap();

        let builder = TransactionBuilder::<TestSignature>::new()
            .add_input(utxo)
            .add_output(test_address, 50000);

        let result = builder.build().unwrap();

        assert_eq!(result.transaction.inputs.len(), 1);
        assert_eq!(result.transaction.outputs.len(), 1);
        assert_eq!(result.total_input, 100000);
        assert_eq!(result.total_output, 50000);
        assert!(result.fee > 0);
    }

    #[test]
    fn test_add_change_if_needed() {
        let utxo = create_test_utxo([1; 32], 0, 100000);

        let builder = TransactionBuilder::<TestSignature>::new()
            .add_input(utxo)
            .add_output(test_address(1), 50000)
            .add_change_if_needed(test_address(2), 1000);

        assert_eq!(builder.outputs.len(), 2);

        let change_output = &builder.outputs[1];
        assert_eq!(change_output.label, Some("change".to_string()));
        assert!(change_output.amount > 1000);
    }

    #[test]
    fn test_size_estimation() {
        let utxo1 = create_test_utxo([1; 32], 0, 50000);
        let utxo2 = create_test_utxo([2; 32], 1, 75000);

        let builder = TransactionBuilder::<TestSignature>::new()
            .add_input(utxo1)
            .add_input(utxo2)
            .add_output(test_address(3), 60000)
            .add_output(test_address(4), 40000);

        let size = builder.estimate_size();

        let per_input =
            32 + 4 + 1 + TestSignature::SIGNATURE_SIZE + TestSignature::PUBLIC_KEY_SIZE + 4;
        let expected_min_size = 10 + 2 * per_input + 2 * 30;
        assert!(size >= expected_min_size);
    }
}
