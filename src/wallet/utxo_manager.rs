//! UTXO management for wallet operations

use crate::wallet::address::Address;

use super::*;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;

/// UTXO manager for tracking wallet UTXOs
pub struct UtxoManager {
    utxos: HashMap<(Vec<u8>, u32), WalletUtxo>, // (txid, vout) -> UTXO
    spent_utxos: HashSet<(Vec<u8>, u32)>,       // Track spent UTXOs
    locked_utxos: HashSet<(Vec<u8>, u32)>,      // Track locked UTXOs (for pending transactions)
}

impl UtxoManager {
    /// Create a new UTXO manager
    pub fn new() -> Self {
        Self {
            utxos: HashMap::new(),
            spent_utxos: HashSet::new(),
            locked_utxos: HashSet::new(),
        }
    }

    /// Add a UTXO to the manager
    pub fn add_utxo(&mut self, utxo: WalletUtxo) {
        let key = (utxo.txid.to_vec(), utxo.vout);

        // Remove from spent set if it was there (in case of reorg)
        self.spent_utxos.remove(&key);

        self.utxos.insert(key, utxo);
    }

    /// Mark a UTXO as spent
    pub fn mark_spent(&mut self, txid: &[u8; 32], vout: u32) {
        let key = (txid.to_vec(), vout);
        self.spent_utxos.insert(key.clone());
        self.utxos.remove(&key);
    }

    /// Mark a UTXO as unspent (for reorg handling)
    pub fn mark_unspent(&mut self, txid: &[u8; 32], vout: u32) {
        let key = (txid.to_vec(), vout);
        self.spent_utxos.remove(&key);
    }

    /// Lock a UTXO (prevent spending in other transactions)
    pub fn lock_utxo(&mut self, txid: &[u8; 32], vout: u32) {
        let key = (txid.to_vec(), vout);
        self.locked_utxos.insert(key);
    }

    /// Unlock a UTXO
    pub fn unlock_utxo(&mut self, txid: &[u8; 32], vout: u32) {
        let key = (txid.to_vec(), vout);
        self.locked_utxos.remove(&key);
    }

    /// Check if a UTXO is locked
    pub fn is_locked(&self, txid: &[u8; 32], vout: u32) -> bool {
        let key = (txid.to_vec(), vout);
        self.locked_utxos.contains(&key)
    }

    /// Get a specific UTXO
    pub fn get_utxo(&self, txid: &[u8; 32], vout: u32) -> Option<&WalletUtxo> {
        let key = (txid.to_vec(), vout);
        self.utxos.get(&key)
    }

    /// Get all UTXOs
    pub fn get_all_utxos(&self) -> Vec<WalletUtxo> {
        self.utxos.values().cloned().collect()
    }

    /// Get spendable UTXOs (confirmed, not spent, not locked)
    pub fn get_spendable_utxos(
        &self,
        min_confirmations: u64,
        coinbase_maturity: u64,
    ) -> Vec<WalletUtxo> {
        self.utxos
            .iter()
            .filter(|(key, utxo)| {
                let required_confirmations = if utxo.is_coinbase {
                    coinbase_maturity.max(min_confirmations)
                } else {
                    min_confirmations
                };
                utxo.confirmations >= required_confirmations
                    && !self.spent_utxos.contains(key)
                    && !self.locked_utxos.contains(key)
                    && utxo.spendable
            })
            .map(|(_, utxo)| utxo.clone())
            .collect()
    }

    /// Get UTXOs for a specific address
    pub fn get_utxos_for_address(&self, address: &Address) -> Vec<WalletUtxo> {
        self.utxos
            .values()
            .filter(|utxo| &utxo.address == address)
            .cloned()
            .collect()
    }

    /// Get total balance
    pub fn get_total_balance(&self) -> u64 {
        self.utxos
            .iter()
            .filter(|(key, _)| !self.spent_utxos.contains(key))
            .map(|(_, utxo)| utxo.amount)
            .sum()
    }

    /// Get locked balance (UTXOs that are temporarily unavailable)
    pub fn get_locked_balance(&self) -> u64 {
        self.utxos
            .iter()
            .filter(|(key, _utxo)| {
                self.locked_utxos.contains(key) && !self.spent_utxos.contains(key)
            })
            .map(|(_, utxo)| utxo.amount)
            .sum()
    }

    /// Get all locked UTXOs
    pub fn get_locked_utxos(&self) -> Vec<WalletUtxo> {
        self.utxos
            .iter()
            .filter(|(key, _utxo)| {
                self.locked_utxos.contains(key) && !self.spent_utxos.contains(key)
            })
            .map(|(_, utxo)| utxo.clone())
            .collect()
    }

    /// Unlock all UTXOs (useful after transaction broadcast or cancellation)
    pub fn unlock_all(&mut self) {
        self.locked_utxos.clear();
    }

