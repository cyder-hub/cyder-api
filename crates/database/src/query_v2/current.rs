//! Current29 persistence; historical implementations compile only for fixtures.
#[path = "v22/mod.rs"]
pub mod v22;
#[cfg(any(test, feature = "test-support"))]
pub use crate::historical_query_v2::*;
use serde::Serialize;
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestStatV2 {
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub cancelled_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProviderRuntimeV2 {
    pub provider_id: i64,
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub cancelled_count: i64,
    pub last_request_at: Option<i64>,
    pub last_error_at: Option<i64>,
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) use crate::historical_query_v2::usd;
