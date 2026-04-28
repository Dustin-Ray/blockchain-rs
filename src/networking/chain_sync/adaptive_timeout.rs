// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

//! Adaptive timeout mechanism for network operations.
//!
//! This module provides an exponentially adaptive timeout that adjusts based on
//! network performance, similar to Forest's implementation.

use parking_lot::Mutex;
use std::time::Duration;
use tracing::debug;

/// Adaptive timeout provider for chain exchange operations
pub struct AdaptiveTimeout {
    inner: Mutex<AdaptiveTimeoutInner>,
}

struct AdaptiveTimeoutInner {
    /// Current timeout value in milliseconds
    current_ms: u64,
    /// Minimum timeout in milliseconds
    min_ms: u64,
    /// Maximum timeout in milliseconds
    max_ms: u64,
    /// Number of consecutive successes
    success_count: u64,
    /// Number of consecutive failures
    failure_count: u64,
}

impl AdaptiveTimeout {
    /// Create a new adaptive timeout with the given range
    ///
    /// # Arguments
    /// * `initial_ms` - Initial timeout in milliseconds
    /// * `min_ms` - Minimum timeout in milliseconds
    /// * `max_ms` - Maximum timeout in milliseconds
    pub fn new(initial_ms: u64, min_ms: u64, max_ms: u64) -> Self {
        Self {
            inner: Mutex::new(AdaptiveTimeoutInner {
                current_ms: initial_ms.clamp(min_ms, max_ms),
                min_ms,
                max_ms,
                success_count: 0,
                failure_count: 0,
            }),
        }
    }

    /// Get the current timeout value
    pub fn get(&self) -> Duration {
        Duration::from_millis(self.inner.lock().current_ms)
    }

    /// Get the current timeout value in milliseconds
    pub fn get_ms(&self) -> u64 {
        self.inner.lock().current_ms
    }

    /// Adapt the timeout based on a successful operation
    ///
    /// Returns true if the timeout was adjusted
    pub fn on_success(&self, actual_duration_ms: u64) -> bool {
        let mut inner = self.inner.lock();
        inner.success_count += 1;
        inner.failure_count = 0; // Reset failure count on success

        // Only decrease if we're consistently fast
        // Use a threshold of 3 consecutive successes to avoid being too aggressive
        if inner.success_count >= 3 {
            // If actual duration is significantly less than current timeout,
            // we can safely decrease
            let target = (actual_duration_ms as f64 * 1.5) as u64; // 50% buffer
            if target < inner.current_ms {
                let old_timeout = inner.current_ms;
                // Decrease by 20% or to target, whichever is higher
                let new_timeout = ((inner.current_ms as f64 * 0.8) as u64)
                    .max(target)
                    .max(inner.min_ms);

                if new_timeout < old_timeout {
                    inner.current_ms = new_timeout;
                    inner.success_count = 0; // Reset after adjustment
                    debug!(
                        "Decreased chain exchange timeout: {}ms -> {}ms (actual: {}ms)",
                        old_timeout, new_timeout, actual_duration_ms
                    );
                    return true;
                }
            }
        }

        false
    }

    /// Adapt the timeout based on a failed operation
    ///
    /// Returns true if the timeout was adjusted
    pub fn on_failure(&self) -> bool {
        let mut inner = self.inner.lock();
        inner.failure_count += 1;
        inner.success_count = 0; // Reset success count on failure

        let old_timeout = inner.current_ms;

        // Increase timeout more aggressively on failure
        // Double the timeout, but cap at max_ms
        let new_timeout = (inner.current_ms * 2).min(inner.max_ms);

        if new_timeout > old_timeout {
            inner.current_ms = new_timeout;
            inner.failure_count = 0; // Reset after adjustment
            debug!(
                "Increased chain exchange timeout: {}ms -> {}ms (failures: {})",
                old_timeout, new_timeout, inner.failure_count
            );
            true
        } else {
            false
        }
    }

    /// Reset the timeout to initial value
    pub fn reset(&self, initial_ms: u64) {
        let mut inner = self.inner.lock();
        inner.current_ms = initial_ms.clamp(inner.min_ms, inner.max_ms);
        inner.success_count = 0;
        inner.failure_count = 0;
        debug!("Reset chain exchange timeout to {}ms", inner.current_ms);
    }

    /// Get statistics about the adaptive timeout
    pub fn stats(&self) -> AdaptiveTimeoutStats {
        let inner = self.inner.lock();
        AdaptiveTimeoutStats {
            current_ms: inner.current_ms,
            min_ms: inner.min_ms,
            max_ms: inner.max_ms,
            success_count: inner.success_count,
            failure_count: inner.failure_count,
        }
    }
}

/// Statistics about the adaptive timeout
#[derive(Debug, Clone, Copy)]
pub struct AdaptiveTimeoutStats {
    pub current_ms: u64,
    pub min_ms: u64,
    pub max_ms: u64,
    pub success_count: u64,
    pub failure_count: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_adaptive_timeout_basic() {
        let timeout = AdaptiveTimeout::new(5000, 2000, 60000);
        assert_eq!(timeout.get_ms(), 5000);
    }

    #[test]
    fn test_adaptive_timeout_on_failure() {
        let timeout = AdaptiveTimeout::new(5000, 2000, 60000);

        timeout.on_failure();
        assert_eq!(timeout.get_ms(), 10000); // Doubled

        timeout.on_failure();
        assert_eq!(timeout.get_ms(), 20000); // Doubled again
    }

    #[test]
    fn test_adaptive_timeout_on_success() {
        let timeout = AdaptiveTimeout::new(10000, 2000, 60000);

        // Need 3 consecutive successes to trigger decrease
        timeout.on_success(1000);
        timeout.on_success(1000);
        let changed = timeout.on_success(1000);

        assert!(changed);
        assert!(timeout.get_ms() < 10000);
        assert!(timeout.get_ms() >= 2000);
    }

    #[test]
    fn test_adaptive_timeout_clamping() {
        let timeout = AdaptiveTimeout::new(5000, 2000, 10000);

        // Try to increase beyond max
        timeout.on_failure();
        timeout.on_failure();
        timeout.on_failure();
        assert_eq!(timeout.get_ms(), 10000); // Should be capped at max

        // Reset and try to decrease below min
        timeout.reset(2500);
        for _ in 0..10 {
            timeout.on_success(100);
        }
        assert!(timeout.get_ms() >= 2000); // Should be capped at min
    }
}
