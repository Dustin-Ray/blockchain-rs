//! Pluggable signature schemes for blockchain-rs.
//!
//! Implement the [`Signature`] trait for your chosen cryptographic scheme,
//! then pass it as a type parameter to [`NodeLauncher`](crate::NodeLauncher).

pub mod error;
pub mod keys;
pub mod signature;
pub mod test_signature;

pub use error::*;
pub use test_signature::TestSignature;

/// Trait for pluggable digital signature schemes.
///
/// Implementors provide key generation, signing, verification, and
/// serialization for their chosen cryptographic primitive.
pub trait Signature: Send + Sync {
    type PublicKey: Clone + std::fmt::Debug + Send + Sync;
    type PrivateKey: Clone + std::fmt::Debug + Send + Sync;
    type Signature: Send + Sync;

    /// Size of the signature in bytes
    const SIGNATURE_SIZE: usize;
    /// Size of the public key in bytes
    const PUBLIC_KEY_SIZE: usize;

    fn keygen() -> (Self::PublicKey, Self::PrivateKey);
    fn sign(sk: &Self::PrivateKey, pk: &Self::PublicKey, msg: &[u8]) -> Self::Signature;
    fn verify(pk: &Self::PublicKey, msg: &[u8], sig: &Self::Signature) -> bool;
    fn public_key_from_slice(bytes: &[u8]) -> Result<Self::PublicKey, String>;
    fn private_key_from_slice(bytes: &[u8]) -> Result<Self::PrivateKey, String>;
    fn signature_from_slice(bytes: &[u8]) -> Result<Self::Signature, String>;
    fn public_key_to_bytes(public_key: &Self::PublicKey) -> Vec<u8>;
    fn private_key_to_bytes(private_key: &Self::PrivateKey) -> Vec<u8>;
    fn signature_to_bytes(signature: &Self::Signature) -> Vec<u8>;
    fn batch_verify(
        public_keys: &[&Self::PublicKey],
        messages: &[&[u8]],
        signatures: &[&Self::Signature],
    ) -> bool;

    /// Generate multiple keypairs in parallel
    fn batch_keygen(count: usize) -> Vec<(Self::PublicKey, Self::PrivateKey)> {
        use rayon::prelude::*;
        (0..count).into_par_iter().map(|_| Self::keygen()).collect()
    }

    /// Sign multiple messages in parallel with the same keypair
    fn batch_sign(
        sk: &Self::PrivateKey,
        pk: &Self::PublicKey,
        messages: &[&[u8]],
    ) -> Vec<Self::Signature> {
        use rayon::prelude::*;
        messages
            .par_iter()
            .map(|msg| Self::sign(sk, pk, msg))
            .collect()
    }

    /// Verify multiple signatures in parallel
    fn batch_verify_with_keys<'a>(
        public_keys: &'a [&'a Self::PublicKey],
        messages: &'a [&'a [u8]],
        signatures: &'a [&'a Self::Signature],
    ) -> BatchVerifyResult<'a, Self> {
        use rayon::prelude::*;

        if public_keys.len() != messages.len() || messages.len() != signatures.len() {
            return vec![];
        }

        public_keys
            .par_iter()
            .zip(messages.par_iter())
            .zip(signatures.par_iter())
            .map(|((&pk, &msg), &sig)| {
                let verified = Self::verify(pk, msg, sig);
                ((sig, pk), verified)
            })
            .collect()
    }
}

/// Result type for batch verification operations
pub type BatchVerifyResult<'a, S> = Vec<(
    (
        &'a <S as Signature>::Signature,
        &'a <S as Signature>::PublicKey,
    ),
    bool,
)>;

/// Signature error type
#[derive(Debug, thiserror::Error)]
pub enum SignatureError {
    #[error("Signature error: {0}")]
    Signing(String),
    #[error("Key error: {0}")]
    Key(String),
    #[error("Other signature error: {0}")]
    Other(String),
}
