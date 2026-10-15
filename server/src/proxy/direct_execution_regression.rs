//! R10.2 direct execution regression entry point.
//!
//! The previous harness persisted retired request/cost rows and therefore could
//! not exercise the current terminal graph. Current tests live in the bounded
//! R10.2 harness below and always query V17 facts after an explicit writer
//! flush.

#[path = "direct_execution_regression/r102_core.rs"]
mod r102_core;

#[path = "direct_execution_regression/images/mod.rs"]
pub(in crate::proxy) mod images;

#[path = "direct_execution_regression/phase1_sensitive_hit_only.rs"]
mod phase1_sensitive_hit_only;
