//! Evidence V19 validates the frozen RatingContext V5 and CostFact V6 graph.
//! Record, usage, diagnostics and artifacts retain their existing contracts;
//! accounting and wallet settlement advance together in this envelope.

use std::{collections::BTreeSet, io::Write};

use serde::Serialize;
use thiserror::Error;

use crate::{
    canonical::{CanonicalJsonCodec, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    cost::{
        rate_card::CurrencyCode,
        rating::v6::{CostFactV6, RatingContextV5, rate_cost_fact_v6},
    },
    credit::settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
    usage::v2::{RequestUsageFact, UsageFactApplicability, UsageFactFinality},
};

use super::{
    ArtifactInitialManifestV4, EncodedArtifactManifestV4, RequestRecordId,
    v17::{EvidenceDiagnosticV17, EvidenceTerminalStatusV17, EvidenceV17Error, RequestRecordV17},
};

pub const EVIDENCE_ENVELOPE_SCHEMA_VERSION_V19: u32 = 19;
pub const EVIDENCE_V19_DIGEST_DOMAIN: &str = "evidence.envelope.v19";
pub const MAX_EVIDENCE_ENVELOPE_V19_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_EVIDENCE_DIAGNOSTICS_V19: usize = 64;
pub const MAX_ARTIFACT_INITIAL_MANIFESTS_V19: usize = 4;

pub type EvidenceDiagnosticV19 = EvidenceDiagnosticV17;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceEnvelopeV19Input {
    pub request_record: RequestRecordV17,
    pub usage_fact: RequestUsageFact,
    pub rating_context: Option<RatingContextV5>,
    pub cost_fact: Option<CostFactV6>,
    pub terminal_credit: Option<TerminalCreditSettlementDraftV3>,
    pub diagnostics: Vec<EvidenceDiagnosticV19>,
    pub artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceEnvelopeV19 {
    request_record: RequestRecordV17,
    usage_fact: RequestUsageFact,
    rating_context: Option<RatingContextV5>,
    cost_fact: Option<CostFactV6>,
    terminal_credit: Option<TerminalCreditSettlementDraftV3>,
    diagnostics: Vec<EvidenceDiagnosticV19>,
    artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    canonical_bytes: Vec<u8>,
    content_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum EvidenceV19Error {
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
    #[error("CostFact V6 disagrees with frozen rating inputs")]
    CostFactMismatch,
    #[error("credit settlement disagrees with CostFact V6")]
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

impl EvidenceEnvelopeV19 {
    pub fn try_new(mut input: EvidenceEnvelopeV19Input) -> Result<Self, EvidenceV19Error> {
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
            CanonicalJsonCodec::try_new(MAX_EVIDENCE_ENVELOPE_V19_BYTES, MAX_CANONICAL_JSON_DEPTH)
                .map_err(|_| EvidenceV19Error::CanonicalEncoding)?
                .encode(&CanonicalEnvelopeV19::from(&input))
                .map_err(|_| EvidenceV19Error::CanonicalEncoding)?;
        let content_digest = ContentDigest::compute(
            EVIDENCE_V19_DIGEST_DOMAIN,
            EVIDENCE_ENVELOPE_SCHEMA_VERSION_V19,
            &canonical,
        )
        .map_err(|_| EvidenceV19Error::CanonicalEncoding)?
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
    pub fn rating_context(&self) -> Option<&RatingContextV5> {
        self.rating_context.as_ref()
    }
    pub fn cost_fact(&self) -> Option<&CostFactV6> {
        self.cost_fact.as_ref()
    }
    pub fn terminal_credit(&self) -> Option<&TerminalCreditSettlementDraftV3> {
        self.terminal_credit.as_ref()
    }
    pub fn diagnostics(&self) -> &[EvidenceDiagnosticV19] {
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

fn validate_graph(input: &EvidenceEnvelopeV19Input) -> Result<(), EvidenceV19Error> {
    match &input.request_record.execution {
        None => {
            if input.usage_fact.applicability() != UsageFactApplicability::NotApplicable
                || input.rating_context.is_some()
                || input.cost_fact.is_some()
                || input.terminal_credit.is_some()
            {
                return Err(EvidenceV19Error::PreDispatchGraphInvalid);
            }
        }
        Some(execution) => {
            if input.usage_fact.applicability() != UsageFactApplicability::Applicable
                || input.usage_fact.request_count() != 1
                || input.rating_context.is_none()
                || input.cost_fact.is_none()
            {
                return Err(EvidenceV19Error::DispatchedGraphInvalid);
            }
            if input.request_record.terminal.status == EvidenceTerminalStatusV17::Succeeded
                && input.usage_fact.finality() != UsageFactFinality::Final
            {
                return Err(EvidenceV19Error::DispatchedGraphInvalid);
            }
            let usage_components = input
                .usage_fact
                .components()
                .iter()
                .map(|component| component.identity())
                .collect::<Vec<_>>();
            if usage_components != execution.components.iter().collect::<Vec<_>>() {
                return Err(EvidenceV19Error::ComponentGraphMismatch);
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
                return Err(EvidenceV19Error::RatingContextMismatch);
            }
            if context.requires_wallet() != execution.credit.is_some() {
                return Err(EvidenceV19Error::CreditContextMismatch);
            }
            if let Some(credit) = &execution.credit {
                let currency = CurrencyCode::parse(credit.account_currency.as_str())
                    .map_err(|_| EvidenceV19Error::CreditContextMismatch)?;
                if context.account_currency() != Some(&currency) {
                    return Err(EvidenceV19Error::CreditContextMismatch);
                }
            }
            let expected_cost = rate_cost_fact_v6(&input.usage_fact, context)
                .map_err(|_| EvidenceV19Error::CostFactMismatch)?;
            if input.cost_fact.as_ref() != Some(&expected_cost) {
                return Err(EvidenceV19Error::CostFactMismatch);
            }
            let account = execution
                .credit
                .as_ref()
                .map(|credit| CreditSettlementAccountV3 {
                    api_key_id: input.request_record.api_key_id,
                    credit_account_id: credit.credit_account_id,
                    account_currency: credit.account_currency,
                });
            let expected_credit =
                TerminalCreditSettlementDraftV3::from_cost_fact(&expected_cost, context, account)
                    .map_err(|_| EvidenceV19Error::CreditSettlementMismatch)?;
            if input.terminal_credit != expected_credit {
                return Err(EvidenceV19Error::CreditSettlementMismatch);
            }
        }
    }
    Ok(())
}

fn validate_diagnostics(input: &EvidenceEnvelopeV19Input) -> Result<(), EvidenceV19Error> {
    if input.diagnostics.len() > MAX_EVIDENCE_DIAGNOSTICS_V19 {
        return Err(EvidenceV19Error::DiagnosticLimitExceeded);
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
            return Err(EvidenceV19Error::DiagnosticInvalid);
        }
    }
    if sequences
        .iter()
        .copied()
        .ne((1..=input.diagnostics.len()).map(|value| value as u16))
    {
        return Err(EvidenceV19Error::DiagnosticInvalid);
    }
    Ok(())
}

fn validate_artifacts(input: &EvidenceEnvelopeV19Input) -> Result<(), EvidenceV19Error> {
    if input.artifact_initial_manifests.len() > MAX_ARTIFACT_INITIAL_MANIFESTS_V19 {
        return Err(EvidenceV19Error::ArtifactLimitExceeded);
    }
    let mut kinds = BTreeSet::new();
    for manifest in &input.artifact_initial_manifests {
        manifest
            .validate()
            .map_err(|_| EvidenceV19Error::ArtifactInvalid)?;
        if manifest.request_id() != &input.request_record.request_id
            || !kinds.insert(manifest.artifact_kind())
            || EncodedArtifactManifestV4::from_manifest(manifest).is_err()
        {
            return Err(EvidenceV19Error::ArtifactInvalid);
        }
    }
    Ok(())
}

#[derive(Serialize)]
struct CanonicalEnvelopeV19<'a> {
    schema_version: u32,
    request_record: &'a RequestRecordV17,
    usage_fact: &'a RequestUsageFact,
    rating_context: Option<&'a RatingContextV5>,
    cost_fact: Option<&'a CostFactV6>,
    terminal_credit: Option<&'a TerminalCreditSettlementDraftV3>,
    diagnostics: &'a [EvidenceDiagnosticV19],
    artifact_initial_manifests: &'a [ArtifactInitialManifestV4],
}

impl<'a> From<&'a EvidenceEnvelopeV19Input> for CanonicalEnvelopeV19<'a> {
    fn from(input: &'a EvidenceEnvelopeV19Input) -> Self {
        Self {
            schema_version: EVIDENCE_ENVELOPE_SCHEMA_VERSION_V19,
            request_record: &input.request_record,
            usage_fact: &input.usage_fact,
            rating_context: input.rating_context.as_ref(),
            cost_fact: input.cost_fact.as_ref(),
            terminal_credit: input.terminal_credit.as_ref(),
            diagnostics: &input.diagnostics,
            artifact_initial_manifests: &input.artifact_initial_manifests,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
