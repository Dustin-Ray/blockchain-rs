use crate::{signatures::Signature, utxo_set_lmdb::UTXOKey, vm::scripts::Opcode};

use serde::{Deserialize, Serialize};

// Custom serialization for varint encoding
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VarInt(pub u64);

impl VarInt {
    pub fn new(value: u64) -> Self {
        Self(value)
    }

    pub fn value(&self) -> u64 {
        self.0
    }
}

/*
 * Compact QDW Script Layout (Optimized)
 * =====================================
 *
 * ┌─────────────────────────────────────────────────┐
 * │                QDWScript                        │
 * ├─────────────────────────────────────────────────┤
 * │ op_qdw: u8 (1 byte)                             │
 * │ └─ 0x01 (OP_QDW opcode)                         │
 * ├─────────────────────────────────────────────────┤
 * │ pubkey_hash: [u8; 20] (20 bytes)                │
 * │ └─ HASH160(public_key) using BLAKE3             │
 * └─────────────────────────────────────────────────┘
 *
 * Total Size: 21 bytes (vs 33 bytes before optimization)
 *
 * This optimized format:
 * - Uses exactly 20 bytes for pubkey hash (no waste)
 * - Uses BLAKE3 for hashing (fast, secure, quantum-resistant)
 * - Enables efficient wire transmission and storage
 */
#[derive(Clone, Debug, Hash, Serialize, Deserialize, PartialEq, Eq)]
pub struct QDWScript {
    pub op_qdw: u8,            // 1-byte tag for OP_QDW
    pub pubkey_hash: [u8; 20], // 20-byte pubkey hash (BLAKE3-160)
}

impl QDWScript {
    pub fn new(pubkey_hash: [u8; 20]) -> Self {
        Self {
            op_qdw: 0x01, // OP_QDW opcode
            pubkey_hash,
        }
    }

    pub fn to_opcodes(&self) -> Vec<Opcode> {
        // For QDWPKH compatibility, return the full 20-byte hash
        vec![Opcode::Op0, Opcode::PushBytes(self.pubkey_hash.to_vec())]
    }

    pub fn from_opcodes(opcodes: &[Opcode]) -> Result<Self, String> {
        if opcodes.len() != 2 {
            return Err("QDWScript must have exactly 2 opcodes".to_string());
        }

        if opcodes[0] != Opcode::Op0 {
            return Err("First opcode must be Op0".to_string());
        }

        match &opcodes[1] {
            Opcode::PushBytes(bytes) => {
                if bytes.len() != 20 {
                    return Err("Pubkey hash must be 20 bytes".to_string());
                }
                let mut hash = [0u8; 20];
                hash.copy_from_slice(bytes);
                Ok(Self::new(hash))
            }
            _ => Err("Second opcode must be PushBytes".to_string()),
        }
    }

    /// Create a multi-signature script from opcodes
    /// This allows QDWScript to support complex scripts like multi-signature
    pub fn from_multisig_opcodes(opcodes: &[Opcode]) -> Result<Self, String> {
        // For multi-signature scripts, we'll use a special approach:
        // Store the script hash (BLAKE3-160) of the multi-signature script
        // This is similar to P2WSH (Pay-to-Witness-Script-Hash)

        // Serialize the opcodes to get the script bytes
        let script_bytes = bincode::serialize(opcodes)
            .map_err(|_| "Failed to serialize multi-signature script".to_string())?;

        // Hash the script bytes to create a 20-byte script hash
        let script_hash = crate::core::vm::scripts::hash160(&script_bytes);

        // Create a QDWScript with the script hash
        let mut hash = [0u8; 20];
        hash.copy_from_slice(&script_hash);
        Ok(Self::new(hash))
    }
}

