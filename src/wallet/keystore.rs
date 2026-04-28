//! Keystore for managing wallet private keys and addresses

use super::*;
use crate::signatures::Signature;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Key information stored in keystore
#[derive(Debug)]
pub struct KeyInfo<S: Signature> {
    pub index: u32,
    pub public_key: S::PublicKey,
    pub private_key: S::PrivateKey,
    pub pubkey_hash: [u8; 20],
    pub address: crate::wallet::address::Address,
}

impl<S: Signature> Clone for KeyInfo<S> {
    fn clone(&self) -> Self {
        Self {
            index: self.index,
            public_key: self.public_key.clone(),
            private_key: self.private_key.clone(),
            pubkey_hash: self.pubkey_hash,
            address: self.address.clone(),
        }
    }
}

/// Keystore for managing wallet keys using .dat file format
/// Each line in the .dat file contains the hex-encoded bytes of a private key
///
/// Address Pool System:
/// - Pre-generates a pool of addresses to prevent key loss
/// - Tracks which addresses have been "given out" vs "in reserve"
/// - Requires backup when pool is exhausted
pub struct Keystore<S: Signature> {
    pub keys: HashMap<u32, KeyInfo<S>>,
    pub next_index: u32,               // Total keys generated (size of pool)
    pub next_unused_index: u32,        // Next key to give out to user
    pub last_backup_time: Option<u64>, // Unix timestamp of last backup
    pub pool_size: u32,                // Target pool size (default: 10000)
    pub backup_required: bool,         // True when pool exhausted, blocks new address generation
}

// Address pool configuration
const DEFAULT_POOL_SIZE: u32 = 10_000; // Pre-generate 10,000 addresses
const POOL_WARNING_THRESHOLD: u32 = 100; // Warn when < 100 unused addresses

impl<S: Signature> Keystore<S> {
    /// Create a new empty keystore
    pub fn new() -> Self {
        Self {
            keys: HashMap::new(),
            next_index: 0,
            next_unused_index: 0,
            last_backup_time: None,
            pool_size: DEFAULT_POOL_SIZE,
            backup_required: false,
        }
    }

    /// Generate a new key pair
    pub fn generate_key(&mut self) -> Result<KeyInfo<S>, WalletError> {
        let (public_key, private_key) = S::keygen();
        let pubkey_bytes = S::public_key_to_bytes(&public_key);
        let address = address::Address::from_pubkey(&pubkey_bytes)?;
        let pubkey_hash = address.pubkey_hash();

        let key_info = KeyInfo {
            index: self.next_index,
            public_key,
            private_key,
            pubkey_hash,
            address,
        };

        self.keys.insert(self.next_index, key_info.clone());
        self.next_index += 1;

        Ok(key_info)
    }

    /// Generate a change address key (same as regular key for now)
    pub fn generate_change_key(&mut self) -> Result<KeyInfo<S>, WalletError> {
        self.generate_key()
    }

    /// Get key by index
    pub fn get_key(&self, index: u32) -> Option<&KeyInfo<S>> {
        self.keys.get(&index)
    }

    /// Get key by address
    pub fn get_key_by_address(
        &self,
        address: &crate::wallet::address::Address,
    ) -> Option<&KeyInfo<S>> {
        self.keys.values().find(|key| &key.address == address)
    }

    /// Get key by pubkey hash
    pub fn get_key_for_pubkey_hash(&self, pubkey_hash: &[u8; 20]) -> Option<&KeyInfo<S>> {
        self.keys
            .values()
            .find(|key| &key.pubkey_hash == pubkey_hash)
    }

    /// Get all addresses
    pub fn get_all_addresses(&self) -> Vec<WalletAddress> {
        self.keys
            .values()
            .map(|key| WalletAddress {
                address: key.address.clone(),
                pubkey_hash: key.pubkey_hash,
                public_key: S::public_key_to_bytes(&key.public_key),
                label: None,
                is_change: false,
            })
            .collect()
    }

    /// Initialize address pool by pre-generating addresses
    /// This should be called on wallet creation
    /// Optionally provide a callback for progress updates (current, total)
    pub fn initialize_pool(&mut self, pool_size: u32) -> Result<(), WalletError> {
        self.initialize_pool_with_progress(pool_size, |_current, _total| {})
    }

