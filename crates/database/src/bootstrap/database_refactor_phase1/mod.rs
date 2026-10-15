//! Synchronous, transaction-owned preparation for the approved 27 -> 28 change.
mod catalog;
pub(crate) mod convert;
pub(crate) mod postgres;
mod postgres_catalog;
pub(crate) mod prepare;
mod preservation;
pub(crate) mod schema_contract;
pub(crate) mod source;
pub(crate) mod sqlite;
mod sqlite_catalog;
mod staging;
