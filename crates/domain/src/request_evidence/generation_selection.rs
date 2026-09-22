//! Immutable instance policy and bounded generation selection proof. This pure
//! contract never probes an upstream or admits an authentication/governance
//! failure as a reason to select a different API.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    channel::{
        CHANNEL_RULES_VERSION, ChannelApiId, ChannelRulesVersion, ChannelType,
        FrozenChannelApiIdentity, GenerationApiPolicy, channel_rules_definition,
    },
    enums::{DownstreamProtocol, RequestOperation, UpstreamProtocol},
    model_diagnostics::{DiagnosticCaseId, DiagnosticEntryKind, diagnostic_case},
};

pub const GENERATION_API_POLICY_SNAPSHOT_VERSION: u32 = 1;
pub const DIAGNOSTIC_API_SELECTION_PROOF_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenGenerationApiPolicyInput {
    pub schema_version: u32,
    pub provider_id: i64,
    pub provider_version_id: i64,
    pub channel_type: ChannelType,
    pub rules_version: ChannelRulesVersion,
    pub policy: GenerationApiPolicy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "FrozenGenerationApiPolicyInput")]
pub struct FrozenGenerationApiPolicy {
    schema_version: u32,
    provider_id: i64,
    provider_version_id: i64,
    channel_type: ChannelType,
    rules_version: ChannelRulesVersion,
    policy: GenerationApiPolicy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum GenerationSelectionEvidenceError {
    #[error("generation policy snapshot version or ownership is invalid")]
    InvalidPolicySnapshot,
    #[error("generation selection candidates are incomplete, duplicated or inconsistent")]
    InvalidCandidates,
    #[error("generation selection has no legal enabled API")]
    NoLegalApi,
    #[error("generation selection proof does not match the frozen target or request")]
    InconsistentSelection,
}

impl TryFrom<FrozenGenerationApiPolicyInput> for FrozenGenerationApiPolicy {
    type Error = GenerationSelectionEvidenceError;
    fn try_from(input: FrozenGenerationApiPolicyInput) -> Result<Self, Self::Error> {
        let rules = channel_rules_definition(input.channel_type, input.rules_version)
            .map_err(|_| Self::Error::InvalidPolicySnapshot)?;
        if input.schema_version != GENERATION_API_POLICY_SNAPSHOT_VERSION
            || input.provider_id <= 0
            || input.provider_version_id <= 0
            || input.policy.validate_for_rules(&rules).is_err()
        {
            return Err(Self::Error::InvalidPolicySnapshot);
        }
        Ok(Self {
            schema_version: input.schema_version,
            provider_id: input.provider_id,
            provider_version_id: input.provider_version_id,
            channel_type: input.channel_type,
            rules_version: input.rules_version,
            policy: input.policy,
        })
    }
}

impl FrozenGenerationApiPolicy {
    pub const fn provider_id(&self) -> i64 {
        self.provider_id
    }
    pub const fn provider_version_id(&self) -> i64 {
        self.provider_version_id
    }
    pub fn capture(
        provider_id: i64,
        provider_version_id: i64,
        channel_type: ChannelType,
        policy: GenerationApiPolicy,
    ) -> Result<Self, GenerationSelectionEvidenceError> {
        Self::try_from(FrozenGenerationApiPolicyInput {
            schema_version: GENERATION_API_POLICY_SNAPSHOT_VERSION,
            provider_id,
            provider_version_id,
            channel_type,
            rules_version: CHANNEL_RULES_VERSION,
            policy,
        })
    }
    pub fn policy(&self) -> &GenerationApiPolicy {
        &self.policy
    }
    pub const fn channel_type(&self) -> ChannelType {
        self.channel_type
    }
    pub const fn rules_version(&self) -> ChannelRulesVersion {
        self.rules_version
    }
    pub fn validate_target(
        &self,
        identity: FrozenChannelApiIdentity,
    ) -> Result<(), GenerationSelectionEvidenceError> {
        if self.provider_id != identity.provider_id()
            || self.provider_version_id != identity.provider_version_id()
            || self.channel_type != identity.api().channel_type
            || self.rules_version != identity.rules_version()
        {
            return Err(GenerationSelectionEvidenceError::InconsistentSelection);
        }
        Ok(())
    }
}

/// The narrowly-scoped policy exceptions that a trusted Manager diagnostic
/// may exercise. They are frozen as facts, never accepted as caller-selected
/// flags: decoding recomputes the exact set from the original object state and
/// generation policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticSelectionException {
    DisabledProvider,
    DisabledModel,
    DisabledApi,
    DisabledCredential,
    DirectAccessDisabled,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticApiSelectionProofInput {
    pub schema_version: u32,
    pub entry_kind: DiagnosticEntryKind,
    pub case_id: DiagnosticCaseId,
    pub identity: FrozenChannelApiIdentity,
    pub operation: RequestOperation,
    pub is_stream: bool,
    pub credential_id: i64,
    pub provider_enabled: bool,
    pub model_enabled: bool,
    pub credential_enabled: bool,
    pub direct_access_enabled: bool,
    pub original_policy: FrozenGenerationApiPolicy,
    pub exceptions: BTreeSet<DiagnosticSelectionException>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "DiagnosticApiSelectionProofInput")]
