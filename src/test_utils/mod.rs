//! Test utilities for integration tests.
//!
//! This module contains common infrastructure for integration tests,
//! including process management, RPC utilities, blockchain generation,
//! and transaction creation helpers.

#[cfg(feature = "test-utils")]
pub mod process;

#[cfg(feature = "test-utils")]
pub mod rpc;

pub mod blockchain;
pub mod transactions;

#[cfg(feature = "test-utils")]
pub mod network;

pub use blockchain::*;
#[cfg(feature = "test-utils")]
pub use network::{NetworkTestConfig, NetworkTestScenario};
#[cfg(feature = "test-utils")]
pub use process::*;
#[cfg(feature = "test-utils")]
pub use rpc::*;
pub use transactions::*;
