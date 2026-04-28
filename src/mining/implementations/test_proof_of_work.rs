use crate::mining::ProofOfWork;

/// Simple test proof-of-work implementation (for testing only)
pub struct TestProofOfWork;

impl ProofOfWork for TestProofOfWork {
    fn validate_proof_of_work(
        _block: &crate::core::blockchain::Block,
        _key: &[u8],
    ) -> Result<(), String> {
        // Trivial test validation - always succeeds
        Ok(())
    }

    fn mine_block(
        mut block: crate::core::blockchain::Block,
        _key: &[u8],
    ) -> Result<crate::core::blockchain::Block, String> {
        // Trivial test mining - just increment nonce once and return
        block.header.nonce = block.header.nonce.wrapping_add(1);
        Ok(block)
    }
}