    /// Lock multiple UTXOs at once (e.g., when building a transaction)
    pub fn lock_utxos(&mut self, utxos: &[(Vec<u8>, u32)]) {
        for (txid, vout) in utxos {
            self.locked_utxos.insert((txid.clone(), *vout));
        }
    }

    /// Get confirmed balance
    pub fn get_confirmed_balance(&self, min_confirmations: u64, coinbase_maturity: u64) -> u64 {
        self.utxos
            .iter()
            .filter(|(key, utxo)| {
                !self.spent_utxos.contains(key)
                    && utxo.confirmations >= min_confirmations
                    && !(utxo.is_coinbase && utxo.confirmations < coinbase_maturity)
            })
            .map(|(_, utxo)| utxo.amount)
            .sum()
    }

    /// Get unconfirmed balance
    pub fn get_unconfirmed_balance(&self, min_confirmations: u64) -> u64 {
        self.utxos
            .iter()
            .filter(|(key, utxo)| {
                !self.spent_utxos.contains(key)
                    && utxo.confirmations < min_confirmations
                    && !utxo.is_coinbase // Don't count immature coinbase
            })
            .map(|(_, utxo)| utxo.amount)
            .sum()
    }

    /// Get immature balance (coinbase with insufficient confirmations)
    pub fn get_immature_balance(&self, coinbase_maturity: u64) -> u64 {
        self.utxos
            .iter()
            .filter(|(key, utxo)| {
                !self.spent_utxos.contains(key)
                    && utxo.is_coinbase
                    && utxo.confirmations < coinbase_maturity
            })
            .map(|(_, utxo)| utxo.amount)
            .sum()
    }

    /// Select UTXOs for spending (simple greedy selection)
    pub fn select_utxos(
        &self,
        target_amount: u64,
        min_confirmations: u64,
        coinbase_maturity: u64,
    ) -> Result<Vec<WalletUtxo>, WalletError> {
        let mut available_utxos = self.get_spendable_utxos(min_confirmations, coinbase_maturity);

        // Sort by amount (largest first for efficiency)
        available_utxos.sort_by(|a, b| b.amount.cmp(&a.amount));

        let mut selected = Vec::new();
        let mut total_selected = 0u64;

        for utxo in available_utxos {
            selected.push(utxo.clone());
            total_selected += utxo.amount;

            if total_selected >= target_amount {
                return Ok(selected);
            }
        }

        Err(WalletError::InsufficientFunds {
            needed: target_amount,
            available: total_selected,
        })
    }

    /// Select UTXOs with fee consideration
    pub fn select_utxos_with_fee(
        &self,
        target_amount: u64,
        fee_rate: f64,
        min_confirmations: u64,
        coinbase_maturity: u64,
    ) -> Result<UtxoSelection, WalletError> {
        let available_utxos = self.get_spendable_utxos(min_confirmations, coinbase_maturity);

        if available_utxos.is_empty() {
            return Err(WalletError::InsufficientFunds {
                needed: target_amount,
                available: 0,
            });
        }

        // Try different combinations to minimize fees
        let mut best_selection = None;
        let mut best_waste = u64::MAX;

        // Simple greedy approach: sort by effective value (amount - input_fee)
        let input_fee = (148.0 * fee_rate) as u64; // Approximate input size
        let mut effective_utxos: Vec<(WalletUtxo, i64)> = available_utxos
            .into_iter()
            .map(|utxo| {
                let effective_value = utxo.amount as i64 - input_fee as i64;
                (utxo, effective_value)
            })
            .filter(|(_, effective_value)| *effective_value > 0) // Only positive effective value
            .collect();

        // Sort by effective value (highest first)
        effective_utxos.sort_by(|a, b| b.1.cmp(&a.1));

        let mut selected = Vec::new();
        let mut total_amount = 0u64;
        let mut total_fee = (34.0 * 2.0 * fee_rate) as u64; // Base transaction size

        for (utxo, _) in effective_utxos {
            selected.push(utxo.clone());
            total_amount += utxo.amount;
            total_fee += input_fee;

            if total_amount >= target_amount + total_fee {
                let change = total_amount - target_amount - total_fee;
                let waste = if change > 0 {
                    // Add output fee for change
                    let change_fee = (34.0 * fee_rate) as u64;
                    if change > change_fee {
                        0 // Change is worth creating
                    } else {
                        change // Change becomes additional fee (waste)
                    }
                } else {
                    0
                };

                if waste < best_waste {
                    best_waste = waste;
                    best_selection = Some(UtxoSelection {
                        utxos: selected.clone(),
                        total_amount,
                        target_amount,
                        fee: total_fee + waste,
                        change: if change > (34.0 * fee_rate) as u64 {
                            change
                        } else {
                            0
                        },
                        waste,
                    });
                }

                if waste == 0 {
                    break; // Perfect selection found
                }
            }
        }

        best_selection.ok_or(WalletError::InsufficientFunds {
            needed: target_amount,
            available: total_amount,
        })
    }