pub struct DiagnosticApiSelectionProof {
    schema_version: u32,
    entry_kind: DiagnosticEntryKind,
    case_id: DiagnosticCaseId,
    identity: FrozenChannelApiIdentity,
    operation: RequestOperation,
    is_stream: bool,
    credential_id: i64,
    provider_enabled: bool,
    model_enabled: bool,
    credential_enabled: bool,
    direct_access_enabled: bool,
    original_policy: FrozenGenerationApiPolicy,
    exceptions: BTreeSet<DiagnosticSelectionException>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum DiagnosticSelectionEvidenceError {
    #[error("diagnostic selection proof has an invalid version or identity")]
    InvalidIdentity,
    #[error("diagnostic case is incompatible with the selected operation or stream mode")]
    IncompatibleCase,
    #[error("diagnostic selection contains an exception not allowed for its entry kind")]
    ExceptionNotAllowed,
    #[error("diagnostic selection exceptions do not describe the original saved state")]
    InconsistentExceptions,
    #[error("diagnostic API is unknown or cannot execute the selected operation")]
    UnsupportedApi,
}

impl TryFrom<DiagnosticApiSelectionProofInput> for DiagnosticApiSelectionProof {
    type Error = DiagnosticSelectionEvidenceError;

    fn try_from(input: DiagnosticApiSelectionProofInput) -> Result<Self, Self::Error> {
        if input.schema_version != DIAGNOSTIC_API_SELECTION_PROOF_VERSION
            || input.credential_id <= 0
            || input
                .original_policy
                .validate_target(input.identity)
                .is_err()
        {
            return Err(Self::Error::InvalidIdentity);
        }
        let case = diagnostic_case(input.case_id);
        if case.operation != input.operation || case.requires_streaming != input.is_stream {
            return Err(Self::Error::IncompatibleCase);
        }
        let api = input
            .identity
            .rules_definition()
            .and_then(|rules| rules.api(input.identity.api().api_id))
            .map_err(|_| Self::Error::UnsupportedApi)?;
        if !api.operations.contains(&input.operation)
            || (input.is_stream && !api.supports_streaming)
        {
            return Err(Self::Error::UnsupportedApi);
        }

        let mut expected = BTreeSet::new();
        if !input.provider_enabled {
            expected.insert(DiagnosticSelectionException::DisabledProvider);
        }
        if !input.model_enabled {
            if !matches!(
                input.entry_kind,
                DiagnosticEntryKind::ModelQuick | DiagnosticEntryKind::ModelAdvanced
            ) {
                return Err(Self::Error::ExceptionNotAllowed);
            }
            expected.insert(DiagnosticSelectionException::DisabledModel);
        }
        if !input.credential_enabled {
            if input.entry_kind != DiagnosticEntryKind::CredentialQuick {
                return Err(Self::Error::ExceptionNotAllowed);
            }
            expected.insert(DiagnosticSelectionException::DisabledCredential);
        }
        if !input.direct_access_enabled {
            expected.insert(DiagnosticSelectionException::DirectAccessDisabled);
        }
        if input
            .original_policy
            .policy()
            .disabled_apis()
            .contains(&input.identity.api().api_id)
        {
            expected.insert(DiagnosticSelectionException::DisabledApi);
        }
        if input.exceptions != expected {
            return Err(Self::Error::InconsistentExceptions);
        }

        Ok(Self {
            schema_version: input.schema_version,
            entry_kind: input.entry_kind,
            case_id: input.case_id,
            identity: input.identity,
            operation: input.operation,
            is_stream: input.is_stream,
            credential_id: input.credential_id,
            provider_enabled: input.provider_enabled,
            model_enabled: input.model_enabled,
            credential_enabled: input.credential_enabled,
            direct_access_enabled: input.direct_access_enabled,
            original_policy: input.original_policy,
            exceptions: input.exceptions,
        })
    }
}

impl DiagnosticApiSelectionProof {
    #[allow(clippy::too_many_arguments)]
    pub fn capture(
        entry_kind: DiagnosticEntryKind,
        case_id: DiagnosticCaseId,
        identity: FrozenChannelApiIdentity,
        operation: RequestOperation,
        is_stream: bool,
        credential_id: i64,
        provider_enabled: bool,
        model_enabled: bool,
        credential_enabled: bool,
        direct_access_enabled: bool,
        original_policy: FrozenGenerationApiPolicy,
    ) -> Result<Self, DiagnosticSelectionEvidenceError> {
        let mut exceptions = BTreeSet::new();
        if !provider_enabled {
            exceptions.insert(DiagnosticSelectionException::DisabledProvider);
        }
        if !model_enabled {
            exceptions.insert(DiagnosticSelectionException::DisabledModel);
        }
        if !credential_enabled {
            exceptions.insert(DiagnosticSelectionException::DisabledCredential);
        }
        if !direct_access_enabled {
            exceptions.insert(DiagnosticSelectionException::DirectAccessDisabled);
        }
        if original_policy
            .policy()
            .disabled_apis()
            .contains(&identity.api().api_id)
        {
            exceptions.insert(DiagnosticSelectionException::DisabledApi);
        }
        Self::try_from(DiagnosticApiSelectionProofInput {
            schema_version: DIAGNOSTIC_API_SELECTION_PROOF_VERSION,
            entry_kind,
            case_id,
            identity,
            operation,
            is_stream,
            credential_id,
            provider_enabled,
            model_enabled,
            credential_enabled,
            direct_access_enabled,
            original_policy,
            exceptions,
        })
    }

