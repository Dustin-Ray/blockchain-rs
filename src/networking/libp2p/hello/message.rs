// networking/src/libp2p/hello/message.rs

// Originally derived from ChainSafe Systems code (Apache-2.0/MIT):
// Adapted for the blockchain-rs project in 2025
//
// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

use serde_tuple::{Deserialize_tuple, Serialize_tuple};

/// A "hello" request sent when two nodes connect or want to identify
/// each other's chain state.  
#[derive(Clone, Debug, PartialEq, Eq, Serialize_tuple, Deserialize_tuple)]
pub struct HelloRequest {
    /// The hash of the node's current best block (raw bytes).
    pub best_block_hash: Vec<u8>,
    /// The node's current chain height.
    pub best_block_height: u64,
    /// The hash of this node's genesis block, so peers can confirm they share the same chain.
    pub genesis_block_hash: Vec<u8>,
    /// Optionally include some network ID or chain ID (e.g. "mainnet").
    #[serde(default)]
    pub chain_id: String,
    /// The node's P2P protocol version (similar to Bitcoin's version message).
    #[serde(default)]
    pub version: u32,
    /// A bitflag representing local services supported by this node (similar to Bitcoin’s nLocalServices).
    #[serde(default)]
    pub local_services: u64,
    /// The Unix time (seconds) at which this request was generated.
    #[serde(default)]
    pub timestamp: i64,
    /// The IP address of the remote node, as seen from this node.
    #[serde(default)]
    pub addr_you: String,
    /// The IP address of the local node, as discovered by this node.
    #[serde(default)]
    pub addr_me: String,
    /// A subversion string describing the client software (e.g. "/blockchain-rs:0.1.0/").
    #[serde(default)]
    pub subver: String,
    /// Indicates whether this node wants to receive unconfirmed transactions (fRelay in Bitcoin).
    #[serde(default)]
    pub relay: bool,
}

/// The response to a `HelloRequest`, which can be used for measuring
/// round-trip latency or verifying the request.  
#[derive(Clone, Debug, PartialEq, Eq, Serialize_tuple, Deserialize_tuple)]
pub struct HelloResponse {
    /// Time of arrival at the responding node in UNIX nanoseconds (optional).
    pub arrival: u64,
    /// Time sent from the responding node in UNIX nanoseconds (optional).
    pub sent: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_cbor;

    #[test]
    fn hello_request_roundtrip() {
        let req = HelloRequest {
            best_block_hash: vec![0xab, 0xcd, 0xef],
            best_block_height: 42,
            genesis_block_hash: vec![0xde, 0xad, 0xbe, 0xef],
            chain_id: "blockchain-rs-mainnet".to_string(),
            version: 70002,
            local_services: 0,
            timestamp: 1610000000,
            addr_you: "127.0.0.1:8333".to_string(),
            addr_me: "127.0.0.1:8334".to_string(),
            subver: "/blockchain-rs:0.1.0/".to_string(),
            relay: true,
        };

        let serialized = serde_cbor::to_vec(&req).expect("Serialize HelloRequest");
        let decoded: HelloRequest =
            serde_cbor::from_slice(&serialized).expect("Deserialize HelloRequest");

        assert_eq!(decoded, req, "HelloRequest round-trip mismatch");
    }

    #[test]
    fn hello_response_roundtrip() {
        let resp = HelloResponse {
            arrival: 123456789,
            sent: 987654321,
        };

        let serialized = serde_cbor::to_vec(&resp).expect("Serialize HelloResponse");
        let decoded: HelloResponse =
            serde_cbor::from_slice(&serialized).expect("Deserialize HelloResponse");

        assert_eq!(decoded, resp, "HelloResponse round-trip mismatch");
    }
}
