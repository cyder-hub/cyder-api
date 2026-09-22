//! Resolution of one saved, explicit diagnostic target. This module does not
//! execute requests and is not reachable from public proxy input.

use cyder_domain::{
    channel::{
        ApiRequestContractId, ChannelApiIdentity, FrozenChannelApiIdentity,
        FrozenChannelApiIdentityInput,
    },
    model::ModelCapability,
    model_diagnostics::{DiagnosticCaseId, DiagnosticEntryKind, diagnostic_case},
    provider::ProviderCredentialSummary,
    request_evidence::{
        DiagnosticApiSelectionProof, FrozenGenerationApiPolicy, FrozenRequestPatchSnapshot,
        SelectedChannelApiSnapshot,
    },
    request_patch::{CatalogRequestPatchVariant, RequestPatchEvaluation},
};
use thiserror::Error;

use crate::service::{
    cache::types::{CacheModel, CacheProvider},
    channel_planner::{ChannelPlanningFailure, evaluate_explicit_diagnostic_channel_api},
    request_patch::resolve_request_patch_plan,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum DiagnosticTargetError {
    #[error("diagnostic target does not match current saved Provider and Model versions")]
    StaleOrForeignTarget,
    #[error("diagnostic credential does not belong to the Provider or has the wrong form")]
    CredentialMismatch,
    #[error("diagnostic entry kind does not allow the saved disabled state")]
    DisabledStateNotAllowed,
    #[error("diagnostic API is not defined for the Provider channel")]
    UnknownApi,
    #[error("diagnostic API does not implement the case operation")]
    OperationUnsupported,
    #[error("diagnostic API does not support streaming")]
    StreamingUnsupported,
    #[error("diagnostic Model does not declare the case capability")]
    CapabilityUnavailable,
    #[error("diagnostic request Patch is conflicting or inapplicable")]
    InvalidPatch,
    #[error("diagnostic proof could not be frozen")]
    InvalidProof,
}

pub struct DiagnosticChannelTargetInput<'a> {
    pub entry_kind: DiagnosticEntryKind,
    pub case_id: DiagnosticCaseId,
    pub provider: &'a CacheProvider,
    pub expected_provider_id: i64,
    pub expected_provider_version_id: i64,
    pub model: &'a CacheModel,
    pub expected_model_id: i64,
    pub expected_model_version_id: i64,
    pub credential: &'a ProviderCredentialSummary,
    pub api: ChannelApiIdentity,
    pub is_stream: bool,
    pub request_patch_variants: &'a [CatalogRequestPatchVariant],
    pub requested_patch_suffix: Option<&'a str>,
}

#[derive(Clone, Debug)]
pub struct DiagnosticChannelTarget {
    identity: FrozenChannelApiIdentity,
    request_contract: ApiRequestContractId,
    proof: DiagnosticApiSelectionProof,
    credential: ProviderCredentialSummary,
    request_patch: Option<RequestPatchEvaluation>,
}

impl DiagnosticChannelTarget {
    pub const fn identity(&self) -> FrozenChannelApiIdentity {
        self.identity
    }

    pub const fn request_contract(&self) -> ApiRequestContractId {
        self.request_contract
    }

    pub fn proof(&self) -> &DiagnosticApiSelectionProof {
        &self.proof
    }

    pub fn credential(&self) -> &ProviderCredentialSummary {
        &self.credential
    }

    pub fn request_patch(&self) -> Option<&RequestPatchEvaluation> {
        self.request_patch.as_ref()
    }

    pub fn freeze_selected_api(&self) -> Result<SelectedChannelApiSnapshot, DiagnosticTargetError> {
        let patch = self
            .request_patch
            .as_ref()
            .map(|evaluation| FrozenRequestPatchSnapshot::capture(self.identity, evaluation))
            .transpose()
            .map_err(|_| DiagnosticTargetError::InvalidPatch)?;
        SelectedChannelApiSnapshot::try_new_diagnostic(
            self.identity,
            &self.credential,
            patch,
            self.proof.clone(),
        )
        .map_err(|_| DiagnosticTargetError::InvalidProof)
    }
}

