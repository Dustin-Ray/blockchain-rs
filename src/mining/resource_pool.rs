//! Generic resource pooling for proof-of-work algorithms
//!
//! This module provides a generic trait for PoW algorithms to implement
//! their own resource pooling strategies for optimal performance.

use std::any::Any;
use std::sync::Arc;

/// Generic trait for PoW resource management
/// Each PoW algorithm can implement this to manage its own expensive resources
pub trait PoWResourcePool: Send + Sync + 'static {
    /// The type of resource this pool manages (e.g., PoW VMs, GPU contexts, etc.)
    type Resource: Send + Sync;

    /// Acquire a resource for validation operations
    fn acquire_validation_resource(&self, key: &[u8]) -> Result<Self::Resource, String>;

    /// Acquire a resource for mining operations (may be more optimized than validation)
    fn acquire_mining_resource(&self, key: &[u8]) -> Result<Self::Resource, String>;

    /// Return statistics about the pool for monitoring
    fn stats(&self) -> PoWResourceStats;

    /// Clear all cached resources (for testing or memory pressure)
    fn clear(&self);
}

/// Statistics for monitoring resource pool performance
#[derive(Debug, Clone, Default)]
pub struct PoWResourceStats {
    pub validation_hits: u64,
    pub validation_misses: u64,
    pub mining_hits: u64,
    pub mining_misses: u64,
    pub resources_cached: usize,
    pub cache_keys: usize,
}

impl std::fmt::Display for PoWResourceStats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "PoW Resource Pool: val_hits={}, val_misses={}, mining_hits={}, mining_misses={}, resources={}, keys={}",
            self.validation_hits, self.validation_misses, self.mining_hits, self.mining_misses,
            self.resources_cached, self.cache_keys
        )
    }
}

/// Registry for PoW algorithms to register their resource pools
/// This allows different algorithms to use different optimization strategies
pub struct PoWResourceRegistry {
    pools: std::collections::HashMap<&'static str, Arc<dyn Any + Send + Sync>>,
}

impl PoWResourceRegistry {
    /// Create a new resource registry
    pub fn new() -> Self {
        Self {
            pools: std::collections::HashMap::new(),
        }
    }

    /// Register a resource pool for a specific PoW algorithm
    pub fn register_pool<P: PoWResourcePool>(
        &mut self,
        algorithm_name: &'static str,
        pool: Arc<P>,
    ) {
        self.pools
            .insert(algorithm_name, pool as Arc<dyn Any + Send + Sync>);
    }

    /// Get a resource pool for a specific algorithm
    pub fn get_pool<P: PoWResourcePool>(&self, algorithm_name: &str) -> Option<Arc<P>> {
        self.pools.get(algorithm_name)?.clone().downcast::<P>().ok()
    }
}

impl Default for PoWResourceRegistry {
    fn default() -> Self {
        Self::new()
    }
}

use once_cell::sync::Lazy;

/// Global registry instance (optional - algorithms can also manage resources internally)
static RESOURCE_REGISTRY: Lazy<std::sync::Mutex<PoWResourceRegistry>> =
    Lazy::new(|| std::sync::Mutex::new(PoWResourceRegistry::new()));

/// Get the global resource registry
pub fn global_resource_registry() -> &'static std::sync::Mutex<PoWResourceRegistry> {
    &RESOURCE_REGISTRY
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockResource {
        value: u32,
    }

    struct MockPoWPool {
        counter: std::sync::atomic::AtomicU32,
    }

    impl PoWResourcePool for MockPoWPool {
        type Resource = MockResource;

        fn acquire_validation_resource(&self, _key: &[u8]) -> Result<Self::Resource, String> {
            let value = self
                .counter
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(MockResource { value })
        }

        fn acquire_mining_resource(&self, _key: &[u8]) -> Result<Self::Resource, String> {
            let value = self
                .counter
                .fetch_add(10, std::sync::atomic::Ordering::SeqCst);
            Ok(MockResource { value })
        }

        fn stats(&self) -> PoWResourceStats {
            PoWResourceStats::default()
        }

        fn clear(&self) {
            self.counter.store(0, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[test]
    fn test_resource_pool_trait() {
        let pool = MockPoWPool {
            counter: std::sync::atomic::AtomicU32::new(0),
        };

        // fetch_add returns the OLD value before incrementing
        let resource1 = pool.acquire_validation_resource(b"test").unwrap();
        assert_eq!(resource1.value, 0); // Returns 0, counter becomes 1

        let resource2 = pool.acquire_mining_resource(b"test").unwrap();
        assert_eq!(resource2.value, 1); // Returns 1, counter becomes 11

        pool.clear();
        let resource3 = pool.acquire_validation_resource(b"test").unwrap();
        assert_eq!(resource3.value, 0); // Counter reset to 0
    }

    #[test]
    fn test_resource_registry() {
        let mut registry = PoWResourceRegistry::new();
        let pool = Arc::new(MockPoWPool {
            counter: std::sync::atomic::AtomicU32::new(42),
        });

        registry.register_pool("mock", pool);

        let retrieved_pool: Arc<MockPoWPool> = registry.get_pool("mock").unwrap();
        let resource = retrieved_pool.acquire_validation_resource(b"test").unwrap();
        assert_eq!(resource.value, 42);
    }
}
