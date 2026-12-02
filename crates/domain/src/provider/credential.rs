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

pub type ProviderCredentialSummary = ProviderCredentialMetadata;
