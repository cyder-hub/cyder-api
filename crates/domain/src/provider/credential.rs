use crate::channel::ChannelCredentialForm;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderCredentialSummary {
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
