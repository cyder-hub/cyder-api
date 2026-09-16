use serde::{Deserialize, Serialize};

use crate::enums::{ProviderApiKeyMode, UpstreamProfileType};

use super::{UpstreamSource, balance::ProviderBalanceQueryConfig};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Provider {
    pub id: i64,
    pub revision: i64,
    pub provider_key: String,
    pub name: String,
    pub balance_query_config: Option<ProviderBalanceQueryConfig>,
    pub is_enabled: bool,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(rename = "credential_selection_mode")]
    pub provider_api_key_mode: ProviderApiKeyMode,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderAggregate {
    #[serde(flatten)]
    pub provider: Provider,
    pub upstream_sources: Vec<UpstreamSource>,
}

impl std::ops::Deref for ProviderAggregate {
    type Target = Provider;

    fn deref(&self) -> &Self::Target {
        &self.provider
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderSummaryItem {
    pub id: i64,
    pub provider_key: String,
    pub name: String,
    pub is_enabled: bool,
    pub source_count: i64,
    pub enabled_source_count: i64,
    pub default_source_id: Option<i64>,
    pub default_source_profile_type: Option<UpstreamProfileType>,
    pub balance_query_available: bool,
}
