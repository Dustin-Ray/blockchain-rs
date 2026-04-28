use crate::signatures::Signature;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Opcode {
    Op0,
    PushBytes(Vec<u8>),
    // Multi-signature support opcodes
    OpDup,           // Duplicate the top stack item
    OpHash160,       // Hash the top stack item with HASH160
    OpEqual,         // Check if top two stack items are equal
    OpEqualVerify,   // Equal + verify (fail if not equal)
    OpCheckMultiSig, // Multi-signature verification
    OpCheckSig,      // Single signature verification
    OpDrop,          // Remove top stack item
    OpSwap,          // Swap top two stack items
}

pub type Script = Vec<Opcode>;

pub struct ScriptInterpreter {
    stack: Vec<Vec<u8>>, // Execution stack
}

pub struct ScriptContext {
    pub tx_hash: Vec<u8>, // The precomputed transaction hash
}

impl Default for ScriptInterpreter {
    fn default() -> Self {
        Self::new()
    }
}

impl ScriptInterpreter {
    pub fn new() -> Self {
        Self { stack: Vec::new() }
    }
    pub fn stack(&self) -> Vec<Vec<u8>> {
        self.stack.clone()
    }

    // We'll skip the older 'execute' which did `for opcode in script`...
    // Instead, define a function for "detached witness qdwpkh checks".
    pub fn verify_qdwpkh<S: Signature>(
        &mut self,
        locking_script: &Script,
        witness: &[Vec<u8>],
        context: &ScriptContext,
    ) -> Result<(), String> {
        // Expect locking_script like: [Op0, PushBytes(20 bytes)]
        if locking_script.len() != 2 {
            return Err("Locking script not recognized as QDWPKH".to_string());
        }
        if locking_script[0] != Opcode::Op0 {
            return Err("First opcode not OP_0, not QDWPKH".to_string());
        }

        // The second opcode should be `PushBytes(20 bytes)`
        let hash160_bytes = match &locking_script[1] {
            Opcode::PushBytes(bytes) => {
                if bytes.len() == 20 {
                    bytes
                } else {
                    return Err("Expect 20-byte hash for QDWPKH".to_string());
                }
            }
            _ => return Err("Second opcode is not PushBytes, invalid QDWPKH script".to_string()),
        };

        // Expect witness = [signature, pubkey]
        if witness.len() != 2 {
            return Err("Witness for QDWPKH must have 2 items: [signature, pubkey]".to_string());
        }
        let sig_bytes = &witness[0];
        let pubkey_bytes = &witness[1];

        // Check HASH160(pubkey) == the 20 bytes from locking_script
        let computed_hash = super::scripts::hash160(pubkey_bytes);
        if computed_hash != *hash160_bytes {
            return Err("Pubkey hash mismatch in QDWPKH witness".to_string());
        }

        // Verify signature
        // We interpret the bytes as the scheme's pubkey & signature
        let signature = S::signature_from_slice(sig_bytes)
            .map_err(|e| format!("Failed to parse signature: {}", e))?;
        let pubkey = S::public_key_from_slice(pubkey_bytes)
            .map_err(|e| format!("Failed to parse pubkey: {}", e))?;

        // If scheme verifies, success
        if S::verify(&pubkey, &context.tx_hash, &signature) {
            Ok(())
        } else {
            Err("Signature check failed for qdwpkh witness".to_string())
        }
    }

    /// Execute a script with the given witness data and context
    pub fn execute<S: Signature>(
        &mut self,
        script: &Script,
        witness: &[Vec<u8>],
        context: &ScriptContext,
    ) -> Result<(), String> {
        // Clear the stack and push witness data
        self.stack.clear();
        self.stack.extend_from_slice(witness);

        // Execute each opcode
        for opcode in script {
            self.execute_opcode::<S>(opcode, context)?;
        }

        // Script is valid if top of stack is non-zero (true)
        if self.stack.is_empty() || self.stack.last().unwrap().is_empty() {
            return Err("Script execution failed: empty stack or false result".to_string());
        }

        Ok(())
    }

