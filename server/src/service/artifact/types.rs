use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::service::request_evidence::RequestRecordId;

pub(crate) const ARTIFACT_SCHEMA_VERSION_V1: u32 = 1;

macro_rules! closed_enum {
    (
        $(#[$meta:meta])*
        $visibility:vis enum $name:ident {
            $($variant:ident => $value:literal),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
        $visibility enum $name {
            $($variant),+
        }

        impl $name {
            #[cfg_attr(not(test), allow(dead_code))]
            pub(crate) const ALL: [Self; closed_enum!(@count $($variant),+)] = [
                $(Self::$variant),+
            ];

            pub(crate) const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $value),+
                }
            }

            pub(crate) fn parse(value: &str) -> Option<Self> {
                match value {
                    $($value => Some(Self::$variant)),+,
                    _ => None,
                }
            }
        }
    };
    (@count $($variant:ident),+) => {
        <[()]>::len(&[$(closed_enum!(@unit $variant)),+])
    };
    (@unit $variant:ident) => { () };
}

closed_enum! {
    /// Request payload stages implemented by Artifact schema v1.
    pub(crate) enum ArtifactKindV1 {
        DownstreamRequest => "DOWNSTREAM_REQUEST",
        UpstreamRequest => "UPSTREAM_REQUEST",
    }
}

impl ArtifactKindV1 {
    pub(crate) const fn file_token(self) -> &'static str {
        match self {
            Self::DownstreamRequest => "downstream-request",
            Self::UpstreamRequest => "upstream-request",
        }
    }

    pub(crate) const fn canonical_order(self) -> u8 {
        match self {
            Self::DownstreamRequest => 0,
            Self::UpstreamRequest => 1,
        }
    }
}

closed_enum! {
    pub(crate) enum ArtifactCaptureOutcomeV1 {
        Complete => "COMPLETE",
        Failed => "FAILED",
    }
}

closed_enum! {
    pub(crate) enum ArtifactBodyRepresentationV1 {
        ExactApplicationBodyV1 => "EXACT_APPLICATION_BODY_V1",
    }
}

closed_enum! {
    pub(crate) enum ArtifactStorageFormatV1 {
        GzipV1 => "GZIP_V1",
    }
}

closed_enum! {
    pub(crate) enum ArtifactStorageBackendV1 {
        Local => "LOCAL",
    }
}

closed_enum! {
    pub(crate) enum ArtifactContentTypeV1 {
        Json => "JSON",
        Text => "TEXT",
        Binary => "BINARY",
        Unknown => "UNKNOWN",
    }
}

impl ArtifactContentTypeV1 {
    pub(crate) fn classify(raw_content_type: Option<&str>) -> Self {
        let Some(raw_content_type) = raw_content_type else {
            return Self::Unknown;
        };
        let Ok(media_type) = raw_content_type.parse::<mime::Mime>() else {
            return Self::Unknown;
        };

        if media_type.type_() == mime::APPLICATION
            && (media_type.subtype() == mime::JSON || media_type.suffix() == Some(mime::JSON))
        {
            Self::Json
        } else if media_type.type_() == mime::TEXT {
            Self::Text
        } else {
            Self::Binary
        }
    }
}

closed_enum! {
    pub(crate) enum ArtifactContentEncodingV1 {
        Identity => "IDENTITY",
        Gzip => "GZIP",
        Other => "OTHER",
    }
}

impl ArtifactContentEncodingV1 {
    pub(crate) fn classify(raw_content_encoding: Option<&str>) -> Self {
        let Some(raw_content_encoding) = raw_content_encoding else {
            return Self::Identity;
        };
        let value = raw_content_encoding.trim();
        if value.eq_ignore_ascii_case("identity") {
            Self::Identity
        } else if value.eq_ignore_ascii_case("gzip") {
            Self::Gzip
        } else {
            Self::Other
        }
    }
}