pub fn resolve_diagnostic_channel_target(
    input: DiagnosticChannelTargetInput<'_>,
) -> Result<DiagnosticChannelTarget, DiagnosticTargetError> {
    if input.provider.id != input.expected_provider_id
        || input.provider.version_id != input.expected_provider_version_id
        || input.model.id != input.expected_model_id
        || input.model.version_id != input.expected_model_version_id
        || input.model.provider_id != input.provider.id
        || input.api.channel_type != input.provider.channel_type
        || input
            .model
            .real_model_name
            .as_deref()
            .is_none_or(str::is_empty)
    {
        return Err(DiagnosticTargetError::StaleOrForeignTarget);
    }
    let channel = input.provider.channel_type.definition();
    if input.credential.provider_id != input.provider.id
        || input.credential.credential_form != channel.credential_form
    {
        return Err(DiagnosticTargetError::CredentialMismatch);
    }
    if (!input.model.is_enabled
        && !matches!(
            input.entry_kind,
            DiagnosticEntryKind::ModelQuick | DiagnosticEntryKind::ModelAdvanced
        ))
        || (!input.credential.is_enabled
            && input.entry_kind != DiagnosticEntryKind::CredentialQuick)
    {
        return Err(DiagnosticTargetError::DisabledStateNotAllowed);
    }

    let case = diagnostic_case(input.case_id);
    if input.is_stream != case.requires_streaming {
        return Err(DiagnosticTargetError::StreamingUnsupported);
    }
    let selected = evaluate_explicit_diagnostic_channel_api(
        input.provider,
        input.model,
        input.api,
        case.operation,
        input.is_stream,
    )
    .map_err(|error| match error {
        ChannelPlanningFailure::InstanceUnavailable => DiagnosticTargetError::StaleOrForeignTarget,
        ChannelPlanningFailure::NoLegalApi => DiagnosticTargetError::UnknownApi,
        ChannelPlanningFailure::UnsupportedOperation => DiagnosticTargetError::OperationUnsupported,
        ChannelPlanningFailure::UnsupportedRequestContract => {
            DiagnosticTargetError::StreamingUnsupported
        }
        _ => DiagnosticTargetError::InvalidProof,
    })?;
    let capability_available = if case.id == DiagnosticCaseId::HostedImageTool {
        input.model.supports_capability("CONVERSATION")
            && input.model.supports_capability("CONVERSATION_IMAGE_OUTPUT")
    } else {
        input
            .model
            .supports_capability(capability_name(case.required_capability))
    };
    if !capability_available {
        return Err(DiagnosticTargetError::CapabilityUnavailable);
    }

    let request_patch = if selected.request_contract.accepts_patch() {
        let evaluation = resolve_request_patch_plan(
            input.request_patch_variants,
            input.provider.id,
            input.provider.channel_type,
            selected.request_contract,
            Some(input.model.id),
            input.requested_patch_suffix,
        );
        if !evaluation.executable {
            return Err(DiagnosticTargetError::InvalidPatch);
        }
        Some(evaluation)
    } else if input.requested_patch_suffix.is_some() {
        return Err(DiagnosticTargetError::InvalidPatch);
    } else {
        None
    };

    let identity = FrozenChannelApiIdentity::try_new_current(FrozenChannelApiIdentityInput {
        provider_id: input.provider.id,
        provider_version_id: input.provider.version_id,
        model_id: input.model.id,
        model_version_id: input.model.version_id,
        api: input.api,
        request_contract: selected.request_contract,
        rules_version: selected.rules_version,
    })
    .map_err(|_| DiagnosticTargetError::InvalidProof)?;
    let policy = FrozenGenerationApiPolicy::capture(
        input.provider.id,
        input.provider.version_id,
        input.provider.channel_type,
        input
            .provider
            .channel_config
            .generation_api_policy()
            .clone(),
    )
    .map_err(|_| DiagnosticTargetError::InvalidProof)?;
    let proof = DiagnosticApiSelectionProof::capture(
        input.entry_kind,
        input.case_id,
        identity,
        case.operation,
        input.is_stream,
        input.credential.id,
        input.provider.is_enabled,
        input.model.is_enabled,
        input.credential.is_enabled,
        input.model.is_direct_access_enabled,
        policy,
    )
    .map_err(|_| DiagnosticTargetError::DisabledStateNotAllowed)?;
    Ok(DiagnosticChannelTarget {
        identity,
        request_contract: selected.request_contract,
        proof,
        credential: input.credential.clone(),
        request_patch,
    })
}

