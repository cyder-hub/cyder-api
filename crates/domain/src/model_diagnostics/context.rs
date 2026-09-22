use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    canonical::{CanonicalJsonCodec, CanonicalJsonError, ContentDigest, ContentDigestError},
    request_evidence::{DiagnosticApiSelectionProof, RequestRecordId},
};

use super::{DIAGNOSTIC_TEMPLATE_VERSION, DiagnosticCaseId, DiagnosticEntryKind, diagnostic_case};

pub const DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION: u32 = 1;
pub const DIAGNOSTIC_REQUEST_CONTEXT_DIGEST_DOMAIN: &str = "request-diagnostic-context";
pub const MAX_DIAGNOSTIC_REQUEST_CONTEXT_BYTES: usize = 8_192;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticRequestContextInput {
    pub schema_version: u32,
    pub request_id: RequestRecordId,
    pub entry_kind: DiagnosticEntryKind,
    pub case_id: DiagnosticCaseId,
    pub template_version: u32,
    pub step_ordinal: u8,
    pub selection: DiagnosticApiSelectionProof,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiagnosticRequestContext {
    schema_version: u32,
    request_id: RequestRecordId,
    entry_kind: DiagnosticEntryKind,
    case_id: DiagnosticCaseId,
    template_version: u32,
    step_ordinal: u8,
    selection: DiagnosticApiSelectionProof,
}

#[derive(Debug, Error)]
pub enum DiagnosticRequestContextError {
    #[error("diagnostic request context has an unsupported schema or template version")]
    UnsupportedVersion,
    #[error("diagnostic request context does not match its request, entry, case, or step")]
    InconsistentContext,
    #[error("diagnostic request context exceeds its canonical payload budget")]
    TooLarge,
    #[error("diagnostic request context payload is not canonical")]
    NonCanonical,
    #[error("diagnostic request context canonical JSON is invalid")]
    Canonical(#[from] CanonicalJsonError),
    #[error("diagnostic request context digest is invalid")]
    Digest(#[from] ContentDigestError),
}

impl DiagnosticRequestContext {
    pub fn try_new(
        input: DiagnosticRequestContextInput,
    ) -> Result<Self, DiagnosticRequestContextError> {
        if input.schema_version != DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION
            // Historical immutable contexts retain their original templates.
            || !(1..=DIAGNOSTIC_TEMPLATE_VERSION).contains(&input.template_version)
        {
            return Err(DiagnosticRequestContextError::UnsupportedVersion);
        }
        RequestRecordId::parse(input.request_id.as_str())
            .map_err(|_| DiagnosticRequestContextError::InconsistentContext)?;
        let case = diagnostic_case(input.case_id);
        if input.entry_kind != input.selection.entry_kind()
            || input.case_id != input.selection.case_id()
            || input.step_ordinal == 0
            || input.step_ordinal > case.max_requests
        {
            return Err(DiagnosticRequestContextError::InconsistentContext);
        }
        let value = Self {
            schema_version: input.schema_version,
            request_id: input.request_id,
            entry_kind: input.entry_kind,
            case_id: input.case_id,
            template_version: input.template_version,
            step_ordinal: input.step_ordinal,
            selection: input.selection,
        };
        if value.canonical_payload()?.len() > MAX_DIAGNOSTIC_REQUEST_CONTEXT_BYTES {
            return Err(DiagnosticRequestContextError::TooLarge);
        }
        Ok(value)
    }

    pub fn decode(payload: &str) -> Result<Self, DiagnosticRequestContextError> {
        if payload.len() > MAX_DIAGNOSTIC_REQUEST_CONTEXT_BYTES {
            return Err(DiagnosticRequestContextError::TooLarge);
        }
        let input = context_codec().decode::<DiagnosticRequestContextInput>(payload.as_bytes())?;
        let value = Self::try_new(input)?;
        if value.canonical_payload()?.as_bytes() != payload.as_bytes() {
            return Err(DiagnosticRequestContextError::NonCanonical);
        }
        Ok(value)
    }

    pub fn canonical_payload(&self) -> Result<String, DiagnosticRequestContextError> {
        let bytes = context_codec().encode(self)?;
        if bytes.len() > MAX_DIAGNOSTIC_REQUEST_CONTEXT_BYTES {
            return Err(DiagnosticRequestContextError::TooLarge);
        }
        String::from_utf8(bytes.into_vec()).map_err(|_| DiagnosticRequestContextError::NonCanonical)
    }

    pub fn content_digest(&self) -> Result<ContentDigest, DiagnosticRequestContextError> {
        let canonical = context_codec().encode(self)?;
        Ok(ContentDigest::compute(
            DIAGNOSTIC_REQUEST_CONTEXT_DIGEST_DOMAIN,
            self.schema_version,
            &canonical,
        )?)
    }

    pub const fn schema_version(&self) -> u32 {
        self.schema_version
    }
    pub fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }
    pub const fn entry_kind(&self) -> DiagnosticEntryKind {
        self.entry_kind
    }
    pub const fn case_id(&self) -> DiagnosticCaseId {
        self.case_id
    }
    pub const fn template_version(&self) -> u32 {
        self.template_version
    }
    pub const fn step_ordinal(&self) -> u8 {
        self.step_ordinal
    }
    pub fn selection(&self) -> &DiagnosticApiSelectionProof {
        &self.selection
    }
}

fn context_codec() -> CanonicalJsonCodec {
    CanonicalJsonCodec::try_new(MAX_DIAGNOSTIC_REQUEST_CONTEXT_BYTES, 32)
        .expect("diagnostic request context codec limits are valid")
}
