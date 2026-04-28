//! Tests for wallet locked balance tracking
//!
//! These tests verify:
//! - Locked UTXO tracking
//! - Locked balance calculation
//! - UTXO locking/unlocking during transaction creation
//! - UTXO unlocking on transaction failure

use blockchain_rs::core::transactions::transaction::QDWScript;
use blockchain_rs::signatures::{Signature, TestSignature};
use blockchain_rs::wallet::address::Address;
use blockchain_rs::wallet::utxo_manager::UtxoManager;
use blockchain_rs::wallet::WalletUtxo;
use tempfile::TempDir;

/// Helper to create a test UTXO
fn create_test_utxo(txid: [u8; 32], vout: u32, amount: u64, confirmations: u64) -> WalletUtxo {
    // Generate a dummy keypair for the address
    let (public_key, _private_key) = TestSignature::keygen();
    let pubkey_bytes = TestSignature::public_key_to_bytes(&public_key);
    let address = Address::from_pubkey(&pubkey_bytes).expect("Failed to create address");

    WalletUtxo {
        txid,
        vout,
        amount,
        script: QDWScript::new([1; 20]),
        address,
        confirmations,
        is_coinbase: false,
        block_height: Some(100),
        block_hash: Some("test_block_hash".to_string()),
        spendable: true,
    }
}

#[test]
fn test_lock_and_unlock_utxo() {
    let mut utxo_manager = UtxoManager::new();

    // Add a UTXO
    let txid = [1u8; 32];
    let utxo = create_test_utxo(txid, 0, 100000, 6);
    utxo_manager.add_utxo(utxo);

    // Initially unlocked
    assert!(!utxo_manager.is_locked(&txid, 0));
    assert_eq!(utxo_manager.get_locked_balance(), 0);

    // Lock the UTXO
    utxo_manager.lock_utxo(&txid, 0);
    assert!(utxo_manager.is_locked(&txid, 0));
    assert_eq!(utxo_manager.get_locked_balance(), 100000);

    // Unlock the UTXO
    utxo_manager.unlock_utxo(&txid, 0);
    assert!(!utxo_manager.is_locked(&txid, 0));
    assert_eq!(utxo_manager.get_locked_balance(), 0);
}

#[test]
fn test_locked_balance_calculation() {
    let mut utxo_manager = UtxoManager::new();

    // Add multiple UTXOs
    let utxo1 = create_test_utxo([1u8; 32], 0, 100000, 6);
    let utxo2 = create_test_utxo([2u8; 32], 0, 200000, 6);
    let utxo3 = create_test_utxo([3u8; 32], 0, 300000, 6);

    utxo_manager.add_utxo(utxo1);
    utxo_manager.add_utxo(utxo2);
    utxo_manager.add_utxo(utxo3);

    // Lock two UTXOs
    utxo_manager.lock_utxo(&[1u8; 32], 0);
    utxo_manager.lock_utxo(&[2u8; 32], 0);

    // Locked balance should be sum of locked UTXOs
    assert_eq!(utxo_manager.get_locked_balance(), 300000);

    // Get locked UTXOs
    let locked_utxos = utxo_manager.get_locked_utxos();
    assert_eq!(locked_utxos.len(), 2);
}

#[test]
fn test_lock_multiple_utxos() {
    let mut utxo_manager = UtxoManager::new();

    // Add UTXOs
    let utxo1 = create_test_utxo([1u8; 32], 0, 100000, 6);
    let utxo2 = create_test_utxo([2u8; 32], 0, 200000, 6);
    let utxo3 = create_test_utxo([3u8; 32], 0, 300000, 6);

    utxo_manager.add_utxo(utxo1);
    utxo_manager.add_utxo(utxo2);
    utxo_manager.add_utxo(utxo3);

    // Lock multiple UTXOs at once
    let utxos_to_lock = vec![([1u8; 32].to_vec(), 0), ([2u8; 32].to_vec(), 0)];
    utxo_manager.lock_utxos(&utxos_to_lock);

    assert_eq!(utxo_manager.get_locked_balance(), 300000);
    assert!(utxo_manager.is_locked(&[1u8; 32], 0));
    assert!(utxo_manager.is_locked(&[2u8; 32], 0));
    assert!(!utxo_manager.is_locked(&[3u8; 32], 0));
}

