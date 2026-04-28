// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT
//! Events in the sync state machine

use crate::core::blockchain::Block;
use std::sync::Arc;

pub enum SyncEvent {
    NewFullBlocks(Vec<Arc<Block>>),
    BadBlock(Arc<Block>, String),
    ValidatedBlock(Arc<Block>),
    FetchFailed(Vec<u8>, u64), // (block_hash, height)
}
