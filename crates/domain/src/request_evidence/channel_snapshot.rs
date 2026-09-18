//! Frozen selected-API and redacted credential identities, never live configuration.

use serde::{Deserialize, Serialize};

use crate::{
    channel::{ChannelCredentialForm, FrozenChannelApiIdentity},
    provider::ProviderCredentialSummary,
};

use super::shared::{invalid, validate_non_empty, validate_positive};
use super::{FrozenRequestPatchSnapshot, RequestRecordValidationError};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelApiSelectionReason {
    OnlyLegalApi,
    LowestLoss,
    ProtocolMatch,
    ChannelDefault,
}

impl ChannelApiSelectionReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OnlyLegalApi => "ONLY_LEGAL_API",
            Self::LowestLoss => "LOWEST_LOSS",
            Self::ProtocolMatch => "PROTOCOL_MATCH",
            Self::ChannelDefault => "CHANNEL_DEFAULT",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProviderCredentialSnapshot {
    id: i64,
    credential_form: ChannelCredentialForm,
    key_prefix: String,
    key_last4: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SelectedChannelApiSnapshot {
    identity: FrozenChannelApiIdentity,
    selection_reason: ChannelApiSelectionReason,
    provider_credential: Option<ProviderCredentialSnapshot>,
    request_patch: Option<FrozenRequestPatchSnapshot>,
}

impl SelectedChannelApiSnapshot {
    /// Optional identities describe planning failures, not anonymous dispatch.
    pub fn try_new(
        identity: FrozenChannelApiIdentity,
        selection_reason: ChannelApiSelectionReason,
        credential: Option<&ProviderCredentialSummary>,
        request_patch: Option<FrozenRequestPatchSnapshot>,
    ) -> Result<Self, RequestRecordValidationError> {
        if selection_reason == ChannelApiSelectionReason::ChannelDefault
            && !identity
                .api()
                .definition()
                .map_err(|_| invalid("target.selection_reason", "requires a declared API"))?
                .is_default_generation
        {
            return Err(invalid(
                "target.selection_reason",
                "CHANNEL_DEFAULT must identify the code-owned default generation API",
            ));
        }
        let provider_credential = credential
            .map(|credential| {
                validate_positive("target.provider_credential.id", credential.id)?;
                if credential.provider_id != identity.provider_id()
                    || !credential.is_enabled
                    || identity
                        .api()
                        .channel_type
                        .definition()
                        .validate_credential(credential.credential_form)
                        .is_err()
                {
                    return Err(invalid(
                        "target.provider_credential",
                        "must be enabled and applicable to the frozen instance",
                    ));
                }
                validate_non_empty(
                    "target.provider_credential.key_prefix",
                    &credential.key_prefix,
                )?;
                validate_non_empty(
                    "target.provider_credential.key_last4",
                    &credential.key_last4,
                )?;
                if credential.key_prefix.chars().count() > 16
                    || credential.key_last4.chars().count() > 4
                    || credential
                        .key_prefix
                        .chars()
                        .chain(credential.key_last4.chars())
                        .any(char::is_control)
                {
                    return Err(invalid(
                        "target.provider_credential",
                        "must contain bounded redacted credential metadata",
                    ));
                }
                Ok(ProviderCredentialSnapshot {
                    id: credential.id,
                    credential_form: credential.credential_form,
                    key_prefix: credential.key_prefix.clone(),
                    key_last4: credential.key_last4.clone(),
                })
            })
            .transpose()?;
        if let Some(patch) = &request_patch {
            if !identity.request_contract().accepts_patch()
                || patch.provider_id() != identity.provider_id()
                || patch.model_id() != identity.model_id()
                || patch.request_contract() != identity.request_contract()
            {
                return Err(invalid(
                    "target.request_patch",
                    "must belong to the frozen target and request contract",
                ));
            }
        }
        Ok(Self {
            identity,
            selection_reason,
            provider_credential,
            request_patch,
        })
    }

    pub const fn identity(&self) -> FrozenChannelApiIdentity {
        self.identity
    }
    pub const fn selection_reason(&self) -> ChannelApiSelectionReason {
        self.selection_reason
    }
    pub fn provider_credential(&self) -> Option<&ProviderCredentialSnapshot> {
        self.provider_credential.as_ref()
    }
    pub fn request_patch(&self) -> Option<&FrozenRequestPatchSnapshot> {
        self.request_patch.as_ref()
    }
}

impl ProviderCredentialSnapshot {
    pub const fn id(&self) -> i64 {
        self.id
    }
    pub const fn credential_form(&self) -> ChannelCredentialForm {
        self.credential_form
    }
    pub fn key_prefix(&self) -> &str {
        &self.key_prefix
    }
    pub fn key_last4(&self) -> &str {
        &self.key_last4
    }
}