    /// Update UTXO confirmations
    pub fn update_confirmations(&mut self, current_height: u64) {
        for utxo in self.utxos.values_mut() {
            if let Some(block_height) = utxo.block_height {
                utxo.confirmations = current_height.saturating_sub(block_height) + 1;
            }
        }
    }

    /// Remove UTXOs older than a certain height (for pruning)
    pub fn prune_old_utxos(&mut self, max_age_blocks: u64, current_height: u64) {
        let cutoff_height = current_height.saturating_sub(max_age_blocks);

        self.utxos.retain(|_, utxo| {
            if let Some(block_height) = utxo.block_height {
                block_height >= cutoff_height
            } else {
                true // Keep unconfirmed UTXOs
            }
        });
    }

    /// Clear all UTXOs (for rescan)
    pub fn clear(&mut self) {
        self.utxos.clear();
        self.spent_utxos.clear();
        self.locked_utxos.clear();
    }

    /// Save UTXO state to file
    pub fn save(&self, path: &Path) -> Result<(), WalletError> {
        let temp_path = path.with_extension("tmp");
        let mut file = fs::File::create(&temp_path)?;

        // Serialize UTXOs as JSON
        let utxos_vec: Vec<_> = self.utxos.values().collect();
        let json = serde_json::to_string_pretty(&utxos_vec)?;
        file.write_all(json.as_bytes())?;
        file.flush()?;
        drop(file);

        // Atomic rename
        fs::rename(&temp_path, path)?;
        Ok(())
    }

    /// Load UTXO state from file
    pub fn load(&mut self, path: &Path) -> Result<(), WalletError> {
        if !path.exists() {
            return Ok(()); // No file to load, start empty
        }

        let contents = fs::read_to_string(path)?;
        let utxos: Vec<WalletUtxo> = serde_json::from_str(&contents)?;

        self.clear();
        for utxo in utxos {
            self.add_utxo(utxo);
        }

        Ok(())
    }

    /// Get UTXO statistics
    pub fn get_stats(&self, coinbase_maturity: u64) -> UtxoStats {
        let total_utxos = self.utxos.len();
        let spent_utxos = self.spent_utxos.len();
        let locked_utxos = self.locked_utxos.len();
        let spendable_utxos = self.get_spendable_utxos(1, coinbase_maturity).len();

        let total_value = self.get_total_balance();
        let confirmed_value = self.get_confirmed_balance(1, coinbase_maturity);
        let unconfirmed_value = self.get_unconfirmed_balance(1);
        let immature_value = self.get_immature_balance(coinbase_maturity);
        let locked_value = self.get_locked_balance();

        UtxoStats {
            total_utxos,
            spent_utxos,
            locked_utxos,
            spendable_utxos,
            total_value,
            confirmed_value,
            unconfirmed_value,
            immature_value,
            locked_value,
        }
    }
}

/// UTXO selection result
#[derive(Debug, Clone)]
pub struct UtxoSelection {
    pub utxos: Vec<WalletUtxo>,
    pub total_amount: u64,
    pub target_amount: u64,
    pub fee: u64,
    pub change: u64,
    pub waste: u64,
}

/// UTXO statistics
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UtxoStats {
    pub total_utxos: usize,
    pub spent_utxos: usize,
    pub locked_utxos: usize,
    pub spendable_utxos: usize,
    pub total_value: u64,
    pub confirmed_value: u64,
    pub unconfirmed_value: u64,
    pub immature_value: u64,
    pub locked_value: u64,
}

