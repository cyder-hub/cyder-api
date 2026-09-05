use serde::{Deserialize, Serialize};

use super::{
    V1CostConfigurationModule, V1DownstreamApiKeyModule, V1LogicalModelModule,
    V1PhysicalModelModule, V1ProviderConnectivityModule, V1RequestPatchModule,
};

pub const CONTAINER_VERSION: u16 = 1;
pub const RESOURCE_SCHEMA_VERSION: u16 = 1;
pub const MAX_METADATA_BYTES: usize = 64 * 1024;
pub const MAX_PACKAGE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_RESOURCE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_MANIFEST_COUNT: usize = 100_000;

/// Fixed outer/inner module names.  The order is validated independently from
/// JSON array order so a future refactor cannot silently change the contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum V1ModuleKind {
    ProviderConnectivity,
    PhysicalModel,
    LogicalModel,
    RequestPatch,
    CostConfiguration,
    DownstreamApiKey,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1ManifestModules {
    pub provider_connectivity: V1ProviderConnectivityModule,
    pub physical_model: V1PhysicalModelModule,
    pub logical_model: V1LogicalModelModule,
    pub request_patch: V1RequestPatchModule,
    pub cost_configuration: V1CostConfigurationModule,
    pub downstream_api_key: V1DownstreamApiKeyModule,
}

/// The encrypted resource plaintext.  It intentionally contains semantic
/// aggregates rather than one object per current database table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1Manifest {
    pub container_version: u16,
    pub resource_schema_version: u16,
    pub manifest_id: String,
    pub exported_at: i64,
    pub modules: V1ManifestModules,
}

impl V1Manifest {
    pub fn new(manifest_id: String, exported_at: i64, modules: V1ManifestModules) -> Self {
        Self {
            container_version: CONTAINER_VERSION,
            resource_schema_version: RESOURCE_SCHEMA_VERSION,
            manifest_id,
            exported_at,
            modules,
        }
    }
}

pub fn canonical_json_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(value)
}
