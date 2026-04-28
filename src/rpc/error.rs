// Copyright 2019-2025 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

use std::fmt::{self, Display};

use jsonrpsee::{
    core::ClientError,
    types::error::{self, ErrorCode, ErrorObjectOwned},
};

/// Trait for errors that can provide additional RPC error data
pub trait RpcErrorData {
    /// Return the error code to use in RPC responses
    fn error_code(&self) -> Option<i32> {
        None
    }

    /// Return the error message to use in RPC responses
    fn error_message(&self) -> Option<String> {
        None
    }

    /// Return additional data to include in the RPC error response
    fn error_data(&self) -> Option<serde_json::Value> {
        None
    }
}

/// An error returned _by the remote server_, not due to e.g serialization errors,
/// protocol errors, or the connection failing.
#[derive(derive_more::From, derive_more::Into, Debug, PartialEq)]
pub struct ServerError {
    inner: ErrorObjectOwned,
}

/// According to the [JSON-RPC 2.0 spec](https://www.jsonrpc.org/specification#response_object),
/// the error codes from -32000 to -32099 are reserved for implementation-defined server-errors.
/// We define them here.
pub(crate) mod implementation_defined_errors {
    /// This error indicates that the method is not supported by the current version of the
    /// blockchain node. Note that it's not the same as not found, as we are explicitly not
    /// supporting it, e.g., because it's deprecated.
    pub(crate) const UNSUPPORTED_METHOD: i32 = -32001;
}

impl ServerError {
    pub fn new(
        code: i32,
        message: impl Display,
        data: impl Into<Option<serde_json::Value>>,
    ) -> Self {
        Self {
            inner: ErrorObjectOwned::owned(code, message.to_string(), data.into()),
        }
    }
    pub fn message(&self) -> &str {
        self.inner.message()
    }
    pub fn known_code(&self) -> ErrorCode {
        self.inner.code().into()
    }
    /// We are only including this method to get the JSON Schemas for our OpenRPC
    /// machinery
    pub fn stubbed_for_openrpc() -> Self {
        Self::new(
            4528,
            "unimplemented",
            Some("This method is stubbed for OpenRPC schema generation".into()),
        )
    }

    pub fn unsupported_method() -> Self {
        Self::new(
            implementation_defined_errors::UNSUPPORTED_METHOD,
            "unsupported method",
            Some(
                "This method is not supported by the current version of the blockchain node".into(),
            ),
        )
    }
}

impl<E: std::error::Error + RpcErrorData + 'static> From<E> for ServerError {
    fn from(error: E) -> Self {
        let code = error.error_code().unwrap_or(error::INTERNAL_ERROR_CODE);
        let message = error.error_message().unwrap_or_else(|| error.to_string());
        let data = error.error_data();

        Self::new(code, message, data)
    }
}

// Default implementation for anyhow::Error to handle downcasting once
impl From<anyhow::Error> for ServerError {
    fn from(error: anyhow::Error) -> Self {
        // Default fallback
        Self::internal_error(error.to_string(), None)
    }
}

impl Display for ServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON-RPC error:\n")?;
        f.write_fmt(format_args!("\tcode: {}\n", self.inner.code()))?;
        f.write_fmt(format_args!("\tmessage: {}\n", self.inner.message()))?;
        if let Some(data) = self.inner.data() {
            f.write_fmt(format_args!("\tdata: {}\n", data))?
        }
        Ok(())
    }
}

impl std::error::Error for ServerError {}

macro_rules! ctor {
    ($($ctor:ident { $code:expr })*) => {
        $(
            impl ServerError {
                pub fn $ctor(message: impl Display, data: impl Into<Option<serde_json::Value>>) -> Self {
                    Self::new($code, message, data)
                }
            }
        )*
    }
}

ctor! {
    parse_error { error::PARSE_ERROR_CODE }
    internal_error { error::INTERNAL_ERROR_CODE }
    invalid_params { error::INVALID_PARAMS_CODE }
    method_not_found { error::METHOD_NOT_FOUND_CODE }
}

macro_rules! from2internal {
    ($($ty:ty),* $(,)?) => {
        $(
            impl From<$ty> for ServerError {
                fn from(it: $ty) -> Self {
                    Self::internal_error(it, None)
                }
            }
        )*
    };
}

// Error mapping: Categorize errors appropriately instead of mapping everything to internal error
//
// Internal errors (server-side issues):
from2internal! {
    std::io::Error,                             // I/O operations failed
    std::time::SystemTimeError,                 // System time issues
    tokio::task::JoinError,                     // Task execution failed
    flume::RecvError,                           // Channel receive failed
    futures::channel::oneshot::Canceled,        // Oneshot channel canceled
}

impl From<String> for ServerError {
    fn from(s: String) -> Self {
        Self::internal_error(s, None)
    }
}

impl From<base64::DecodeError> for ServerError {
    fn from(e: base64::DecodeError) -> Self {
        // Base64 decode errors are typically from invalid user input
        Self::invalid_params(format!("Invalid base64 encoding: {}", e), None)
    }
}

impl From<cid::multibase::Error> for ServerError {
    fn from(e: cid::multibase::Error) -> Self {
        // Multibase errors are typically from invalid user input
        Self::invalid_params(format!("Invalid multibase encoding: {}", e), None)
    }
}

impl From<serde_json::Error> for ServerError {
    fn from(e: serde_json::Error) -> Self {
        // JSON errors during parsing should be parse errors
        // JSON errors during serialization are internal errors
        if e.is_syntax() || e.is_data() {
            Self::parse_error(format!("JSON parse error: {}", e), None)
        } else {
            Self::internal_error(format!("JSON serialization error: {}", e), None)
        }
    }
}

impl From<jsonwebtoken::errors::Error> for ServerError {
    fn from(e: jsonwebtoken::errors::Error) -> Self {
        use jsonwebtoken::errors::ErrorKind;
        match e.kind() {
            ErrorKind::InvalidToken
            | ErrorKind::InvalidSignature
            | ErrorKind::ExpiredSignature
            | ErrorKind::InvalidIssuer
            | ErrorKind::InvalidAudience
            | ErrorKind::InvalidSubject => {
                // Token validation failures are invalid parameters
                Self::invalid_params(format!("JWT validation failed: {}", e), None)
            }
            _ => {
                // Other JWT errors are internal (e.g., crypto failures)
                Self::internal_error(format!("JWT processing error: {}", e), None)
            }
        }
    }
}

impl From<jsonrpsee::core::client::error::Error> for ServerError {
    fn from(e: jsonrpsee::core::client::error::Error) -> Self {
        // Forward client errors as internal errors
        // In a real implementation, we might want to inspect the error type
        Self::internal_error(format!("RPC client error: {}", e), None)
    }
}

impl From<ServerError> for ClientError {
    fn from(value: ServerError) -> Self {
        Self::Call(value.inner)
    }
}

impl<T> From<flume::SendError<T>> for ServerError {
    fn from(e: flume::SendError<T>) -> Self {
        Self::internal_error(e, None)
    }
}

impl<T> From<tokio::sync::mpsc::error::SendError<T>> for ServerError {
    fn from(e: tokio::sync::mpsc::error::SendError<T>) -> Self {
        Self::internal_error(e, None)
    }
}
