// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

//! Progress tracking for chain synchronization to detect stuck syncs.
//!
//! This module tracks sync progress and can detect when the sync process
//! has stalled or gotten stuck, triggering appropriate recovery actions.

use parking_lot::RwLock;
use std::time::{Duration, SystemTime};
use tracing::{debug, warn};

/// Default timeout after which we consider sync to be stuck (in seconds)
pub const DEFAULT_SYNC_STUCK_TIMEOUT_SECS: u64 = 120; // 2 minutes

/// Minimum timeout (in seconds)
pub const MIN_SYNC_STUCK_TIMEOUT_SECS: u64 = 30;

/// Maximum timeout (in seconds)
pub const MAX_SYNC_STUCK_TIMEOUT_SECS: u64 = 300; // 5 minutes

/// Tracks the progress of chain synchronization to detect stuck syncs.
#[derive(Debug)]
pub struct SyncProgressTracker {
    inner: RwLock<SyncProgressInner>,
}

#[derive(Debug)]
struct SyncProgressInner {
    /// The height of the last block that was successfully processed
    last_progress_height: u64,
    /// When we last made progress (received and processed a new block)
    last_progress_time: SystemTime,
    /// Number of times we've detected a stuck sync
    stuck_count: u64,
    /// Number of recovery attempts
    recovery_attempts: u64,
    /// Whether we're currently in a stuck state
    is_stuck: bool,
    /// Configurable timeout duration
    stuck_timeout: Duration,
}

impl SyncProgressTracker {
    /// Create a new sync progress tracker
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(SyncProgressInner {
                last_progress_height: 0,
                last_progress_time: SystemTime::now(),
                stuck_count: 0,
                recovery_attempts: 0,
                is_stuck: false,
                stuck_timeout: Duration::from_secs(DEFAULT_SYNC_STUCK_TIMEOUT_SECS),
            }),
        }
    }

    /// Record that we made progress by processing a block at the given height
    pub fn record_progress(&self, height: u64) {
        let mut inner = self.inner.write();

        // Only count as progress if height is increasing
        if height > inner.last_progress_height {
            debug!(
                "Sync progress: height {} -> {} (was stuck: {})",
                inner.last_progress_height, height, inner.is_stuck
            );

            // If we were stuck and now making progress, we've recovered
            if inner.is_stuck {
                warn!(
                    "Sync unstuck! Recovered after {} attempts",
                    inner.recovery_attempts
                );
                inner.is_stuck = false;
            }

            inner.last_progress_height = height;
            inner.last_progress_time = SystemTime::now();
        }
    }

    /// Check if sync appears to be stuck (no progress for stuck_timeout duration)
    pub fn is_stuck(&self) -> bool {
        let inner = self.inner.read();
        inner.is_stuck
    }

    /// Check for stuck sync and update state if necessary.
    /// Returns true if we just detected a stuck sync (transition from not stuck -> stuck)
    pub fn check_for_stuck(&self) -> bool {
        let mut inner = self.inner.write();

        let elapsed = inner
            .last_progress_time
            .elapsed()
            .unwrap_or(Duration::from_secs(0));

        let was_stuck = inner.is_stuck;
        let is_now_stuck = elapsed > inner.stuck_timeout;

        if is_now_stuck && !was_stuck {
            // Just became stuck
            inner.is_stuck = true;
            inner.stuck_count += 1;
            warn!(
                "Sync appears stuck! No progress for {:?} (last height: {}, stuck count: {})",
                elapsed, inner.last_progress_height, inner.stuck_count
            );
            true
        } else if is_now_stuck {
            // Still stuck
            debug!(
                "Sync still stuck after {:?} (last height: {})",
                elapsed, inner.last_progress_height
            );
            false
        } else {
            // Not stuck
            false
        }
    }

    /// Record a recovery attempt
    pub fn record_recovery_attempt(&self) {
        let mut inner = self.inner.write();
        inner.recovery_attempts += 1;
        debug!(
            "Sync recovery attempt #{} (last height: {})",
            inner.recovery_attempts, inner.last_progress_height
        );
    }

    /// Get statistics about sync progress
    pub fn stats(&self) -> SyncProgressStats {
        let inner = self.inner.read();
        SyncProgressStats {
            last_progress_height: inner.last_progress_height,
            last_progress_time: inner.last_progress_time,
            time_since_progress: inner
                .last_progress_time
                .elapsed()
                .unwrap_or(Duration::from_secs(0)),
            stuck_count: inner.stuck_count,
            recovery_attempts: inner.recovery_attempts,
            is_stuck: inner.is_stuck,
            stuck_timeout: inner.stuck_timeout,
        }
    }

    /// Reset the stuck state (useful after manual intervention)
    pub fn reset_stuck_state(&self) {
        let mut inner = self.inner.write();
        inner.is_stuck = false;
        inner.last_progress_time = SystemTime::now();
    }

    /// Update the timeout duration
    pub fn set_timeout(&self, timeout: Duration) {
        let mut inner = self.inner.write();
        let timeout = timeout.clamp(
            Duration::from_secs(MIN_SYNC_STUCK_TIMEOUT_SECS),
            Duration::from_secs(MAX_SYNC_STUCK_TIMEOUT_SECS),
        );
        debug!("Updated sync stuck timeout to {:?}", timeout);
        inner.stuck_timeout = timeout;
    }
}

impl Default for SyncProgressTracker {
    fn default() -> Self {
        Self::new()
    }
}

/// Statistics about sync progress
#[derive(Debug, Clone)]
pub struct SyncProgressStats {
    pub last_progress_height: u64,
    pub last_progress_time: SystemTime,
    pub time_since_progress: Duration,
    pub stuck_count: u64,
    pub recovery_attempts: u64,
    pub is_stuck: bool,
    pub stuck_timeout: Duration,
}
