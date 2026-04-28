use std::path::PathBuf;

/// Standardized cache paths for the new organized cache structure
pub struct CachePaths;

impl CachePaths {
    /// Get the base cache directory
    pub fn base_dir() -> PathBuf {
        PathBuf::from("tests/cached_data")
    }

    /// Get the blocks cache directory
    pub fn blocks_dir() -> PathBuf {
        Self::base_dir().join("blocks")
    }

    /// Get the chains cache directory
    pub fn chains_dir() -> PathBuf {
        Self::base_dir().join("chains")
    }

    /// Get the transactions cache directory
    pub fn transactions_dir() -> PathBuf {
        Self::base_dir().join("transactions")
    }

    /// Get the temp cache directory
    pub fn temp_dir() -> PathBuf {
        Self::base_dir().join("temp")
    }

    /// Get path for a chain cache file
    pub fn chain_file(name: &str, num_blocks: usize, num_outputs: usize) -> PathBuf {
        Self::chains_dir().join(format!("chain_{}_{}_{}.bin", name, num_blocks, num_outputs))
    }

    /// Get path for a blocks directory
    pub fn blocks_subdir(name: &str) -> PathBuf {
        Self::blocks_dir().join(format!("blocks_{}", name))
    }

    /// Get path for a specific block file
    pub fn block_file(name: &str, block_index: usize) -> PathBuf {
        Self::blocks_subdir(name).join(format!("block_{}.bin", block_index))
    }

    /// Get path for a transactions cache file
    pub fn transactions_file(name: &str, count: usize) -> PathBuf {
        Self::transactions_dir().join(format!("transactions_{}_{}.bin", name, count))
    }

    /// Get path for a block cache file
    pub fn block_cache_file(name: &str, height: u64, num_transactions: usize) -> PathBuf {
        Self::blocks_dir().join(format!(
            "block_{}_{}_{}.bin",
            name, height, num_transactions
        ))
    }

    /// Get path for a temp cache file
    pub fn temp_file(name: &str) -> PathBuf {
        Self::temp_dir().join(format!("temp_{}.bin", name))
    }

    /// Ensure all cache directories exist
    pub fn ensure_dirs() -> std::io::Result<()> {
        std::fs::create_dir_all(Self::blocks_dir())?;
        std::fs::create_dir_all(Self::chains_dir())?;
        std::fs::create_dir_all(Self::transactions_dir())?;
        std::fs::create_dir_all(Self::temp_dir())?;
        Ok(())
    }

    /// Clear all cache data
    pub fn clear_all() -> std::io::Result<()> {
        if Self::base_dir().exists() {
            std::fs::remove_dir_all(Self::base_dir())?;
        }
        Self::ensure_dirs()
    }
}
