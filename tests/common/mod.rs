//! Common utilities for integration tests
//!
//! This module contains test-specific fixtures, assertions, and utilities
//! that are only used within the test suite.

#[cfg(feature = "test-utils")]
pub mod assertions;
#[cfg(feature = "test-utils")]
pub mod fixtures;
