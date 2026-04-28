use crate::signatures::Signature;

/// A generic keypair containing both public and secret keys
#[derive(Debug, Clone)]
pub struct KeyPair<S: Signature> {
    pub public_key: S::PublicKey,
    pub secret_key: S::PrivateKey,
}

impl<S: Signature> KeyPair<S> {
    /// Create a new keypair from existing keys
    pub fn new(public_key: S::PublicKey, secret_key: S::PrivateKey) -> Self {
        Self {
            public_key,
            secret_key,
        }
    }

    /// Generate a new keypair
    pub fn generate() -> Self {
        let (public_key, secret_key) = S::keygen();
        Self {
            public_key,
            secret_key,
        }
    }
}
