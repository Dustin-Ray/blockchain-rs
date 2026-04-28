use std::fmt;

/// Error types for cryptographic signature operations.
#[derive(Debug, Clone)]
pub enum CryptoError {
    KeyGenerationFailed,
    SigningFailed,
    VerificationFailed,
    InvalidKeySize,
    InvalidSignatureSize,
    InvalidSecurityLevel,
    MemoryAllocationFailed,
    InternalError(i32),
    Other(String),
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CryptoError::KeyGenerationFailed => write!(f, "Key generation failed"),
            CryptoError::SigningFailed => write!(f, "Signing operation failed"),
            CryptoError::VerificationFailed => write!(f, "Verification operation failed"),
            CryptoError::InvalidKeySize => write!(f, "Invalid key size"),
            CryptoError::InvalidSignatureSize => write!(f, "Invalid signature size"),
            CryptoError::InvalidSecurityLevel => write!(f, "Invalid security level"),
            CryptoError::MemoryAllocationFailed => write!(f, "Memory allocation failed"),
            CryptoError::InternalError(code) => write!(f, "Internal error with code: {}", code),
            CryptoError::Other(msg) => write!(f, "Other error: {}", msg),
        }
    }
}

impl std::error::Error for CryptoError {}

/// Result type for cryptographic signature operations.
pub type CryptoResult<T> = Result<T, CryptoError>;