#[test]
fn test_unlock_all() {
    let mut utxo_manager = UtxoManager::new();

    // Add and lock multiple UTXOs
    let utxo1 = create_test_utxo([1u8; 32], 0, 100000, 6);
    let utxo2 = create_test_utxo([2u8; 32], 0, 200000, 6);

    utxo_manager.add_utxo(utxo1);
    utxo_manager.add_utxo(utxo2);

    utxo_manager.lock_utxo(&[1u8; 32], 0);
    utxo_manager.lock_utxo(&[2u8; 32], 0);

    assert_eq!(utxo_manager.get_locked_balance(), 300000);

    // Unlock all
    utxo_manager.unlock_all();

    assert_eq!(utxo_manager.get_locked_balance(), 0);
    assert!(!utxo_manager.is_locked(&[1u8; 32], 0));
    assert!(!utxo_manager.is_locked(&[2u8; 32], 0));
}

#[test]
fn test_locked_utxos_not_spendable() {
    let mut utxo_manager = UtxoManager::new();

    // Add UTXOs
    let utxo1 = create_test_utxo([1u8; 32], 0, 100000, 6);
    let utxo2 = create_test_utxo([2u8; 32], 0, 200000, 6);

    utxo_manager.add_utxo(utxo1);
    utxo_manager.add_utxo(utxo2);

    // Lock one UTXO
    utxo_manager.lock_utxo(&[1u8; 32], 0);

    // Get spendable UTXOs should exclude locked ones
    let spendable = utxo_manager.get_spendable_utxos(1, 100);
    assert_eq!(spendable.len(), 1);
    assert_eq!(spendable[0].txid, [2u8; 32]);
}

#[test]
fn test_locked_balance_excludes_spent() {
    let mut utxo_manager = UtxoManager::new();

    // Add and lock a UTXO
    let txid = [1u8; 32];
    let utxo = create_test_utxo(txid, 0, 100000, 6);
    utxo_manager.add_utxo(utxo);
    utxo_manager.lock_utxo(&txid, 0);

    assert_eq!(utxo_manager.get_locked_balance(), 100000);

    // Mark as spent
    utxo_manager.mark_spent(&txid, 0);

    // Locked balance should be 0 because the UTXO is spent
    assert_eq!(utxo_manager.get_locked_balance(), 0);
}

#[test]
fn test_persistence_of_locked_state() {
    let temp_dir = TempDir::new().unwrap();
    let path = temp_dir.path().join("utxos.json");

    // Create and save with locked UTXOs
    {
        let mut utxo_manager = UtxoManager::new();
        let utxo = create_test_utxo([1u8; 32], 0, 100000, 6);
        utxo_manager.add_utxo(utxo);
        utxo_manager.lock_utxo(&[1u8; 32], 0);

        // Save to file
        utxo_manager.save(&path).unwrap();
    }

    // Load and verify
    {
        let mut utxo_manager = UtxoManager::new();
        utxo_manager.load(&path).unwrap();

        // Note: Currently locked state is NOT persisted (UTXOs are persisted but lock state is in-memory)
        // This is by design as locked state is transient
        // After reload, all UTXOs should be unlocked
        assert_eq!(utxo_manager.get_locked_balance(), 0);
    }
}

#[test]
fn test_select_utxos_excludes_locked() {
    let mut utxo_manager = UtxoManager::new();

    // Add three UTXOs
    let utxo1 = create_test_utxo([1u8; 32], 0, 100000, 6);
    let utxo2 = create_test_utxo([2u8; 32], 0, 200000, 6);
    let utxo3 = create_test_utxo([3u8; 32], 0, 300000, 6);

    utxo_manager.add_utxo(utxo1);
    utxo_manager.add_utxo(utxo2);
    utxo_manager.add_utxo(utxo3);

    // Lock the largest UTXO
    utxo_manager.lock_utxo(&[3u8; 32], 0);

    // Select UTXOs for 250000
    let selected = utxo_manager.select_utxos(250000, 1, 100).unwrap();

    // Should select both unlocked UTXOs (100k + 200k = 300k)
    // Should NOT include the locked 300k UTXO
    assert_eq!(selected.len(), 2);
    assert!(!selected.iter().any(|u| u.txid == [3u8; 32]));
}

#[test]
fn test_concurrent_transaction_prevention() {
    let mut utxo_manager = UtxoManager::new();

    // Add a UTXO
    let utxo = create_test_utxo([1u8; 32], 0, 100000, 6);
    utxo_manager.add_utxo(utxo);

    // Simulate first transaction locking the UTXO
    utxo_manager.lock_utxo(&[1u8; 32], 0);

    // Second transaction tries to use the same UTXO
    let spendable = utxo_manager.get_spendable_utxos(1, 100);

    // Should not be available
    assert_eq!(spendable.len(), 0);

    // First transaction completes and marks as spent
    utxo_manager.mark_spent(&[1u8; 32], 0);
    utxo_manager.unlock_utxo(&[1u8; 32], 0);

    // Still not available (spent)
    let spendable = utxo_manager.get_spendable_utxos(1, 100);
    assert_eq!(spendable.len(), 0);
}
