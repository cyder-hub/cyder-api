//! Current29 persistence; historical implementations compile only for fixtures.
#[path = "v2.rs"]
pub mod v2;
#[cfg(any(test, feature = "test-support"))]
pub use crate::historical_fx_rate::*;
