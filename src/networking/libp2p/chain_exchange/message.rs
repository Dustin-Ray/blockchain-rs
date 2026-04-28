// Originally derived from ChainSafe Systems code (Apache-2.0/MIT):

// Adapted for the blockchain-rs project in 2025
//
// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

use crate::core::{blockchain::Block, transactions::transaction::Transaction};
use core::fmt;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_tuple::{self, Deserialize_tuple, Serialize_tuple};
use std::convert::TryFrom;

/// Bitmask flag indicating we want block header data in the chain exchange.
pub const HEADERS: u64 = 0b01;
/// Bitmask flag indicating we want transaction data in the chain exchange.
pub const TXS: u64 = 0b10;

/// A request for a set of consecutive blocks (and optionally transactions)
/// starting from a specified block hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize_tuple, Deserialize_tuple)]
pub struct ChainExchangeRequest {
    /// The block hash at which to start fetching subsequent blocks.
    pub start: Vec<u8>,

    /// The number of blocks to request in ascending order, including the start.
    pub request_len: u64,

    /// Bitmask specifying what data to include:
    ///   1 => block headers only,
    ///   2 => transactions only,
    ///   3 => both block headers and transaction data.
    pub options: u64,
}

impl ChainExchangeRequest {
    /// True if the request wants block data (headers).
    pub fn include_blocks(&self) -> bool {
        self.options & HEADERS > 0
    }

    /// True if the request wants transaction data.
    pub fn include_txs(&self) -> bool {
        self.options & TXS > 0
    }

    /// Returns `true` if at least one of `BLOCKS` or `TXS` is requested.
    pub fn is_options_valid(&self) -> bool {
        self.include_blocks() || self.include_txs()
    }
}

/// Status codes for a `ChainExchangeResponse`.
#[derive(Clone, Debug, PartialEq, Eq, Copy)]
#[cfg_attr(test, derive(derive_quickcheck_arbitrary::Arbitrary))]
pub enum ChainExchangeResponseStatus {
    /// Request fully succeeded.
    Success,

    /// Only part of the requested range was available, so partial data returned.
    PartialResponse,

    /// Could not find the requested start block in the local DB.
    BlockNotFound,

    /// The requester is making too many requests (throttling or rate limit).
    GoAway,

    /// Some internal error occurred on the server side.
    InternalError,

    /// The request was invalid (bad bitmask, etc.).
    BadRequest,

    /// Any other undefined or custom error code.
    Other(#[cfg_attr(test, arbitrary(gen(|_| 1)))] i32),
}

impl Serialize for ChainExchangeResponseStatus {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let code: i32 = match self {
            ChainExchangeResponseStatus::Success => 0,
            ChainExchangeResponseStatus::PartialResponse => 101,
            ChainExchangeResponseStatus::BlockNotFound => 201,
            ChainExchangeResponseStatus::GoAway => 202,
            ChainExchangeResponseStatus::InternalError => 203,
            ChainExchangeResponseStatus::BadRequest => 204,
            ChainExchangeResponseStatus::Other(i) => *i,
        };
        code.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ChainExchangeResponseStatus {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let code: i32 = Deserialize::deserialize(deserializer)?;
        Ok(match code {
            0 => ChainExchangeResponseStatus::Success,
            101 => ChainExchangeResponseStatus::PartialResponse,
            201 => ChainExchangeResponseStatus::BlockNotFound,
            202 => ChainExchangeResponseStatus::GoAway,
            203 => ChainExchangeResponseStatus::InternalError,
            204 => ChainExchangeResponseStatus::BadRequest,
            x => ChainExchangeResponseStatus::Other(x),
        })
    }
}

impl fmt::Display for ChainExchangeResponseStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChainExchangeResponseStatus::Success => write!(f, "Success"),
            ChainExchangeResponseStatus::PartialResponse => write!(f, "PartialResponse"),
            ChainExchangeResponseStatus::BlockNotFound => write!(f, "BlockNotFound"),
            ChainExchangeResponseStatus::GoAway => write!(f, "GoAway"),
            ChainExchangeResponseStatus::InternalError => write!(f, "InternalError"),
            ChainExchangeResponseStatus::BadRequest => write!(f, "BadRequest"),
            ChainExchangeResponseStatus::Other(code) => write!(f, "Other({code})"),
        }
    }
}

/// The response to a `ChainExchangeRequest`.
#[derive(Clone, Debug, PartialEq, Serialize_tuple, Deserialize_tuple)]
pub struct ChainExchangeResponse {
    /// Response status code.
    pub status: ChainExchangeResponseStatus,

    /// Human-readable message (explanation of error, etc.).
    pub message: String,

    /// The blocks retrieved, in ascending order from `start` onward.
    pub chain: Vec<Block>,
}

impl ChainExchangeResponse {
    /// Converts `chain_exchange` response into result.
    /// Returns an error if the response status is not `Ok`.
    /// Block bundle is converted into generic return type with `TryFrom` trait
    /// implementation.
    pub fn into_result<T>(self) -> Result<Vec<T>, String>
    where
        T: TryFrom<Block>,  // ✔ no concrete error type
        T::Error: ToString, // ✔ anything that can be string-ified
    {
        use ChainExchangeResponseStatus::*;

        if self.status != Success && self.status != PartialResponse {
            return Err(format!("Status {:?}: {}", self.status, self.message));
        }

        self.chain
            .into_iter()
            .map(|blk| T::try_from(blk).map_err(|e| e.to_string()))
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize_tuple, Deserialize_tuple)]
pub struct CompactedMessages {
    /// Signed messages.
    pub secp_msgs: Vec<Transaction>,
    /// Describes which block each message belongs to.
    pub secp_msg_includes: Vec<Vec<u64>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use quickcheck_macros::quickcheck;
    use serde_json;

    #[quickcheck]
    fn chain_exchange_response_status_roundtrip(status: ChainExchangeResponseStatus) {
        let serialized = serde_json::to_string(&status).expect("Serialization should succeed");
        let parsed: ChainExchangeResponseStatus =
            serde_json::from_str(&serialized).expect("Deserialization should succeed");
        assert_eq!(status, parsed);
    }
}