    /// Execute a single opcode
    fn execute_opcode<S: Signature>(
        &mut self,
        opcode: &Opcode,
        context: &ScriptContext,
    ) -> Result<(), String> {
        match opcode {
            Opcode::Op0 => {
                self.stack.push(vec![0]);
            }
            Opcode::PushBytes(bytes) => {
                self.stack.push(bytes.clone());
            }
            Opcode::OpDup => {
                if self.stack.is_empty() {
                    return Err("Stack underflow for OpDup".to_string());
                }
                let top = self.stack.last().unwrap().clone();
                self.stack.push(top);
            }
            Opcode::OpHash160 => {
                if self.stack.is_empty() {
                    return Err("Stack underflow for OpHash160".to_string());
                }
                let data = self.stack.pop().unwrap();
                let hash = hash160(&data);
                self.stack.push(hash);
            }
            Opcode::OpEqual => {
                if self.stack.len() < 2 {
                    return Err("Stack underflow for OpEqual".to_string());
                }
                let b = self.stack.pop().unwrap();
                let a = self.stack.pop().unwrap();
                let result = if a == b { vec![1] } else { vec![0] };
                self.stack.push(result);
            }
            Opcode::OpEqualVerify => {
                if self.stack.len() < 2 {
                    return Err("Stack underflow for OpEqualVerify".to_string());
                }
                let b = self.stack.pop().unwrap();
                let a = self.stack.pop().unwrap();
                if a != b {
                    return Err("OpEqualVerify failed".to_string());
                }
            }
            Opcode::OpCheckSig => {
                if self.stack.len() < 2 {
                    return Err("Stack underflow for OpCheckSig".to_string());
                }
                let pubkey_bytes = self.stack.pop().unwrap();
                let signature_bytes = self.stack.pop().unwrap();

                let signature = S::signature_from_slice(&signature_bytes)
                    .map_err(|e| format!("Failed to parse signature: {}", e))?;
                let pubkey = S::public_key_from_slice(&pubkey_bytes)
                    .map_err(|e| format!("Failed to parse pubkey: {}", e))?;

                let result = if S::verify(&pubkey, &context.tx_hash, &signature) {
                    vec![1]
                } else {
                    vec![0]
                };
                self.stack.push(result);
            }
            Opcode::OpCheckMultiSig => {
                // For multi-signature, the stack has:
                // [witness_data..., script_values...]
                // where script_values = [required, pubkey1, pubkey2, ..., pubkeyN, total]
                // and witness_data = [signature1, signature2, ..., signatureM, pubkey1, pubkey2, ..., pubkeyM]

                if self.stack.len() < 3 {
                    // Minimum: required, total, at least one pubkey
                    return Err("Stack underflow for OpCheckMultiSig".to_string());
                }

                // Pop script values (total, pubkeyN, ..., pubkey1, required)
                let total_pubkeys_bytes = self.stack.pop().unwrap();
                let total_pubkeys = if total_pubkeys_bytes.is_empty() {
                    0
                } else {
                    total_pubkeys_bytes[0] as usize
                };

                // Validate total_pubkeys is reasonable (Bitcoin allows up to 20)
                if total_pubkeys == 0 || total_pubkeys > 20 {
                    return Err(format!(
                        "Invalid total_pubkeys: {} (must be 1-20)",
                        total_pubkeys
                    ));
                }

                // Collect the script pubkey hashes (20-byte HASH160 entries)
                let mut allowed_pubkey_hashes: Vec<Vec<u8>> = Vec::with_capacity(total_pubkeys);
                for _ in 0..total_pubkeys {
                    if self.stack.is_empty() {
                        return Err("Stack underflow while popping script pubkeys".to_string());
                    }
                    let pk_hash = self.stack.pop().unwrap();
                    // Enforce 20-byte HASH160 in script (defense-in-depth; structure validator should already check this)
                    if pk_hash.len() != 20 {
                        return Err(format!(
                            "Invalid pubkey hash length in script: expected 20, got {}",
                            pk_hash.len()
                        ));
                    }
                    allowed_pubkey_hashes.push(pk_hash);
                }

                let required_sigs_bytes = self.stack.pop().unwrap();
                let required_count = if required_sigs_bytes.is_empty() {
                    0
                } else {
                    required_sigs_bytes[0] as usize
                };

                // Validate required_count is reasonable
                if required_count == 0 || required_count > total_pubkeys {
                    return Err(format!(
                        "Invalid required_count: {} (must be 1-{} for {} total pubkeys)",
                        required_count, total_pubkeys, total_pubkeys
                    ));
                }

                // The witness data contains the actual signatures and pubkeys used
                // We need to verify that we have enough items for the required signatures
                if self.stack.len() < required_count * 2 {
                    return Err(format!("Insufficient stack items for OpCheckMultiSig: need {} ({} signatures + {} pubkeys), have {}", 
                        required_count * 2, required_count, required_count, self.stack.len()));
                }

                // Pop witness public keys (in reverse order)
                let mut pubkeys = Vec::new();
                for _ in 0..required_count {
                    let pubkey_bytes = self.stack.pop().unwrap();
                    // Parse pubkey (validates encoding)
                    let pubkey = S::public_key_from_slice(&pubkey_bytes)
                        .map_err(|e| format!("Failed to parse pubkey: {}", e))?;
                    // Enforce that HASH160(pubkey_bytes_as_provided) is listed in the script's allowed set
                    // We intentionally hash the original witness bytes to match how scripts were constructed
                    // (tests use pubkey.as_bytes() when building the script hashes).
                    let pubkey_hash = hash160(&pubkey_bytes);
                    if !allowed_pubkey_hashes.contains(&pubkey_hash) {
                        return Err(
                            "Witness pubkey not authorized by multi-signature script".to_string()
                        );
                    }
                    pubkeys.push(pubkey);
                }

                // Pop witness signatures (in reverse order)
                let mut signatures = Vec::new();
                for _ in 0..required_count {
                    let signature_bytes = self.stack.pop().unwrap();
                    let signature = S::signature_from_slice(&signature_bytes)
                        .map_err(|e| format!("Failed to parse signature: {}", e))?;
                    signatures.push(signature);
                }

                // Verify signatures against the required count
                let mut valid_sigs = 0;
                for (pubkey, signature) in pubkeys.iter().zip(signatures.iter()) {
                    if S::verify(pubkey, &context.tx_hash, signature) {
                        valid_sigs += 1;
                    }
                }

                let result = if valid_sigs >= required_count {
                    vec![1]
                } else {
                    vec![0]
                };
                self.stack.push(result);
            }
            Opcode::OpDrop => {
                if self.stack.is_empty() {
                    return Err("Stack underflow for OpDrop".to_string());
                }
                self.stack.pop();
            }
            Opcode::OpSwap => {
                if self.stack.len() < 2 {
                    return Err("Stack underflow for OpSwap".to_string());
                }
                let a = self.stack.pop().unwrap();
                let b = self.stack.pop().unwrap();
                self.stack.push(a);
                self.stack.push(b);
            }
        }

        Ok(())
    }