closed_enum! {
    pub(crate) enum ArtifactFailureCodeV1 {
        BodyReadFailed => "BODY_READ_FAILED",
        BodyLimitExceeded => "BODY_LIMIT_EXCEEDED",
        ItemCapacityExhausted => "ITEM_CAPACITY_EXHAUSTED",
        ByteCapacityExhausted => "BYTE_CAPACITY_EXHAUSTED",
        DiskReserveExhausted => "DISK_RESERVE_EXHAUSTED",
        WriterUnavailable => "WRITER_UNAVAILABLE",
        CompressionFailed => "COMPRESSION_FAILED",
        ObjectWriteFailed => "OBJECT_WRITE_FAILED",
        ObjectFinalizeFailed => "OBJECT_FINALIZE_FAILED",
        ObjectConflict => "OBJECT_CONFLICT",
        CompletionTimeout => "COMPLETION_TIMEOUT",
        ShutdownInterrupted => "SHUTDOWN_INTERRUPTED",
    }
}

closed_enum! {
    pub(crate) enum ArtifactObjectStateV1 {
        Present => "PRESENT",
        NotCreated => "NOT_CREATED",
        Missing => "MISSING",
        Corrupt => "CORRUPT",
    }
}

#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub(crate) struct ArtifactObjectKeyV1(String);

impl ArtifactObjectKeyV1 {
    pub(crate) fn for_request(request_id: &RequestRecordId, kind: ArtifactKindV1) -> Self {
        let request_id = request_id.as_str();
        Self(format!(
            "objects/v1/{}/{}/{request_id}/{}.body.gz",
            &request_id[0..2],
            &request_id[2..4],
            kind.file_token()
        ))
    }

    pub(crate) fn parse_for_request(
        request_id: &RequestRecordId,
        kind: ArtifactKindV1,
        value: impl Into<String>,
    ) -> Result<Self, ArtifactManifestValidationError> {
        let value = value.into();
        let expected = Self::for_request(request_id, kind);
        if value != expected.0 {
            return Err(ArtifactManifestValidationError::ObjectKeyInvalid);
        }
        Ok(Self(value))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ArtifactObjectKeyV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactObjectKeyV1(<redacted>)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct CompleteArtifactManifestInputV1 {
    pub(crate) request_id: RequestRecordId,
    pub(crate) artifact_kind: ArtifactKindV1,
    pub(crate) content_type: ArtifactContentTypeV1,
    pub(crate) content_encoding: ArtifactContentEncodingV1,
    pub(crate) original_size_bytes: i64,
    pub(crate) stored_size_bytes: i64,
    pub(crate) content_sha256: String,
    pub(crate) object_sha256: String,
    pub(crate) object_key: ArtifactObjectKeyV1,
    pub(crate) captured_at: i64,
}

impl fmt::Debug for CompleteArtifactManifestInputV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CompleteArtifactManifestInputV1")
            .field("artifact_kind", &self.artifact_kind)
            .field("content_type", &self.content_type)
            .field("content_encoding", &self.content_encoding)
            .field("original_size_bytes", &self.original_size_bytes)
            .field("stored_size_bytes", &self.stored_size_bytes)
            .field("captured_at", &self.captured_at)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FailedArtifactManifestInputV1 {
    pub(crate) request_id: RequestRecordId,
    pub(crate) artifact_kind: ArtifactKindV1,
    pub(crate) failure_code: ArtifactFailureCodeV1,
    pub(crate) content_type: ArtifactContentTypeV1,
    pub(crate) content_encoding: ArtifactContentEncodingV1,
    pub(crate) original_size_bytes: Option<i64>,
    pub(crate) captured_at: i64,
}

/// Immutable initial Artifact manifest persisted in Evidence Envelope V4.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ArtifactInitialManifestV1 {
    request_id: RequestRecordId,
    artifact_kind: ArtifactKindV1,
    capture_outcome: ArtifactCaptureOutcomeV1,
    failure_code: Option<ArtifactFailureCodeV1>,
    body_representation: ArtifactBodyRepresentationV1,
    storage_format: Option<ArtifactStorageFormatV1>,
    content_type: ArtifactContentTypeV1,
    content_encoding: ArtifactContentEncodingV1,
    original_size_bytes: Option<i64>,
    stored_size_bytes: Option<i64>,
    content_sha256: Option<String>,
    object_sha256: Option<String>,
    storage_backend: Option<ArtifactStorageBackendV1>,
    object_key: Option<ArtifactObjectKeyV1>,
    captured_at: i64,
    #[serde(skip)]
    _sealed: (),
}

impl ArtifactInitialManifestV1 {
    pub(crate) fn try_complete(
        input: CompleteArtifactManifestInputV1,
    ) -> Result<Self, ArtifactManifestValidationError> {
        let manifest = Self {
            request_id: input.request_id,
            artifact_kind: input.artifact_kind,
            capture_outcome: ArtifactCaptureOutcomeV1::Complete,
            failure_code: None,
            body_representation: ArtifactBodyRepresentationV1::ExactApplicationBodyV1,
            storage_format: Some(ArtifactStorageFormatV1::GzipV1),
            content_type: input.content_type,
            content_encoding: input.content_encoding,
            original_size_bytes: Some(input.original_size_bytes),
            stored_size_bytes: Some(input.stored_size_bytes),
            content_sha256: Some(input.content_sha256),
            object_sha256: Some(input.object_sha256),
            storage_backend: Some(ArtifactStorageBackendV1::Local),
            object_key: Some(input.object_key),
            captured_at: input.captured_at,
            _sealed: (),
        };
        manifest.validate()?;
        Ok(manifest)
    }

