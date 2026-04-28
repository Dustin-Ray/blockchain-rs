#[cfg(test)]
mod tests {
    use crate::signatures::{Signature, TestSignature};

    #[test]
    fn test_batch_keygen() {
        let count = 10;
        let keypairs = TestSignature::batch_keygen(count);

        assert_eq!(keypairs.len(), count);

        for (i, (public_key, secret_key)) in keypairs.iter().enumerate() {
            assert_eq!(
                TestSignature::public_key_to_bytes(public_key).len(),
                TestSignature::PUBLIC_KEY_SIZE
            );

            let message = format!("test message {}", i).into_bytes();
            let signature = TestSignature::sign(secret_key, public_key, &message);
            let is_valid = TestSignature::verify(public_key, &message, &signature);
            assert!(is_valid, "Keypair {} failed signature verification", i);
        }
    }

    #[test]
    fn test_batch_sign() {
        let (public_key, secret_key) = TestSignature::keygen();
        let messages: Vec<&[u8]> = vec![
            b"message 1",
            b"message 2",
            b"message 3",
            b"message 4",
            b"message 5",
        ];

        let signatures = TestSignature::batch_sign(&secret_key, &public_key, &messages);

        assert_eq!(signatures.len(), messages.len());

        for (i, (message, signature)) in messages.iter().zip(signatures.iter()).enumerate() {
            let is_valid = TestSignature::verify(&public_key, message, signature);
            assert!(is_valid, "Signature {} failed verification", i);
        }
    }

    #[test]
    fn test_batch_verify_with_keys() {
        let count = 5;
        let keypairs = TestSignature::batch_keygen(count);
        let messages: Vec<Vec<u8>> = (0..count)
            .map(|i| format!("test message {}", i).into_bytes())
            .collect();

        let mut signatures = Vec::new();
        let mut public_keys = Vec::new();
        let mut message_refs = Vec::new();

        for (i, (public_key, secret_key)) in keypairs.iter().enumerate() {
            let signature = TestSignature::sign(secret_key, public_key, &messages[i]);
            signatures.push(signature);
            public_keys.push(public_key);
            message_refs.push(&messages[i]);
        }

        let sig_refs: Vec<&<TestSignature as crate::signatures::Signature>::Signature> =
            signatures.iter().collect();
        let pk_refs: Vec<&<TestSignature as crate::signatures::Signature>::PublicKey> =
            public_keys.to_vec();
        let msg_refs: Vec<&[u8]> = message_refs.iter().map(|m| m.as_slice()).collect();

        let results = TestSignature::batch_verify_with_keys(&pk_refs, &msg_refs, &sig_refs);

        assert_eq!(results.len(), count);

        for (i, ((_sig, _pk), verified)) in results.iter().enumerate() {
            assert!(*verified, "Batch verification failed for signature {}", i);
        }
    }

    #[test]
    fn test_batch_verify_with_invalid_signatures() {
        let (public_key, secret_key) = TestSignature::keygen();
        let message = b"test message";

        let valid_signature = TestSignature::sign(&secret_key, &public_key, message);

        let wrong_message = b"wrong message";
        let invalid_signature = TestSignature::sign(&secret_key, &public_key, wrong_message);

        let public_keys = vec![&public_key, &public_key];
        let messages: Vec<&[u8]> = vec![message, message];
        let signatures = vec![&valid_signature, &invalid_signature];

        let results = TestSignature::batch_verify_with_keys(&public_keys, &messages, &signatures);

        assert_eq!(results.len(), 2);
        assert!(results[0].1, "First signature should be valid");
        assert!(!results[1].1, "Second signature should be invalid");
    }

    #[test]
    fn test_batch_operations_performance() {
        use std::time::Instant;

        let count = 100;

        let start = Instant::now();
        let keypairs = TestSignature::batch_keygen(count);
        let keygen_time = start.elapsed();

        let (public_key, secret_key) = &keypairs[0];
        let messages: Vec<Vec<u8>> = (0..count)
            .map(|i| format!("performance test message {}", i).into_bytes())
            .collect();
        let message_refs: Vec<&[u8]> = messages.iter().map(|m| m.as_slice()).collect();

        let start = Instant::now();
        let signatures = TestSignature::batch_sign(secret_key, public_key, &message_refs);
        let signing_time = start.elapsed();

        let sig_refs: Vec<&<TestSignature as crate::signatures::Signature>::Signature> =
            signatures.iter().collect();
        let pk_refs: Vec<&<TestSignature as crate::signatures::Signature>::PublicKey> =
            std::iter::repeat_n(public_key, count).collect();

        let start = Instant::now();
        let results = TestSignature::batch_verify_with_keys(&pk_refs, &message_refs, &sig_refs);
        let verification_time = start.elapsed();

        println!("Batch operations performance:");
        println!("  Keygen ({} keypairs): {:?}", count, keygen_time);
        println!("  Signing ({} signatures): {:?}", count, signing_time);
        println!(
            "  Verification ({} signatures): {:?}",
            count, verification_time
        );

        assert_eq!(results.len(), count);
        assert!(results.iter().all(|(_, verified)| *verified));
    }
}