    /// Create a QDWPKH script (OP_0 <pubkey_hash>)
    pub fn create_qdwpkh_script(pubkey_hash: &[u8; 20]) -> Script {
        vec![Opcode::Op0, Opcode::PushBytes(pubkey_hash.to_vec())]
    }

    /// Create a multi-signature script (M-of-N)
    /// Format: <M> <pubkey1> <pubkey2> ... <pubkeyN> <N> OP_CHECKMULTISIG
    pub fn create_multisig_script(required: u8, pubkeys: &[Vec<u8>]) -> Script {
        let mut script = Vec::new();

        // Push required signature count
        script.push(Opcode::PushBytes(vec![required]));

        // Push all public keys
        for pubkey in pubkeys {
            script.push(Opcode::PushBytes(pubkey.clone()));
        }

        // Push total public key count
        script.push(Opcode::PushBytes(vec![pubkeys.len() as u8]));

        // Add the multi-signature check
        script.push(Opcode::OpCheckMultiSig);

        script
    }

    /// Create a P2WSH (Pay-to-Witness-Script-Hash) script
    /// Format: OP_0 <script_hash>
    pub fn create_p2wsh_script(script_hash: &[u8; 32]) -> Script {
        vec![Opcode::Op0, Opcode::PushBytes(script_hash.to_vec())]
    }
}

pub fn check_script_limits(
    script: &Script,
    max_script_size: usize,
    max_opcode_count: usize,
) -> Result<(), String> {
    let serialized =
        bincode::serialize(script).map_err(|_| "Failed to serialize script".to_string())?;
    if serialized.len() > max_script_size {
        return Err(format!(
            "Script size {} exceeds limit {}",
            serialized.len(),
            max_script_size
        ));
    }

    if script.len() > max_opcode_count {
        return Err(format!(
            "Script has {} opcodes, which exceeds the maximum of {}",
            script.len(),
            max_opcode_count
        ));
    }

    // For scripts that exceed the original anti-NFT limits, validate they follow legitimate patterns
    if script.len() > 2 || serialized.len() > 200 {
        // This could be a multi-signature script - validate its structure
        validate_multisig_script_structure(script)?;
    }

    Ok(())
}

