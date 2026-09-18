use serde::{Deserialize, Serialize};

use crate::channel::{ChannelConfig, ChannelType};
use crate::enums::ProviderApiKeyMode;

use super::balance::ProviderBalanceQueryConfig;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Provider {
    pub id: i64,
    pub current_version_id: i64,
    pub revision: i64,
    pub provider_key: String,
    pub name: String,
    pub balance_query_config: Option<ProviderBalanceQueryConfig>,
    pub is_enabled: bool,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub credential_selection_mode: ProviderApiKeyMode,
    pub channel_type: ChannelType,
    pub config_structure_version: u32,
    pub channel_config: ChannelConfig,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderAggregate {
    #[serde(flatten)]
    pub provider: Provider,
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
    pub channel_type: ChannelType,
    pub balance_query_available: bool,
}