    pub(crate) fn try_failed(
        input: FailedArtifactManifestInputV1,
    ) -> Result<Self, ArtifactManifestValidationError> {
        let manifest = Self {
            request_id: input.request_id,
            artifact_kind: input.artifact_kind,
            capture_outcome: ArtifactCaptureOutcomeV1::Failed,
            failure_code: Some(input.failure_code),
            body_representation: ArtifactBodyRepresentationV1::ExactApplicationBodyV1,
            storage_format: None,
            content_type: input.content_type,
            content_encoding: input.content_encoding,
            original_size_bytes: input.original_size_bytes,
            stored_size_bytes: None,
            content_sha256: None,
            object_sha256: None,
            storage_backend: None,
            object_key: None,
            captured_at: input.captured_at,
            _sealed: (),
        };
        manifest.validate()?;
        Ok(manifest)
    }

    pub(crate) fn validate(&self) -> Result<(), ArtifactManifestValidationError> {
        if self.captured_at < 0 {
            return Err(ArtifactManifestValidationError::CapturedAtInvalid);
        }
        if self.original_size_bytes.is_some_and(|size| size < 0) {
            return Err(ArtifactManifestValidationError::OriginalSizeInvalid);
        }

        match self.capture_outcome {
            ArtifactCaptureOutcomeV1::Complete => {
                if self.failure_code.is_some()
                    || self.storage_format != Some(ArtifactStorageFormatV1::GzipV1)
                    || self.original_size_bytes.is_none()
                    || self.stored_size_bytes.is_none_or(|size| size <= 0)
                    || self.storage_backend != Some(ArtifactStorageBackendV1::Local)
                    || self.object_key.is_none()
                {
                    return Err(ArtifactManifestValidationError::FieldCombinationInvalid);
                }
                validate_sha256(self.content_sha256.as_deref())?;
                validate_sha256(self.object_sha256.as_deref())?;
                let object_key = self
                    .object_key
                    .as_ref()
                    .ok_or(ArtifactManifestValidationError::FieldCombinationInvalid)?;
                ArtifactObjectKeyV1::parse_for_request(
                    &self.request_id,
                    self.artifact_kind,
                    object_key.as_str(),
                )?;
            }
            ArtifactCaptureOutcomeV1::Failed => {
                if self.failure_code.is_none()
                    || self.storage_format.is_some()
                    || self.stored_size_bytes.is_some()
                    || self.content_sha256.is_some()
                    || self.object_sha256.is_some()
                    || self.storage_backend.is_some()
                    || self.object_key.is_some()
                {
                    return Err(ArtifactManifestValidationError::FieldCombinationInvalid);
                }
                let body_never_formed = matches!(
                    self.failure_code,
                    Some(
                        ArtifactFailureCodeV1::BodyReadFailed
                            | ArtifactFailureCodeV1::BodyLimitExceeded
                    )
                );
                if body_never_formed != self.original_size_bytes.is_none() {
                    return Err(ArtifactManifestValidationError::FieldCombinationInvalid);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub(crate) const fn artifact_kind(&self) -> ArtifactKindV1 {
        self.artifact_kind
    }

    pub(crate) const fn capture_outcome(&self) -> ArtifactCaptureOutcomeV1 {
        self.capture_outcome
    }

    pub(crate) const fn failure_code(&self) -> Option<ArtifactFailureCodeV1> {
        self.failure_code
    }

    pub(crate) const fn body_representation(&self) -> ArtifactBodyRepresentationV1 {
        self.body_representation
    }

    pub(crate) const fn storage_format(&self) -> Option<ArtifactStorageFormatV1> {
        self.storage_format
    }

    pub(crate) const fn content_type(&self) -> ArtifactContentTypeV1 {
        self.content_type
    }

    pub(crate) const fn content_encoding(&self) -> ArtifactContentEncodingV1 {
        self.content_encoding
    }

    pub(crate) const fn original_size_bytes(&self) -> Option<i64> {
        self.original_size_bytes
    }

    pub(crate) const fn stored_size_bytes(&self) -> Option<i64> {
        self.stored_size_bytes
    }

    pub(crate) fn content_sha256(&self) -> Option<&str> {
        self.content_sha256.as_deref()
    }

    pub(crate) fn object_sha256(&self) -> Option<&str> {
        self.object_sha256.as_deref()
    }

    pub(crate) const fn storage_backend(&self) -> Option<ArtifactStorageBackendV1> {
        self.storage_backend
    }

    pub(crate) fn object_key(&self) -> Option<&ArtifactObjectKeyV1> {
        self.object_key.as_ref()
    }

    pub(crate) const fn captured_at(&self) -> i64 {
        self.captured_at
    }

    pub(crate) const fn initial_object_state(&self) -> ArtifactObjectStateV1 {
        match self.capture_outcome {
            ArtifactCaptureOutcomeV1::Complete => ArtifactObjectStateV1::Present,
            ArtifactCaptureOutcomeV1::Failed => ArtifactObjectStateV1::NotCreated,
        }
    }

    pub(crate) fn failed_with(
        &self,
        failure_code: ArtifactFailureCodeV1,
    ) -> ArtifactInitialManifestV1 {
        ArtifactInitialManifestV1::try_failed(FailedArtifactManifestInputV1 {
            request_id: self.request_id.clone(),
            artifact_kind: self.artifact_kind,
            failure_code,
            content_type: self.content_type,
            content_encoding: self.content_encoding,
            original_size_bytes: self.original_size_bytes,
            captured_at: self.captured_at,
        })
        .expect("validated Artifact metadata must create a failed manifest")
    }
}

impl fmt::Debug for ArtifactInitialManifestV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactInitialManifestV1")
            .field("artifact_kind", &self.artifact_kind)
            .field("capture_outcome", &self.capture_outcome)
            .field("failure_code", &self.failure_code)
            .field("body_representation", &self.body_representation)
            .field("storage_format", &self.storage_format)
            .field("content_type", &self.content_type)
            .field("content_encoding", &self.content_encoding)
            .field("original_size_bytes", &self.original_size_bytes)
            .field("stored_size_bytes", &self.stored_size_bytes)
            .field("storage_backend", &self.storage_backend)
            .field("captured_at", &self.captured_at)
            .finish_non_exhaustive()
    }
}

impl ArtifactObjectStateV1 {
    pub(crate) const fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Present, Self::Missing | Self::Corrupt)
                | (Self::Missing, Self::Present | Self::Corrupt)
        )
    }
}

