//! Wallet - RPC-based wallet implementation
//!
//! This wallet connects to a running node via RPC to provide:
//! - Key management and address generation
//! - Balance tracking and UTXO management
//! - Transaction creation and signing
//! - Transaction history and monitoring

pub mod client;
pub mod keystore;
pub mod transaction_builder;
pub mod utxo_manager;

pub use client::*;
pub use keystore::*;
pub use transaction_builder::*;
pub use utxo_manager::*;

use crate::core::transactions::transaction::{QDWScript, Transaction};
use serde::{Deserialize, Serialize};

/// Wallet error type
#[derive(Debug, thiserror::Error)]
pub enum WalletError {
    #[error("RPC error: {0}")]
    Rpc(#[from] jsonrpsee::core::ClientError),
    #[error("Transaction error: {0}")]
    Transaction(String),
    #[error("Key management error: {0}")]
    KeyManagement(String),
    #[error("Insufficient funds: need {needed}, have {available}")]
    InsufficientFunds { needed: u64, available: u64 },
    #[error("Address error: {0}")]
    Address(String),
    #[error("Signature error: {0}")]
    Signature(String),
    #[error("Serialization error: {0}")]
    Serialization(String),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Other wallet error: {0}")]
    Other(String),
}

/// Wallet address information
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalletAddress {
    pub address: address::Address, // Type-safe address
    pub pubkey_hash: [u8; 20],     // Hash160 of public key (cached from Address)
    pub public_key: Vec<u8>,       // Full public key bytes
    pub label: Option<String>,     // Optional label
    pub is_change: bool,           // Whether this is a change address
}

/// UTXO information for wallet management
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalletUtxo {
    pub txid: [u8; 32],
    pub vout: u32,
    pub amount: u64,
    pub script: QDWScript,
    pub address: address::Address,
    pub confirmations: u64,
    pub is_coinbase: bool,
    pub block_height: Option<u64>,
    pub block_hash: Option<String>,
    pub spendable: bool,
}

/// Transaction information for wallet history
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalletTransaction {
    pub txid: String,
    pub confirmations: u64,
    pub block_height: Option<u64>,
    pub block_hash: Option<String>,
    pub time: u64,
    pub amount: i64,      // Net amount (positive for receives, negative for sends)
    pub fee: Option<u64>, // Fee paid (only for outgoing transactions)
    pub category: TransactionCategory,
    pub addresses: Vec<address::Address>, // Involved addresses
    pub label: Option<String>,
}

/// Transaction category for wallet display
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum TransactionCategory {
    Send,
    Receive,
    Generate, // Coinbase/mining reward
    Immature, // Immature coinbase
}

/// Wallet balance information
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalletBalance {
    pub confirmed: u64,   // Confirmed balance
    pub unconfirmed: u64, // Unconfirmed balance (mempool)
    pub immature: u64,    // Immature coinbase rewards
    pub total: u64,       // Total spendable balance
    pub locked: u64,      // Locked/reserved balance
}

/// Fee estimation result
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeeEstimate {
    pub fee_rate: f64,      // Recommended fee rate (sat/vB)
    pub total_fee: u64,     // Total fee for transaction
    pub target_blocks: u32, // Target confirmation blocks
}

/// Transaction send parameters
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendParams {
    pub to_address: address::Address,
    pub amount: u64,
    pub fee_rate: f64,         // Fee rate in sat/vB
    pub subtract_fee: bool,    // Subtract fee from amount
    pub label: Option<String>, // Optional transaction label
}

/// Transaction creation result
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateTransactionResult {
    pub transaction: Transaction,
    pub hex: String,                              // Hex-encoded transaction
    pub fee: u64,                                 // Transaction fee
    pub change_address: Option<address::Address>, // Change address if used
    pub inputs_used: Vec<WalletUtxo>,             // UTXOs consumed
}

/// Wallet configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalletConfig {
    pub name: String,
    pub rpc_url: String,
    pub data_dir: String,
    pub keystore_file: String,
    pub default_fee_rate: f64,           // Default fee rate (sat/vB)
    pub min_confirmations: u32,          // Minimum confirmations for spending
    pub gap_limit: u32,                  // Address gap limit for HD wallets
    pub rescan_from_height: Option<u64>, // Rescan blockchain from height
    pub coinbase_maturity: u64,          // Blocks before coinbase outputs are spendable
    pub smallest_unit_per_coin: u64,     // Smallest unit per whole coin (e.g. 100_000_000)
}

