//! Evidence V21 validates the frozen RatingContext V6 and CostFact V7 graph.
//! Record, usage, diagnostics and artifacts retain their existing contracts;
//! User and captured credential identities are included; Settlement V3 wire is unchanged.

use std::{collections::BTreeSet, io::Write};

use serde::Serialize;
use thiserror::Error;

use crate::{
    canonical::{CanonicalJsonCodec, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    cost::{
        rate_card::CurrencyCode,
        rating::v7::{CostFactV7, RatingContextV6, rate_cost_fact_v7},
    },
    credit::settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
    usage::v2::{RequestUsageFact, UsageFactApplicability, UsageFactFinality},
};

use super::{
    ArtifactInitialManifestV4, EncodedArtifactManifestV4, RequestRecordId,
    v17::{EvidenceDiagnosticV17, EvidenceTerminalStatusV17, EvidenceV17Error, RequestRecordV17},
};

pub const EVIDENCE_ENVELOPE_SCHEMA_VERSION_V21: u32 = 21;
pub const EVIDENCE_V21_DIGEST_DOMAIN: &str = "evidence.envelope.v21";
pub const MAX_EVIDENCE_ENVELOPE_V21_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_EVIDENCE_DIAGNOSTICS_V21: usize = 64;
pub const MAX_ARTIFACT_INITIAL_MANIFESTS_V21: usize = 4;

pub type EvidenceDiagnosticV21 = EvidenceDiagnosticV17;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceEnvelopeV21Input {
    pub user_identity: crate::user::UserIdentity,
    pub credentials: CapturedCredentialIdentityV21,
    pub request_record: RequestRecordV17,
    pub usage_fact: RequestUsageFact,
    pub rating_context: Option<RatingContextV6>,
    pub cost_fact: Option<CostFactV7>,
    pub terminal_credit: Option<TerminalCreditSettlementDraftV3>,
    pub diagnostics: Vec<EvidenceDiagnosticV21>,
    pub artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceEnvelopeV21 {
    user_identity: crate::user::UserIdentity,
    credentials: CapturedCredentialIdentityV21,
    request_record: RequestRecordV17,
    usage_fact: RequestUsageFact,
    rating_context: Option<RatingContextV6>,
    cost_fact: Option<CostFactV7>,
    terminal_credit: Option<TerminalCreditSettlementDraftV3>,
    diagnostics: Vec<EvidenceDiagnosticV21>,
    artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    canonical_bytes: Vec<u8>,
    content_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum EvidenceV21Error {
    #[error(transparent)]
    Record(#[from] EvidenceV17Error),
    #[error("captured credential identities disagree with the request execution")]
    CredentialIdentityMismatch,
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
    #[error("CostFact V7 disagrees with frozen rating inputs")]
    CostFactMismatch,
    #[error("credit settlement disagrees with CostFact V7")]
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

impl EvidenceEnvelopeV21 {
    pub fn try_new(mut input: EvidenceEnvelopeV21Input) -> Result<Self, EvidenceV21Error> {
        input.request_record = RequestRecordV17::try_new(input.request_record)?;
        validate_credentials(&input)?;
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
            CanonicalJsonCodec::try_new(MAX_EVIDENCE_ENVELOPE_V21_BYTES, MAX_CANONICAL_JSON_DEPTH)
                .map_err(|_| EvidenceV21Error::CanonicalEncoding)?
                .encode(&CanonicalEnvelopeV21::from(&input))
                .map_err(|_| EvidenceV21Error::CanonicalEncoding)?;
        let content_digest = ContentDigest::compute(
            EVIDENCE_V21_DIGEST_DOMAIN,
            EVIDENCE_ENVELOPE_SCHEMA_VERSION_V21,
            &canonical,
        )
        .map_err(|_| EvidenceV21Error::CanonicalEncoding)?
        .to_hex();
        Ok(Self {
            user_identity: input.user_identity,
            credentials: input.credentials,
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

    pub fn user_identity(&self) -> &crate::user::UserIdentity {
        &self.user_identity
    }
    pub fn credentials(&self) -> &CapturedCredentialIdentityV21 {
        &self.credentials
    }
    pub fn schema_version(&self) -> u32 {
        EVIDENCE_ENVELOPE_SCHEMA_VERSION_V21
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
    pub fn rating_context(&self) -> Option<&RatingContextV6> {
        self.rating_context.as_ref()
    }
    pub fn cost_fact(&self) -> Option<&CostFactV7> {
        self.cost_fact.as_ref()
    }
    pub fn terminal_credit(&self) -> Option<&TerminalCreditSettlementDraftV3> {
        self.terminal_credit.as_ref()
    }
    pub fn diagnostics(&self) -> &[EvidenceDiagnosticV21] {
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

fn validate_graph(input: &EvidenceEnvelopeV21Input) -> Result<(), EvidenceV21Error> {
    match &input.request_record.execution {
        None => {
            if input.usage_fact.applicability() != UsageFactApplicability::NotApplicable
                || input.rating_context.is_some()
                || input.cost_fact.is_some()
                || input.terminal_credit.is_some()
            {
                return Err(EvidenceV21Error::PreDispatchGraphInvalid);
            }
        }
        Some(execution) => {
            if input.usage_fact.applicability() != UsageFactApplicability::Applicable
                || input.usage_fact.request_count() != 1
                || input.rating_context.is_none()
                || input.cost_fact.is_none()
            {
                return Err(EvidenceV21Error::DispatchedGraphInvalid);
            }
            if input.request_record.terminal.status == EvidenceTerminalStatusV17::Succeeded
                && input.usage_fact.finality() != UsageFactFinality::Final
            {
                return Err(EvidenceV21Error::DispatchedGraphInvalid);
            }
            let usage_components = input
                .usage_fact
                .components()
                .iter()
                .map(|component| component.identity())
                .collect::<Vec<_>>();
            if usage_components != execution.components.iter().collect::<Vec<_>>() {
                return Err(EvidenceV21Error::ComponentGraphMismatch);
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
                return Err(EvidenceV21Error::RatingContextMismatch);
            }
            if context.requires_wallet() != execution.credit.is_some() {
                return Err(EvidenceV21Error::CreditContextMismatch);
            }
            if let Some(credit) = &execution.credit {
                let currency = CurrencyCode::parse(credit.account_currency.as_str())
                    .map_err(|_| EvidenceV21Error::CreditContextMismatch)?;
                if context.account_currency() != Some(&currency) {
                    return Err(EvidenceV21Error::CreditContextMismatch);
                }
            }
            let expected_cost = rate_cost_fact_v7(&input.usage_fact, context)
                .map_err(|_| EvidenceV21Error::CostFactMismatch)?;
            if input.cost_fact.as_ref() != Some(&expected_cost) {
                return Err(EvidenceV21Error::CostFactMismatch);
            }
            let account = execution
                .credit
                .as_ref()
                .map(|credit| CreditSettlementAccountV3 {
                    api_key_id: input.request_record.api_key_id,
                    credit_account_id: credit.credit_account_id,
                    account_currency: credit.account_currency,
                });
            let expected_credit = TerminalCreditSettlementDraftV3::from_cost_fact_v7(
                &expected_cost,
                context,
                account,
            )
            .map_err(|_| EvidenceV21Error::CreditSettlementMismatch)?;
            if input.terminal_credit != expected_credit {
                return Err(EvidenceV21Error::CreditSettlementMismatch);
            }
        }
    }
    Ok(())
}

fn validate_diagnostics(input: &EvidenceEnvelopeV21Input) -> Result<(), EvidenceV21Error> {
    if input.diagnostics.len() > MAX_EVIDENCE_DIAGNOSTICS_V21 {
        return Err(EvidenceV21Error::DiagnosticLimitExceeded);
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
            return Err(EvidenceV21Error::DiagnosticInvalid);
        }
    }
    if sequences
        .iter()
        .copied()
        .ne((1..=input.diagnostics.len()).map(|value| value as u16))
    {
        return Err(EvidenceV21Error::DiagnosticInvalid);
    }
    Ok(())
}

fn validate_artifacts(input: &EvidenceEnvelopeV21Input) -> Result<(), EvidenceV21Error> {
    if input.artifact_initial_manifests.len() > MAX_ARTIFACT_INITIAL_MANIFESTS_V21 {
        return Err(EvidenceV21Error::ArtifactLimitExceeded);
    }
    let mut kinds = BTreeSet::new();
    for manifest in &input.artifact_initial_manifests {
        manifest
            .validate()
            .map_err(|_| EvidenceV21Error::ArtifactInvalid)?;
        if manifest.request_id() != &input.request_record.request_id
            || !kinds.insert(manifest.artifact_kind())
            || EncodedArtifactManifestV4::from_manifest(manifest).is_err()
        {
            return Err(EvidenceV21Error::ArtifactInvalid);
        }
    }
    Ok(())
}

#[derive(Serialize)]
struct CanonicalEnvelopeV21<'a> {
    schema_version: u32,
    user_identity: &'a crate::user::UserIdentity,
    credentials: &'a CapturedCredentialIdentityV21,
    request_record: &'a RequestRecordV17,
    usage_fact: &'a RequestUsageFact,
    rating_context: Option<&'a RatingContextV6>,
    cost_fact: Option<&'a CostFactV7>,
    terminal_credit: Option<&'a TerminalCreditSettlementDraftV3>,
    diagnostics: &'a [EvidenceDiagnosticV21],
    artifact_initial_manifests: &'a [ArtifactInitialManifestV4],
}

impl<'a> From<&'a EvidenceEnvelopeV21Input> for CanonicalEnvelopeV21<'a> {
    fn from(input: &'a EvidenceEnvelopeV21Input) -> Self {
        Self {
            schema_version: EVIDENCE_ENVELOPE_SCHEMA_VERSION_V21,
            user_identity: &input.user_identity,
            credentials: &input.credentials,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CapturedCredentialIdentityV21 {
    pub api_key_credential_id: i64,
    pub provider: Option<CapturedProviderCredentialV21>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CapturedProviderCredentialV21 {
    pub provider_id: i64,
    pub provider_version_id: i64,
    pub provider_credential_id: i64,
    pub credential_form: crate::channel::ChannelCredentialForm,
}
fn validate_credentials(input: &EvidenceEnvelopeV21Input) -> Result<(), EvidenceV21Error> {
    if input.credentials.api_key_credential_id <= 0 {
        return Err(EvidenceV21Error::CredentialIdentityMismatch);
    }
    match (&input.request_record.execution, &input.credentials.provider) {
        (None, None) => {}
        (Some(execution), Some(provider))
            if provider.provider_id > 0
                && provider.provider_version_id > 0
                && provider.provider_credential_id > 0
                && execution
                    .components
                    .iter()
                    .find(|c| c.role == crate::usage::v2::UsageComponentRole::Primary)
                    .is_some_and(|c| c.provider_id == provider.provider_id) => {}
        _ => return Err(EvidenceV21Error::CredentialIdentityMismatch),
    }
    Ok(())
}
#[cfg(test)]
mod tests;