/*
 * Transaction Layout (Compact Detached Witness)
 * =============================================
 *
 * ┌─────────────────────────────────────────────────────────────────┐
 * │                        Transaction                              │
 * ├─────────────────────────────────────────────────────────────────┤
 * │ version: u32 (4 bytes)                                          │
 * ├─────────────────────────────────────────────────────────────────┤
 * │ inputs_len: VarInt (1 byte)                                     │
 * ├─────────────────────────────────────────────────────────────────┤
 * │ inputs: Vec<Input>                                              │
 * │ ┌─────────────────────────────────────────────────────────────┐ │
 * │ │ Input 0:                                                    │ │
 * │ │ ├─ prev_txid: [u8; 32] (32 bytes)                           │ │
 * │ │ ├─ vout_index: u32 (4 bytes)                                │ │
 * │ │ └─ witness_blob: Vec<u8> (Combined witness data)            │ │
 * │ │    └─ [signature_bytes + pubkey_bytes]                      │ │
 * │ └─────────────────────────────────────────────────────────────┘ │
 * │ ... (more inputs)                                               │
 * ├─────────────────────────────────────────────────────────────────┤
 * │ outputs_len: VarInt (1 byte)                                    │
 * ├─────────────────────────────────────────────────────────────────┤
 * │ outputs: Vec<Output>                                            │
 * │ ┌─────────────────────────────────────────────────────────────┐ │
 * │ │ Output 0:                                                   │ │
 * │ │ ├─ amount: u64 (8 bytes)                                    │ │
 * │ │ ├─ script: QDWScript (21 bytes)                             │ │
 * │ │ │  ├─ op_qdw: u8 (1 byte)                                   │ │
 * │ │ │  └─ pubkey_hash: [u8; 20] (20 bytes)                      │ │
 * │ │ ├─ created_height: u64 (8 bytes)                            │ │
 * │ │ └─ is_coinbase: bool (1 byte)                               │ │
 * │ └─────────────────────────────────────────────────────────────┘ │
 * │ ... (more outputs)                                              │
 * ├─────────────────────────────────────────────────────────────────┤
 * │ lock_time: u32 (4 bytes)                                        │
 * └─────────────────────────────────────────────────────────────────┘
 *
 */
#[derive(Debug, Clone, Hash, Serialize, Deserialize, PartialEq, Eq)]
pub struct Transaction {
    pub version: u32,         // 4 bytes
    pub inputs_len: VarInt,   // 1 byte varint
    pub inputs: Vec<Input>,   // Variable length
    pub outputs_len: VarInt,  // 1 byte varint
    pub outputs: Vec<Output>, // Variable length
    pub lock_time: u32,       // 4 bytes
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Input {
    pub prev_txid: [u8; 32],   // Fixed 32-byte array instead of Vec<u8>
    pub vout_index: u32,       // 4 bytes
    pub witness_blob: Vec<u8>, // Single blob instead of Vec<Vec<u8>>
}

#[derive(Clone, Debug, Hash, Serialize, Deserialize, PartialEq, Eq)]
pub struct Output {
    pub amount: u64,         // 8 bytes
    pub script: QDWScript,   // Compact QDW script (33 bytes)
    pub created_height: u64, // 8 bytes
    pub is_coinbase: bool,   // 1 byte
}

impl Transaction {
    pub fn new(version: u32, inputs: Vec<Input>, outputs: Vec<Output>, lock_time: u32) -> Self {
        Self {
            version,
            inputs_len: VarInt::new(inputs.len() as u64),
            inputs,
            outputs_len: VarInt::new(outputs.len() as u64),
            outputs,
            lock_time,
        }
    }

    /// Calculates the serialized size of the transaction in bytes
    pub fn size(&self) -> usize {
        bincode::serialize(&self)
            .unwrap_or_else(|_| {
                tracing::error!("Failed to serialize transaction for size calculation");
                Vec::new()
            })
            .len()
    }

    /// Compute the transaction ID (TXID with witness data included)
    pub fn txid(&self) -> Vec<u8> {
        let serialized_tx = bincode::serialize(self).unwrap_or_else(|e| {
            tracing::error!("Failed to serialize transaction: {}", e);
            panic!("Critical error: failed to serialize transaction")
        });
        blake3::hash(blake3::hash(&serialized_tx).as_bytes())
            .as_bytes()
            .to_vec()
    }