impl Default for WalletConfig {
    fn default() -> Self {
        Self {
            name: "default".to_string(),
            rpc_url: "http://127.0.0.1:2345".to_string(),
            data_dir: "./wallet_data".to_string(),
            keystore_file: "wallet.dat".to_string(),
            default_fee_rate: 1.0,
            min_confirmations: 1,
            gap_limit: 20,
            rescan_from_height: None,
            coinbase_maturity: 100,
            smallest_unit_per_coin: 100_000_000,
        }
    }
}

/// Main wallet interface
#[async_trait::async_trait]
pub trait Wallet: Send + Sync {
    /// Initialize the wallet with configuration
    async fn init(&mut self, config: WalletConfig) -> Result<(), WalletError>;

    /// Get wallet balance
    async fn get_balance(&self) -> Result<WalletBalance, WalletError>;

    /// Generate a new receiving address
    async fn get_new_address(
        &mut self,
        label: Option<String>,
    ) -> Result<WalletAddress, WalletError>;

    /// Get a change address (internal use)
    async fn get_change_address(&mut self) -> Result<WalletAddress, WalletError>;

    /// List all wallet addresses
    async fn list_addresses(&self) -> Result<Vec<WalletAddress>, WalletError>;

    /// Get wallet UTXOs
    async fn list_unspent(
        &self,
        min_confirmations: Option<u32>,
    ) -> Result<Vec<WalletUtxo>, WalletError>;

    /// Create a transaction
    async fn create_transaction(
        &mut self,
        params: SendParams,
    ) -> Result<CreateTransactionResult, WalletError>;

    /// Sign a transaction
    async fn sign_transaction(&self, transaction: &mut Transaction) -> Result<(), WalletError>;

    /// Send a transaction
    async fn send_transaction(&mut self, params: SendParams) -> Result<String, WalletError>;

    /// Get transaction history
    async fn list_transactions(
        &self,
        count: Option<usize>,
        skip: Option<usize>,
    ) -> Result<Vec<WalletTransaction>, WalletError>;

    /// Get specific transaction
    async fn get_transaction(&self, txid: &str) -> Result<Option<WalletTransaction>, WalletError>;

    /// Estimate transaction fee
    async fn estimate_fee(
        &self,
        target_blocks: u32,
        amount: u64,
    ) -> Result<FeeEstimate, WalletError>;

    /// Rescan the blockchain for wallet transactions
    async fn rescan(&mut self, from_height: Option<u64>) -> Result<(), WalletError>;

    /// Backup wallet to file
    async fn backup(&self, backup_path: &str) -> Result<(), WalletError>;

    /// Restore wallet from backup
    async fn restore(&mut self, backup_path: &str) -> Result<(), WalletError>;

    /// Lock the wallet
    async fn lock(&mut self) -> Result<(), WalletError>;

    /// Unlock the wallet with passphrase
    async fn unlock(&mut self, passphrase: &str, timeout: Option<u64>) -> Result<(), WalletError>;

    /// Check if wallet is locked
    fn is_locked(&self) -> bool;

    /// Get wallet info
    async fn get_info(&self) -> Result<serde_json::Value, WalletError>;
}

/// Utility functions for address handling
pub mod address {
    use super::*;
    use num::Integer;
    use num_bigint::BigUint;
    use std::fmt;

    // Network byte constants
    const MAINNET_BYTE: u8 = 0x00; // Results in addresses starting with '1' like Bitcoin
    const TESTNET_BYTE: u8 = 0x6F; // Results in addresses starting with 'm' or 'n'

    // Base58 alphabet (excludes 0, O, I, l to avoid confusion)
    const BASE58_ALPHABET: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

