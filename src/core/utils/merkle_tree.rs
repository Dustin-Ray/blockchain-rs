use rayon::prelude::*;

use crate::core::transactions::transaction::Transaction;

pub struct ParMerkleTree {
    pub root: Vec<u8>,
    pub layers: Vec<Vec<Vec<u8>>>,
}

impl ParMerkleTree {
    pub fn new(transaction_hashes: &[Vec<u8>]) -> Self {
        if transaction_hashes.is_empty() {
            return Self {
                root: vec![0; 32],
                layers: vec![],
            };
        }

        let mut layers = vec![];
        let mut current_layer = transaction_hashes.to_vec();

        while current_layer.len() > 1 {
            layers.push(current_layer.clone());
            current_layer = ParMerkleTree::next_layer_parallel(&current_layer);
        }

        layers.push(current_layer.clone());
        let root = current_layer[0].clone();

        Self { root, layers }
    }

    /// Compute the next layer of the tree in parallel
    fn next_layer_parallel(hashes: &[Vec<u8>]) -> Vec<Vec<u8>> {
        (0..hashes.len() / 2 + hashes.len() % 2) // Ensure deterministic chunking
            .into_par_iter() // Parallelize this range
            .map(|i| {
                let left = &hashes[i * 2];
                let right = if i * 2 + 1 < hashes.len() {
                    &hashes[i * 2 + 1]
                } else {
                    left
                };

                let mut hasher = blake3::Hasher::new();
                hasher.update(left);
                hasher.update(right);
                hasher.finalize().as_bytes().to_vec()
            })
            .collect()
    }

    pub fn calculate_merkle_root(transactions: &[Transaction]) -> Vec<u8> {
        if transactions.is_empty() {
            return vec![0; 32]; // Return a zeroed hash for empty transactions
        }

        let transaction_hashes: Vec<Vec<u8>> = transactions.iter().map(|tx| tx.hash()).collect();

        let merkle_tree = Self::new(&transaction_hashes);

        merkle_tree.root
    }
}

#[cfg(test)]
mod tests {
    use rand::{rngs::StdRng, Rng, SeedableRng};

    use super::*;
    #[test]
    fn test_merkle_tree() {
        let tx_hashes: Vec<Vec<u8>> = vec![
            vec![0xab; 32],
            vec![0xcd; 32],
            vec![0xef; 32],
            vec![0x12; 32],
        ];

        // Sequential
        let tree = ParMerkleTree::new(&tx_hashes);
        assert_eq!(tree.layers.len(), 3); // Three layers: leaves, one intermediate, root
        assert_eq!(tree.root.len(), 32); // Root is a 32-byte hash
    }

    #[test]
    fn test_large_merkle_tree() {
        // Simulate a large number of transactions
        const TRANSACTION_COUNT: usize = 28_000; // Approximate for a 7 MB block

        // Generate random transaction hashes
        let mut rng = StdRng::seed_from_u64(42); // Use a fixed seed for reproducibility
        let tx_hashes: Vec<Vec<u8>> = (0..TRANSACTION_COUNT)
            .map(|_| {
                let mut hasher = blake3::Hasher::new();
                let mut random_data = [0u8; 64];
                rng.fill(&mut random_data); // Simulate random transaction data
                hasher.update(&random_data);
                hasher.finalize().as_bytes().to_vec()
            })
            .collect();

        // Create the Merkle tree
        let _tree = ParMerkleTree::new(&tx_hashes);
    }
}
