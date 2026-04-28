// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

use crate::for_each_rpc_method;
use crate::rpc::reflect::ApiPaths;
use ahash::{HashMap, HashSet};
use futures::{future::BoxFuture, FutureExt};
use jsonrpsee::server::middleware::rpc::RpcServiceT;
use jsonrpsee::types::ErrorObject;
use jsonrpsee::MethodResponse;
use once_cell::sync::Lazy;
use tower::Layer;

static VERSION_METHODS_MAPPINGS: Lazy<HashMap<ApiPaths, HashSet<&'static str>>> = Lazy::new(|| {
    let mut map = HashMap::default();
    for version in [ApiPaths::V0, ApiPaths::V1, ApiPaths::V2] {
        let supported = HashSet::default();
        {
            #[allow(unused_macros)]
            macro_rules! insert {
                ($ty:ty) => {
                    if <$ty>::API_PATHS.contains(version) {
                        supported.insert(<$ty>::NAME);
                        if let Some(alias) = <$ty>::NAME_ALIAS {
                            supported.insert(alias);
                        }
                    }
                };
            }
            for_each_rpc_method!(insert);
        }

        map.insert(version, supported);
    }

    map
});

/// JSON-RPC middleware layer for segregating RPC methods by the versions they support.
#[derive(Clone, Default)]
pub(super) struct SegregationLayer;

impl<S> Layer<S> for SegregationLayer {
    type Service = SegregationService<S>;

    fn layer(&self, service: S) -> Self::Service {
        SegregationService { service }
    }
}

#[derive(Clone)]
pub(super) struct SegregationService<S> {
    service: S,
}

impl<'a, S> RpcServiceT<'a> for SegregationService<S>
where
    S: RpcServiceT<'a> + Send + Sync + Clone + 'static,
{
    type Future = BoxFuture<'a, MethodResponse>;

    fn call(&self, req: jsonrpsee::types::Request<'a>) -> Self::Future {
        let path = req.extensions().get::<ApiPaths>();
        let method_name = req.method_name();

        // Debug logging for RPC method calls
        tracing::debug!("RPC call: method='{}', path={:?}", method_name, path);

        // Allow mining and chain methods to pass through regardless of version
        let is_allowed_method = method_name == "mining_getWork"
            || method_name == "mining_submitBlock"
            || method_name == "chain_get_tip"
            || method_name == "chain_get_block_by_height"
            || method_name == "chain_get_block_by_hash"
            || method_name == "chain_get_transaction"
            || method_name == "get_total_utxo_value"  // UTXO total value
            || method_name == "get_utxo_count"        // UTXO count for integrity checking
            || method_name == "get_utxo_keys"         // All UTXO keys for deep validation
            || method_name == "verify_utxo"           // Verify specific UTXO exists
            || method_name == "get_utxos_by_pubkey_hash" // Get UTXOs for specific address
            || method_name == "getrawmempool"         // Explicitly allow getrawmempool
            || method_name == "getmempoolinfo"        // Explicitly allow getmempoolinfo
            || method_name == "getmempoolentry"       // Explicitly allow getmempoolentry
            || method_name == "mempool_submit_transaction"
            || method_name == "mempool_get_stats"
            || method_name == "submitrawtransaction"
            || method_name == "testmempoolaccept"
            || method_name == "getnetworkinfo"        // Network information
            || method_name == "getpeerinfo"; // Peer information

        let supported = if is_allowed_method {
            true
        } else {
            path.and_then(|p| VERSION_METHODS_MAPPINGS.get(p))
                .map(|set| set.contains(method_name))
                .unwrap_or(false)
        };

        let service = self.service.clone();
        async move {
            if supported {
                service.call(req).await
            } else {
                MethodResponse::error(
                    req.id(),
                    ErrorObject::borrowed(
                        http::StatusCode::NOT_FOUND.as_u16() as _,
                        "Not Found",
                        None,
                    ),
                )
            }
        }
        .boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_version_methods_mappings() {
        assert!(!VERSION_METHODS_MAPPINGS.is_empty());
    }
}