    /// Type-safe address representation with Base58Check encoding
    ///
    /// Addresses use a Bitcoin-style Base58Check encoding format for error resistance
    /// and human readability. The address format prevents typos through checksums and
    /// avoids visually similar characters (0, O, I, l).
    ///
    /// ## Address Structure
    ///
    /// ```text
    /// Raw Address Payload (25 bytes):
    /// ┌─────────────┬────────────────────────────┬──────────────┐
    /// │ Network (1) │      PubKey Hash (20)      │ Checksum (4) │
    /// └─────────────┴────────────────────────────┴──────────────┘
    ///       0x00           Blake3(pubkey)[0..20]      Blake3(payload)[0..4]
    ///    (mainnet)
    ///
    /// Base58Check Encoded Result: "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa" (example)
    /// ```
    ///
    /// ## Encoding Process
    ///
    /// 1. **Hash Public Key**: `Blake3(65-byte_uncompressed_pubkey) → 32 bytes`
    /// 2. **Take Hash160**: `hash[0..20] → 20 bytes` (pubkey_hash)
    /// 3. **Add Network Byte**: `[0x00] + pubkey_hash → 21 bytes` (payload)
    /// 4. **Calculate Checksum**: `Blake3(payload)[0..4] → 4 bytes`
    /// 5. **Combine**: `payload + checksum → 25 bytes`
    /// 6. **Base58 Encode**: `25_bytes → Base58_string`
    ///
    /// ## Error Detection
    ///
    /// - **4-byte checksum** provides ~1 in 4.3 billion error detection
    /// - **Base58 alphabet** excludes visually similar chars: `0OIl`
    /// - **Length validation** ensures proper structure
    /// - **Network validation** prevents cross-network usage
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub struct Address {
        // Private field to prevent direct construction - ensures validation
        inner: String,
        // Cached pubkey hash for performance (avoids re-decoding)
        pubkey_hash: [u8; 20],
        // Network information for validation
        is_mainnet: bool,
    }

    impl Address {
        /// Create a new address from a public key (mainnet)
        pub fn from_pubkey(public_key: &[u8]) -> Result<Self, WalletError> {
            Self::from_pubkey_with_network(public_key, true)
        }

        /// Create a new address from a public key with network selection
        pub fn from_pubkey_with_network(
            public_key: &[u8],
            is_mainnet: bool,
        ) -> Result<Self, WalletError> {
            let address_str = pubkey_to_address_with_network(public_key, is_mainnet)?;
            let pubkey_hash = Self::extract_pubkey_hash(&address_str)?;

            Ok(Address {
                inner: address_str,
                pubkey_hash,
                is_mainnet,
            })
        }

        // Create an address from a validated string
        fn from_validated_string(address: String) -> Result<Self, WalletError> {
            let pubkey_hash = Self::extract_pubkey_hash(&address)?;
            let is_mainnet = is_mainnet_address(&address)?;

            Ok(Address {
                inner: address,
                pubkey_hash,
                is_mainnet,
            })
        }

        /// Extract and validate pubkey hash from address string
        fn extract_pubkey_hash(address: &str) -> Result<[u8; 20], WalletError> {
            address_to_pubkey_hash(address)
        }

        /// Get the address as a string
        pub fn as_str(&self) -> &str {
            &self.inner
        }

        /// Get the pubkey hash (cached for performance)
        pub fn pubkey_hash(&self) -> [u8; 20] {
            self.pubkey_hash
        }

        /// Check if this is a mainnet address
        pub fn is_mainnet(&self) -> bool {
            self.is_mainnet
        }

        /// Check if this is a testnet address
        pub fn is_testnet(&self) -> bool {
            !self.is_mainnet
        }

        /// Validate an address string without creating an Address instance
        pub fn is_valid(address: &str) -> bool {
            validate_address(address)
        }
    }