fn validate_sha256(value: Option<&str>) -> Result<(), ArtifactManifestValidationError> {
    let Some(value) = value else {
        return Err(ArtifactManifestValidationError::Sha256Invalid);
    };
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(ArtifactManifestValidationError::Sha256Invalid);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub(crate) enum ArtifactManifestValidationError {
    #[error("artifact captured_at must be a non-negative Unix epoch millisecond value")]
    CapturedAtInvalid,
    #[error("artifact original size must be non-negative")]
    OriginalSizeInvalid,
    #[error("artifact SHA-256 must contain 64 lowercase hexadecimal characters")]
    Sha256Invalid,
    #[error("artifact object key does not match the typed request and kind")]
    ObjectKeyInvalid,
    #[error("artifact initial manifest field combination is invalid")]
    FieldCombinationInvalid,
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST_ID: &str = "018f0f52-9f87-7d6b-bc11-493b7a1a4fb2";
    const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn request_id() -> RequestRecordId {
        RequestRecordId::parse(REQUEST_ID).expect("fixture request id should be canonical")
    }

    fn complete_manifest() -> ArtifactInitialManifestV1 {
        let request_id = request_id();
        ArtifactInitialManifestV1::try_complete(CompleteArtifactManifestInputV1 {
            object_key: ArtifactObjectKeyV1::for_request(
                &request_id,
                ArtifactKindV1::DownstreamRequest,
            ),
            request_id,
            artifact_kind: ArtifactKindV1::DownstreamRequest,
            content_type: ArtifactContentTypeV1::Json,
            content_encoding: ArtifactContentEncodingV1::Identity,
            original_size_bytes: 0,
            stored_size_bytes: 20,
            content_sha256: SHA_A.to_string(),
            object_sha256: SHA_B.to_string(),
            captured_at: 1_724_000_000_000,
        })
        .expect("complete fixture should be valid")
    }

    #[test]
    fn all_closed_enums_have_stable_exhaustive_wire_values() {
        fn assert_wire<T>(values: &[T], expected: &[&str])
        where
            T: Copy + Serialize,
        {
            let actual: Vec<String> = values
                .iter()
                .map(|value| {
                    serde_json::to_value(value)
                        .expect("enum should serialize")
                        .as_str()
                        .expect("enum should serialize as a string")
                        .to_string()
                })
                .collect();
            assert_eq!(actual, expected);
        }

        assert_wire(
            &ArtifactKindV1::ALL,
            &["DOWNSTREAM_REQUEST", "UPSTREAM_REQUEST"],
        );
        assert_wire(&ArtifactCaptureOutcomeV1::ALL, &["COMPLETE", "FAILED"]);
        assert_wire(
            &ArtifactBodyRepresentationV1::ALL,
            &["EXACT_APPLICATION_BODY_V1"],
        );
        assert_wire(&ArtifactStorageFormatV1::ALL, &["GZIP_V1"]);
        assert_wire(&ArtifactStorageBackendV1::ALL, &["LOCAL"]);
        assert_wire(
            &ArtifactContentTypeV1::ALL,
            &["JSON", "TEXT", "BINARY", "UNKNOWN"],
        );
        assert_wire(
            &ArtifactContentEncodingV1::ALL,
            &["IDENTITY", "GZIP", "OTHER"],
        );
        assert_wire(
            &ArtifactFailureCodeV1::ALL,
            &[
                "BODY_READ_FAILED",
                "BODY_LIMIT_EXCEEDED",
                "ITEM_CAPACITY_EXHAUSTED",
                "BYTE_CAPACITY_EXHAUSTED",
                "DISK_RESERVE_EXHAUSTED",
                "WRITER_UNAVAILABLE",
                "COMPRESSION_FAILED",
                "OBJECT_WRITE_FAILED",
                "OBJECT_FINALIZE_FAILED",
                "OBJECT_CONFLICT",
                "COMPLETION_TIMEOUT",
                "SHUTDOWN_INTERRUPTED",
            ],
        );
        assert_wire(
            &ArtifactObjectStateV1::ALL,
            &["PRESENT", "NOT_CREATED", "MISSING", "CORRUPT"],
        );
    }

    #[test]
    fn schema_v1_rejects_future_or_retired_enum_values() {
        for value in [
            "UPSTREAM_RESPONSE",
            "DOWNSTREAM_RESPONSE",
            "PARTIAL",
            "S3",
            "DELETED",
            "EXPIRED",
        ] {
            assert!(serde_json::from_str::<ArtifactKindV1>(&format!("\"{value}\"")).is_err());
            assert!(
                serde_json::from_str::<ArtifactCaptureOutcomeV1>(&format!("\"{value}\"")).is_err()
            );
            assert!(
                serde_json::from_str::<ArtifactStorageBackendV1>(&format!("\"{value}\"")).is_err()
            );
            assert!(
                serde_json::from_str::<ArtifactObjectStateV1>(&format!("\"{value}\"")).is_err()
            );
        }
    }

    #[test]
    fn artifact_kind_order_and_file_tokens_are_fixed() {
        assert_eq!(ArtifactKindV1::DownstreamRequest.canonical_order(), 0);
        assert_eq!(ArtifactKindV1::UpstreamRequest.canonical_order(), 1);
        assert_eq!(
            ArtifactKindV1::DownstreamRequest.file_token(),
            "downstream-request"
        );
        assert_eq!(
            ArtifactKindV1::UpstreamRequest.file_token(),
            "upstream-request"
        );
    }

    #[test]
    fn media_type_and_content_encoding_classification_is_closed() {
        for (raw, expected) in [
            (Some("application/json"), ArtifactContentTypeV1::Json),
            (
                Some("application/problem+json; charset=utf-8"),
                ArtifactContentTypeV1::Json,
            ),
            (
                Some("text/plain; charset=utf-8"),
                ArtifactContentTypeV1::Text,
            ),
            (Some("image/png"), ArtifactContentTypeV1::Binary),
            (Some("not a media type"), ArtifactContentTypeV1::Unknown),
            (None, ArtifactContentTypeV1::Unknown),
        ] {
            assert_eq!(ArtifactContentTypeV1::classify(raw), expected);
        }
        for (raw, expected) in [
            (None, ArtifactContentEncodingV1::Identity),
            (Some("identity"), ArtifactContentEncodingV1::Identity),
            (Some(" GZIP "), ArtifactContentEncodingV1::Gzip),
            (Some("br"), ArtifactContentEncodingV1::Other),
            (Some("gzip, br"), ArtifactContentEncodingV1::Other),
            (Some(""), ArtifactContentEncodingV1::Other),
        ] {
            assert_eq!(ArtifactContentEncodingV1::classify(raw), expected);
        }
    }

    #[test]
    fn complete_and_failed_manifests_enforce_the_closed_field_matrix() {
        let complete = complete_manifest();
        assert_eq!(
            complete.capture_outcome(),
            ArtifactCaptureOutcomeV1::Complete
        );
        assert_eq!(
            complete.initial_object_state(),
            ArtifactObjectStateV1::Present
        );
        assert_eq!(complete.original_size_bytes(), Some(0));
        assert_eq!(complete.stored_size_bytes(), Some(20));
        assert_eq!(
            complete.storage_backend(),
            Some(ArtifactStorageBackendV1::Local)
        );
        assert!(complete.validate().is_ok());

        let failed = ArtifactInitialManifestV1::try_failed(FailedArtifactManifestInputV1 {
            request_id: request_id(),
            artifact_kind: ArtifactKindV1::UpstreamRequest,
            failure_code: ArtifactFailureCodeV1::ByteCapacityExhausted,
            content_type: ArtifactContentTypeV1::Json,
            content_encoding: ArtifactContentEncodingV1::Identity,
            original_size_bytes: Some(42),
            captured_at: 1_724_000_000_001,
        })
        .expect("failed fixture should be valid");
        assert_eq!(failed.capture_outcome(), ArtifactCaptureOutcomeV1::Failed);
        assert_eq!(
            failed.initial_object_state(),
            ArtifactObjectStateV1::NotCreated
        );
        assert_eq!(
            failed.failure_code(),
            Some(ArtifactFailureCodeV1::ByteCapacityExhausted)
        );
        assert_eq!(failed.stored_size_bytes(), None);
        assert_eq!(failed.storage_backend(), None);
        assert!(failed.object_key().is_none());

        for failure_code in [
            ArtifactFailureCodeV1::BodyReadFailed,
            ArtifactFailureCodeV1::BodyLimitExceeded,
        ] {
            ArtifactInitialManifestV1::try_failed(FailedArtifactManifestInputV1 {
                request_id: request_id(),
                artifact_kind: ArtifactKindV1::DownstreamRequest,
                failure_code,
                content_type: ArtifactContentTypeV1::Unknown,
                content_encoding: ArtifactContentEncodingV1::Other,
                original_size_bytes: None,
                captured_at: 1,
            })
            .expect("failure before complete Body formation must not carry a size");
        }
    }

    #[test]
    fn manifest_rejects_invalid_sizes_hashes_keys_timestamps_and_combinations() {
        let mut manifest = complete_manifest();
        manifest.original_size_bytes = Some(-1);
        assert_eq!(
            manifest.validate(),
            Err(ArtifactManifestValidationError::OriginalSizeInvalid)
        );

        let mut manifest = complete_manifest();
        manifest.stored_size_bytes = Some(0);
        assert_eq!(
            manifest.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let mut manifest = complete_manifest();
        manifest.content_sha256 = Some("A".repeat(64));
        assert_eq!(
            manifest.validate(),
            Err(ArtifactManifestValidationError::Sha256Invalid)
        );

        let mut manifest = complete_manifest();
        manifest.object_key = Some(ArtifactObjectKeyV1("../outside".to_string()));
        assert_eq!(
            manifest.validate(),
            Err(ArtifactManifestValidationError::ObjectKeyInvalid)
        );

        let mut manifest = complete_manifest();
        manifest.captured_at = -1;
        assert_eq!(
            manifest.validate(),
            Err(ArtifactManifestValidationError::CapturedAtInvalid)
        );

        let mut manifest = complete_manifest();
        manifest.failure_code = Some(ArtifactFailureCodeV1::ObjectWriteFailed);
        assert_eq!(
            manifest.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let failed_with_unknown_size =
            ArtifactInitialManifestV1::try_failed(FailedArtifactManifestInputV1 {
                request_id: request_id(),
                artifact_kind: ArtifactKindV1::DownstreamRequest,
                failure_code: ArtifactFailureCodeV1::WriterUnavailable,
                content_type: ArtifactContentTypeV1::Json,
                content_encoding: ArtifactContentEncodingV1::Identity,
                original_size_bytes: None,
                captured_at: 1,
            });
        assert_eq!(
            failed_with_unknown_size,
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let failed_with_incomplete_body_size =
            ArtifactInitialManifestV1::try_failed(FailedArtifactManifestInputV1 {
                request_id: request_id(),
                artifact_kind: ArtifactKindV1::DownstreamRequest,
                failure_code: ArtifactFailureCodeV1::BodyReadFailed,
                content_type: ArtifactContentTypeV1::Unknown,
                content_encoding: ArtifactContentEncodingV1::Identity,
                original_size_bytes: Some(1),
                captured_at: 1,
            });
        assert_eq!(
            failed_with_incomplete_body_size,
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let mut failed = ArtifactInitialManifestV1::try_failed(FailedArtifactManifestInputV1 {
            request_id: request_id(),
            artifact_kind: ArtifactKindV1::UpstreamRequest,
            failure_code: ArtifactFailureCodeV1::ObjectWriteFailed,
            content_type: ArtifactContentTypeV1::Json,
            content_encoding: ArtifactContentEncodingV1::Identity,
            original_size_bytes: Some(42),
            captured_at: 1,
        })
        .expect("failed fixture should be valid");
        failed.storage_format = Some(ArtifactStorageFormatV1::GzipV1);
        assert_eq!(
            failed.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );
    }

    #[test]
    fn object_state_lifecycle_allows_only_the_r4_5_transitions() {
        for state in ArtifactObjectStateV1::ALL {
            assert!(!state.can_transition_to(state));
        }
        assert!(ArtifactObjectStateV1::Present.can_transition_to(ArtifactObjectStateV1::Missing));
        assert!(ArtifactObjectStateV1::Present.can_transition_to(ArtifactObjectStateV1::Corrupt));
        assert!(ArtifactObjectStateV1::Missing.can_transition_to(ArtifactObjectStateV1::Present));
        assert!(ArtifactObjectStateV1::Missing.can_transition_to(ArtifactObjectStateV1::Corrupt));
        for next in ArtifactObjectStateV1::ALL {
            assert!(!ArtifactObjectStateV1::NotCreated.can_transition_to(next));
            assert!(!ArtifactObjectStateV1::Corrupt.can_transition_to(next));
        }
    }

    #[test]
    fn deterministic_object_key_is_tied_to_typed_request_and_kind() {
        let request_id = request_id();
        let key = ArtifactObjectKeyV1::for_request(&request_id, ArtifactKindV1::DownstreamRequest);
        assert_eq!(
            key.as_str(),
            "objects/v1/01/8f/018f0f52-9f87-7d6b-bc11-493b7a1a4fb2/downstream-request.body.gz"
        );
        assert!(
            ArtifactObjectKeyV1::parse_for_request(
                &request_id,
                ArtifactKindV1::UpstreamRequest,
                key.as_str(),
            )
            .is_err()
        );
    }

    #[test]
    fn debug_and_validation_errors_do_not_disclose_hash_or_object_key() {
        let manifest = complete_manifest();
        let debug = format!("{manifest:?}");
        assert!(!debug.contains(SHA_A));
        assert!(!debug.contains(SHA_B));
        assert!(!debug.contains("objects/v1"));

        let error = ArtifactObjectKeyV1::parse_for_request(
            &request_id(),
            ArtifactKindV1::DownstreamRequest,
            "objects/v1/secret-path",
        )
        .expect_err("invalid key should fail");
        assert!(!error.to_string().contains("secret-path"));
    }
}
