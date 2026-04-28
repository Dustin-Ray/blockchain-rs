// Originally derived from ChainSafe Systems code (Apache-2.0/MIT):

// Adapted for the blockchain-rs project in 2025
//
// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

mod behaviour;
pub mod chain_exchange;
pub mod config;
pub mod discovery;
mod gossip_params;
pub mod hello;
pub mod keypair;
pub mod metrics;
pub mod peer_manager;
pub mod ping;
pub mod rpc;
pub mod service;

// Re-export some libp2p types
pub use libp2p::identity::{ed25519, PeerId};

pub(in crate::networking::libp2p) use self::behaviour::*;
pub use self::{config::*, peer_manager::*, service::*};
#[cfg(test)]
mod tests {
    mod decode_test;
}
