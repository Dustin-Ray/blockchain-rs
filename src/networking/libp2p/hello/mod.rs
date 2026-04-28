// Originally derived from ChainSafe Systems code (Apache-2.0/MIT):

// Adapted for the blockchain-rs project in 2025
//
// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

mod message;
pub use self::message::*;
mod behaviour;
pub use behaviour::*;
mod codec;
use codec::*;

/// Libp2p Hello protocol name.
pub const HELLO_PROTOCOL_NAME: &str = "/blockchain-rs/hello/1.0.0";