    pub const fn entry_kind(&self) -> DiagnosticEntryKind {
        self.entry_kind
    }
    pub const fn case_id(&self) -> DiagnosticCaseId {
        self.case_id
    }
    pub const fn identity(&self) -> FrozenChannelApiIdentity {
        self.identity
    }
    pub const fn operation(&self) -> RequestOperation {
        self.operation
    }
    pub const fn is_stream(&self) -> bool {
        self.is_stream
    }
    pub const fn credential_id(&self) -> i64 {
        self.credential_id
    }
    pub const fn credential_enabled(&self) -> bool {
        self.credential_enabled
    }
    pub const fn provider_enabled(&self) -> bool {
        self.provider_enabled
    }
    pub const fn model_enabled(&self) -> bool {
        self.model_enabled
    }
    pub const fn direct_access_enabled(&self) -> bool {
        self.direct_access_enabled
    }
    pub fn original_policy(&self) -> &FrozenGenerationApiPolicy {
        &self.original_policy
    }
    pub fn exceptions(&self) -> &BTreeSet<DiagnosticSelectionException> {
        &self.exceptions
    }
    pub fn allows(&self, exception: DiagnosticSelectionException) -> bool {
        self.exceptions.contains(&exception)
    }

    pub fn validate_request(
        &self,
        identity: FrozenChannelApiIdentity,
        operation: RequestOperation,
        is_stream: bool,
        credential_id: i64,
    ) -> Result<(), DiagnosticSelectionEvidenceError> {
        if self.identity != identity
            || self.operation != operation
            || self.is_stream != is_stream
            || self.credential_id != credential_id
        {
            return Err(DiagnosticSelectionEvidenceError::InvalidIdentity);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GenerationCandidateLoss {
    Lossless,
    ControlledMinor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GenerationCandidateExclusion {
    Disabled,
    UnsupportedOperation,
    StreamingUnsupported,
    PatchContractMismatch,
    SemanticRejected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "eligibility",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum GenerationCandidateDisposition {
    Eligible {
        loss: GenerationCandidateLoss,
    },
    Excluded {
        reason: GenerationCandidateExclusion,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationCandidateEvidence {
    pub api_id: ChannelApiId,
    pub disposition: GenerationCandidateDisposition,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GenerationSelectionReason {
    ProtocolMatch,
    InstanceDefault,
    RemainingLowestLoss,
    RemainingPriority,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenGenerationSelectionInput {
    pub policy: FrozenGenerationApiPolicy,
    pub model_id: i64,
    pub model_version_id: i64,
    pub downstream_protocol: DownstreamProtocol,
    pub selected_api: ChannelApiId,
    pub selection_reason: GenerationSelectionReason,
    pub candidates: Vec<GenerationCandidateEvidence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "FrozenGenerationSelectionInput")]
pub struct FrozenGenerationSelection {
    policy: FrozenGenerationApiPolicy,
    model_id: i64,
    model_version_id: i64,
    downstream_protocol: DownstreamProtocol,
    selected_api: ChannelApiId,
    selection_reason: GenerationSelectionReason,
    candidates: Vec<GenerationCandidateEvidence>,
}

impl TryFrom<FrozenGenerationSelectionInput> for FrozenGenerationSelection {
    type Error = GenerationSelectionEvidenceError;
    fn try_from(input: FrozenGenerationSelectionInput) -> Result<Self, Self::Error> {
        let proof = Self::try_new(
            input.policy,
            input.model_id,
            input.model_version_id,
            input.downstream_protocol,
            input.candidates,
        )?;
        if proof.selected_api != input.selected_api
            || proof.selection_reason != input.selection_reason
        {
            return Err(Self::Error::InconsistentSelection);
        }
        Ok(proof)
    }
}

impl FrozenGenerationSelection {
    /// Each generation API appears exactly once. Disabled API facts must agree
    /// with the frozen policy; diagnostics contain only code-owned IDs/enums.
    pub fn try_new(
        policy: FrozenGenerationApiPolicy,
        model_id: i64,
        model_version_id: i64,
        downstream_protocol: DownstreamProtocol,
        mut candidates: Vec<GenerationCandidateEvidence>,
    ) -> Result<Self, GenerationSelectionEvidenceError> {
        if model_id <= 0 || model_version_id <= 0 {
            return Err(GenerationSelectionEvidenceError::InvalidPolicySnapshot);
        }
        let (selected_api, selection_reason) =
            select_generation_candidates(&policy, downstream_protocol, &mut candidates)?;
        Ok(Self {
            policy,
            model_id,
            model_version_id,
            downstream_protocol,
            selected_api,
            selection_reason,
            candidates,
        })
    }

    pub const fn selected_api(&self) -> ChannelApiId {
        self.selected_api
    }
    pub const fn downstream_protocol(&self) -> DownstreamProtocol {
        self.downstream_protocol
    }
    pub const fn selection_reason(&self) -> GenerationSelectionReason {
        self.selection_reason
    }
    pub fn policy(&self) -> &FrozenGenerationApiPolicy {
        &self.policy
    }
    pub fn candidates(&self) -> &[GenerationCandidateEvidence] {
        &self.candidates
    }
    pub fn validate_target(
        &self,
        identity: FrozenChannelApiIdentity,
        downstream_protocol: DownstreamProtocol,
        reason: GenerationSelectionReason,
    ) -> Result<(), GenerationSelectionEvidenceError> {
        self.policy.validate_target(identity)?;
        if self.selected_api != identity.api().api_id
            || self.model_id != identity.model_id()
            || self.model_version_id != identity.model_version_id()
            || self.downstream_protocol != downstream_protocol
            || self.selection_reason != reason
            || !identity
                .request_contract()
                .implemented_operations()
                .contains(&RequestOperation::Conversation)
        {
            return Err(GenerationSelectionEvidenceError::InconsistentSelection);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenGenerationPlanningFailureInput {
    pub policy: FrozenGenerationApiPolicy,
    pub model_id: i64,
    pub model_version_id: i64,
    pub downstream_protocol: DownstreamProtocol,
    pub candidates: Vec<GenerationCandidateEvidence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "FrozenGenerationPlanningFailureInput")]
pub struct FrozenGenerationPlanningFailure {
    policy: FrozenGenerationApiPolicy,
    model_id: i64,
    model_version_id: i64,
    downstream_protocol: DownstreamProtocol,
    candidates: Vec<GenerationCandidateEvidence>,
}

impl TryFrom<FrozenGenerationPlanningFailureInput> for FrozenGenerationPlanningFailure {
    type Error = GenerationSelectionEvidenceError;
    fn try_from(mut input: FrozenGenerationPlanningFailureInput) -> Result<Self, Self::Error> {
        if input.model_id <= 0 || input.model_version_id <= 0 {
            return Err(Self::Error::InvalidPolicySnapshot);
        }
        match select_generation_candidates(
            &input.policy,
            input.downstream_protocol,
            &mut input.candidates,
        ) {
            Err(GenerationSelectionEvidenceError::NoLegalApi) => Ok(Self {
                policy: input.policy,
                model_id: input.model_id,
                model_version_id: input.model_version_id,
                downstream_protocol: input.downstream_protocol,
                candidates: input.candidates,
            }),
            Err(error) => Err(error),
            Ok(_) => Err(Self::Error::InconsistentSelection),
        }
    }
}

impl FrozenGenerationPlanningFailure {
    pub fn policy(&self) -> &FrozenGenerationApiPolicy {
        &self.policy
    }
    pub fn candidates(&self) -> &[GenerationCandidateEvidence] {
        &self.candidates
    }
    pub const fn downstream_protocol(&self) -> DownstreamProtocol {
        self.downstream_protocol
    }
    pub fn validate_target(
        &self,
        provider_id: i64,
        provider_version_id: i64,
        model_id: i64,
        model_version_id: i64,
        downstream_protocol: DownstreamProtocol,
    ) -> Result<(), GenerationSelectionEvidenceError> {
        if self.policy.provider_id != provider_id
            || self.policy.provider_version_id != provider_version_id
            || self.model_id != model_id
            || self.model_version_id != model_version_id
            || self.downstream_protocol != downstream_protocol
        {
            return Err(GenerationSelectionEvidenceError::InconsistentSelection);
        }
        Ok(())
    }
}

fn select_generation_candidates(
    policy: &FrozenGenerationApiPolicy,
    downstream_protocol: DownstreamProtocol,
    candidates: &mut [GenerationCandidateEvidence],
) -> Result<(ChannelApiId, GenerationSelectionReason), GenerationSelectionEvidenceError> {
    let channel = policy.channel_type();
    let rules = channel_rules_definition(channel, policy.rules_version())
        .map_err(|_| GenerationSelectionEvidenceError::InvalidPolicySnapshot)?;
    let priority = rules
        .apis()
        .iter()
        .filter(|api| api.operations.contains(&RequestOperation::Conversation))
        .map(|api| api.api_id)
        .collect::<Vec<_>>();
    if candidates.len() != priority.len() {
        return Err(GenerationSelectionEvidenceError::InvalidCandidates);
    }
    let mut seen = BTreeSet::new();
    for candidate in candidates.iter() {
        if !priority.contains(&candidate.api_id) || !seen.insert(candidate.api_id) {
            return Err(GenerationSelectionEvidenceError::InvalidCandidates);
        }
        let disabled = policy.policy().disabled_apis().contains(&candidate.api_id);
        if disabled
            != matches!(
                candidate.disposition,
                GenerationCandidateDisposition::Excluded {
                    reason: GenerationCandidateExclusion::Disabled
                }
            )
        {
            return Err(GenerationSelectionEvidenceError::InvalidCandidates);
        }
    }
    candidates.sort_by_key(|candidate| {
        priority
            .iter()
            .position(|&api| api == candidate.api_id)
            .expect("validated complete priority set")
    });
    let eligible = candidates
        .iter()
        .filter_map(|candidate| match candidate.disposition {
            GenerationCandidateDisposition::Eligible { loss } => Some((candidate.api_id, loss)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let desired = match downstream_protocol {
        DownstreamProtocol::Openai => UpstreamProtocol::Openai,
        DownstreamProtocol::Responses => UpstreamProtocol::Responses,
        DownstreamProtocol::Anthropic => UpstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini => UpstreamProtocol::Gemini,
    };
    let protocol_match = eligible.iter().find(|(api, _)| {
        rules
            .api(*api)
            .is_ok_and(|definition| definition.request_contract.wire_protocol() == desired)
    });
    let default = eligible
        .iter()
        .find(|(api, _)| *api == policy.policy().default_api());
    let (selected_api, selection_reason) = if let Some(&(api, _)) = protocol_match {
        (api, GenerationSelectionReason::ProtocolMatch)
    } else if let Some(&(api, _)) = default {
        (api, GenerationSelectionReason::InstanceDefault)
    } else {
        let lowest = eligible
            .iter()
            .map(|(_, loss)| *loss)
            .min()
            .ok_or(GenerationSelectionEvidenceError::NoLegalApi)?;
        let mut winners = eligible.iter().filter(|(_, loss)| *loss == lowest);
        let &(api, _) = winners.next().expect("at least one lowest-loss API");
        (
            api,
            if winners.next().is_some() {
                GenerationSelectionReason::RemainingPriority
            } else {
                GenerationSelectionReason::RemainingLowestLoss
            },
        )
    };
    Ok((selected_api, selection_reason))
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_legal_proof_is_complete_owner_and_model_bound_and_cannot_hide_an_eligible_api() {
        let input = FrozenGenerationPlanningFailureInput {
            policy: policy(I::Responses, &[]),
            model_id: 2,
            model_version_id: 22,
            downstream_protocol: DownstreamProtocol::Anthropic,
            candidates: vec![
                excluded(
                    I::ChatCompletions,
                    GenerationCandidateExclusion::SemanticRejected,
                ),
                excluded(
                    I::Responses,
                    GenerationCandidateExclusion::PatchContractMismatch,
                ),
            ],
        };
        let proof = FrozenGenerationPlanningFailure::try_from(input.clone()).unwrap();
        assert!(
            proof
                .validate_target(1, 11, 2, 22, DownstreamProtocol::Anthropic)
                .is_ok()
        );
        for (provider, provider_version, model, model_version) in [
            (9, 11, 2, 22),
            (1, 99, 2, 22),
            (1, 11, 9, 22),
            (1, 11, 2, 99),
        ] {
            assert!(
                proof
                    .validate_target(
                        provider,
                        provider_version,
                        model,
                        model_version,
                        DownstreamProtocol::Anthropic
                    )
                    .is_err()
            );
        }
        let mut reversed = input.clone();
        reversed.candidates.reverse();
        assert_eq!(
            FrozenGenerationPlanningFailure::try_from(reversed).unwrap(),
            proof
        );
        let json = serde_json::to_value(&proof).unwrap();
        assert_eq!(
            serde_json::from_value::<FrozenGenerationPlanningFailure>(json).unwrap(),
            proof
        );
        let mut eligible_input = input.clone();
        eligible_input.candidates[0] = eligible(I::ChatCompletions, L::Lossless);
        assert_eq!(
            FrozenGenerationPlanningFailure::try_from(eligible_input),
            Err(GenerationSelectionEvidenceError::InconsistentSelection)
        );
        let mut missing = input;
        missing.candidates.pop();
        assert_eq!(
            FrozenGenerationPlanningFailure::try_from(missing),
            Err(GenerationSelectionEvidenceError::InvalidCandidates)
        );
    }
    use super::*;
    use crate::channel::{ApiRequestContractId, ChannelApiIdentity, FrozenChannelApiIdentityInput};
    use ChannelApiId as I;
    use ChannelType as C;
    use GenerationCandidateLoss as L;

    fn eligible(
        api_id: ChannelApiId,
        loss: GenerationCandidateLoss,
    ) -> GenerationCandidateEvidence {
        GenerationCandidateEvidence {
            api_id,
            disposition: GenerationCandidateDisposition::Eligible { loss },
        }
    }
    fn excluded(
        api_id: ChannelApiId,
        reason: GenerationCandidateExclusion,
    ) -> GenerationCandidateEvidence {
        GenerationCandidateEvidence {
            api_id,
            disposition: GenerationCandidateDisposition::Excluded { reason },
        }
    }
    fn policy(default: ChannelApiId, disabled: &[ChannelApiId]) -> FrozenGenerationApiPolicy {
        FrozenGenerationApiPolicy::capture(
            1,
            11,
            C::Openai,
            GenerationApiPolicy::try_new(C::Openai, default, disabled.iter().copied()).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn protocol_then_instance_default_priority_is_proven_even_when_other_loss_is_lower() {
        let proof = FrozenGenerationSelection::try_new(
            policy(I::Responses, &[]),
            2,
            22,
            DownstreamProtocol::Openai,
            vec![
                eligible(I::Responses, L::Lossless),
                eligible(I::ChatCompletions, L::ControlledMinor),
            ],
        )
        .unwrap();
        assert_eq!(proof.selected_api(), I::ChatCompletions);
        assert_eq!(
            proof.selection_reason(),
            GenerationSelectionReason::ProtocolMatch
        );
        let default = FrozenGenerationSelection::try_new(
            policy(I::ChatCompletions, &[]),
            2,
            22,
            DownstreamProtocol::Anthropic,
            vec![
                eligible(I::Responses, L::Lossless),
                eligible(I::ChatCompletions, L::ControlledMinor),
            ],
        )
        .unwrap();
        assert_eq!(default.selected_api(), I::ChatCompletions);
        assert_eq!(
            default.selection_reason(),
            GenerationSelectionReason::InstanceDefault
        );
        let blocked_protocol = FrozenGenerationSelection::try_new(
            policy(I::Responses, &[I::ChatCompletions]),
            2,
            22,
            DownstreamProtocol::Openai,
            vec![
                eligible(I::Responses, L::Lossless),
                excluded(I::ChatCompletions, GenerationCandidateExclusion::Disabled),
            ],
        )
        .unwrap();
        assert_eq!(
            blocked_protocol.selection_reason(),
            GenerationSelectionReason::InstanceDefault
        );
    }

    #[test]
    fn retained_v3_policy_and_selection_use_the_frozen_registry() {
        let policy = FrozenGenerationApiPolicy::try_from(FrozenGenerationApiPolicyInput {
            schema_version: GENERATION_API_POLICY_SNAPSHOT_VERSION,
            provider_id: 1,
            provider_version_id: 11,
            channel_type: C::Openai,
            rules_version: ChannelRulesVersion(3),
            policy: GenerationApiPolicy::historical_initial(I::Responses),
        })
        .unwrap();
        let proof = FrozenGenerationSelection::try_new(
            policy.clone(),
            2,
            22,
            DownstreamProtocol::Openai,
            vec![
                eligible(I::Responses, L::Lossless),
                eligible(I::ChatCompletions, L::ControlledMinor),
            ],
        )
        .unwrap();
        assert_eq!(proof.policy().rules_version(), ChannelRulesVersion(3));
        assert_eq!(proof.selected_api(), I::ChatCompletions);

        let identity = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
            provider_id: 1,
            provider_version_id: 11,
            model_id: 2,
            model_version_id: 22,
            api: ChannelApiIdentity {
                channel_type: C::Openai,
                api_id: I::ChatCompletions,
            },
            request_contract: ApiRequestContractId::ChatCompletions,
            rules_version: ChannelRulesVersion(3),
        })
        .unwrap();
        proof
            .validate_target(
                identity,
                DownstreamProtocol::Openai,
                GenerationSelectionReason::ProtocolMatch,
            )
            .unwrap();
        let snapshot = crate::request_evidence::SelectedChannelApiSnapshot::try_new_current(
            identity,
            crate::request_evidence::ChannelApiSelectionReason::ProtocolMatch,
            None,
            None,
            policy,
            Some(proof),
        )
        .unwrap();
        let detail = crate::request_evidence::diagnostic::ChannelApiSelectedDetailV3::capture(
            &snapshot,
            DownstreamProtocol::Openai,
        )
        .unwrap();
        crate::request_evidence::diagnostic::DiagnosticDetailV5::ChannelApiSelected(detail)
            .validate()
            .unwrap();
    }

    #[test]
    fn illegal_default_uses_remaining_legal_api_and_candidate_order_does_not_change_proof() {
        let facts = vec![
            eligible(I::ChatCompletions, L::ControlledMinor),
            excluded(I::Responses, GenerationCandidateExclusion::SemanticRejected),
        ];
        let first = FrozenGenerationSelection::try_new(
            policy(I::Responses, &[]),
            2,
            22,
            DownstreamProtocol::Anthropic,
            facts.clone(),
        )
        .unwrap();
        let mut reversed = facts;
        reversed.reverse();
        let second = FrozenGenerationSelection::try_new(
            policy(I::Responses, &[]),
            2,
            22,
            DownstreamProtocol::Anthropic,
            reversed,
        )
        .unwrap();
        assert_eq!(first, second);
        assert_eq!(first.selected_api(), I::ChatCompletions);
        assert_eq!(
            first.selection_reason(),
            GenerationSelectionReason::RemainingLowestLoss
        );
        assert_eq!(
            serde_json::to_string(&first).unwrap(),
            serde_json::to_string(&second).unwrap()
        );
    }

    #[test]
    fn disabled_selection_duplicate_missing_unknown_and_forged_disabled_reasons_are_rejected() {
        for facts in [
            vec![
                eligible(I::Responses, L::Lossless),
                eligible(I::ChatCompletions, L::Lossless),
            ],
            vec![
                eligible(I::Responses, L::Lossless),
                eligible(I::Responses, L::Lossless),
            ],
            vec![eligible(I::Responses, L::Lossless)],
            vec![
                eligible(I::Responses, L::Lossless),
                eligible(I::Messages, L::Lossless),
            ],
        ] {
            assert!(
                FrozenGenerationSelection::try_new(
                    policy(I::Responses, &[I::ChatCompletions]),
                    2,
                    22,
                    DownstreamProtocol::Openai,
                    facts
                )
                .is_err()
            );
        }
        assert!(
            FrozenGenerationSelection::try_new(
                policy(I::Responses, &[]),
                2,
                22,
                DownstreamProtocol::Anthropic,
                vec![
                    eligible(I::Responses, L::Lossless),
                    excluded(I::ChatCompletions, GenerationCandidateExclusion::Disabled)
                ]
            )
            .is_err()
        );
        assert_eq!(
            FrozenGenerationSelection::try_new(
                policy(I::Responses, &[]),
                2,
                22,
                DownstreamProtocol::Anthropic,
                vec![
                    excluded(I::Responses, GenerationCandidateExclusion::SemanticRejected),
                    excluded(
                        I::ChatCompletions,
                        GenerationCandidateExclusion::PatchContractMismatch
                    )
                ]
            ),
            Err(GenerationSelectionEvidenceError::NoLegalApi)
        );
    }

    #[test]
    fn policy_and_selected_proof_are_owner_version_wire_and_reason_bound() {
        let proof = FrozenGenerationSelection::try_new(
            policy(I::Responses, &[]),
            2,
            22,
            DownstreamProtocol::Openai,
            vec![
                eligible(I::Responses, L::Lossless),
                eligible(I::ChatCompletions, L::Lossless),
            ],
        )
        .unwrap();
        let base = FrozenChannelApiIdentityInput {
            provider_id: 1,
            provider_version_id: 11,
            model_id: 2,
            model_version_id: 22,
            api: ChannelApiIdentity {
                channel_type: C::Openai,
                api_id: I::ChatCompletions,
            },
            request_contract: ApiRequestContractId::ChatCompletions,
            rules_version: CHANNEL_RULES_VERSION,
        };
        let identity = FrozenChannelApiIdentity::try_new_current(base).unwrap();
        assert!(
            proof
                .validate_target(
                    identity,
                    DownstreamProtocol::Openai,
                    GenerationSelectionReason::ProtocolMatch
                )
                .is_ok()
        );
        for changed in [
            FrozenChannelApiIdentityInput {
                provider_id: 9,
                ..base
            },
            FrozenChannelApiIdentityInput {
                provider_version_id: 99,
                ..base
            },
            FrozenChannelApiIdentityInput {
                model_id: 9,
                ..base
            },
            FrozenChannelApiIdentityInput {
                model_version_id: 99,
                ..base
            },
            FrozenChannelApiIdentityInput {
                api: ChannelApiIdentity {
                    channel_type: C::OpenaiCompatible,
                    api_id: I::ChatCompletions,
                },
                ..base
            },
        ] {
            assert!(
                proof
                    .validate_target(
                        FrozenChannelApiIdentity::try_new_current(changed).unwrap(),
                        DownstreamProtocol::Openai,
                        GenerationSelectionReason::ProtocolMatch
                    )
                    .is_err()
            );
        }
        assert!(
            proof
                .validate_target(
                    identity,
                    DownstreamProtocol::Anthropic,
                    GenerationSelectionReason::ProtocolMatch
                )
                .is_err()
        );
        assert!(
            proof
                .validate_target(
                    identity,
                    DownstreamProtocol::Openai,
                    GenerationSelectionReason::InstanceDefault
                )
                .is_err()
        );
        let mut json = serde_json::to_value(proof.policy()).unwrap();
        json["schema_version"] = 99.into();
        assert!(serde_json::from_value::<FrozenGenerationApiPolicy>(json).is_err());
    }

    #[test]
    fn deserialization_rederives_the_selection_instead_of_trusting_claimed_api_or_reason() {
        let proof = FrozenGenerationSelection::try_new(
            policy(I::Responses, &[]),
            2,
            22,
            DownstreamProtocol::Openai,
            vec![
                eligible(I::Responses, L::Lossless),
                eligible(I::ChatCompletions, L::Lossless),
            ],
        )
        .unwrap();
        let json = serde_json::to_value(&proof).unwrap();
        assert_eq!(
            serde_json::from_value::<FrozenGenerationSelection>(json.clone()).unwrap(),
            proof
        );
        for (field, value) in [
            ("selected_api", serde_json::json!("responses")),
            ("selection_reason", serde_json::json!("INSTANCE_DEFAULT")),
            ("model_id", serde_json::json!(0)),
            ("model_version_id", serde_json::json!(-1)),
            ("secret", serde_json::json!("not-a-proof-field")),
        ] {
            let mut forged = json.clone();
            forged[field] = value;
            assert!(
                serde_json::from_value::<FrozenGenerationSelection>(forged).is_err(),
                "accepted forged {field}"
            );
        }
        let mut forged = json;
        forged["policy"]["policy"]["disabled_apis"] = serde_json::json!(["chat_completions"]);
        assert!(serde_json::from_value::<FrozenGenerationSelection>(forged).is_err());
    }
    #[test]
    fn deepseek_three_entries_resolve_remaining_loss_and_explicit_priority() {
        let policy = FrozenGenerationApiPolicy::capture(
            1,
            11,
            ChannelType::Deepseek,
            GenerationApiPolicy::initial(ChannelType::Deepseek),
        )
        .unwrap();
        for (responses_loss, messages_loss, selected, reason) in [
            (
                L::Lossless,
                L::ControlledMinor,
                I::Responses,
                GenerationSelectionReason::RemainingLowestLoss,
            ),
            (
                L::ControlledMinor,
                L::Lossless,
                I::Messages,
                GenerationSelectionReason::RemainingLowestLoss,
            ),
            (
                L::Lossless,
                L::Lossless,
                I::Responses,
                GenerationSelectionReason::RemainingPriority,
            ),
        ] {
            let facts = vec![
                eligible(I::Messages, messages_loss),
                excluded(
                    I::ChatCompletions,
                    GenerationCandidateExclusion::SemanticRejected,
                ),
                eligible(I::Responses, responses_loss),
            ];
            let first = FrozenGenerationSelection::try_new(
                policy.clone(),
                2,
                22,
                DownstreamProtocol::Gemini,
                facts.clone(),
            )
            .unwrap();
            assert_eq!(first.selected_api(), selected);
            assert_eq!(first.selection_reason(), reason);
            let second = FrozenGenerationSelection::try_new(
                policy.clone(),
                2,
                22,
                DownstreamProtocol::Gemini,
                facts.into_iter().rev().collect(),
            )
            .unwrap();
            assert_eq!(first, second);
        }
    }
}