    impl fmt::Display for Address {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "{}", self.inner)
        }
    }

    impl AsRef<str> for Address {
        fn as_ref(&self) -> &str {
            &self.inner
        }
    }

    // TryFrom implementations for safe construction
    impl TryFrom<String> for Address {
        type Error = WalletError;

        fn try_from(address: String) -> Result<Self, Self::Error> {
            Self::from_validated_string(address)
        }
    }

    impl TryFrom<&str> for Address {
        type Error = WalletError;

        fn try_from(address: &str) -> Result<Self, Self::Error> {
            Self::from_validated_string(address.to_string())
        }
    }

    impl TryFrom<Vec<u8>> for Address {
        type Error = WalletError;

        fn try_from(bytes: Vec<u8>) -> Result<Self, Self::Error> {
            let address_str = String::from_utf8(bytes)
                .map_err(|_| WalletError::Address("Invalid UTF-8 in address bytes".to_string()))?;
            Self::from_validated_string(address_str)
        }
    }

    impl TryFrom<&[u8]> for Address {
        type Error = WalletError;

        fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
            let address_str = std::str::from_utf8(bytes)
                .map_err(|_| WalletError::Address("Invalid UTF-8 in address bytes".to_string()))?;
            Self::from_validated_string(address_str.to_string())
        }
    }

    // Serde support for serialization
    impl serde::Serialize for Address {
        fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: serde::Serializer,
        {
            self.inner.serialize(serializer)
        }
    }

    impl<'de> serde::Deserialize<'de> for Address {
        fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
        where
            D: serde::Deserializer<'de>,
        {
            let address_str = String::deserialize(deserializer)?;
            Self::from_validated_string(address_str)
                .map_err(|e| serde::de::Error::custom(format!("Invalid address: {}", e)))
        }
    }

    /// Generate address from public key with proper checksum (mainnet)
    pub fn pubkey_to_address(public_key: &[u8]) -> Result<String, WalletError> {
        pubkey_to_address_with_network(public_key, true)
    }

    /// Generate address from public key with network selection
    pub fn pubkey_to_address_with_network(
        public_key: &[u8],
        is_mainnet: bool,
    ) -> Result<String, WalletError> {
        // Use the same hash160 function as the rest of the system (Blake3-160)
        let hash_vec = crate::vm::scripts::hash160(public_key);
        let pubkey_hash: [u8; 20] = hash_vec
            .try_into()
            .map_err(|_| WalletError::Address("Failed to create pubkey hash".to_string()))?;

        // Create address payload: [network_byte][pubkey_hash]
        let network_byte = if is_mainnet {
            MAINNET_BYTE
        } else {
            TESTNET_BYTE
        };
        let mut payload = Vec::with_capacity(21);
        payload.push(network_byte);
        payload.extend_from_slice(&pubkey_hash);

        // Calculate checksum: first 4 bytes of Blake3 hash of payload
        let checksum_hash = blake3::hash(&payload);

        // Create final address: [network_byte][pubkey_hash][checksum]
        let mut address_bytes = Vec::with_capacity(25);
        address_bytes.extend_from_slice(&payload);
        address_bytes.extend_from_slice(&checksum_hash.as_bytes()[..4]);

        // Encode with Base58
        Ok(base58_encode(&address_bytes))
    }

    /// Extract pubkey hash from address with validation
    pub fn address_to_pubkey_hash(address: &str) -> Result<[u8; 20], WalletError> {
        // Decode Base58
        let decoded = base58_decode(address)
            .map_err(|_| WalletError::Address("Invalid Base58 encoding".to_string()))?;

        // Check minimum length: 1 (network) + 20 (hash) + 4 (checksum) = 25 bytes
        if decoded.len() != 25 {
            return Err(WalletError::Address("Invalid address length".to_string()));
        }

        // Split components
        let network_byte = decoded[0];
        let pubkey_hash = &decoded[1..21];
        let checksum = &decoded[21..25];

        // Validate network byte
        if network_byte != MAINNET_BYTE && network_byte != TESTNET_BYTE {
            return Err(WalletError::Address("Invalid network byte".to_string()));
        }

        // Verify checksum
        let payload = &decoded[0..21]; // network_byte + pubkey_hash
        let expected_checksum = blake3::hash(payload);

        if checksum != &expected_checksum.as_bytes()[..4] {
            return Err(WalletError::Address("Invalid checksum".to_string()));
        }

        // Return pubkey hash
        let mut result = [0u8; 20];
        result.copy_from_slice(pubkey_hash);
        Ok(result)
    }

    /// Validate address format and checksum
    pub fn validate_address(address: &str) -> bool {
        address_to_pubkey_hash(address).is_ok()
    }

    /// Check if address is for mainnet
    pub fn is_mainnet_address(address: &str) -> Result<bool, WalletError> {
        let decoded = base58_decode(address)
            .map_err(|_| WalletError::Address("Invalid Base58 encoding".to_string()))?;

        if decoded.is_empty() {
            return Err(WalletError::Address("Empty address".to_string()));
        }

        Ok(decoded[0] == MAINNET_BYTE)
    }

    /// Base58 encoding
    fn base58_encode(input: &[u8]) -> String {
        if input.is_empty() {
            return String::new();
        }

        // Count leading zeros
        let leading_zeros = input.iter().take_while(|&&b| b == 0).count();

        // Convert to base 58
        let mut num = BigUint::from_bytes_be(input);
        let base = BigUint::from(58u8);
        let mut result = Vec::new();

        while num > BigUint::from(0u8) {
            let (quotient, remainder) = num.div_rem(&base);
            let remainder_u32 = remainder.to_u32_digits();
            let digit = if remainder_u32.is_empty() {
                0
            } else {
                remainder_u32[0]
            };
            result.push(BASE58_ALPHABET[digit as usize]);
            num = quotient;
        }

        // Add leading '1's for leading zeros
        for _ in 0..leading_zeros {
            result.push(BASE58_ALPHABET[0]); // '1'
        }

        result.reverse();
        String::from_utf8(result).unwrap()
    }

    /// Base58 decoding
    fn base58_decode(input: &str) -> Result<Vec<u8>, &'static str> {
        if input.is_empty() {
            return Ok(Vec::new());
        }

        // Count leading '1's
        let leading_ones = input.chars().take_while(|&c| c == '1').count();

        // Convert from base 58
        let mut num = BigUint::from(0u8);
        let base = BigUint::from(58u8);

        for c in input.chars() {
            let digit = BASE58_ALPHABET
                .iter()
                .position(|&b| b == c as u8)
                .ok_or("Invalid Base58 character")?;
            num = num * &base + BigUint::from(digit);
        }

        // Convert to bytes
        let result = num.to_bytes_be();

        // Add leading zeros for leading '1's
        let mut final_result = vec![0u8; leading_ones];
        final_result.extend(result);

        Ok(final_result)
    }
}