/// Validate that a script follows legitimate multi-signature structure
/// This prevents abuse of increased script limits for NFT/ordinal embedding
pub fn validate_multisig_script_structure(script: &Script) -> Result<(), String> {
    // Multi-signature scripts must follow exact format: [M, pubkey1, pubkey2, ..., N, OP_CHECKMULTISIG]
    if script.len() < 3 {
        return Err(
            "Multi-signature script too short: must have at least M, one pubkey, and N".to_string(),
        );
    }

    // Check first opcode: must be PushBytes with required signature count (M)
    let first_opcode = &script[0];
    if !matches!(first_opcode, Opcode::PushBytes(bytes) if bytes.len() == 1) {
        return Err(
            "First opcode must be PushBytes with single byte for required signature count"
                .to_string(),
        );
    }

    // Check last opcode: must be OpCheckMultiSig
    let last_opcode = script.last().unwrap();
    if !matches!(last_opcode, Opcode::OpCheckMultiSig) {
        return Err("Last opcode must be OpCheckMultiSig".to_string());
    }

    // Check second-to-last opcode: must be PushBytes with total pubkey count (N)
    let second_last_opcode = &script[script.len() - 2];
    if !matches!(second_last_opcode, Opcode::PushBytes(bytes) if bytes.len() == 1) {
        return Err(
            "Second-to-last opcode must be PushBytes with single byte for total pubkey count"
                .to_string(),
        );
    }

    // Validate the counts make sense
    let required_count = if let Opcode::PushBytes(bytes) = &script[0] {
        bytes[0] as usize
    } else {
        unreachable!("Already validated above");
    };

    let total_pubkeys = if let Opcode::PushBytes(bytes) = &script[script.len() - 2] {
        bytes[0] as usize
    } else {
        unreachable!("Already validated above");
    };

    // Validate required <= total
    if required_count == 0 || required_count > total_pubkeys {
        return Err(format!(
            "Invalid multi-signature parameters: required={}, total={}",
            required_count, total_pubkeys
        ));
    }

    // Validate total pubkeys is reasonable (Bitcoin limit is 20)
    if total_pubkeys == 0 || total_pubkeys > 20 {
        return Err(format!(
            "Invalid total pubkey count: {} (must be 1-20)",
            total_pubkeys
        ));
    }

    // Check that middle opcodes are all PushBytes (public key hashes)
    let expected_pubkey_count = total_pubkeys;
    let actual_pubkey_count = script.len() - 3; // Total - (M, N, OP_CHECKMULTISIG)

    if actual_pubkey_count != expected_pubkey_count {
        return Err(format!(
            "Public key count mismatch: expected {}, got {}",
            expected_pubkey_count, actual_pubkey_count
        ));
    }

    // Validate all middle opcodes are PushBytes with 20-byte hashes
    // Also reject duplicate pubkey hashes to avoid exotic encodings
    let mut seen_hashes: std::collections::HashSet<Vec<u8>> =
        std::collections::HashSet::with_capacity(expected_pubkey_count);
    for (i, opcode) in script.iter().enumerate().take(script.len() - 2).skip(1) {
        match opcode {
            Opcode::PushBytes(bytes) if bytes.len() == 20 => {
                if !seen_hashes.insert(bytes.clone()) {
                    return Err(format!(
                        "Duplicate public key hash detected at opcode {}",
                        i
                    ));
                }
            }
            _ => {
                return Err(format!(
                    "Opcode {} must be PushBytes with 20-byte public key hash, got {:?}",
                    i, opcode
                ));
            }
        }
    }

    Ok(())
}

// BLAKE3-160: hashing for compatibility with Bitcoin's HASH160
pub fn hash160(data: &[u8]) -> Vec<u8> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(data);
    let result = hasher.finalize();
    // Return the first 20 bytes
    result.as_bytes()[..20].to_vec()
}

#[cfg(test)]
mod detached_witness_engine_tests {
    use super::{hash160, Opcode, ScriptContext, ScriptInterpreter};
    use crate::signatures::{Signature, TestSignature};

    fn test_qdwpkh_valid_witness<S: Signature>() {
        let mut interpreter = ScriptInterpreter::new();

        let (pubkey, privkey) = S::keygen();

        let pubkey_hash = hash160(S::public_key_to_bytes(&pubkey).as_slice());
        let locking_script = vec![Opcode::Op0, Opcode::PushBytes(pubkey_hash.clone())];

        let tx_hash = b"fake-transaction-hash".to_vec();

        let signature = S::sign(&privkey, &pubkey, &tx_hash);

        let witness = vec![
            S::signature_to_bytes(&signature),
            S::public_key_to_bytes(&pubkey),
        ];

        let context = ScriptContext {
            tx_hash: tx_hash.clone(),
        };
        let result = interpreter.verify_qdwpkh::<S>(&locking_script, &witness, &context);

        assert!(result.is_ok(), "Expected a valid detached witness check");
    }