    /// Initialize address pool with progress callback
    pub fn initialize_pool_with_progress<F>(
        &mut self,
        pool_size: u32,
        mut progress_fn: F,
    ) -> Result<(), WalletError>
    where
        F: FnMut(u32, u32),
    {
        tracing::info!("Initializing address pool with {} addresses...", pool_size);
        let start = std::time::Instant::now();

        for i in 0..pool_size {
            self.generate_key()?;

            // Report progress every 10 addresses for smooth updates
            if (i + 1) % 10 == 0 || (i + 1) == pool_size {
                progress_fn(i + 1, pool_size);
            }

            if (i + 1) % 1000 == 0 {
                tracing::info!("Generated {}/{} addresses...", i + 1, pool_size);
            }
        }

        let elapsed = start.elapsed();
        tracing::info!(
            "Address pool initialized: {} addresses in {:.2}s ({:.0} addr/sec)",
            pool_size,
            elapsed.as_secs_f64(),
            pool_size as f64 / elapsed.as_secs_f64()
        );

        self.pool_size = pool_size;
        self.next_unused_index = 0;
        self.backup_required = false;

        Ok(())
    }

    /// Get next unused address from pool (doesn't generate new keys)
    pub fn get_next_unused_address(&mut self) -> Result<&KeyInfo<S>, WalletError> {
        // Check if pool is exhausted
        if self.next_unused_index >= self.next_index {
            if self.backup_required {
                return Err(WalletError::KeyManagement(
                    "Address pool exhausted. Please backup your wallet before generating more addresses.".to_string()
                ));
            }

            // Pool exhausted, require backup before continuing
            self.backup_required = true;
            return Err(WalletError::KeyManagement(
                "Address pool exhausted. Please backup your wallet before generating more addresses.".to_string()
            ));
        }

        let key_info = self
            .keys
            .get(&self.next_unused_index)
            .ok_or_else(|| WalletError::KeyManagement("Address pool corrupted".to_string()))?;

        self.next_unused_index += 1;

        // Warn if running low
        let remaining = self.remaining_addresses();
        if remaining == POOL_WARNING_THRESHOLD {
            tracing::warn!(
                "Address pool running low: {} addresses remaining. Backup recommended.",
                remaining
            );
        }

        Ok(key_info)
    }

    /// Get number of unused addresses remaining in pool
    pub fn remaining_addresses(&self) -> u32 {
        self.next_index.saturating_sub(self.next_unused_index)
    }

    /// Check if backup is required before generating more addresses
    pub fn needs_backup(&self) -> bool {
        self.backup_required
    }

    /// Check if pool is running low (should warn user)
    pub fn pool_is_low(&self) -> bool {
        self.remaining_addresses() < POOL_WARNING_THRESHOLD
    }

