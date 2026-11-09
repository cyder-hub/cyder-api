//! direct execution regression entry point.
//!
//! The previous harness persisted retired request/cost rows and therefore could
//! not exercise the current terminal graph. Current tests live in the bounded
//! harness below and always query facts after an explicit writer
//! flush.

#[path = "direct_execution_regression/execution_contracts.rs"]
mod execution_contracts;

#[path = "direct_execution_regression/images/mod.rs"]
pub(in crate::proxy) mod images;

#[path = "direct_execution_regression/sensitive_hit_only.rs"]
mod sensitive_hit_only;
