// networking/src/tests/decode_test.rs

// Originally derived from ChainSafe Systems code (Apache-2.0/MIT):
// Adapted for the blockchain-rs project in 2025
//
// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

use crate::core::blockchain::{Block, BlockHeader};
use crate::libp2p::chain_exchange::{ChainExchangeResponse, ChainExchangeResponseStatus};
use serde::{Deserialize, Serialize};
use std::convert::TryFrom;

/// A structure that tries to convert from the chain exchange
/// response into a "full blocks" type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FullBlocks(pub Vec<Block>);

impl TryFrom<ChainExchangeResponse> for FullBlocks {
    type Error = String;

    /// Attempts to create a FullBlocks object from a
    /// ChainExchangeResponse.
    fn try_from(resp: ChainExchangeResponse) -> Result<Self, Self::Error> {
        if resp.status != ChainExchangeResponseStatus::Success
            && resp.status != ChainExchangeResponseStatus::PartialResponse
        {
            return Err(format!(
                "ChainExchangeResponse had error status: {:?} / {}",
                resp.status, resp.message
            ));
        }
        Ok(FullBlocks(resp.chain))
    }
}

/// Tests for decoding a chain exchange response into a "full" set of blocks.
#[test]
fn test_convert_single_block_response() {
    // Create a sample block
    let dummy_block = Block {
        header: BlockHeader::default(),
        transactions: vec![], // or some dummy tx
    };

    // Build a chain exchange response with one block
    let response = ChainExchangeResponse {
        chain: vec![dummy_block.clone()],
        status: ChainExchangeResponseStatus::Success,
        message: "".into(),
    };

    // Attempt to convert into FullBlocks
    let result = FullBlocks::try_from(response).unwrap();
    // Check that we get the single block back
    assert_eq!(result.0.len(), 1);
    assert_eq!(result.0[0], dummy_block);
}

#[test]
fn test_convert_multi_block_response() {
    // Create multiple blocks
    let block1 = Block {
        header: BlockHeader::default(),
        transactions: vec![], // or some test tx
    };
    let block2 = Block {
        header: BlockHeader::default(),
        transactions: vec![], // or another test tx
    };

    // Make a response with multiple blocks
    let response = ChainExchangeResponse {
        chain: vec![block1.clone(), block2.clone()],
        status: ChainExchangeResponseStatus::Success,
        message: "All good".into(),
    };

    // Convert
    let full = FullBlocks::try_from(response).unwrap();
    // Validate
    assert_eq!(full.0.len(), 2);
    assert_eq!(full.0[0], block1);
    assert_eq!(full.0[1], block2);
}

#[test]
fn test_error_response() {
    // If the response status indicates an error, .try_from() should fail
    let resp = ChainExchangeResponse {
        chain: vec![],
        status: ChainExchangeResponseStatus::BlockNotFound,
        message: "no block".into(),
    };

    let res = FullBlocks::try_from(resp);
    assert!(
        res.is_err(),
        "Expected error for non-success/partial status"
    );
}

#[test]
fn test_partial_response_ok() {
    // PartialResponse is considered "ok", but we might want to verify this
    let resp = ChainExchangeResponse {
        chain: vec![], // maybe we found some blocks, but not all
        status: ChainExchangeResponseStatus::PartialResponse,
        message: "Only got some blocks".into(),
    };

    let full = FullBlocks::try_from(resp).unwrap();
    // It's an empty chain, but "partial response" is not an error
    assert_eq!(full.0.len(), 0);
    // any other checks here?
}
