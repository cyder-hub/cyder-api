//! Evidence V18 validates the frozen RatingContext V4 and CostFact V5 graph.
//! Record, usage, diagnostics, artifact, and settlement business contracts
//! remain the existing versions; only the envelope and rating input advance.

use std::{collections::BTreeSet, io::Write};

use serde::Serialize;
use thiserror::Error;

use crate::{
    canonical::{CanonicalJsonCodec, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    cost::{
        rate_card::CurrencyCode,
        rating::v5::{
            ComponentBillingContextV4, CostFactV5, FrozenRateCardAny, RatingContextV4,
            rate_cost_fact_v5,
        },
    },
    credit::settlement_v2::TerminalCreditSettlementDraftV2,
    enums::BillingMode,
    usage::v2::{RequestUsageFact, UsageFactApplicability, UsageFactFinality},
};

use super::{
    ArtifactInitialManifestV4, EncodedArtifactManifestV4, RequestRecordId,
    v17::{EvidenceDiagnosticV17, EvidenceTerminalStatusV17, EvidenceV17Error, RequestRecordV17},
};

pub const EVIDENCE_ENVELOPE_SCHEMA_VERSION_V18: u32 = 18;
pub const EVIDENCE_V18_DIGEST_DOMAIN: &str = "evidence.envelope.v18";
pub const MAX_EVIDENCE_ENVELOPE_V18_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_EVIDENCE_DIAGNOSTICS_V18: usize = 64;
pub const MAX_ARTIFACT_INITIAL_MANIFESTS_V18: usize = 4;

pub type EvidenceDiagnosticV18 = EvidenceDiagnosticV17;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceEnvelopeV18Input {
    pub request_record: RequestRecordV17,
    pub usage_fact: RequestUsageFact,
    pub rating_context: Option<RatingContextV4>,
    pub cost_fact: Option<CostFactV5>,
    pub terminal_credit: Option<TerminalCreditSettlementDraftV2>,
    pub diagnostics: Vec<EvidenceDiagnosticV18>,
    pub artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceEnvelopeV18 {
    request_record: RequestRecordV17,
    usage_fact: RequestUsageFact,
    rating_context: Option<RatingContextV4>,
    cost_fact: Option<CostFactV5>,
    terminal_credit: Option<TerminalCreditSettlementDraftV2>,
    diagnostics: Vec<EvidenceDiagnosticV18>,
    artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    canonical_bytes: Vec<u8>,
    content_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum EvidenceV18Error {
    #[error(transparent)]
    Record(#[from] EvidenceV17Error),
    #[error("pre-dispatch evidence graph is invalid")]
    PreDispatchGraphInvalid,
    #[error("dispatched evidence graph is invalid")]
    DispatchedGraphInvalid,
    #[error("usage and execution components disagree")]
    ComponentGraphMismatch,
    #[error("rating context disagrees with the execution snapshot")]
    RatingContextMismatch,
    #[error("credit context disagrees with the execution snapshot")]
    CreditContextMismatch,
    #[error("CostFact V5 disagrees with frozen rating inputs")]
    CostFactMismatch,
    #[error("credit settlement disagrees with CostFact V5")]
    CreditSettlementMismatch,
    #[error("evidence diagnostic is invalid")]
    DiagnosticInvalid,
    #[error("too many evidence diagnostics")]
    DiagnosticLimitExceeded,
    #[error("artifact manifest is invalid")]
    ArtifactInvalid,
    #[error("too many artifact manifests")]
    ArtifactLimitExceeded,
    #[error("evidence canonical encoding failed")]
    CanonicalEncoding,
}

impl EvidenceEnvelopeV18 {
    pub fn try_new(mut input: EvidenceEnvelopeV18Input) -> Result<Self, EvidenceV18Error> {
        input.request_record = RequestRecordV17::try_new(input.request_record)?;
        validate_graph(&input)?;
        validate_diagnostics(&input)?;
        validate_artifacts(&input)?;
        input
            .diagnostics
            .sort_by_key(|diagnostic| diagnostic.sequence);
        input
            .artifact_initial_manifests
            .sort_by_key(|manifest| manifest.artifact_kind());
        let canonical =
            CanonicalJsonCodec::try_new(MAX_EVIDENCE_ENVELOPE_V18_BYTES, MAX_CANONICAL_JSON_DEPTH)
                .map_err(|_| EvidenceV18Error::CanonicalEncoding)?
                .encode(&CanonicalEnvelopeV18::from(&input))
                .map_err(|_| EvidenceV18Error::CanonicalEncoding)?;
        let content_digest = ContentDigest::compute(
            EVIDENCE_V18_DIGEST_DOMAIN,
            EVIDENCE_ENVELOPE_SCHEMA_VERSION_V18,
            &canonical,
        )
        .map_err(|_| EvidenceV18Error::CanonicalEncoding)?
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

    pub fn request_id(&self) -> &RequestRecordId {
        &self.request_record.request_id
    }
    pub fn request_record(&self) -> &RequestRecordV17 {
        &self.request_record
    }
    pub fn usage_fact(&self) -> &RequestUsageFact {
        &self.usage_fact
    }
    pub fn rating_context(&self) -> Option<&RatingContextV4> {
        self.rating_context.as_ref()
    }
    pub fn cost_fact(&self) -> Option<&CostFactV5> {
        self.cost_fact.as_ref()
    }
    pub fn terminal_credit(&self) -> Option<&TerminalCreditSettlementDraftV2> {
        self.terminal_credit.as_ref()
    }
    pub fn diagnostics(&self) -> &[EvidenceDiagnosticV18] {
        &self.diagnostics
    }
    pub fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4] {
        &self.artifact_initial_manifests
    }
    pub fn canonical_size_bytes(&self) -> usize {
        self.canonical_bytes.len()
    }
    pub fn canonical_bytes(&self) -> &[u8] {
        &self.canonical_bytes
    }
    pub fn content_digest(&self) -> &str {
        &self.content_digest
    }
    pub fn write_canonical(&self, writer: &mut dyn Write) -> std::io::Result<()> {
        writer.write_all(&self.canonical_bytes)
    }
}

fn validate_graph(input: &EvidenceEnvelopeV18Input) -> Result<(), EvidenceV18Error> {
    match &input.request_record.execution {
        None => {
            if input.usage_fact.applicability() != UsageFactApplicability::NotApplicable
                || input.rating_context.is_some()
                || input.cost_fact.is_some()
                || input.terminal_credit.is_some()
            {
                return Err(EvidenceV18Error::PreDispatchGraphInvalid);
            }
        }
        Some(execution) => {
            if input.usage_fact.applicability() != UsageFactApplicability::Applicable
                || input.usage_fact.request_count() != 1
                || input.rating_context.is_none()
                || input.cost_fact.is_none()
            {
                return Err(EvidenceV18Error::DispatchedGraphInvalid);
            }
            if input.request_record.terminal.status == EvidenceTerminalStatusV17::Succeeded
                && input.usage_fact.finality() != UsageFactFinality::Final
            {
                return Err(EvidenceV18Error::DispatchedGraphInvalid);
            }
            let usage_components = input
                .usage_fact
                .components()
                .iter()
                .map(|component| component.identity())
                .collect::<Vec<_>>();
            if usage_components != execution.components.iter().collect::<Vec<_>>() {
                return Err(EvidenceV18Error::ComponentGraphMismatch);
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
                return Err(EvidenceV18Error::RatingContextMismatch);
            }
            let any_metered = context
                .components()
                .iter()
                .any(|component| component.billing.mode() == BillingMode::Metered);
            if any_metered != execution.credit.is_some() {
                return Err(EvidenceV18Error::CreditContextMismatch);
            }
            if let Some(credit) = &execution.credit {
                let currency = CurrencyCode::parse(credit.account_currency.as_str())
                    .map_err(|_| EvidenceV18Error::CreditContextMismatch)?;
                if context.account_currency() != &currency {
                    return Err(EvidenceV18Error::CreditContextMismatch);
                }
            }
            let expected_cost = rate_cost_fact_v5(&input.usage_fact, context)
                .map_err(|_| EvidenceV18Error::CostFactMismatch)?;
            if input.cost_fact.as_ref() != Some(&expected_cost) {
                return Err(EvidenceV18Error::CostFactMismatch);
            }
            let expected_credit = if let Some(credit) = &execution.credit {
                TerminalCreditSettlementDraftV2::from_cost_fact(
                    input.request_record.api_key_id,
                    credit.credit_account_id,
                    credit.account_currency,
                    expected_cost.calculation_fact(),
                    context.calculation_context(),
                )
                .map_err(|_| EvidenceV18Error::CreditSettlementMismatch)?
            } else {
                None
            };
            if input.terminal_credit != expected_credit {
                return Err(EvidenceV18Error::CreditSettlementMismatch);
            }
        }
    }
    Ok(())
}

fn validate_diagnostics(input: &EvidenceEnvelopeV18Input) -> Result<(), EvidenceV18Error> {
    if input.diagnostics.len() > MAX_EVIDENCE_DIAGNOSTICS_V18 {
        return Err(EvidenceV18Error::DiagnosticLimitExceeded);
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
                .is_some_and(|id| !components.contains(&id))
        {
            return Err(EvidenceV18Error::DiagnosticInvalid);
        }
    }
    if sequences
        .iter()
        .copied()
        .ne((1..=input.diagnostics.len()).map(|value| value as u16))
    {
        return Err(EvidenceV18Error::DiagnosticInvalid);
    }
    Ok(())
}

fn validate_artifacts(input: &EvidenceEnvelopeV18Input) -> Result<(), EvidenceV18Error> {
    if input.artifact_initial_manifests.len() > MAX_ARTIFACT_INITIAL_MANIFESTS_V18 {
        return Err(EvidenceV18Error::ArtifactLimitExceeded);
    }
    let mut kinds = BTreeSet::new();
    for manifest in &input.artifact_initial_manifests {
        manifest
            .validate()
            .map_err(|_| EvidenceV18Error::ArtifactInvalid)?;
        if manifest.request_id() != &input.request_record.request_id
            || !kinds.insert(manifest.artifact_kind())
            || EncodedArtifactManifestV4::from_manifest(manifest).is_err()
        {
            return Err(EvidenceV18Error::ArtifactInvalid);
        }
    }
    Ok(())
}

#[derive(Serialize)]
struct RatingContextWireV18<'a> {
    schema_version: u16,
    request_id: &'a str,
    pricing_at: i64,
    account_currency: &'a CurrencyCode,
    components: Vec<RatingComponentWireV18<'a>>,
}

#[derive(Serialize)]
struct RatingComponentWireV18<'a> {
    identity: &'a crate::usage::v2::UsageComponentIdentity,
    billing: RatingBillingWireV18<'a>,
    fx: &'a Option<crate::cost::rating::v4::FrozenFxConversionV2>,
}

#[derive(Serialize)]
#[serde(tag = "mode", rename_all = "SCREAMING_SNAKE_CASE")]
enum RatingBillingWireV18<'a> {
    Free {
        retained_rate_card_id: Option<i64>,
        retained_rate_card_version_id: Option<i64>,
    },
    Metered {
        card: Option<RatingCardWireV18<'a>>,
        adjustment: Option<crate::cost::rating::v4::FrozenPricingAdjustmentV2>,
    },
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
enum RatingCardWireV18<'a> {
    V2 {
        rate_card_id: i64,
        version_id: i64,
        version_no: i64,
        effective_from: i64,
        currency: &'a CurrencyCode,
        pricing_canonical: &'a str,
        pricing_digest: String,
    },
    V3 {
        rate_card_id: i64,
        version_id: i64,
        version_no: i64,
        effective_from: i64,
        currency: &'a CurrencyCode,
        pricing_canonical: &'a str,
        pricing_digest: String,
        schedule: Option<&'a crate::cost::rating::v5::FrozenScheduleSelectionV1>,
    },
}

impl<'a> From<&'a RatingContextV4> for RatingContextWireV18<'a> {
    fn from(context: &'a RatingContextV4) -> Self {
        let components = context
            .components()
            .iter()
            .map(|component| {
                let billing = match &component.billing {
                    ComponentBillingContextV4::Free {
                        retained_rate_card_id,
                        retained_rate_card_version_id,
                    } => RatingBillingWireV18::Free {
                        retained_rate_card_id: *retained_rate_card_id,
                        retained_rate_card_version_id: *retained_rate_card_version_id,
                    },
                    ComponentBillingContextV4::Metered {
                        rate_card,
                        adjustment,
                    } => RatingBillingWireV18::Metered {
                        card: rate_card.as_ref().map(|card| match card {
                            FrozenRateCardAny::V2(card) => RatingCardWireV18::V2 {
                                rate_card_id: card.rate_card_id,
                                version_id: card.rate_card_version_id,
                                version_no: card.rate_card_version_no,
                                effective_from: card.effective_from,
                                currency: &card.currency,
                                pricing_canonical: card.pricing.canonical(),
                                pricing_digest: card.pricing.digest().to_hex(),
                            },
                            FrozenRateCardAny::V3(card) => RatingCardWireV18::V3 {
                                rate_card_id: card.rate_card_id(),
                                version_id: card.rate_card_version_id(),
                                version_no: card.rate_card_version_no(),
                                effective_from: card.effective_from(),
                                currency: card.currency(),
                                pricing_canonical: card.pricing().canonical(),
                                pricing_digest: card.pricing().digest().to_hex(),
                                schedule: card.schedule(),
                            },
                        }),
                        adjustment: *adjustment,
                    },
                };
                RatingComponentWireV18 {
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
struct CanonicalEnvelopeV18<'a> {
    schema_version: u32,
    request_record: &'a RequestRecordV17,
    usage_fact: &'a RequestUsageFact,
    rating_context: Option<RatingContextWireV18<'a>>,
    cost_fact: Option<&'a CostFactV5>,
    terminal_credit: Option<&'a TerminalCreditSettlementDraftV2>,
    diagnostics: &'a [EvidenceDiagnosticV18],
    artifact_initial_manifests: &'a [ArtifactInitialManifestV4],
}

impl<'a> From<&'a EvidenceEnvelopeV18Input> for CanonicalEnvelopeV18<'a> {
    fn from(input: &'a EvidenceEnvelopeV18Input) -> Self {
        Self {
            schema_version: EVIDENCE_ENVELOPE_SCHEMA_VERSION_V18,
            request_record: &input.request_record,
            usage_fact: &input.usage_fact,
            rating_context: input.rating_context.as_ref().map(Into::into),
            cost_fact: input.cost_fact.as_ref(),
            terminal_credit: input.terminal_credit.as_ref(),
            diagnostics: &input.diagnostics,
            artifact_initial_manifests: &input.artifact_initial_manifests,
        }
    }
}

#[cfg(test)]
mod tests;