/// Utility functions for amount formatting
pub mod amount {
    /// Convert smallest units to whole coins (with 8 decimal places)
    pub fn units_to_coins(units: u64, smallest_unit_per_coin: u64) -> f64 {
        units as f64 / smallest_unit_per_coin as f64
    }

    /// Convert whole coins to smallest units with validation
    /// Returns None if the amount is invalid (negative, too many decimals, or overflow)
    pub fn coins_to_units_checked(coins: f64, smallest_unit_per_coin: u64) -> Option<u64> {
        if coins < 0.0 || coins.is_nan() || coins.is_infinite() {
            return None;
        }

        let units_f64 = coins * smallest_unit_per_coin as f64;

        if (units_f64 - units_f64.round()).abs() > 1e-10 {
            return None;
        }

        if units_f64 > u64::MAX as f64 {
            return None;
        }

        let units = units_f64.round() as u64;
        if units == 0 && coins > 0.0 {
            return None; // Too small to represent
        }

        Some(units)
    }

    /// Convert whole coins to smallest units (legacy, unchecked - prefer coins_to_units_checked)
    pub fn coins_to_units(coins: f64, smallest_unit_per_coin: u64) -> u64 {
        (coins * smallest_unit_per_coin as f64) as u64
    }

    /// Format amount for display
    pub fn format_amount(units: u64, smallest_unit_per_coin: u64) -> String {
        format!("{:.8} coins", units_to_coins(units, smallest_unit_per_coin))
    }
}

#[cfg(test)]
mod amount_tests {
    use super::amount::*;

    const UNITS_PER_COIN: u64 = 100_000_000;

    #[test]
    fn test_coins_to_units_checked_valid() {
        assert_eq!(
            coins_to_units_checked(1.0, UNITS_PER_COIN),
            Some(UNITS_PER_COIN)
        );
        assert_eq!(
            coins_to_units_checked(0.5, UNITS_PER_COIN),
            Some(UNITS_PER_COIN / 2)
        );
        assert_eq!(coins_to_units_checked(0.00000001, UNITS_PER_COIN), Some(1));
        assert_eq!(
            coins_to_units_checked(21_000_000.0, UNITS_PER_COIN),
            Some(21_000_000 * UNITS_PER_COIN)
        );
    }

