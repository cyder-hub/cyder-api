//! Trusted, price-independent Usage V2 facts.
//!
//! Provider-wire decoding lives in `cyder-transform`; the domain exposes only
//! the typed, bounded facts that may be persisted, rated, and audited.

pub mod v2;
pub mod v22;
pub mod v24;
