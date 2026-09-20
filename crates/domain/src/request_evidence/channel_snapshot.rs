//! Frozen selected-API and redacted credential identities, never live configuration.

use serde::{Deserialize, Serialize};

use crate::{
    channel::{ChannelCredentialForm, FrozenChannelApiIdentity},
    provider::ProviderCredentialSummary,
};

use super::shared::{invalid, validate_non_empty, validate_positive};
use super::{
    FrozenGenerationApiPolicy, FrozenGenerationSelection, FrozenRequestPatchSnapshot,
    GenerationSelectionReason, RequestRecordValidationError,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelApiSelectionReason {
    OnlyLegalApi,
    LowestLoss,
    ProtocolMatch,
    ChannelDefault,
    InstanceDefault,
    RemainingLowestLoss,
    RemainingPriority,
}

impl ChannelApiSelectionReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OnlyLegalApi => "ONLY_LEGAL_API",
            Self::LowestLoss => "LOWEST_LOSS",
            Self::ProtocolMatch => "PROTOCOL_MATCH",
            Self::ChannelDefault => "CHANNEL_DEFAULT",
            Self::InstanceDefault => "INSTANCE_DEFAULT",
            Self::RemainingLowestLoss => "REMAINING_LOWEST_LOSS",
            Self::RemainingPriority => "REMAINING_PRIORITY",
        }
    }
}

impl From<GenerationSelectionReason> for ChannelApiSelectionReason {
    fn from(value: GenerationSelectionReason) -> Self {
        match value {
            GenerationSelectionReason::ProtocolMatch => Self::ProtocolMatch,
            GenerationSelectionReason::InstanceDefault => Self::InstanceDefault,
            GenerationSelectionReason::RemainingLowestLoss => Self::RemainingLowestLoss,
            GenerationSelectionReason::RemainingPriority => Self::RemainingPriority,
        }
    }
}

impl TryFrom<ChannelApiSelectionReason> for GenerationSelectionReason {
    type Error = RequestRecordValidationError;
    fn try_from(value: ChannelApiSelectionReason) -> Result<Self, Self::Error> {
        match value {
            ChannelApiSelectionReason::ProtocolMatch => Ok(Self::ProtocolMatch),
            ChannelApiSelectionReason::InstanceDefault => Ok(Self::InstanceDefault),
            ChannelApiSelectionReason::RemainingLowestLoss => Ok(Self::RemainingLowestLoss),
            ChannelApiSelectionReason::RemainingPriority => Ok(Self::RemainingPriority),
            _ => Err(invalid(
                "target.selection_reason",
                "requires a current generation reason",
            )),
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
    generation_api_policy: Option<FrozenGenerationApiPolicy>,
    generation_selection: Option<FrozenGenerationSelection>,
}

impl SelectedChannelApiSnapshot {
    /// Optional identities describe planning failures, not anonymous dispatch.
    pub fn try_new(
        identity: FrozenChannelApiIdentity,
        selection_reason: ChannelApiSelectionReason,
        credential: Option<&ProviderCredentialSummary>,
        request_patch: Option<FrozenRequestPatchSnapshot>,
    ) -> Result<Self, RequestRecordValidationError> {
        let rules = identity
            .rules_definition()
            .map_err(|_| invalid("target.channel_api", "requires supported frozen rules"))?;
        if identity.rules_version() == crate::channel::HISTORICAL_CHANNEL_RULES_V1
            && !matches!(
                selection_reason,
                ChannelApiSelectionReason::OnlyLegalApi
                    | ChannelApiSelectionReason::LowestLoss
                    | ChannelApiSelectionReason::ProtocolMatch
                    | ChannelApiSelectionReason::ChannelDefault
            )
        {
            return Err(invalid(
                "target.selection_reason",
                "historical V1 requires its frozen selection reason set",
            ));
        }
        if selection_reason == ChannelApiSelectionReason::ChannelDefault
            && identity.api().api_id != rules.initial_default_api()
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
                    || rules.credential_form() != credential.credential_form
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
            generation_api_policy: None,
            generation_selection: None,
        })
    }