    /// Creates a preimage for signing, excluding the unlocking script for a specific input
    pub fn preimage(&self, index: usize) -> Result<Vec<u8>, String> {
        if index >= self.inputs.len() {
            return Err(format!("Invalid input index: {}", index));
        }

        // Clone all inputs and clear ALL witness blobs
        // This ensures consistent signing regardless of signing order
        let mut inputs_for_preimage = self.inputs.clone();
        for input in inputs_for_preimage.iter_mut() {
            input.witness_blob.clear();
        }

        let signing_tx = Transaction {
            inputs: inputs_for_preimage,
            outputs: self.outputs.clone(),
            version: self.version,
            inputs_len: self.inputs_len.clone(),
            outputs_len: self.outputs_len.clone(),
            lock_time: self.lock_time,
        };

        bincode::serialize(&signing_tx)
            .map_err(|e| format!("Failed to serialize signing transaction: {}", e))
    }

    /// Computes the hash of the preimage for a specific input
    pub fn preimage_hash(&self, input_index: usize) -> Result<Vec<u8>, String> {
        let preimage = self.preimage(input_index)?;
        Ok(blake3::hash(&preimage).as_bytes().to_vec())
    }

    /// Add QDWPKH witness data to an input
    pub fn add_qdwpkh_witness(&mut self, input_index: usize, signature: Vec<u8>, pubkey: Vec<u8>) {
        if let Some(inp) = self.inputs.get_mut(input_index) {
            // Combine signature and pubkey into single blob
            let mut witness_blob = Vec::new();
            witness_blob.extend_from_slice(&signature);
            witness_blob.extend_from_slice(&pubkey);
            inp.witness_blob = witness_blob;
        }
    }

    /// Compute the base transaction hash (TXID without witness data)
    pub fn hash(&self) -> Vec<u8> {
        let mut hasher = blake3::Hasher::new();
        hasher.update(
            &bincode::serialize(&(
                self.version,
                self.inputs.clone(),
                self.outputs.clone(),
                self.lock_time,
            ))
            .unwrap_or_else(|_| {
                tracing::error!("Failed to serialize transaction for hash calculation");
                Vec::new()
            }),
        );
        hasher.finalize().as_bytes().to_vec()
    }
}

impl Input {
    pub fn new(prev_txid: [u8; 32], vout_index: u32, witness_blob: Vec<u8>) -> Self {
        Self {
            prev_txid,
            vout_index,
            witness_blob,
        }
    }

    /// Extract signature and public key from witness blob
    pub fn extract_witness<S: Signature>(&self) -> Result<(Vec<u8>, Vec<u8>), String> {
        let expected_total_size = S::SIGNATURE_SIZE + S::PUBLIC_KEY_SIZE;

        if self.witness_blob.len() != expected_total_size {
            return Err(format!(
                "Invalid witness blob size: expected {}, got {}",
                expected_total_size,
                self.witness_blob.len()
            ));
        }

        let signature = self.witness_blob[..S::SIGNATURE_SIZE].to_vec();
        let pubkey = self.witness_blob[S::SIGNATURE_SIZE..].to_vec();

        Ok((signature, pubkey))
    }

    /// Get the UTXO key for this input
    pub fn to_utxo_key(&self) -> UTXOKey {
        UTXOKey {
            txid: self.prev_txid,
            index: self.vout_index,
        }
    }
}

impl Output {
    pub fn new(amount: u64, script: QDWScript, created_height: u64, is_coinbase: bool) -> Self {
        Self {
            amount,
            script,
            created_height,
            is_coinbase,
        }
    }

    /// Convert to legacy opcode format for compatibility
    pub fn to_opcodes(&self) -> Vec<Opcode> {
        self.script.to_opcodes()
    }

    /// Create from legacy opcode format
    pub fn from_opcodes(
        amount: u64,
        opcodes: &[Opcode],
        created_height: u64,
        is_coinbase: bool,
    ) -> Result<Self, String> {
        let script = QDWScript::from_opcodes(opcodes)?;
        Ok(Self {
            amount,
            script,
            created_height,
            is_coinbase,
        })
    }

    /// Get the locking script as opcodes
    pub fn locking_script(&self) -> Vec<Opcode> {
        self.script.to_opcodes()
    }
}