const fn capability_name(capability: ModelCapability) -> &'static str {
    match capability {
        ModelCapability::Conversation => "CONVERSATION",
        ModelCapability::ImageGeneration => "IMAGE_GENERATION",
        ModelCapability::ImageEdit => "IMAGE_EDIT",
        ModelCapability::Embedding => "EMBEDDING",
        ModelCapability::Rerank => "RERANK",
        ModelCapability::CountTokens => "COUNT_TOKENS",
        ModelCapability::ConversationImageOutput => "CONVERSATION_IMAGE_OUTPUT",
        ModelCapability::HostedImageTool => "HOSTED_IMAGE_TOOL",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::{
        channel::{
            CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelApiId, ChannelConfig, ChannelCredentialForm,
            ChannelType, GenerationApiPolicy, KnownApiRootConfig,
        },
        enums::{ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement},
        request_evidence::{ChannelApiSelectionReason, DiagnosticSelectionException},
        request_patch::CatalogRequestPatchRule,
    };

    fn provider() -> CacheProvider {
        CacheProvider {
            id: 10,
            version_id: 11,
            provider_key: "provider".into(),
            name: "Provider".into(),
            provider_api_key_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                base_url_override: None,
                use_proxy: false,
                generation_api_policy: GenerationApiPolicy::try_new(
                    ChannelType::Openai,
                    ChannelApiId::Responses,
                    [ChannelApiId::ChatCompletions],
                )
                .unwrap(),
            }),
            is_enabled: false,
        }
    }

    fn model() -> CacheModel {
        CacheModel {
            id: 20,
            version_id: 21,
            provider_id: 10,
            model_name: "model".into(),
            real_model_name: Some("upstream-model".into()),
            capabilities: vec!["CONVERSATION".into(), "EMBEDDING".into()],
            default_image_tool_model_id: None,
            billing_profiles: Vec::new(),
            is_enabled: true,
            is_direct_access_enabled: false,
        }
    }

    fn credential(enabled: bool) -> ProviderCredentialSummary {
        ProviderCredentialSummary {
            id: 30,
            provider_id: 10,
            credential_form: ChannelCredentialForm::ApiKey,
            description: None,
            key_prefix: "sk-test".into(),
            key_last4: "test".into(),
            is_enabled: enabled,
            created_at: 1,
            updated_at: 1,
        }
    }

    fn input<'a>(
        provider: &'a CacheProvider,
        model: &'a CacheModel,
        credential: &'a ProviderCredentialSummary,
        variants: &'a [CatalogRequestPatchVariant],
    ) -> DiagnosticChannelTargetInput<'a> {
        DiagnosticChannelTargetInput {
            entry_kind: DiagnosticEntryKind::CredentialQuick,
            case_id: DiagnosticCaseId::ConversationTextNonStreaming,
            provider,
            expected_provider_id: 10,
            expected_provider_version_id: 11,
            model,
            expected_model_id: 20,
            expected_model_version_id: 21,
            credential,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ChatCompletions,
            },
            is_stream: false,
            request_patch_variants: variants,
            requested_patch_suffix: None,
        }
    }

    #[test]
    fn model_diagnostics_target_freezes_exact_disabled_exceptions_without_faking_state() {
        let provider = provider();
        let model = model();
        let credential = credential(false);
        let target =
            resolve_diagnostic_channel_target(input(&provider, &model, &credential, &[])).unwrap();
        assert!(
            target
                .proof()
                .allows(DiagnosticSelectionException::DisabledProvider)
        );
        assert!(
            target
                .proof()
                .allows(DiagnosticSelectionException::DisabledApi)
        );
        assert!(
            target
                .proof()
                .allows(DiagnosticSelectionException::DisabledCredential)
        );
        assert!(
            target
                .proof()
                .allows(DiagnosticSelectionException::DirectAccessDisabled)
        );
        assert!(!target.credential().is_enabled);
        let frozen = target.freeze_selected_api().unwrap();
        assert_eq!(
            frozen.selection_reason(),
            ChannelApiSelectionReason::AdminDiagnostic
        );
        assert_eq!(frozen.provider_credential().unwrap().id(), 30);

        let mut stale = input(&provider, &model, &credential, &[]);
        stale.expected_model_version_id = 99;
        assert_eq!(
            resolve_diagnostic_channel_target(stale).unwrap_err(),
            DiagnosticTargetError::StaleOrForeignTarget
        );
        let mut foreign = credential.clone();
        foreign.provider_id = 99;
        assert_eq!(
            resolve_diagnostic_channel_target(input(&provider, &model, &foreign, &[])).unwrap_err(),
            DiagnosticTargetError::CredentialMismatch
        );
    }

    #[test]
    fn model_diagnostics_target_keeps_disabled_api_credential_and_semantic_limits_closed() {
        let provider = provider();
        let model = model();
        let disabled = credential(false);
        let mut advanced = input(&provider, &model, &disabled, &[]);
        advanced.entry_kind = DiagnosticEntryKind::ModelAdvanced;
        assert_eq!(
            resolve_diagnostic_channel_target(advanced).unwrap_err(),
            DiagnosticTargetError::DisabledStateNotAllowed
        );

        let enabled = credential(true);
        let mut wrong_operation = input(&provider, &model, &enabled, &[]);
        wrong_operation.api.api_id = ChannelApiId::Embeddings;
        assert_eq!(
            resolve_diagnostic_channel_target(wrong_operation).unwrap_err(),
            DiagnosticTargetError::OperationUnsupported
        );
        let mut invalid_stream = input(&provider, &model, &enabled, &[]);
        invalid_stream.is_stream = true;
        assert_eq!(
            resolve_diagnostic_channel_target(invalid_stream).unwrap_err(),
            DiagnosticTargetError::StreamingUnsupported
        );

        let protected_patch = CatalogRequestPatchVariant {
            id: 40,
            version_id: 41,
            provider_id: 10,
            request_contract: ApiRequestContractId::ChatCompletions,
            model_id: None,
            suffix: None,
            enabled: true,
            expose_in_models: false,
            rules: vec![CatalogRequestPatchRule {
                variant_id: 40,
                version_id: 41,
                ordinal: 1,
                placement: RequestPatchPlacement::Body,
                target: "/model".into(),
                operation: RequestPatchOperation::Set,
                value_json: Some("\"forged\"".into()),
                description: None,
                created_at: 1,
                updated_at: 1,
            }],
        };
        assert_eq!(
            resolve_diagnostic_channel_target(input(
                &provider,
                &model,
                &enabled,
                &[protected_patch],
            ))
            .unwrap_err(),
            DiagnosticTargetError::InvalidPatch
        );
    }

    #[test]
    fn hosted_image_tool_case_binds_a_compatible_conversation_host() {
        let provider = provider();
        let mut host = model();
        host.capabilities.push("CONVERSATION_IMAGE_OUTPUT".into());
        let credential = credential(true);
        let mut hosted = input(&provider, &host, &credential, &[]);
        hosted.entry_kind = DiagnosticEntryKind::ModelAdvanced;
        hosted.case_id = DiagnosticCaseId::HostedImageTool;
        hosted.api.api_id = ChannelApiId::Responses;
        let target = resolve_diagnostic_channel_target(hosted).unwrap();
        assert_eq!(target.proof().case_id(), DiagnosticCaseId::HostedImageTool);
        assert_eq!(target.proof().identity().model_id(), host.id);

        host.capabilities
            .retain(|capability| capability != "CONVERSATION_IMAGE_OUTPUT");
        let mut unavailable = input(&provider, &host, &credential, &[]);
        unavailable.entry_kind = DiagnosticEntryKind::ModelAdvanced;
        unavailable.case_id = DiagnosticCaseId::HostedImageTool;
        unavailable.api.api_id = ChannelApiId::Responses;
        assert_eq!(
            resolve_diagnostic_channel_target(unavailable).unwrap_err(),
            DiagnosticTargetError::CapabilityUnavailable
        );
    }
}
