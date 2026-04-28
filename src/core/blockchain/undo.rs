/// Block Undo Data
///
/// Stores the information needed to revert a block's UTXO changes during a reorganization.
/// This is inspired by Bitcoin Core's undo.dat files.
///
/// When a block is applied:
/// - New UTXOs are added (transaction outputs)
/// - Existing UTXOs are spent (transaction inputs)
///
/// To revert a block, we need to:
/// - Remove the UTXOs that were created
/// - Restore the UTXOs that were spent
///
/// This structure stores the spent UTXOs so they can be restored during reorg.
use crate::core::transactions::transaction::Output;
use crate::core::utxo_set_lmdb::UTXOKey;
use serde::{Deserialize, Serialize};

/// Undo data for a single block
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockUndo {
    /// The hash of the block this undo data applies to
    pub block_hash: Vec<u8>,

    /// All outputs that were spent by transactions in this block
    /// Each entry is (UTXOKey, Output) - the key and the full output data
    /// These will be restored to the UTXO set if this block is reverted
    pub spent_outputs: Vec<(UTXOKey, Output)>,
}

impl BlockUndo {
    /// Create a new BlockUndo instance
    pub fn new(block_hash: Vec<u8>, spent_outputs: Vec<(UTXOKey, Output)>) -> Self {
        Self {
            block_hash,
            spent_outputs,
        }
    }

    /// Create an empty BlockUndo (for blocks with no spent outputs, like genesis)
    pub fn empty(block_hash: Vec<u8>) -> Self {
        Self {
            block_hash,
            spent_outputs: Vec::new(),
        }
    }

    /// Get the number of spent outputs tracked
    pub fn spent_count(&self) -> usize {
        self.spent_outputs.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::transactions::transaction::QDWScript;

    #[test]
    fn test_block_undo_creation() {
        let block_hash = vec![1, 2, 3, 4];
        let utxo_key = UTXOKey {
            txid: [5u8; 32],
            index: 0,
        };
        let output = Output::new(100, QDWScript::new([0; 20]), 0, false);

        let undo = BlockUndo::new(block_hash.clone(), vec![(utxo_key, output)]);

        assert_eq!(undo.block_hash, block_hash);
        assert_eq!(undo.spent_count(), 1);
    }

    #[test]
    fn test_empty_block_undo() {
        let block_hash = vec![1, 2, 3, 4];
        let undo = BlockUndo::empty(block_hash.clone());

        assert_eq!(undo.block_hash, block_hash);
        assert_eq!(undo.spent_count(), 0);
    }
}
