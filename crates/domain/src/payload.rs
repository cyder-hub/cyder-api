//! Fixed byte budget for the current persisted request-patch payload.

use serde::Serialize;
use thiserror::Error;

use crate::canonical::{
    CanonicalJsonBytes, CanonicalJsonCodec, CanonicalJsonError, MAX_CANONICAL_JSON_DEPTH,
};

pub const MAX_DIAGNOSTIC_PAYLOAD_BYTES: usize = 256 * 1024;
pub const MAX_ARTIFACT_MANIFEST_PAYLOAD_BYTES: usize = 16 * 1024;
pub const MAX_REQUEST_PATCH_RULES: usize = 128;
pub const MAX_REQUEST_PATCH_VALUE_BYTES: usize = 64 * 1024;
pub const MAX_REQUEST_PATCH_JSON_DEPTH: usize = 16;
pub const MAX_REQUEST_PATCH_TARGET_BYTES: usize = 1_024;
pub const MAX_REQUEST_PATCH_DESCRIPTION_CHARS: usize = 500;

const MAX_JSON_ESCAPE_BYTES_PER_INPUT_BYTE: usize = 6;
const MAX_REQUEST_PATCH_RULE_CANONICAL_BYTES: usize = 256
    + MAX_REQUEST_PATCH_VALUE_BYTES
    + MAX_REQUEST_PATCH_TARGET_BYTES * MAX_JSON_ESCAPE_BYTES_PER_INPUT_BYTE
    + MAX_REQUEST_PATCH_DESCRIPTION_CHARS * MAX_JSON_ESCAPE_BYTES_PER_INPUT_BYTE;
pub const MAX_REQUEST_PATCH_PAYLOAD_BYTES: usize =
    512 + MAX_REQUEST_PATCH_RULES * MAX_REQUEST_PATCH_RULE_CANONICAL_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PayloadKind {
    RequestPatch,
}

impl PayloadKind {
    pub const fn max_bytes(self) -> usize {
        match self {
            Self::RequestPatch => MAX_REQUEST_PATCH_PAYLOAD_BYTES,
        }
    }

    pub const fn max_depth(self) -> usize {
        MAX_CANONICAL_JSON_DEPTH
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundedPayload {
    kind: PayloadKind,
    canonical: CanonicalJsonBytes,
}

impl BoundedPayload {
    pub fn try_from_json(kind: PayloadKind, input: &[u8]) -> Result<Self, BoundedPayloadError> {
        let canonical =
            CanonicalJsonCodec::try_new(kind.max_bytes(), kind.max_depth())?.canonicalize(input)?;
        Ok(Self { kind, canonical })
    }

    pub fn try_encode<T: Serialize + ?Sized>(
        kind: PayloadKind,
        value: &T,
    ) -> Result<Self, BoundedPayloadError> {
        let canonical =
            CanonicalJsonCodec::try_new(kind.max_bytes(), kind.max_depth())?.encode(value)?;
        Ok(Self { kind, canonical })
    }

    pub const fn kind(&self) -> PayloadKind {
        self.kind
    }

    pub fn canonical_bytes(&self) -> &[u8] {
        self.canonical.as_slice()
    }

    pub const fn canonical(&self) -> &CanonicalJsonBytes {
        &self.canonical
    }

    pub const fn len(&self) -> usize {
        self.canonical.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum BoundedPayloadError {
    #[error(transparent)]
    Canonical(#[from] CanonicalJsonError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_patch_budget_accepts_limit_and_rejects_above() {
        let limit = PayloadKind::RequestPatch.max_bytes();
        let at_limit = serde_json::to_vec(&"x".repeat(limit - 2)).unwrap();
        let above = serde_json::to_vec(&"x".repeat(limit - 1)).unwrap();
        assert_eq!(
            BoundedPayload::try_from_json(PayloadKind::RequestPatch, &at_limit)
                .unwrap()
                .len(),
            limit
        );
        assert!(BoundedPayload::try_from_json(PayloadKind::RequestPatch, &above).is_err());
    }
}
