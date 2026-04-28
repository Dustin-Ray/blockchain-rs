use super::Signature;

/// A trivial signature scheme for testing and development.
///
/// Uses SHA-256 hashing to create deterministic key pairs and signatures.
/// The public key is derived as `SHA256(private_key)`, and signing produces
/// `SHA256(private_key || message)`. Verification recomputes this using the
/// private key embedded in the relationship `pk = SHA256(sk)`.
///
/// **NOT CRYPTOGRAPHICALLY SECURE** - use only for testing and development.
pub struct TestSignature;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestPublicKey(pub [u8; 32]);

#[derive(Clone, Debug)]
pub struct TestPrivateKey(pub [u8; 32]);

#[derive(Clone, Debug)]
pub struct TestSig(pub [u8; 64]);

fn sha256(data: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(data);
    let result = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&result);
    out
}

impl Signature for TestSignature {
    type PublicKey = TestPublicKey;
    type PrivateKey = TestPrivateKey;
    type Signature = TestSig;

    const SIGNATURE_SIZE: usize = 64;
    const PUBLIC_KEY_SIZE: usize = 32;

    fn keygen() -> (Self::PublicKey, Self::PrivateKey) {
        let mut sk = [0u8; 32];
        rand::Rng::fill(&mut rand::thread_rng(), &mut sk);
        let pk = sha256(&sk);
        (TestPublicKey(pk), TestPrivateKey(sk))
    }

    fn sign(sk: &Self::PrivateKey, _pk: &Self::PublicKey, msg: &[u8]) -> Self::Signature {
        let mut buf = Vec::with_capacity(32 + msg.len());
        buf.extend_from_slice(&sk.0);
        buf.extend_from_slice(msg);
        let hash = sha256(&buf);
        let mut sig = [0u8; 64];
        sig[..32].copy_from_slice(&hash);
        sig[32..].copy_from_slice(&sk.0);
        TestSig(sig)
    }

    fn verify(pk: &Self::PublicKey, msg: &[u8], sig: &Self::Signature) -> bool {
        let sk_from_sig = &sig.0[32..64];
        if sha256(sk_from_sig) != pk.0 {
            return false;
        }
        let mut buf = Vec::with_capacity(32 + msg.len());
        buf.extend_from_slice(sk_from_sig);
        buf.extend_from_slice(msg);
        let expected = sha256(&buf);
        sig.0[..32] == expected
    }

    fn public_key_from_slice(bytes: &[u8]) -> Result<Self::PublicKey, String> {
        if bytes.len() != 32 {
            return Err(format!("expected 32 bytes, got {}", bytes.len()));
        }
        let mut arr = [0u8; 32];
        arr.copy_from_slice(bytes);
        Ok(TestPublicKey(arr))
    }

    fn private_key_from_slice(bytes: &[u8]) -> Result<Self::PrivateKey, String> {
        if bytes.len() != 32 {
            return Err(format!("expected 32 bytes, got {}", bytes.len()));
        }
        let mut arr = [0u8; 32];
        arr.copy_from_slice(bytes);
        Ok(TestPrivateKey(arr))
    }

    fn signature_from_slice(bytes: &[u8]) -> Result<Self::Signature, String> {
        if bytes.len() != 64 {
            return Err(format!("expected 64 bytes, got {}", bytes.len()));
        }
        let mut arr = [0u8; 64];
        arr.copy_from_slice(bytes);
        Ok(TestSig(arr))
    }

    fn public_key_to_bytes(pk: &Self::PublicKey) -> Vec<u8> {
        pk.0.to_vec()
    }

    fn private_key_to_bytes(sk: &Self::PrivateKey) -> Vec<u8> {
        sk.0.to_vec()
    }

    fn signature_to_bytes(sig: &Self::Signature) -> Vec<u8> {
        sig.0.to_vec()
    }

    fn batch_verify(pks: &[&Self::PublicKey], msgs: &[&[u8]], sigs: &[&Self::Signature]) -> bool {
        if pks.len() != msgs.len() || msgs.len() != sigs.len() {
            return false;
        }
        pks.iter()
            .zip(msgs)
            .zip(sigs)
            .all(|((&pk, msg), sig)| Self::verify(pk, msg, sig))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_verify_round_trip() {
        let (pk, sk) = TestSignature::keygen();
        let msg = b"hello world";
        let sig = TestSignature::sign(&sk, &pk, msg);
        assert!(TestSignature::verify(&pk, msg, &sig));
    }

    #[test]
    fn wrong_message_fails() {
        let (pk, sk) = TestSignature::keygen();
        let sig = TestSignature::sign(&sk, &pk, b"msg1");
        assert!(!TestSignature::verify(&pk, b"msg2", &sig));
    }

    #[test]
    fn wrong_key_fails() {
        let (pk, sk) = TestSignature::keygen();
        let (pk2, _) = TestSignature::keygen();
        let sig = TestSignature::sign(&sk, &pk, b"test");
        assert!(!TestSignature::verify(&pk2, b"test", &sig));
    }

    #[test]
    fn serialization_round_trip() {
        let (pk, sk) = TestSignature::keygen();
        let sig = TestSignature::sign(&sk, &pk, b"test");

        let pk_bytes = TestSignature::public_key_to_bytes(&pk);
        let sk_bytes = TestSignature::private_key_to_bytes(&sk);
        let sig_bytes = TestSignature::signature_to_bytes(&sig);

        let pk2 = TestSignature::public_key_from_slice(&pk_bytes).unwrap();
        let sk2 = TestSignature::private_key_from_slice(&sk_bytes).unwrap();
        let sig2 = TestSignature::signature_from_slice(&sig_bytes).unwrap();

        assert!(TestSignature::verify(&pk2, b"test", &sig2));
        let new_sig = TestSignature::sign(&sk2, &pk2, b"roundtrip");
        assert!(TestSignature::verify(&pk2, b"roundtrip", &new_sig));
    }
}