    /// Current admission requires a policy for every API and a complete proof
    /// for generation. Legacy construction remains readable but cannot be
    /// admitted to a sealed Evidence V17 payload.
    pub fn try_new_current(
        identity: FrozenChannelApiIdentity,
        selection_reason: ChannelApiSelectionReason,
        credential: Option<&ProviderCredentialSummary>,
        request_patch: Option<FrozenRequestPatchSnapshot>,
        policy: FrozenGenerationApiPolicy,
        selection: Option<FrozenGenerationSelection>,
    ) -> Result<Self, RequestRecordValidationError> {
        Self::try_new_current_for_operation(
            identity,
            crate::enums::RequestOperation::Conversation,
            selection_reason,
            credential,
            request_patch,
            policy,
            selection,
        )
    }

    /// Freeze a current selected API using the admitted business operation.
    /// This is required when an Images operation deliberately executes through
    /// GenerateContent: the wire contract is generation-capable, while the
    /// request is not part of generation API candidate selection.
    pub fn try_new_current_for_operation(
        identity: FrozenChannelApiIdentity,
        operation: crate::enums::RequestOperation,
        selection_reason: ChannelApiSelectionReason,
        credential: Option<&ProviderCredentialSummary>,
        request_patch: Option<FrozenRequestPatchSnapshot>,
        policy: FrozenGenerationApiPolicy,
        selection: Option<FrozenGenerationSelection>,
    ) -> Result<Self, RequestRecordValidationError> {
        policy.validate_target(identity).map_err(|_| {
            invalid(
                "target.generation_api_policy",
                "must match the frozen provider version and rules",
            )
        })?;
        if matches!(operation, crate::enums::RequestOperation::Conversation) {
            let selection = selection.as_ref().ok_or_else(|| {
                invalid("target.generation_selection", "is required for generation")
            })?;
            if selection.policy() != &policy {
                return Err(invalid(
                    "target.generation_selection",
                    "must use the frozen instance policy",
                ));
            }
            selection
                .validate_target(
                    identity,
                    selection.downstream_protocol(),
                    selection_reason.try_into()?,
                )
                .map_err(|_| {
                    invalid(
                        "target.generation_selection",
                        "must match the selected identity and reason",
                    )
                })?;
        } else if selection.is_some() || selection_reason != ChannelApiSelectionReason::OnlyLegalApi
        {
            return Err(invalid(
                "target.generation_selection",
                "utility selection requires ONLY_LEGAL_API without a generation proof",
            ));
        }
        let mut value = Self::try_new(identity, selection_reason, credential, request_patch)?;
        value.generation_api_policy = Some(policy);
        value.generation_selection = selection;
        Ok(value)
    }