    /// Mark wallet as backed up, allowing more address generation
    pub fn mark_backed_up(&mut self) -> Result<(), WalletError> {
        self.last_backup_time = Some(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| WalletError::KeyManagement("System time error".to_string()))?
                .as_secs(),
        );
        self.backup_required = false;
        tracing::info!("Wallet marked as backed up. Backup requirement cleared.");
        Ok(())
    }

    /// Refill address pool after backup (generate more addresses)
    pub fn refill_pool(&mut self, batch_size: u32) -> Result<(), WalletError> {
        tracing::info!("Refilling address pool with {} addresses...", batch_size);
        let start = std::time::Instant::now();

        for _ in 0..batch_size {
            self.generate_key()?;
        }

        let elapsed = start.elapsed();
        tracing::info!(
            "Address pool refilled: {} addresses in {:.2}s",
            batch_size,
            elapsed.as_secs_f64()
        );

        Ok(())
    }

    /// Get keystore statistics
    pub fn get_stats(&self) -> KeystoreStats {
        KeystoreStats {
            total_keys: self.keys.len(),
            next_index: self.next_index,
        }
    }

    /// Save keystore to .dat file
    /// Format: metadata header line + one key per line
    /// Header: #v2:next_index:next_unused:last_backup:pool_size:backup_required
    pub fn save(&self, path: &Path) -> Result<(), WalletError> {
        // Write to temporary file first, then rename for atomic operation
        let temp_path = path.with_extension("tmp");
        let mut file = fs::File::create(&temp_path)?;

        // Write metadata header (v2 format)
        writeln!(
            file,
            "#v2:{}:{}:{}:{}:{}",
            self.next_index,
            self.next_unused_index,
            self.last_backup_time.unwrap_or(0),
            self.pool_size,
            if self.backup_required { "1" } else { "0" }
        )?;

        // Write private keys in order, one per line
        let mut sorted_keys: Vec<_> = self.keys.iter().collect();
        sorted_keys.sort_by_key(|(index, _)| *index);

        for (_index, key_info) in sorted_keys {
            let private_key_bytes = S::private_key_to_bytes(&key_info.private_key);
            let public_key_bytes = S::public_key_to_bytes(&key_info.public_key);
            writeln!(
                file,
                "{}:{}",
                hex::encode(private_key_bytes),
                hex::encode(public_key_bytes)
            )?;
        }

        file.flush()?;
        drop(file);

        // Atomic rename
        fs::rename(&temp_path, path)?;

        Ok(())
    }

    /// Load keystore from .dat file
    /// Supports both v1 (no metadata) and v2 (with metadata header) formats
    pub fn load(&mut self, path: &Path) -> Result<(), WalletError> {
        let file = fs::File::open(path)?;
        let reader = BufReader::new(file);

        self.keys.clear();
        let mut index = 0u32;
        let mut is_v2_format = false;
        let mut lines_iter = reader.lines();

        // Check first line for v2 metadata header
        if let Some(first_line) = lines_iter.next() {
            let line = first_line?;
            let line = line.trim();

            if line.starts_with("#v2:") {
                // Parse v2 metadata header
                is_v2_format = true;
                let metadata = line.trim_start_matches("#v2:");
                let parts: Vec<&str> = metadata.split(':').collect();

                if parts.len() >= 5 {
                    self.next_index = parts[0].parse().unwrap_or(0);
                    self.next_unused_index = parts[1].parse().unwrap_or(0);
                    self.last_backup_time = parts[2].parse().ok().filter(|&t| t > 0);
                    self.pool_size = parts[3].parse().unwrap_or(DEFAULT_POOL_SIZE);
                    self.backup_required = parts[4] == "1";

                    tracing::info!(
                        "Loaded v2 keystore: {} keys, {} unused, backup_required={}",
                        self.next_index,
                        self.remaining_addresses(),
                        self.backup_required
                    );
                } else {
                    return Err(WalletError::KeyManagement(
                        "Invalid v2 keystore metadata format".to_string(),
                    ));
                }
            } else {
                // v1 format - first line is a key, need to process it
                // Parse the first key line
                if !line.is_empty() {
                    self.load_key_from_line(line, &mut index)?;
                }
            }
        }

        // Load remaining keys
        for line_result in lines_iter {
            let line = line_result?;
            let line = line.trim();

            // Skip empty lines
            if line.is_empty() {
                continue;
            }

            self.load_key_from_line(line, &mut index)?;
        }

        // For v1 format, set metadata to sensible defaults and auto-migrate
        if !is_v2_format {
            tracing::info!(
                "Detected v1 keystore with {} keys. Auto-migrating to v2 with address pool...",
                index
            );
            self.next_index = index;
            // IMPORTANT: Assume existing keys haven't been given out yet (or only first one used)
            // This allows user to access their existing keys
            self.next_unused_index = 0; // Start from beginning
            self.pool_size = DEFAULT_POOL_SIZE;
            self.backup_required = false;
            self.last_backup_time = None;

            // Auto-generate more keys to reach pool size
            if self.next_index < self.pool_size {
                let keys_to_generate = self.pool_size - self.next_index;
                tracing::info!(
                    "Generating {} additional addresses to reach pool size of {}...",
                    keys_to_generate,
                    self.pool_size
                );

                for i in 0..keys_to_generate {
                    let (public_key, private_key) = S::keygen();
                    let pubkey_bytes = S::public_key_to_bytes(&public_key);
                    let address = address::Address::from_pubkey(&pubkey_bytes).map_err(|e| {
                        WalletError::KeyManagement(format!("Failed to create address: {}", e))
                    })?;
                    let pubkey_hash = address.pubkey_hash();

                    let key_info = KeyInfo {
                        index: self.next_index,
                        public_key,
                        private_key,
                        pubkey_hash,
                        address,
                    };

                    self.keys.insert(self.next_index, key_info);
                    self.next_index += 1;

                    if (i + 1) % 1000 == 0 {
                        tracing::info!("Generated {}/{} addresses...", i + 1, keys_to_generate);
                    }
                }

                tracing::info!(
                    "V1 to V2 migration complete: {} total addresses in pool",
                    self.next_index
                );
            }
        }

        Ok(())
    }

    /// Helper to load a single key from a line
    fn load_key_from_line(&mut self, line: &str, index: &mut u32) -> Result<(), WalletError> {
        // Parse private:public key format
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() != 2 {
            return Err(WalletError::KeyManagement(
                "Invalid key format - expected private:public".to_string(),
            ));
        }

        let private_key_bytes = hex::decode(parts[0])
            .map_err(|_| WalletError::KeyManagement("Invalid private key hex".to_string()))?;
        let public_key_bytes = hex::decode(parts[1])
            .map_err(|_| WalletError::KeyManagement("Invalid public key hex".to_string()))?;

        let private_key = S::private_key_from_slice(&private_key_bytes).map_err(|e| {
            WalletError::KeyManagement(format!("Failed to reconstruct private key: {}", e))
        })?;
        let public_key = S::public_key_from_slice(&public_key_bytes).map_err(|e| {
            WalletError::KeyManagement(format!("Failed to reconstruct public key: {}", e))
        })?;

        let pubkey_bytes = S::public_key_to_bytes(&public_key);
        let address = address::Address::from_pubkey(&pubkey_bytes)?;
        let pubkey_hash = address.pubkey_hash();

        let key_info = KeyInfo {
            index: *index,
            public_key,
            private_key,
            pubkey_hash,
            address,
        };

        self.keys.insert(*index, key_info);
        *index += 1;

        Ok(())
    }

    /// Export keys to .dat format (same as save)
    pub fn export_keys(&self, export_path: &Path) -> Result<(), WalletError> {
        self.save(export_path)
    }

    /// Import keys from .dat format (same as load)
    pub fn import_keys(&mut self, import_path: &Path) -> Result<(), WalletError> {
        self.load(import_path)
    }
}