    #[test]
    fn test_qdwpkh_valid_witness_test_signature() {
        test_qdwpkh_valid_witness::<TestSignature>();
    }

    fn test_qdwpkh_wrong_hash<S: Signature>() {
        let mut interpreter = ScriptInterpreter::new();

        let (pubkey, privkey) = S::keygen();

        let wrong_hash = vec![0x99; 20];
        let locking_script = vec![Opcode::Op0, Opcode::PushBytes(wrong_hash)];

        let tx_hash = b"some-transaction-hash".to_vec();
        let signature = S::sign(&privkey, &pubkey, &tx_hash);

        let witness = vec![
            S::signature_to_bytes(&signature),
            S::public_key_to_bytes(&pubkey),
        ];

        let context = ScriptContext { tx_hash };
        let result = interpreter.verify_qdwpkh::<S>(&locking_script, &witness, &context);

        assert!(result.is_err(), "Should fail for incorrect pubkey hash");
    }

    #[test]
    fn test_qdwpkh_wrong_hash_test_signature() {
        test_qdwpkh_wrong_hash::<TestSignature>();
    }

    fn test_qdwpkh_bad_signature<S: Signature>() {
        let mut interpreter = ScriptInterpreter::new();

        let (pubkey, privkey) = S::keygen();

        let pubkey_hash = hash160(S::public_key_to_bytes(&pubkey).as_slice());
        let locking_script = vec![Opcode::Op0, Opcode::PushBytes(pubkey_hash)];

        let tx_hash = b"some-transaction-hash".to_vec();

        let wrong_message = b"wrong-message";
        let bad_signature = S::sign(&privkey, &pubkey, wrong_message);

        let witness = vec![
            S::signature_to_bytes(&bad_signature),
            S::public_key_to_bytes(&pubkey),
        ];

        let context = ScriptContext { tx_hash };
        let result = interpreter.verify_qdwpkh::<S>(&locking_script, &witness, &context);

        assert!(result.is_err(), "Should fail for bad signature");
    }

    #[test]
    fn test_qdwpkh_bad_signature_test_signature() {
        test_qdwpkh_bad_signature::<TestSignature>();
    }

    fn test_qdwpkh_empty_witness<S: Signature>() {
        let mut interpreter = ScriptInterpreter::new();

        let (pubkey, _privkey) = S::keygen();
        let pubkey_hash = hash160(S::public_key_to_bytes(&pubkey).as_slice());
        let locking_script = vec![Opcode::Op0, Opcode::PushBytes(pubkey_hash)];

        let witness = Vec::new();

        let context = ScriptContext {
            tx_hash: b"any-hash".to_vec(),
        };
        let result = interpreter.verify_qdwpkh::<S>(&locking_script, &witness, &context);
        assert!(result.is_err(), "Empty witness cannot pass qdwpkh check");
    }

    #[test]
    fn test_qdwpkh_empty_witness_test_signature() {
        test_qdwpkh_empty_witness::<TestSignature>();
    }

    fn test_qdwpkh_wrong_witness_length<S: Signature>() {
        let mut interpreter = ScriptInterpreter::new();

        let (pubkey, privkey) = S::keygen();
        let pubkey_hash = hash160(S::public_key_to_bytes(&pubkey).as_slice());
        let locking_script = vec![Opcode::Op0, Opcode::PushBytes(pubkey_hash)];

        let tx_hash = b"random".to_vec();
        let signature = S::sign(&privkey, &pubkey, &tx_hash);

        let witness = vec![
            S::signature_to_bytes(&signature),
            S::public_key_to_bytes(&pubkey),
            vec![0xDE, 0xAD, 0xBE, 0xEF],
        ];

        let context = ScriptContext { tx_hash };
        let result = interpreter.verify_qdwpkh::<S>(&locking_script, &witness, &context);
        assert!(
            result.is_err(),
            "Should fail for incorrect witness item count"
        );
    }

    #[test]
    fn test_qdwpkh_wrong_witness_length_test_signature() {
        test_qdwpkh_wrong_witness_length::<TestSignature>();
    }
}