    pub fn generation_api_policy(&self) -> Option<&FrozenGenerationApiPolicy> {
        self.generation_api_policy.as_ref()
    }
    pub fn generation_selection(&self) -> Option<&FrozenGenerationSelection> {
        self.generation_selection.as_ref()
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

    /// Synthetic selection input for existing test fixtures. Other APIs are
    /// explicitly semantically ineligible; production planners must capture
    /// the actual per-candidate assessment instead.
    #[cfg(any(test, feature = "test-support"))]
    pub fn current_for_test(
        identity: FrozenChannelApiIdentity,
        downstream_protocol: crate::enums::DownstreamProtocol,
        credential: Option<&ProviderCredentialSummary>,
        request_patch: Option<FrozenRequestPatchSnapshot>,
    ) -> Result<Self, RequestRecordValidationError> {
        Self::current_with_policy_for_test(
            identity,
            downstream_protocol,
            credential,
            request_patch,
            crate::channel::GenerationApiPolicy::initial(identity.api().channel_type),
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn current_with_policy_for_test(
        identity: FrozenChannelApiIdentity,
        downstream_protocol: crate::enums::DownstreamProtocol,
        credential: Option<&ProviderCredentialSummary>,
        request_patch: Option<FrozenRequestPatchSnapshot>,
        policy: crate::channel::GenerationApiPolicy,
    ) -> Result<Self, RequestRecordValidationError> {
        use super::{
            GenerationCandidateDisposition as D, GenerationCandidateEvidence,
            GenerationCandidateExclusion, GenerationCandidateLoss,
        };
        let channel = identity.api().channel_type;
        let generation = identity
            .request_contract()
            .implemented_operations()
            .contains(&crate::enums::RequestOperation::Conversation);
        let policy = FrozenGenerationApiPolicy::capture(
            identity.provider_id(),
            identity.provider_version_id(),
            channel,
            policy,
        )
        .map_err(|_| invalid("target.policy", "test owner must be valid"))?;
        let selection = if generation {
            let candidates = channel
                .generation_api_priority()
                .iter()
                .map(|&api_id| GenerationCandidateEvidence {
                    api_id,
                    disposition: if policy.policy().disabled_apis().contains(&api_id) {
                        D::Excluded {
                            reason: GenerationCandidateExclusion::Disabled,
                        }
                    } else if api_id == identity.api().api_id {
                        D::Eligible {
                            loss: GenerationCandidateLoss::Lossless,
                        }
                    } else {
                        D::Excluded {
                            reason: GenerationCandidateExclusion::SemanticRejected,
                        }
                    },
                })
                .collect();
            Some(
                FrozenGenerationSelection::try_new(
                    policy.clone(),
                    identity.model_id(),
                    identity.model_version_id(),
                    downstream_protocol,
                    candidates,
                )
                .map_err(|_| {
                    invalid("target.selection", "test candidate selection must be legal")
                })?,
            )
        } else {
            None
        };
        let reason = selection
            .as_ref()
            .map_or(ChannelApiSelectionReason::OnlyLegalApi, |proof| {
                proof.selection_reason().into()
            });
        Self::try_new_current(
            identity,
            reason,
            credential,
            request_patch,
            policy,
            selection,
        )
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{channel::*, enums::DownstreamProtocol, request_evidence::*};

    #[test]
    fn current_snapshot_rejects_a_different_policy_even_when_it_would_select_the_same_api() {
        let identity = FrozenChannelApiIdentity::try_new_current(FrozenChannelApiIdentityInput {
            provider_id: 1,
            provider_version_id: 11,
            model_id: 2,
            model_version_id: 22,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ChatCompletions,
            },
            request_contract: ApiRequestContractId::ChatCompletions,
            rules_version: CHANNEL_RULES_VERSION,
        })
        .unwrap();
        let policy = FrozenGenerationApiPolicy::capture(
            1,
            11,
            ChannelType::Openai,
            GenerationApiPolicy::initial(ChannelType::Openai),
        )
        .unwrap();
        let selection = FrozenGenerationSelection::try_new(
            policy.clone(),
            2,
            22,
            DownstreamProtocol::Openai,
            [ChannelApiId::Responses, ChannelApiId::ChatCompletions]
                .into_iter()
                .map(|api_id| GenerationCandidateEvidence {
                    api_id,
                    disposition: GenerationCandidateDisposition::Eligible {
                        loss: GenerationCandidateLoss::Lossless,
                    },
                })
                .collect(),
        )
        .unwrap();
        assert!(
            SelectedChannelApiSnapshot::try_new_current(
                identity,
                ChannelApiSelectionReason::ProtocolMatch,
                None,
                None,
                policy,
                Some(selection.clone())
            )
            .is_ok()
        );
        let different = FrozenGenerationApiPolicy::capture(
            1,
            11,
            ChannelType::Openai,
            GenerationApiPolicy::try_new(ChannelType::Openai, ChannelApiId::ChatCompletions, [])
                .unwrap(),
        )
        .unwrap();
        assert!(
            SelectedChannelApiSnapshot::try_new_current(
                identity,
                ChannelApiSelectionReason::ProtocolMatch,
                None,
                None,
                different,
                Some(selection.clone())
            )
            .is_err()
        );
        let foreign_version = FrozenGenerationApiPolicy::capture(
            1,
            99,
            ChannelType::Openai,
            GenerationApiPolicy::initial(ChannelType::Openai),
        )
        .unwrap();
        assert!(
            SelectedChannelApiSnapshot::try_new_current(
                identity,
                ChannelApiSelectionReason::ProtocolMatch,
                None,
                None,
                foreign_version,
                Some(selection)
            )
            .is_err()
        );
    }
}