    #[test]
    fn test_coins_to_units_checked_invalid() {
        assert_eq!(coins_to_units_checked(-1.0, UNITS_PER_COIN), None);
        assert_eq!(coins_to_units_checked(0.000000001, UNITS_PER_COIN), None);
        assert_eq!(coins_to_units_checked(1.123456789, UNITS_PER_COIN), None);
        assert_eq!(coins_to_units_checked(f64::NAN, UNITS_PER_COIN), None);
        assert_eq!(coins_to_units_checked(f64::INFINITY, UNITS_PER_COIN), None);
        assert_eq!(
            coins_to_units_checked(f64::NEG_INFINITY, UNITS_PER_COIN),
            None
        );
        assert_eq!(coins_to_units_checked(1e20, UNITS_PER_COIN), None);
    }

    #[test]
    fn test_coins_to_units_checked_edge_cases() {
        assert_eq!(coins_to_units_checked(0.0, UNITS_PER_COIN), Some(0));

        let max_coins = (u64::MAX as f64) / (UNITS_PER_COIN as f64);
        assert!(coins_to_units_checked(max_coins, UNITS_PER_COIN).is_some());
        assert_eq!(
            coins_to_units_checked(max_coins * 1.1, UNITS_PER_COIN),
            None
        );
    }

    #[test]
    fn test_round_trip_conversion() {
        let original = 123.45678901_f64;
        let units = coins_to_units_checked(original, UNITS_PER_COIN).unwrap();
        let converted_back = units_to_coins(units, UNITS_PER_COIN);

        assert!((original - converted_back).abs() < 1e-8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_address_generation() {
        let public_key = vec![1u8; 65]; // Mock public key
        let address = address::pubkey_to_address(&public_key).unwrap();
        println!("Generated address: {}", address);

        // New format should start with '1' for mainnet (like Bitcoin)
        assert!(address.starts_with("1"));
        assert!(address.len() > 30); // Base58 encoded addresses are variable length

        // Test round-trip: address -> pubkey_hash -> address
        let _pubkey_hash = address::address_to_pubkey_hash(&address).unwrap();
        let reconstructed = address::pubkey_to_address(&public_key).unwrap();
        assert_eq!(address, reconstructed);
    }

    #[test]
    fn test_address_validation() {
        let public_key = vec![1u8; 65];
        let address = address::pubkey_to_address(&public_key).unwrap();
        assert!(address::validate_address(&address));
        assert!(!address::validate_address("invalid"));
        assert!(!address::validate_address("btc1234567890abcdef"));
        assert!(!address::validate_address("1InvalidChecksum123456789"));
    }

    #[test]
    fn test_mainnet_testnet_addresses() {
        let public_key = vec![42u8; 65];

        // Test mainnet address
        let mainnet_addr = address::pubkey_to_address_with_network(&public_key, true).unwrap();
        assert!(mainnet_addr.starts_with("1"));
        assert!(address::is_mainnet_address(&mainnet_addr).unwrap());

        // Test testnet address
        let testnet_addr = address::pubkey_to_address_with_network(&public_key, false).unwrap();
        assert!(testnet_addr.starts_with("m") || testnet_addr.starts_with("n"));
        assert!(!address::is_mainnet_address(&testnet_addr).unwrap());
    }

    #[test]
    fn test_address_checksum_validation() {
        let public_key = vec![123u8; 65];
        let address = address::pubkey_to_address(&public_key).unwrap();

        // Valid address should validate
        assert!(address::validate_address(&address));

        // Corrupt one character - should fail validation
        let mut chars: Vec<char> = address.chars().collect();
        chars[5] = if chars[5] == '1' { '2' } else { '1' };
        let corrupted_address: String = chars.into_iter().collect();
        assert!(!address::validate_address(&corrupted_address));
    }

    #[test]
    fn test_amount_conversion() {
        const UNITS_PER_COIN: u64 = 100_000_000;
        assert_eq!(amount::units_to_coins(UNITS_PER_COIN, UNITS_PER_COIN), 1.0);
        assert_eq!(amount::coins_to_units(1.0, UNITS_PER_COIN), UNITS_PER_COIN);
        assert_eq!(
            amount::format_amount(150_000_000, UNITS_PER_COIN),
            "1.50000000 coins"
        );
    }

    #[test]
    fn test_wallet_config_default() {
        let config = WalletConfig::default();
        assert_eq!(config.name, "default");
        assert_eq!(config.rpc_url, "http://127.0.0.1:2345");
        assert_eq!(config.default_fee_rate, 1.0);
        assert_eq!(config.min_confirmations, 1);
    }

    #[test]
    fn test_address_type_safe_construction() {
        use std::convert::TryFrom;

        let public_key = vec![1u8; 65];

        // Test construction from public key
        let addr1 = address::Address::from_pubkey(&public_key).unwrap();
        assert!(addr1.is_mainnet());
        assert!(!addr1.is_testnet());

        // Test construction from string
        let addr_str = addr1.as_str();
        let addr2 = address::Address::try_from(addr_str).unwrap();
        assert_eq!(addr1, addr2);

        // Test construction from String
        let addr3 = address::Address::try_from(addr_str.to_string()).unwrap();
        assert_eq!(addr1, addr3);

        // Test construction from bytes
        let addr_bytes = addr_str.as_bytes();
        let addr4 = address::Address::try_from(addr_bytes).unwrap();
        assert_eq!(addr1, addr4);

        // Test construction from Vec<u8>
        let addr5 = address::Address::try_from(addr_bytes.to_vec()).unwrap();
        assert_eq!(addr1, addr5);

        // Test Display trait
        assert_eq!(format!("{}", addr1), addr_str);

        // Test AsRef<str>
        let addr_ref: &str = addr1.as_ref();
        assert_eq!(addr_ref, addr_str);

        // Test pubkey_hash caching
        let hash1 = addr1.pubkey_hash();
        let hash2 = addr1.pubkey_hash();
        assert_eq!(hash1, hash2);
    }

    #[test]
    fn test_address_type_safe_validation() {
        use std::convert::TryFrom;

        // Test invalid address string
        let invalid_addr = "invalid_address_123";
        let result = address::Address::try_from(invalid_addr);
        assert!(result.is_err());

        // Test empty address
        let empty_addr = "";
        let result = address::Address::try_from(empty_addr);
        assert!(result.is_err());

        // Test invalid UTF-8 bytes
        let invalid_utf8 = vec![0xFF, 0xFE, 0xFD];
        let result = address::Address::try_from(invalid_utf8);
        assert!(result.is_err());

        // Test static validation method
        assert!(!address::Address::is_valid("invalid_address"));

        let public_key = vec![1u8; 65];
        let valid_addr = address::pubkey_to_address(&public_key).unwrap();
        assert!(address::Address::is_valid(&valid_addr));
    }

    #[test]
    fn test_address_network_detection() {
        let public_key = vec![1u8; 65];

        // Test mainnet address
        let mainnet_addr = address::Address::from_pubkey_with_network(&public_key, true).unwrap();
        assert!(mainnet_addr.is_mainnet());
        assert!(!mainnet_addr.is_testnet());

        // Test testnet address
        let testnet_addr = address::Address::from_pubkey_with_network(&public_key, false).unwrap();
        assert!(!testnet_addr.is_mainnet());
        assert!(testnet_addr.is_testnet());

        // Addresses should be different
        assert_ne!(mainnet_addr, testnet_addr);
        assert_ne!(mainnet_addr.as_str(), testnet_addr.as_str());
    }

    #[test]
    fn test_address_serde() {
        let public_key = vec![1u8; 65];
        let addr = address::Address::from_pubkey(&public_key).unwrap();

        // Test serialization
        let serialized = serde_json::to_string(&addr).unwrap();
        assert!(serialized.contains(addr.as_str()));

        // Test deserialization
        let deserialized: address::Address = serde_json::from_str(&serialized).unwrap();
        assert_eq!(addr, deserialized);

        // Test deserialization of invalid address should fail
        let invalid_json = "\"invalid_address_123\"";
        let result: Result<address::Address, _> = serde_json::from_str(invalid_json);
        assert!(result.is_err());
    }
}