impl Default for UtxoManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::transactions::transaction::QDWScript;

    const TEST_COINBASE_MATURITY: u64 = 100;

    fn create_test_utxo(txid: [u8; 32], vout: u32, amount: u64, confirmations: u64) -> WalletUtxo {
        WalletUtxo {
            txid,
            vout,
            amount,
            script: QDWScript::new([0; 20]),
            address: {
                let test_pubkey = vec![1u8; 65];
                Address::from_pubkey(&test_pubkey).unwrap()
            },
            confirmations,
            is_coinbase: false,
            block_height: Some(100),
            block_hash: None,
            spendable: true,
        }
    }

    #[test]
    fn test_utxo_manager_creation() {
        let manager = UtxoManager::new();
        assert_eq!(manager.utxos.len(), 0);
        assert_eq!(manager.spent_utxos.len(), 0);
        assert_eq!(manager.locked_utxos.len(), 0);
    }

    #[test]
    fn test_add_utxo() {
        let mut manager = UtxoManager::new();
        let utxo = create_test_utxo([1; 32], 0, 100000, 6);

        manager.add_utxo(utxo.clone());
        assert_eq!(manager.utxos.len(), 1);

        let retrieved = manager.get_utxo(&[1; 32], 0).unwrap();
        assert_eq!(retrieved.amount, 100000);
    }

    #[test]
    fn test_mark_spent() {
        let mut manager = UtxoManager::new();
        let utxo = create_test_utxo([1; 32], 0, 100000, 6);

        manager.add_utxo(utxo);
        assert_eq!(manager.utxos.len(), 1);

        manager.mark_spent(&[1; 32], 0);
        assert_eq!(manager.utxos.len(), 0);
        assert_eq!(manager.spent_utxos.len(), 1);
    }

    #[test]
    fn test_lock_unlock_utxo() {
        let mut manager = UtxoManager::new();
        let utxo = create_test_utxo([1; 32], 0, 100000, 6);

        manager.add_utxo(utxo);
        assert!(!manager.is_locked(&[1; 32], 0));

        manager.lock_utxo(&[1; 32], 0);
        assert!(manager.is_locked(&[1; 32], 0));

        manager.unlock_utxo(&[1; 32], 0);
        assert!(!manager.is_locked(&[1; 32], 0));
    }

    #[test]
    fn test_get_spendable_utxos() {
        let mut manager = UtxoManager::new();

        let utxo1 = create_test_utxo([1; 32], 0, 100000, 6);
        manager.add_utxo(utxo1);

        let utxo2 = create_test_utxo([2; 32], 0, 50000, 0);
        manager.add_utxo(utxo2);

        let utxo3 = create_test_utxo([3; 32], 0, 75000, 10);
        manager.add_utxo(utxo3);
        manager.lock_utxo(&[3; 32], 0);

        let spendable = manager.get_spendable_utxos(1, TEST_COINBASE_MATURITY);
        assert_eq!(spendable.len(), 1);
        assert_eq!(spendable[0].amount, 100000);

        let spendable = manager.get_spendable_utxos(0, TEST_COINBASE_MATURITY);
        assert_eq!(spendable.len(), 2);
    }

    #[test]
    fn test_balance_calculations() {
        let mut manager = UtxoManager::new();

        let utxo1 = create_test_utxo([1; 32], 0, 100000, 6);
        manager.add_utxo(utxo1);

        let utxo2 = create_test_utxo([2; 32], 0, 50000, 0);
        manager.add_utxo(utxo2);

        let mut utxo3 = create_test_utxo([3; 32], 0, 25000, TEST_COINBASE_MATURITY - 1);
        utxo3.is_coinbase = true;
        manager.add_utxo(utxo3);

        assert_eq!(manager.get_total_balance(), 175000);
        assert_eq!(
            manager.get_confirmed_balance(1, TEST_COINBASE_MATURITY),
            100000
        );
        assert_eq!(manager.get_unconfirmed_balance(1), 50000);
        assert_eq!(manager.get_immature_balance(TEST_COINBASE_MATURITY), 25000);
    }

    #[test]
    fn test_utxo_selection() {
        let mut manager = UtxoManager::new();

        manager.add_utxo(create_test_utxo([1; 32], 0, 100000, 6));
        manager.add_utxo(create_test_utxo([2; 32], 0, 50000, 6));
        manager.add_utxo(create_test_utxo([3; 32], 0, 25000, 6));

        let selected = manager
            .select_utxos(120000, 1, TEST_COINBASE_MATURITY)
            .unwrap();
        assert_eq!(selected.len(), 2);

        let total: u64 = selected.iter().map(|u| u.amount).sum();
        assert!(total >= 120000);
    }

    #[test]
    fn test_insufficient_funds() {
        let mut manager = UtxoManager::new();
        manager.add_utxo(create_test_utxo([1; 32], 0, 50000, 6));

        let result = manager.select_utxos(100000, 1, TEST_COINBASE_MATURITY);
        assert!(matches!(result, Err(WalletError::InsufficientFunds { .. })));
    }

    #[test]
    fn test_utxo_stats() {
        let mut manager = UtxoManager::new();

        manager.add_utxo(create_test_utxo([1; 32], 0, 100000, 6));
        manager.add_utxo(create_test_utxo([2; 32], 0, 50000, 0));
        manager.lock_utxo(&[1; 32], 0);

        let stats = manager.get_stats(TEST_COINBASE_MATURITY);
        assert_eq!(stats.total_utxos, 2);
        assert_eq!(stats.locked_utxos, 1);
        assert_eq!(stats.spendable_utxos, 0);
        assert_eq!(stats.total_value, 150000);
        assert_eq!(stats.locked_value, 100000);
    }
}
