//! Shared container definitions and limits for Portable Config.
//!
//! These definitions are independent of any specific Resource schema version
//! and belong to the outer package / container contract.

use serde::{Deserialize, Serialize};

/// The container package version. Currently fixed to 1 (`CYDERPC1`).
pub const CONTAINER_VERSION: u16 = 1;

/// Maximum size of the outer unencrypted metadata header JSON in bytes (64 KiB).
pub const MAX_METADATA_BYTES: usize = 64 * 1024;

/// Maximum size of the entire raw package bytes (32 MiB).
pub const MAX_PACKAGE_BYTES: usize = 32 * 1024 * 1024;

/// Maximum size of the decrypted resource plaintext bytes (32 MiB).
pub const MAX_RESOURCE_BYTES: usize = 32 * 1024 * 1024;

/// Maximum count of items across all modules in a manifest.
pub const MAX_MANIFEST_COUNT: usize = 100_000;

/// The exact number of modules in the container wire contract.
pub const MODULE_COUNT: usize = 6;

/// Fixed outer/inner module kinds. The ordering in [`MODULE_ORDER`] is strictly
/// defined and validated so a refactor cannot silently change the wire contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PortableModuleKind {
    ProviderConnectivity,
    PhysicalModel,
    LogicalModel,
    RequestPatch,
    CostConfiguration,
    DownstreamApiKey,
}

/// The fixed module order used by both metadata and the encrypted manifest.
pub const MODULE_ORDER: [PortableModuleKind; MODULE_COUNT] = [
    PortableModuleKind::ProviderConnectivity,
    PortableModuleKind::PhysicalModel,
    PortableModuleKind::LogicalModel,
    PortableModuleKind::RequestPatch,
    PortableModuleKind::CostConfiguration,
    PortableModuleKind::DownstreamApiKey,
];

/// Encodes a value into canonical JSON bytes.
pub fn canonical_json_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(value)
}