/// Keystore statistics
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeystoreStats {
    pub total_keys: usize,
    pub next_index: u32,
}

impl<S: Signature> Default for Keystore<S> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signatures::TestSignature;
    use tempfile::NamedTempFile;

    #[test]
    fn test_keystore_creation() {
        let keystore = Keystore::<TestSignature>::new();
        assert_eq!(keystore.keys.len(), 0);
        assert_eq!(keystore.next_index, 0);
    }

    #[test]
    fn test_key_generation() {
        let mut keystore = Keystore::<TestSignature>::new();
        let key1 = keystore.generate_key().unwrap();
        let key2 = keystore.generate_key().unwrap();

        assert_eq!(key1.index, 0);
        assert_eq!(key2.index, 1);
        assert_eq!(keystore.keys.len(), 2);
    }

    #[test]
    fn test_change_key_generation() {
        let mut keystore = Keystore::<TestSignature>::new();
        let change_key = keystore.generate_change_key().unwrap();

        assert_eq!(change_key.index, 0);
    }

    #[test]
    fn test_key_lookup() {
        let mut keystore = Keystore::<TestSignature>::new();
        let key = keystore.generate_key().unwrap();

        let found_key = keystore.get_key(0).unwrap();
        assert_eq!(found_key.address, key.address);

        let found_key = keystore.get_key_by_address(&key.address).unwrap();
        assert_eq!(found_key.index, 0);

        let found_key = keystore.get_key_for_pubkey_hash(&key.pubkey_hash).unwrap();
        assert_eq!(found_key.address, key.address);
    }

    #[test]
    fn test_keystore_save_load() {
        let mut keystore = Keystore::<TestSignature>::new();
        let original_key = keystore.generate_key().unwrap();

        let temp_file = NamedTempFile::new().unwrap();
        let path = temp_file.path();

        keystore.save(path).unwrap();

        let mut loaded_keystore = Keystore::<TestSignature>::new();
        loaded_keystore.load(path).unwrap();

        assert_eq!(loaded_keystore.keys.len(), 1);
        assert_eq!(loaded_keystore.next_index, 1);

        let loaded_key = loaded_keystore.get_key(0).unwrap();
        assert_eq!(loaded_key.address, original_key.address);
    }

    #[test]
    fn test_keystore_stats() {
        let mut keystore = Keystore::<TestSignature>::new();
        keystore.generate_key().unwrap();
        keystore.generate_key().unwrap();
        keystore.generate_change_key().unwrap();
        keystore.generate_change_key().unwrap();

        let stats = keystore.get_stats();
        assert_eq!(stats.total_keys, 4);
        assert_eq!(stats.next_index, 4);
    }
}
