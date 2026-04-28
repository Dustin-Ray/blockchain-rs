use super::transaction::{Input, Output, QDWScript, Transaction};

impl Transaction {
    /// Create a coinbase transaction
    /// Create a coinbase transaction that pays to a QDWPKH script.
    pub fn create_coinbase_transaction(
        miner_address: crate::wallet::address::Address,
        block_height: u64,
        tx_fees: u64,
        block_reward: u64,
        coinbase_data: &[u8],
    ) -> Transaction {
        // Use the cached pubkey hash from the Address type
        let hash_array = miner_address.pubkey_hash();

        // Build the coinbase transaction
        Transaction::new(
            0, // Default transaction version
            vec![Input::new([0; 32], 0xffffffff, coinbase_data.to_vec())],
            vec![Output::new(
                block_reward + tx_fees, // reward + fees
                QDWScript::new(hash_array),
                block_height,
                true, // Mark as coinbase
            )],
            0, // Default locktime
        )
    }

    pub fn create_coinbase_transaction_with_outputs(
        block_height: u64,
        outputs: &[Output],
    ) -> Transaction {
        // Mark each output as coinbase and set its created_height
        // so they can be recognized in chain logic.
        let mut coinbase_outputs = Vec::with_capacity(outputs.len());
        for output in outputs {
            let mut out = output.clone();
            out.is_coinbase = true;
            out.created_height = block_height;
            coinbase_outputs.push(out);
        }

        Transaction::new(
            0,
            vec![Input::new([0; 32], 0xffffffff, vec![])],
            coinbase_outputs,
            0,
        )
    }
}
