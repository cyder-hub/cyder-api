//! Evidence V20 freezes the authenticated downstream User identity beside the
//! unchanged V19 request, Usage V2, Rating V5, Cost V6 and Settlement V3 graph.

use std::io::Write;

use serde::Serialize;
use thiserror::Error;

use crate::{
    canonical::{CanonicalJsonCodec, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    user::UserIdentity,
};

use super::{
    RequestRecordId,
    v17::RequestRecordV17,
    v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input, EvidenceV19Error},
};

pub const EVIDENCE_ENVELOPE_SCHEMA_VERSION_V20: u32 = 20;
pub const EVIDENCE_V20_DIGEST_DOMAIN: &str = "evidence.envelope.v20";
pub const MAX_EVIDENCE_ENVELOPE_V20_BYTES: usize = 32 * 1024 * 1024 + 512;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceEnvelopeV20Input {
    pub user_identity: UserIdentity,
    pub graph: EvidenceEnvelopeV19Input,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceEnvelopeV20 {
    user_identity: UserIdentity,
    graph: EvidenceEnvelopeV19,
    canonical_bytes: Vec<u8>,
    content_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum EvidenceV20Error {
    #[error(transparent)]
    Graph(#[from] EvidenceV19Error),
    #[error("Evidence V20 canonical encoding failed")]
    CanonicalEncoding,
}

impl EvidenceEnvelopeV20 {
    pub fn try_new(input: EvidenceEnvelopeV20Input) -> Result<Self, EvidenceV20Error> {
        let graph = EvidenceEnvelopeV19::try_new(input.graph)?;
        let canonical =
            CanonicalJsonCodec::try_new(MAX_EVIDENCE_ENVELOPE_V20_BYTES, MAX_CANONICAL_JSON_DEPTH)
                .map_err(|_| EvidenceV20Error::CanonicalEncoding)?
                .encode(&CanonicalEnvelopeV20 {
                    schema_version: EVIDENCE_ENVELOPE_SCHEMA_VERSION_V20,
                    user_identity: &input.user_identity,
                    request_record: graph.request_record(),
                    usage_fact: graph.usage_fact(),
                    rating_context: graph.rating_context(),
                    cost_fact: graph.cost_fact(),
                    terminal_credit: graph.terminal_credit(),
                    diagnostics: graph.diagnostics(),
                    artifact_initial_manifests: graph.artifact_initial_manifests(),
                })
                .map_err(|_| EvidenceV20Error::CanonicalEncoding)?;
        let content_digest = ContentDigest::compute(
            EVIDENCE_V20_DIGEST_DOMAIN,
            EVIDENCE_ENVELOPE_SCHEMA_VERSION_V20,
            &canonical,
        )
        .map_err(|_| EvidenceV20Error::CanonicalEncoding)?
        .to_hex();
        Ok(Self {
            user_identity: input.user_identity,
            graph,
            canonical_bytes: canonical.into_vec(),
            content_digest,
        })
    }

    pub fn user_identity(&self) -> &UserIdentity {
        &self.user_identity
    }

    pub fn graph(&self) -> &EvidenceEnvelopeV19 {
        &self.graph
    }

    pub fn request_id(&self) -> &RequestRecordId {
        self.graph.request_id()
    }

    pub fn request_record(&self) -> &RequestRecordV17 {
        self.graph.request_record()
    }

    pub fn canonical_bytes(&self) -> &[u8] {
        &self.canonical_bytes
    }

    pub fn canonical_size_bytes(&self) -> usize {
        self.canonical_bytes.len()
    }

    pub fn content_digest(&self) -> &str {
        &self.content_digest
    }

    pub fn write_canonical(&self, writer: &mut dyn Write) -> std::io::Result<()> {
        writer.write_all(&self.canonical_bytes)
    }
}

#[derive(Serialize)]
struct CanonicalEnvelopeV20<'a> {
    schema_version: u32,
    user_identity: &'a UserIdentity,
    request_record: &'a RequestRecordV17,
    usage_fact: &'a crate::usage::v2::RequestUsageFact,
    rating_context: Option<&'a crate::cost::rating::v6::RatingContextV5>,
    cost_fact: Option<&'a crate::cost::rating::v6::CostFactV6>,
    terminal_credit: Option<&'a crate::credit::settlement_v3::TerminalCreditSettlementDraftV3>,
    diagnostics: &'a [super::v19::EvidenceDiagnosticV19],
    artifact_initial_manifests: &'a [super::ArtifactInitialManifestV4],
}

#[cfg(test)]
mod tests;
