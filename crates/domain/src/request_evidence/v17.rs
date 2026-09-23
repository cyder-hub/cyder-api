//! Evidence V17 for multi-component image-capable executions.

use std::{
    collections::BTreeSet,
    io::Write,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use serde::Serialize;
use thiserror::Error;

use crate::{
    canonical::{CanonicalJsonCodec, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    channel::{ApiRequestContractId, ChannelApiId, ChannelApiIdentity},
    cost::{
        rate_card::{CurrencyCode, v2::PriceSelectorV2},
        rating::v4::{ComponentBillingContextV3, CostFactV4, RatingContextV3, rate_cost_fact_v4},
    },
    credit::{AccountCurrency, settlement_v2::TerminalCreditSettlementDraftV2},
    enums::{DownstreamProtocol, RequestOperation},
    model::BillingScene,
    usage::v2::{
        MAX_REQUEST_USAGE_FACT_BYTES, MAX_USAGE_COMPONENTS, RequestUsageFact,
        UsageComponentIdentity, UsageComponentRole, UsageFactApplicability, UsageFactFinality,
    },
};

use super::{
    ArtifactInitialManifestV4, EncodedArtifactManifestV4, MAX_ARTIFACT_MANIFEST_PAYLOAD_BYTES,
    RequestRecordId,
};

pub const EVIDENCE_ENVELOPE_SCHEMA_VERSION_V17: u32 = 17;
pub const EVIDENCE_V17_DIGEST_DOMAIN: &str = "evidence.envelope.v17";
pub const MAX_EVIDENCE_DIAGNOSTICS_V17: usize = 64;
pub const MAX_ARTIFACT_INITIAL_MANIFESTS_V17: usize = 4;
pub const MAX_EVIDENCE_ENVELOPE_V17_BYTES: usize = 32 * 1024 * 1024;
const MAX_RECORD_V17_BYTES: usize = 64 * 1024;
const MAX_RATING_CONTEXT_V3_BYTES: usize = 1 * 1024 * 1024
    + MAX_USAGE_COMPONENTS * crate::cost::rate_card::v2::MAX_PRICING_V2_PAYLOAD_BYTES;
const MAX_COST_FACT_V4_BYTES: usize = 2 * 1024 * 1024;
const MAX_SETTLEMENT_V2_BYTES: usize = 256 * 1024;
const MAX_DIAGNOSTICS_V17_BYTES: usize = MAX_EVIDENCE_DIAGNOSTICS_V17 * 512;
pub const MAX_EVIDENCE_ENVELOPE_V17_WORST_CASE_BYTES: usize = MAX_RECORD_V17_BYTES
    + MAX_REQUEST_USAGE_FACT_BYTES
    + MAX_RATING_CONTEXT_V3_BYTES
    + MAX_COST_FACT_V4_BYTES
    + MAX_SETTLEMENT_V2_BYTES
    + MAX_DIAGNOSTICS_V17_BYTES
    + MAX_ARTIFACT_INITIAL_MANIFESTS_V17 * MAX_ARTIFACT_MANIFEST_PAYLOAD_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvidenceTerminalStatusV17 {
    Rejected,
    Succeeded,
    Failed,
    Cancelled,
    DeliveryFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvidenceTerminalStageV17 {
    Admission,
    Parse,
    PreDispatch,
    Upstream,
    Transform,
    DownstreamDelivery,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EvidenceTerminalV17 {
    pub status: EvidenceTerminalStatusV17,
    pub stage: EvidenceTerminalStageV17,
    pub downstream_formed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditAccountSnapshotV17 {
    pub api_key_id: i64,
    pub credit_account_id: i64,
    pub account_currency: AccountCurrency,
    pub verified_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ExecutionSnapshotV17 {
    pub actual_api: ChannelApiIdentity,
    pub request_contract: ApiRequestContractId,
    pub components: Vec<UsageComponentIdentity>,
    pub credit: Option<CreditAccountSnapshotV17>,
    pub dispatched_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestRecordV17 {
    pub request_id: RequestRecordId,
    pub api_key_id: i64,
    pub operation: RequestOperation,
    pub downstream_protocol: DownstreamProtocol,
    pub execution: Option<ExecutionSnapshotV17>,
    pub terminal: EvidenceTerminalV17,
}

impl RequestRecordV17 {
    pub fn try_new(mut value: Self) -> Result<Self, EvidenceV17Error> {
        RequestRecordId::parse(value.request_id.as_str().to_owned())
            .map_err(|_| EvidenceV17Error::InvalidRecord)?;
        if value.api_key_id <= 0 || !RequestOperation::EXECUTION_ALL.contains(&value.operation) {
            return Err(EvidenceV17Error::InvalidRecord);
        }
        match &mut value.execution {
            None => {
                if !matches!(
                    value.terminal.status,
                    EvidenceTerminalStatusV17::Rejected
                        | EvidenceTerminalStatusV17::Failed
                        | EvidenceTerminalStatusV17::Cancelled
                ) || !matches!(
                    value.terminal.stage,
                    EvidenceTerminalStageV17::Admission
                        | EvidenceTerminalStageV17::Parse
                        | EvidenceTerminalStageV17::PreDispatch
                ) {
                    return Err(EvidenceV17Error::InvalidRecord);
                }
            }
            Some(execution) => {
                if execution.dispatched_at < 0
                    || value.terminal.status == EvidenceTerminalStatusV17::Rejected
                    || !execution
                        .request_contract
                        .implemented_operations()
                        .contains(&value.operation)
                    || !api_matches_contract(
                        execution.actual_api.api_id,
                        execution.request_contract,
                    )
                {
                    return Err(EvidenceV17Error::InvalidExecution);
                }
                execution
                    .components
                    .sort_by_key(|component| component.component_id);
                validate_components(&execution.components)?;
                let primary = execution
                    .components
                    .iter()
                    .find(|component| component.role == UsageComponentRole::Primary)
                    .ok_or(EvidenceV17Error::InvalidExecution)?;
                if BillingScene::for_operation(value.operation) != Some(primary.scene)
                    || (value.operation != RequestOperation::Conversation
                        && execution.components.len() != 1)
                    || (value.terminal.status == EvidenceTerminalStatusV17::Succeeded
                        && (value.terminal.stage != EvidenceTerminalStageV17::DownstreamDelivery
                            || !value.terminal.downstream_formed))
                    || (value.terminal.status == EvidenceTerminalStatusV17::DeliveryFailed
                        && value.terminal.stage != EvidenceTerminalStageV17::DownstreamDelivery)
                    || (matches!(
                        value.terminal.status,
                        EvidenceTerminalStatusV17::Failed | EvidenceTerminalStatusV17::Cancelled
                    ) && matches!(
                        value.terminal.stage,
                        EvidenceTerminalStageV17::Admission
                            | EvidenceTerminalStageV17::Parse
                            | EvidenceTerminalStageV17::PreDispatch
                    ))
                {
                    return Err(EvidenceV17Error::InvalidExecution);
                }
                if let Some(credit) = &execution.credit
                    && (credit.api_key_id != value.api_key_id
                        || credit.credit_account_id <= 0
                        || credit.verified_at < 0
                        || credit.verified_at > execution.dispatched_at)
                {
                    return Err(EvidenceV17Error::InvalidExecution);
                }
            }
        }
        Ok(value)
    }

    pub const fn dispatched(&self) -> bool {
        self.execution.is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvidenceDiagnosticCodeV17 {
    CapabilityRejected,
    UsageIncomplete,
    ImageResultIncomplete,
    PriceMissing,
    FxMissing,
    RatingPartial,
    DeliveryFailed,
    ClientCancelled,
    ResourceLimit,
    ArtifactCaptureFailed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EvidenceDiagnosticV17 {
    pub sequence: u16,
    pub code: EvidenceDiagnosticCodeV17,
    pub component_id: Option<u16>,
    pub selector: Option<PriceSelectorV2>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceEnvelopeV17Input {
    pub request_record: RequestRecordV17,
    pub usage_fact: RequestUsageFact,
    pub rating_context: Option<RatingContextV3>,
    pub cost_fact: Option<CostFactV4>,
    pub terminal_credit: Option<TerminalCreditSettlementDraftV2>,
    pub diagnostics: Vec<EvidenceDiagnosticV17>,
    pub artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceEnvelopeV17 {
    request_record: RequestRecordV17,
    usage_fact: RequestUsageFact,
    rating_context: Option<RatingContextV3>,
    cost_fact: Option<CostFactV4>,
    terminal_credit: Option<TerminalCreditSettlementDraftV2>,
    diagnostics: Vec<EvidenceDiagnosticV17>,
    artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    canonical_bytes: Vec<u8>,
    content_digest: String,
}

impl EvidenceEnvelopeV17 {
    pub fn try_new(mut input: EvidenceEnvelopeV17Input) -> Result<Self, EvidenceV17Error> {
        input.request_record = RequestRecordV17::try_new(input.request_record)?;
        validate_diagnostics(&input)?;
        validate_artifacts(&input)?;
        validate_graph(&input)?;
        input
            .diagnostics
            .sort_by_key(|diagnostic| diagnostic.sequence);
        input
            .artifact_initial_manifests
            .sort_by_key(|manifest| manifest.artifact_kind());
        let canonical = encode_input(&input)?;
        let content_digest = ContentDigest::compute(
            EVIDENCE_V17_DIGEST_DOMAIN,
            EVIDENCE_ENVELOPE_SCHEMA_VERSION_V17,
            &canonical,
        )
        .map_err(|_| EvidenceV17Error::CanonicalEncoding)?
        .to_hex();
        Ok(Self {
            request_record: input.request_record,
            usage_fact: input.usage_fact,
            rating_context: input.rating_context,
            cost_fact: input.cost_fact,
            terminal_credit: input.terminal_credit,
            diagnostics: input.diagnostics,
            artifact_initial_manifests: input.artifact_initial_manifests,
            canonical_bytes: canonical.into_vec(),
            content_digest,
        })
    }

    pub const fn schema_version(&self) -> u32 {
        EVIDENCE_ENVELOPE_SCHEMA_VERSION_V17
    }

    pub fn request_id(&self) -> &RequestRecordId {
        &self.request_record.request_id
    }

    pub fn request_record(&self) -> &RequestRecordV17 {
        &self.request_record
    }

    pub fn usage_fact(&self) -> &RequestUsageFact {
        &self.usage_fact
    }

    pub fn rating_context(&self) -> Option<&RatingContextV3> {
        self.rating_context.as_ref()
    }

    pub fn cost_fact(&self) -> Option<&CostFactV4> {
        self.cost_fact.as_ref()
    }

    pub fn terminal_credit(&self) -> Option<&TerminalCreditSettlementDraftV2> {
        self.terminal_credit.as_ref()
    }

    pub fn diagnostics(&self) -> &[EvidenceDiagnosticV17] {
        &self.diagnostics
    }

    pub fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4] {
        &self.artifact_initial_manifests
    }

    pub fn canonical_size_bytes(&self) -> usize {
        self.canonical_bytes.len()
    }

    pub fn content_digest(&self) -> &str {
        &self.content_digest
    }

    pub fn write_canonical(&self, writer: &mut dyn Write) -> Result<(), std::io::Error> {
        writer.write_all(&self.canonical_bytes)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn canonical_bytes(&self) -> &[u8] {
        &self.canonical_bytes
    }
}

fn validate_graph(input: &EvidenceEnvelopeV17Input) -> Result<(), EvidenceV17Error> {
    match &input.request_record.execution {
        None => {
            if input.usage_fact.applicability() != UsageFactApplicability::NotApplicable
                || input.rating_context.is_some()
                || input.cost_fact.is_some()
                || input.terminal_credit.is_some()
            {
                return Err(EvidenceV17Error::PreDispatchGraphInvalid);
            }
        }
        Some(execution) => {
            if input.usage_fact.applicability() != UsageFactApplicability::Applicable
                || input.usage_fact.request_count() != 1
                || input.rating_context.is_none()
                || input.cost_fact.is_none()
            {
                return Err(EvidenceV17Error::DispatchedGraphInvalid);
            }
            if input.request_record.terminal.status == EvidenceTerminalStatusV17::Succeeded
                && input.usage_fact.finality() != UsageFactFinality::Final
            {
                return Err(EvidenceV17Error::DispatchedGraphInvalid);
            }
            let usage_components = input
                .usage_fact
                .components()
                .iter()
                .map(|component| component.identity())
                .collect::<Vec<_>>();
            if usage_components != execution.components.iter().collect::<Vec<_>>() {
                return Err(EvidenceV17Error::ComponentGraphMismatch);
            }
            let context = input.rating_context.as_ref().expect("checked above");
            if context.request_id() != input.request_record.request_id.as_str()
                || context.pricing_at() != execution.dispatched_at
                || !context.is_dispatch_ready()
                || context.components().len() != execution.components.len()
                || context
                    .components()
                    .iter()
                    .zip(&execution.components)
                    .any(|(left, right)| left.identity != *right)
            {
                return Err(EvidenceV17Error::RatingContextMismatch);
            }
            let any_metered = context
                .components()
                .iter()
                .any(|component| component.billing.mode() == crate::enums::BillingMode::Metered);
            if any_metered != execution.credit.is_some() {
                return Err(EvidenceV17Error::CreditContextMismatch);
            }
            if let Some(credit) = &execution.credit {
                let account_currency = CurrencyCode::parse(credit.account_currency.as_str())
                    .map_err(|_| EvidenceV17Error::CreditContextMismatch)?;
                if context.account_currency() != &account_currency {
                    return Err(EvidenceV17Error::CreditContextMismatch);
                }
            }
            let expected_cost = rate_cost_fact_v4(&input.usage_fact, context)
                .map_err(|_| EvidenceV17Error::CostFactMismatch)?;
            if input.cost_fact.as_ref() != Some(&expected_cost) {
                return Err(EvidenceV17Error::CostFactMismatch);
            }
            let expected_credit = if let Some(credit) = &execution.credit {
                TerminalCreditSettlementDraftV2::from_cost_fact(
                    input.request_record.api_key_id,
                    credit.credit_account_id,
                    credit.account_currency,
                    &expected_cost,
                    context,
                )
                .map_err(|_| EvidenceV17Error::CreditSettlementMismatch)?
            } else {
                None
            };
            if input.terminal_credit != expected_credit {
                return Err(EvidenceV17Error::CreditSettlementMismatch);
            }
        }
    }
    Ok(())
}

fn validate_diagnostics(input: &EvidenceEnvelopeV17Input) -> Result<(), EvidenceV17Error> {
    if input.diagnostics.len() > MAX_EVIDENCE_DIAGNOSTICS_V17 {
        return Err(EvidenceV17Error::DiagnosticLimitExceeded);
    }
    let components = input
        .request_record
        .execution
        .as_ref()
        .map(|execution| {
            execution
                .components
                .iter()
                .map(|component| component.component_id)
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();
    let mut sequences = BTreeSet::new();
    for diagnostic in &input.diagnostics {
        if diagnostic.sequence == 0
            || !sequences.insert(diagnostic.sequence)
            || diagnostic
                .component_id
                .is_some_and(|component_id| !components.contains(&component_id))
        {
            return Err(EvidenceV17Error::DiagnosticInvalid);
        }
    }
    if sequences
        .iter()
        .copied()
        .ne((1..=input.diagnostics.len()).map(|value| value as u16))
    {
        return Err(EvidenceV17Error::DiagnosticInvalid);
    }
    Ok(())
}

fn validate_artifacts(input: &EvidenceEnvelopeV17Input) -> Result<(), EvidenceV17Error> {
    if input.artifact_initial_manifests.len() > MAX_ARTIFACT_INITIAL_MANIFESTS_V17 {
        return Err(EvidenceV17Error::ArtifactLimitExceeded);
    }
    let mut kinds = BTreeSet::new();
    for manifest in &input.artifact_initial_manifests {
        manifest
            .validate()
            .map_err(|_| EvidenceV17Error::ArtifactInvalid)?;
        if manifest.request_id() != &input.request_record.request_id
            || !kinds.insert(manifest.artifact_kind())
            || EncodedArtifactManifestV4::from_manifest(manifest).is_err()
        {
            return Err(EvidenceV17Error::ArtifactInvalid);
        }
    }
    Ok(())
}

fn validate_components(components: &[UsageComponentIdentity]) -> Result<(), EvidenceV17Error> {
    if components.is_empty() || components.len() > MAX_USAGE_COMPONENTS {
        return Err(EvidenceV17Error::InvalidExecution);
    }
    let primary_count = components
        .iter()
        .filter(|component| component.role == UsageComponentRole::Primary)
        .count();
    let unique = components
        .iter()
        .map(|component| component.component_id)
        .collect::<BTreeSet<_>>();
    if primary_count != 1 || unique.len() != components.len() {
        Err(EvidenceV17Error::InvalidExecution)
    } else {
        Ok(())
    }
}

fn api_matches_contract(api: ChannelApiId, contract: ApiRequestContractId) -> bool {
    matches!(
        (api, contract),
        (ChannelApiId::Responses, ApiRequestContractId::Responses)
            | (
                ChannelApiId::ChatCompletions | ChannelApiId::OpenaiChat,
                ApiRequestContractId::ChatCompletions
            )
            | (
                ChannelApiId::Embeddings | ChannelApiId::OpenaiEmbeddings,
                ApiRequestContractId::OpenaiEmbeddings
            )
            | (
                ChannelApiId::ImagesGenerations,
                ApiRequestContractId::ImagesGenerations
                    | ApiRequestContractId::SiliconflowImages
                    | ApiRequestContractId::OpenrouterImages
                    | ApiRequestContractId::XaiImagesGenerations
            )
            | (
                ChannelApiId::ImagesEdits,
                ApiRequestContractId::ImagesEdits | ApiRequestContractId::XaiImagesEdits
            )
            | (
                ChannelApiId::Messages,
                ApiRequestContractId::AnthropicMessages
            )
            | (
                ChannelApiId::GenerateContent,
                ApiRequestContractId::GeminiGenerateContent
            )
            | (
                ChannelApiId::CountTokens,
                ApiRequestContractId::GeminiCountTokens
            )
            | (ChannelApiId::Rerank, ApiRequestContractId::CompatibleRerank)
    )
}

#[derive(Serialize)]
struct RatingContextWireV17<'a> {
    schema_version: u16,
    request_id: &'a str,
    pricing_at: i64,
    account_currency: &'a CurrencyCode,
    components: Vec<RatingComponentWireV17<'a>>,
}

#[derive(Serialize)]
struct RatingComponentWireV17<'a> {
    identity: &'a UsageComponentIdentity,
    billing: RatingBillingWireV17<'a>,
    fx: &'a Option<crate::cost::rating::v4::FrozenFxConversionV2>,
}

#[derive(Serialize)]
#[serde(tag = "mode", rename_all = "SCREAMING_SNAKE_CASE")]
enum RatingBillingWireV17<'a> {
    Free {
        retained_rate_card_id: Option<i64>,
        retained_rate_card_version_id: Option<i64>,
    },
    Metered {
        rate_card_id: Option<i64>,
        rate_card_version_id: Option<i64>,
        rate_card_version_no: Option<i64>,
        effective_from: Option<i64>,
        currency: Option<&'a CurrencyCode>,
        pricing_canonical: Option<&'a str>,
        pricing_digest: Option<String>,
        adjustment: Option<crate::cost::rating::v4::FrozenPricingAdjustmentV2>,
    },
}

impl<'a> From<&'a RatingContextV3> for RatingContextWireV17<'a> {
    fn from(context: &'a RatingContextV3) -> Self {
        let components = context
            .components()
            .iter()
            .map(|component| {
                let billing = match &component.billing {
                    ComponentBillingContextV3::Free {
                        retained_rate_card_id,
                        retained_rate_card_version_id,
                    } => RatingBillingWireV17::Free {
                        retained_rate_card_id: *retained_rate_card_id,
                        retained_rate_card_version_id: *retained_rate_card_version_id,
                    },
                    ComponentBillingContextV3::Metered {
                        rate_card,
                        adjustment,
                    } => RatingBillingWireV17::Metered {
                        rate_card_id: rate_card.as_ref().map(|value| value.rate_card_id),
                        rate_card_version_id: rate_card
                            .as_ref()
                            .map(|value| value.rate_card_version_id),
                        rate_card_version_no: rate_card
                            .as_ref()
                            .map(|value| value.rate_card_version_no),
                        effective_from: rate_card.as_ref().map(|value| value.effective_from),
                        currency: rate_card.as_ref().map(|value| &value.currency),
                        pricing_canonical: rate_card
                            .as_ref()
                            .map(|value| value.pricing.canonical()),
                        pricing_digest: rate_card
                            .as_ref()
                            .map(|value| value.pricing.digest().to_hex()),
                        adjustment: *adjustment,
                    },
                };
                RatingComponentWireV17 {
                    identity: &component.identity,
                    billing,
                    fx: &component.fx,
                }
            })
            .collect();
        Self {
            schema_version: context.schema_version(),
            request_id: context.request_id(),
            pricing_at: context.pricing_at(),
            account_currency: context.account_currency(),
            components,
        }
    }
}

#[derive(Serialize)]
struct CanonicalEnvelopeV17<'a> {
    schema_version: u32,
    request_record: &'a RequestRecordV17,
    usage_fact: &'a RequestUsageFact,
    rating_context: Option<RatingContextWireV17<'a>>,
    cost_fact: Option<&'a CostFactV4>,
    terminal_credit: Option<&'a TerminalCreditSettlementDraftV2>,
    diagnostics: &'a [EvidenceDiagnosticV17],
    artifact_initial_manifests: &'a [ArtifactInitialManifestV4],
}

fn encode_input(
    input: &EvidenceEnvelopeV17Input,
) -> Result<crate::canonical::CanonicalJsonBytes, EvidenceV17Error> {
    debug_assert!(MAX_EVIDENCE_ENVELOPE_V17_WORST_CASE_BYTES <= MAX_EVIDENCE_ENVELOPE_V17_BYTES);
    CanonicalJsonCodec::try_new(MAX_EVIDENCE_ENVELOPE_V17_BYTES, MAX_CANONICAL_JSON_DEPTH)
        .map_err(|_| EvidenceV17Error::CanonicalEncoding)?
        .encode(&CanonicalEnvelopeV17 {
            schema_version: EVIDENCE_ENVELOPE_SCHEMA_VERSION_V17,
            request_record: &input.request_record,
            usage_fact: &input.usage_fact,
            rating_context: input.rating_context.as_ref().map(Into::into),
            cost_fact: input.cost_fact.as_ref(),
            terminal_credit: input.terminal_credit.as_ref(),
            diagnostics: &input.diagnostics,
            artifact_initial_manifests: &input.artifact_initial_manifests,
        })
        .map_err(|error| match error {
            crate::canonical::CanonicalJsonError::OutputTooLarge => {
                EvidenceV17Error::EnvelopeTooLarge
            }
            _ => EvidenceV17Error::CanonicalEncoding,
        })
}

mod sealed {
    pub trait EvidencePayloadV17 {}
}

/// Closed current-writer surface. Only the sealed V17 envelope can be admitted.
pub trait EvidenceEnvelopePayloadV17: sealed::EvidencePayloadV17 {
    fn schema_version(&self) -> u32;
    fn request_id(&self) -> &RequestRecordId;
    fn canonical_size_bytes(&self) -> usize;
    fn content_digest(&self) -> &str;
}

impl sealed::EvidencePayloadV17 for EvidenceEnvelopeV17 {}

impl EvidenceEnvelopePayloadV17 for EvidenceEnvelopeV17 {
    fn schema_version(&self) -> u32 {
        self.schema_version()
    }

    fn request_id(&self) -> &RequestRecordId {
        self.request_id()
    }

    fn canonical_size_bytes(&self) -> usize {
        self.canonical_size_bytes()
    }

    fn content_digest(&self) -> &str {
        self.content_digest()
    }
}

#[derive(Clone, Debug)]
pub struct EvidenceAdmissionBudgetV17 {
    capacity_bytes: usize,
    used_bytes: Arc<AtomicUsize>,
}

impl EvidenceAdmissionBudgetV17 {
    pub fn try_new(capacity_bytes: usize) -> Result<Self, EvidenceV17Error> {
        if capacity_bytes == 0 {
            return Err(EvidenceV17Error::InvalidBudget);
        }
        Ok(Self {
            capacity_bytes,
            used_bytes: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub fn try_reserve(
        &self,
        envelope: &EvidenceEnvelopeV17,
    ) -> Result<EvidenceAdmissionPermitV17, EvidenceV17Error> {
        let bytes = envelope.canonical_size_bytes();
        let mut current = self.used_bytes.load(Ordering::Acquire);
        loop {
            let next = current
                .checked_add(bytes)
                .ok_or(EvidenceV17Error::BudgetExhausted)?;
            if next > self.capacity_bytes {
                return Err(EvidenceV17Error::BudgetExhausted);
            }
            match self.used_bytes.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Ok(EvidenceAdmissionPermitV17 {
                        bytes,
                        used_bytes: Arc::clone(&self.used_bytes),
                    });
                }
                Err(observed) => current = observed,
            }
        }
    }

    pub fn used_bytes(&self) -> usize {
        self.used_bytes.load(Ordering::Acquire)
    }
}

#[derive(Debug)]
pub struct EvidenceAdmissionPermitV17 {
    bytes: usize,
    used_bytes: Arc<AtomicUsize>,
}

impl EvidenceAdmissionPermitV17 {
    pub const fn bytes(&self) -> usize {
        self.bytes
    }
}

impl Drop for EvidenceAdmissionPermitV17 {
    fn drop(&mut self) {
        let previous = self.used_bytes.fetch_sub(self.bytes, Ordering::AcqRel);
        debug_assert!(previous >= self.bytes);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum EvidenceV17Error {
    #[error("Evidence V17 request record is invalid")]
    InvalidRecord,
    #[error("Evidence V17 execution snapshot is invalid")]
    InvalidExecution,
    #[error("pre-dispatch evidence contains dispatched facts")]
    PreDispatchGraphInvalid,
    #[error("dispatched evidence omits required frozen facts")]
    DispatchedGraphInvalid,
    #[error("Evidence V17 component graphs disagree")]
    ComponentGraphMismatch,
    #[error("RatingContext V3 does not match the execution snapshot")]
    RatingContextMismatch,
    #[error("CostFact V4 does not match deterministic rating")]
    CostFactMismatch,
    #[error("credit context does not match metered components")]
    CreditContextMismatch,
    #[error("CreditSettlement V2 does not match deterministic settlement")]
    CreditSettlementMismatch,
    #[error("Evidence V17 diagnostic is invalid")]
    DiagnosticInvalid,
    #[error("Evidence V17 diagnostic collection limit exceeded")]
    DiagnosticLimitExceeded,
    #[error("Evidence V17 Artifact manifest is invalid")]
    ArtifactInvalid,
    #[error("Evidence V17 Artifact manifest collection limit exceeded")]
    ArtifactLimitExceeded,
    #[error("Evidence V17 canonical encoding failed")]
    CanonicalEncoding,
    #[error("Evidence V17 canonical envelope exceeds its byte budget")]
    EnvelopeTooLarge,
    #[error("Evidence V17 admission budget must be positive")]
    InvalidBudget,
    #[error("Evidence V17 admission budget is exhausted")]
    BudgetExhausted,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        channel::ChannelType,
        cost::{
            rate_card::v2::{
                PriceBandV2, PriceItemV2, PriceProfileV2, PricingPayloadV2, UnitPriceV2,
                ValidatedPricingPayloadV2,
            },
            rating::v4::{ComponentRatingContextV3, FrozenFxConversionV2, FrozenRateCardV2},
        },
        usage::v2::{
            IMAGE_OUTPUT_FINAL, RequestUsageObservation, TOKEN_INPUT_STANDARD,
            TOKEN_OUTPUT_STANDARD, UsageAccountingRole, UsageComponentObservation,
            UsageObservationSemantics, UsageProducerProfileV2, UsageQuantitySource,
        },
    };

    const REQUEST_ID: &str = "7a24ee24-6268-47f0-89ce-e76e501ef101";

    fn currency(value: &str) -> CurrencyCode {
        CurrencyCode::parse(value).unwrap()
    }

    fn identity(scene: BillingScene) -> UsageComponentIdentity {
        UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            scene,
            10,
            20,
            30,
            "public",
            "native",
        )
        .unwrap()
    }

    fn conversation_usage(output: u64, finality: UsageFactFinality) -> RequestUsageFact {
        let mut component = UsageComponentObservation::new(
            identity(BillingScene::Conversation),
            UsageProducerProfileV2::ResponsesConversation,
        )
        .unwrap();
        component
            .observe_quantity(
                TOKEN_INPUT_STANDARD,
                0,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::Absolute,
            )
            .unwrap();
        component
            .observe_quantity(
                TOKEN_OUTPUT_STANDARD,
                output,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        let mut request = RequestUsageObservation::default();
        request.add_component(component).unwrap();
        request.freeze(finality).unwrap()
    }

    fn image_usage() -> RequestUsageFact {
        let mut component = UsageComponentObservation::new(
            identity(BillingScene::ImageGeneration),
            UsageProducerProfileV2::GeminiImagesBridge,
        )
        .unwrap();
        component
            .observe_quantity(
                IMAGE_OUTPUT_FINAL,
                1,
                UsageQuantitySource::GatewayObserved,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        let mut request = RequestUsageObservation::default();
        request.add_component(component).unwrap();
        request.freeze(UsageFactFinality::Final).unwrap()
    }

    fn free_context(scene: BillingScene) -> RatingContextV3 {
        let cny = currency("CNY");
        let component = ComponentRatingContextV3::try_new(
            identity(scene),
            ComponentBillingContextV3::Free {
                retained_rate_card_id: None,
                retained_rate_card_version_id: None,
            },
            None,
            &cny,
            100,
        )
        .unwrap();
        RatingContextV3::try_new(REQUEST_ID, 100, cny, vec![component]).unwrap()
    }

    fn execution(
        identity: UsageComponentIdentity,
        actual_api: ChannelApiIdentity,
        request_contract: ApiRequestContractId,
        credit: Option<CreditAccountSnapshotV17>,
    ) -> ExecutionSnapshotV17 {
        ExecutionSnapshotV17 {
            actual_api,
            request_contract,
            components: vec![identity],
            credit,
            dispatched_at: 100,
        }
    }

    fn record(
        operation: RequestOperation,
        execution: Option<ExecutionSnapshotV17>,
        status: EvidenceTerminalStatusV17,
    ) -> RequestRecordV17 {
        RequestRecordV17 {
            request_id: RequestRecordId::parse(REQUEST_ID).unwrap(),
            api_key_id: 7,
            operation,
            downstream_protocol: DownstreamProtocol::Responses,
            execution,
            terminal: EvidenceTerminalV17 {
                status,
                stage: if status == EvidenceTerminalStatusV17::Rejected {
                    EvidenceTerminalStageV17::PreDispatch
                } else {
                    EvidenceTerminalStageV17::DownstreamDelivery
                },
                downstream_formed: status != EvidenceTerminalStatusV17::Rejected,
            },
        }
    }

    fn free_input() -> EvidenceEnvelopeV17Input {
        let usage = conversation_usage(3, UsageFactFinality::Final);
        let context = free_context(BillingScene::Conversation);
        let cost = rate_cost_fact_v4(&usage, &context).unwrap();
        EvidenceEnvelopeV17Input {
            request_record: record(
                RequestOperation::Conversation,
                Some(execution(
                    identity(BillingScene::Conversation),
                    ChannelApiIdentity {
                        channel_type: ChannelType::Openai,
                        api_id: ChannelApiId::Responses,
                    },
                    ApiRequestContractId::Responses,
                    None,
                )),
                EvidenceTerminalStatusV17::Succeeded,
            ),
            usage_fact: usage,
            rating_context: Some(context),
            cost_fact: Some(cost),
            terminal_credit: None,
            diagnostics: Vec::new(),
            artifact_initial_manifests: Vec::new(),
        }
    }

    fn metered_input() -> EvidenceEnvelopeV17Input {
        let usage = conversation_usage(3, UsageFactFinality::Final);
        let cny = currency("CNY");
        let pricing = ValidatedPricingPayloadV2::try_new(
            BillingScene::Conversation,
            PricingPayloadV2 {
                standard: Some(PriceProfileV2 {
                    tier_basis: None,
                    base: PriceBandV2 {
                        min_basis_quantity: 0,
                        items: [TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD]
                            .into_iter()
                            .map(|key| PriceItemV2 {
                                selector: PriceSelectorV2::Usage { key },
                                unit_price: UnitPriceV2::Flat {
                                    amount_picos: 1,
                                    pricing_quantity: 1,
                                },
                                charge_trigger: None,
                            })
                            .collect(),
                    },
                    tiers: Vec::new(),
                }),
                scheduled: None,
            },
        )
        .unwrap();
        let rate_card = FrozenRateCardV2::try_new(
            40,
            41,
            1,
            0,
            cny.clone(),
            pricing,
            BillingScene::Conversation,
        )
        .unwrap();
        let component = ComponentRatingContextV3::try_new(
            identity(BillingScene::Conversation),
            ComponentBillingContextV3::Metered {
                rate_card: Some(rate_card),
                adjustment: None,
            },
            Some(FrozenFxConversionV2::identity(cny.clone())),
            &cny,
            100,
        )
        .unwrap();
        let context = RatingContextV3::try_new(REQUEST_ID, 100, cny, vec![component]).unwrap();
        let cost = rate_cost_fact_v4(&usage, &context).unwrap();
        let credit = CreditAccountSnapshotV17 {
            api_key_id: 7,
            credit_account_id: 8,
            account_currency: AccountCurrency::Cny,
            verified_at: 90,
        };
        let terminal_credit = TerminalCreditSettlementDraftV2::from_cost_fact(
            7,
            8,
            AccountCurrency::Cny,
            &cost,
            &context,
        )
        .unwrap();
        EvidenceEnvelopeV17Input {
            request_record: record(
                RequestOperation::Conversation,
                Some(execution(
                    identity(BillingScene::Conversation),
                    ChannelApiIdentity {
                        channel_type: ChannelType::Openai,
                        api_id: ChannelApiId::Responses,
                    },
                    ApiRequestContractId::Responses,
                    Some(credit),
                )),
                EvidenceTerminalStatusV17::Succeeded,
            ),
            usage_fact: usage,
            rating_context: Some(context),
            cost_fact: Some(cost),
            terminal_credit,
            diagnostics: Vec::new(),
            artifact_initial_manifests: Vec::new(),
        }
    }

    #[test]
    fn dispatched_v17_is_canonical_bounded_and_current_only() {
        let mut input = free_input();
        input.diagnostics = vec![
            EvidenceDiagnosticV17 {
                sequence: 2,
                code: EvidenceDiagnosticCodeV17::RatingPartial,
                component_id: Some(1),
                selector: None,
            },
            EvidenceDiagnosticV17 {
                sequence: 1,
                code: EvidenceDiagnosticCodeV17::UsageIncomplete,
                component_id: Some(1),
                selector: None,
            },
        ];
        let envelope = EvidenceEnvelopeV17::try_new(input).unwrap();
        assert_eq!(envelope.schema_version(), 17);
        assert_eq!(envelope.content_digest().len(), 64);
        assert_eq!(
            envelope.canonical_size_bytes(),
            envelope.canonical_bytes().len()
        );
        assert!(envelope.canonical_size_bytes() <= MAX_EVIDENCE_ENVELOPE_V17_BYTES);
        assert!(MAX_EVIDENCE_ENVELOPE_V17_WORST_CASE_BYTES <= MAX_EVIDENCE_ENVELOPE_V17_BYTES);
        assert_eq!(envelope.diagnostics()[0].sequence, 1);
        assert_eq!(
            envelope.canonical_bytes(),
            include_str!("fixtures/evidence_v17_golden.json")
                .trim()
                .as_bytes()
        );
        fn admit_current(payload: &impl EvidenceEnvelopePayloadV17) -> u32 {
            payload.schema_version()
        }
        assert_eq!(admit_current(&envelope), 17);
    }

    #[test]
    fn image_operation_and_actual_gemini_api_remain_separate() {
        let usage = image_usage();
        let context = free_context(BillingScene::ImageGeneration);
        let cost = rate_cost_fact_v4(&usage, &context).unwrap();
        let envelope = EvidenceEnvelopeV17::try_new(EvidenceEnvelopeV17Input {
            request_record: record(
                RequestOperation::ImageGeneration,
                Some(execution(
                    identity(BillingScene::ImageGeneration),
                    ChannelApiIdentity {
                        channel_type: ChannelType::Gemini,
                        api_id: ChannelApiId::GenerateContent,
                    },
                    ApiRequestContractId::GeminiGenerateContent,
                    None,
                )),
                EvidenceTerminalStatusV17::Succeeded,
            ),
            usage_fact: usage,
            rating_context: Some(context),
            cost_fact: Some(cost),
            terminal_credit: None,
            diagnostics: Vec::new(),
            artifact_initial_manifests: Vec::new(),
        })
        .unwrap();
        assert_eq!(
            envelope.request_record().operation,
            RequestOperation::ImageGeneration
        );
        assert_eq!(
            envelope
                .request_record()
                .execution
                .as_ref()
                .unwrap()
                .request_contract,
            ApiRequestContractId::GeminiGenerateContent
        );
    }

    #[test]
    fn pre_dispatch_rejection_cannot_forge_execution_or_financial_facts() {
        let record = record(
            RequestOperation::ImageEdit,
            None,
            EvidenceTerminalStatusV17::Rejected,
        );
        let valid = EvidenceEnvelopeV17Input {
            request_record: record.clone(),
            usage_fact: RequestUsageFact::not_applicable(),
            rating_context: None,
            cost_fact: None,
            terminal_credit: None,
            diagnostics: Vec::new(),
            artifact_initial_manifests: Vec::new(),
        };
        assert!(EvidenceEnvelopeV17::try_new(valid.clone()).is_ok());
        let mut forged = valid;
        let free = free_input();
        forged.rating_context = free.rating_context;
        assert_eq!(
            EvidenceEnvelopeV17::try_new(forged),
            Err(EvidenceV17Error::PreDispatchGraphInvalid)
        );
    }

    #[test]
    fn deterministic_cost_and_settlement_tampering_are_rejected() {
        let mut wrong_usage = free_input();
        wrong_usage.usage_fact = conversation_usage(4, UsageFactFinality::Final);
        assert_eq!(
            EvidenceEnvelopeV17::try_new(wrong_usage),
            Err(EvidenceV17Error::CostFactMismatch)
        );

        let mut tampered = metered_input();
        tampered
            .terminal_credit
            .as_mut()
            .unwrap()
            .settlement
            .converted_amount_picos = Some(999);
        assert_eq!(
            EvidenceEnvelopeV17::try_new(tampered),
            Err(EvidenceV17Error::CreditSettlementMismatch)
        );
    }

    #[test]
    fn successful_dispatch_requires_final_usage_and_matching_components() {
        let mut non_final = free_input();
        let usage = conversation_usage(3, UsageFactFinality::NonFinal);
        let context = non_final.rating_context.as_ref().unwrap();
        non_final.cost_fact = Some(rate_cost_fact_v4(&usage, context).unwrap());
        non_final.usage_fact = usage;
        assert_eq!(
            EvidenceEnvelopeV17::try_new(non_final),
            Err(EvidenceV17Error::DispatchedGraphInvalid)
        );

        let mut foreign = free_input();
        foreign
            .request_record
            .execution
            .as_mut()
            .unwrap()
            .components[0]
            .model_id = 999;
        assert_eq!(
            EvidenceEnvelopeV17::try_new(foreign),
            Err(EvidenceV17Error::ComponentGraphMismatch)
        );
    }

    #[test]
    fn diagnostic_limits_and_identity_are_rejected_without_truncation() {
        let mut foreign = free_input();
        foreign.diagnostics = vec![EvidenceDiagnosticV17 {
            sequence: 1,
            code: EvidenceDiagnosticCodeV17::RatingPartial,
            component_id: Some(99),
            selector: None,
        }];
        assert_eq!(
            EvidenceEnvelopeV17::try_new(foreign),
            Err(EvidenceV17Error::DiagnosticInvalid)
        );

        let mut excessive = free_input();
        excessive.diagnostics = (1..=MAX_EVIDENCE_DIAGNOSTICS_V17 + 1)
            .map(|sequence| EvidenceDiagnosticV17 {
                sequence: u16::try_from(sequence).unwrap(),
                code: EvidenceDiagnosticCodeV17::ResourceLimit,
                component_id: Some(1),
                selector: None,
            })
            .collect();
        assert_eq!(
            EvidenceEnvelopeV17::try_new(excessive),
            Err(EvidenceV17Error::DiagnosticLimitExceeded)
        );
    }

    #[test]
    fn admission_permit_releases_budget_on_drop_and_failed_reserve() {
        let envelope = EvidenceEnvelopeV17::try_new(free_input()).unwrap();
        let budget = EvidenceAdmissionBudgetV17::try_new(envelope.canonical_size_bytes()).unwrap();
        let permit = budget.try_reserve(&envelope).unwrap();
        assert_eq!(permit.bytes(), envelope.canonical_size_bytes());
        assert_eq!(budget.used_bytes(), envelope.canonical_size_bytes());
        assert_eq!(
            budget.try_reserve(&envelope).unwrap_err(),
            EvidenceV17Error::BudgetExhausted
        );
        assert_eq!(budget.used_bytes(), envelope.canonical_size_bytes());
        drop(permit);
        assert_eq!(budget.used_bytes(), 0);
        let second = budget.try_reserve(&envelope).unwrap();
        drop(second);
        assert_eq!(budget.used_bytes(), 0);
    }

    #[test]
    fn siliconflow_images_api_is_bound_to_its_distinct_evidence_contract() {
        assert!(api_matches_contract(
            ChannelApiId::ImagesGenerations,
            ApiRequestContractId::SiliconflowImages
        ));
        assert!(!api_matches_contract(
            ChannelApiId::ImagesEdits,
            ApiRequestContractId::SiliconflowImages
        ));
    }

    #[test]
    fn openrouter_images_api_is_bound_to_its_distinct_evidence_contract() {
        assert!(api_matches_contract(
            ChannelApiId::ImagesGenerations,
            ApiRequestContractId::OpenrouterImages
        ));
        assert!(!api_matches_contract(
            ChannelApiId::ImagesEdits,
            ApiRequestContractId::OpenrouterImages
        ));
        assert!(!api_matches_contract(
            ChannelApiId::ImagesGenerations,
            ApiRequestContractId::ImagesEdits
        ));
    }

    #[test]
    fn r105_r109_xai_images_api_is_bound_to_each_distinct_evidence_contract() {
        assert!(api_matches_contract(
            ChannelApiId::ImagesGenerations,
            ApiRequestContractId::XaiImagesGenerations
        ));
        assert!(api_matches_contract(
            ChannelApiId::ImagesEdits,
            ApiRequestContractId::XaiImagesEdits
        ));
        assert!(!api_matches_contract(
            ChannelApiId::ImagesGenerations,
            ApiRequestContractId::XaiImagesEdits
        ));
        assert!(!api_matches_contract(
            ChannelApiId::ImagesEdits,
            ApiRequestContractId::XaiImagesGenerations
        ));
    }

    #[test]
    fn delivery_failure_and_cancellation_keep_deterministic_usage_cost_and_settlement() {
        for (status, code) in [
            (
                EvidenceTerminalStatusV17::DeliveryFailed,
                EvidenceDiagnosticCodeV17::DeliveryFailed,
            ),
            (
                EvidenceTerminalStatusV17::Cancelled,
                EvidenceDiagnosticCodeV17::ClientCancelled,
            ),
        ] {
            let mut input = metered_input();
            input.request_record.terminal.status = status;
            input.diagnostics = vec![EvidenceDiagnosticV17 {
                sequence: 1,
                code,
                component_id: Some(1),
                selector: None,
            }];
            let expected_usage = input.usage_fact.clone();
            let expected_cost = input.cost_fact.clone().unwrap();
            let expected_settlement = input.terminal_credit.clone().unwrap();
            let envelope = EvidenceEnvelopeV17::try_new(input).unwrap();
            assert_eq!(envelope.usage_fact(), &expected_usage);
            assert_eq!(envelope.cost_fact(), Some(&expected_cost));
            assert_eq!(envelope.terminal_credit(), Some(&expected_settlement));
        }
    }
}
