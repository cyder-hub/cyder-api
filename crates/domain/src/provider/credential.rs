use crate::channel::ChannelCredentialForm;
use serde::{Deserialize, Serialize};

/// Current credential metadata. Secret material never belongs to this DTO.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderCredentialMetadata {
    pub id: i64,
    pub provider_id: i64,
    pub credential_form: ChannelCredentialForm,
    pub description: Option<String>,
    pub key_mask: String,
    pub revision: i64,
    pub is_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoricalProviderCredentialSummary {
    pub id: i64,
    pub provider_id: i64,
    pub credential_form: ChannelCredentialForm,
    pub description: Option<String>,
    pub key_prefix: String,
    pub key_last4: String,
    pub is_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

pub type ProviderCredentialSummary = ProviderCredentialMetadata;

/// Capture current metadata; explicit archived display inputs remain a test boundary.
pub trait FrozenProviderCredentialSource {
    fn current(&self) -> Option<&ProviderCredentialMetadata> {
        None
    }
    fn historical_v13(&self) -> Option<&HistoricalProviderCredentialSummary>;
}
impl FrozenProviderCredentialSource for HistoricalProviderCredentialSummary {
    fn historical_v13(&self) -> Option<&HistoricalProviderCredentialSummary> {
        Some(self)
    }
}
impl FrozenProviderCredentialSource for ProviderCredentialMetadata {
    fn current(&self) -> Option<&ProviderCredentialMetadata> {
        Some(self)
    }
    fn historical_v13(&self) -> Option<&HistoricalProviderCredentialSummary> {
        None
    }
}
