//! Read-only V15 canonical evidence. This reader never rerates, reconstructs
//! a live request, or implements the current persistence payload trait.

use crate::{
    canonical::{CanonicalJsonCodec, MAX_CANONICAL_JSON_DEPTH},
    channel::{FrozenChannelApiIdentity, HISTORICAL_CHANNEL_RULES_V1},
    request_evidence::RequestRecordId,
};
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::DiagnosticTimelineV2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceEnvelopeV15 {
    canonical_bytes: Vec<u8>,
    request_id: RequestRecordId,
    content_sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("historical Evidence V15 canonical payload, digest or frozen identity is invalid")]
pub struct EvidenceEnvelopeV15ReadError;

impl EvidenceEnvelopeV15 {
    pub fn decode(
        bytes: &[u8],
        expected_sha256: &str,
        maximum_bytes: usize,
    ) -> Result<Self, EvidenceEnvelopeV15ReadError> {
        let digest = format!("{:x}", Sha256::digest(bytes));
        if digest != expected_sha256 {
            return Err(EvidenceEnvelopeV15ReadError);
        }
        let codec = CanonicalJsonCodec::try_new(maximum_bytes, MAX_CANONICAL_JSON_DEPTH)
            .map_err(|_| EvidenceEnvelopeV15ReadError)?;
        let value: serde_json::Value = codec
            .decode(bytes)
            .map_err(|_| EvidenceEnvelopeV15ReadError)?;
        if value["schema_version"] != 15 || value["diagnostic_timeline_schema_version"] != 2 {
            return Err(EvidenceEnvelopeV15ReadError);
        }
        let request_id = RequestRecordId::parse(
            value["request_id"]
                .as_str()
                .ok_or(EvidenceEnvelopeV15ReadError)?,
        )
        .map_err(|_| EvidenceEnvelopeV15ReadError)?;
        if value["request_record"]["request_id"].as_str() != Some(request_id.as_str()) {
            return Err(EvidenceEnvelopeV15ReadError);
        }
        let timeline = DiagnosticTimelineV2::decode(
            2,
            value["diagnostic_timeline_payload"]
                .as_str()
                .ok_or(EvidenceEnvelopeV15ReadError)?,
        )
        .map_err(|_| EvidenceEnvelopeV15ReadError)?;
        if timeline.request_id() != &request_id
            || timeline.digest().to_hex() != value["diagnostic_timeline_digest"]
        {
            return Err(EvidenceEnvelopeV15ReadError);
        }
        if let Some(target) = value["request_record"]["target"]["channel_api"].as_object() {
            let identity: FrozenChannelApiIdentity = serde_json::from_value(
                target
                    .get("identity")
                    .ok_or(EvidenceEnvelopeV15ReadError)?
                    .clone(),
            )
            .map_err(|_| EvidenceEnvelopeV15ReadError)?;
            if identity.rules_version() != HISTORICAL_CHANNEL_RULES_V1 {
                return Err(EvidenceEnvelopeV15ReadError);
            }
        }
        Ok(Self {
            canonical_bytes: bytes.to_vec(),
            request_id,
            content_sha256: digest,
        })
    }

    pub fn canonical_bytes(&self) -> &[u8] {
        &self.canonical_bytes
    }
    pub fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }
    pub fn content_sha256(&self) -> &str {
        &self.content_sha256
    }
}
