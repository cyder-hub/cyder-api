use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use crate::payload::MAX_ARTIFACT_MANIFEST_PAYLOAD_BYTES;

use super::RequestRecordId;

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
            pub const ALL: [Self; closed_enum!(@count $($variant),+)] = [
                $(Self::$variant),+
            ];

            #[cfg_attr(not(test), allow(dead_code))]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $value),+
                }
            }

            #[cfg_attr(not(test), allow(dead_code))]
            pub fn parse(value: &str) -> Option<Self> {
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
    /// Canonical application payload stages.
    pub enum ArtifactKind {
        DownstreamRequest => "DOWNSTREAM_REQUEST",
        UpstreamRequest => "UPSTREAM_REQUEST",
        UpstreamResponse => "UPSTREAM_RESPONSE",
        DownstreamResponse => "DOWNSTREAM_RESPONSE",
    }
}

impl ArtifactKind {
    pub const fn file_token(self) -> &'static str {
        match self {
            Self::DownstreamRequest => "downstream-request",
            Self::UpstreamRequest => "upstream-request",
            Self::UpstreamResponse => "upstream-response",
            Self::DownstreamResponse => "downstream-response",
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const fn path_token(self) -> &'static str {
        self.file_token()
    }

    pub const fn canonical_order(self) -> u8 {
        match self {
            Self::DownstreamRequest => 0,
            Self::UpstreamRequest => 1,
            Self::UpstreamResponse => 2,
            Self::DownstreamResponse => 3,
        }
    }

    pub const fn is_response(self) -> bool {
        matches!(self, Self::UpstreamResponse | Self::DownstreamResponse)
    }
}

closed_enum! {
    pub enum ArtifactCaptureOutcome {
        Complete => "COMPLETE",
        Partial => "PARTIAL",
        Failed => "FAILED",
    }
}

closed_enum! {
    pub enum ArtifactPartialReason {
        ExecutionInterrupted => "EXECUTION_INTERRUPTED",
        ClientCancelled => "CLIENT_CANCELLED",
        Timeout => "TIMEOUT",
        BodyLimitExceeded => "BODY_LIMIT_EXCEEDED",
        CaptureCapacityExhausted => "CAPTURE_CAPACITY_EXHAUSTED",
        CaptureStorageInterrupted => "CAPTURE_STORAGE_INTERRUPTED",
        ShutdownInterrupted => "SHUTDOWN_INTERRUPTED",
    }
}

closed_enum! {
    pub enum ArtifactBodyRepresentation {
        ExactApplicationBody => "EXACT_APPLICATION_BODY",
    }
}

closed_enum! {
    pub enum ArtifactStorageFormat {
        Gzip => "GZIP",
    }
}

closed_enum! {
    pub enum ArtifactStorageBackend {
        Local => "LOCAL",
        S3 => "S3",
    }
}

closed_enum! {
    pub enum ArtifactContentType {
        Json => "JSON",
        Text => "TEXT",
        Binary => "BINARY",
        Unknown => "UNKNOWN",
    }
}

impl ArtifactContentType {
    pub fn classify(raw_content_type: Option<&str>) -> Self {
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
    pub enum ArtifactContentEncoding {
        Identity => "IDENTITY",
        Gzip => "GZIP",
        Other => "OTHER",
    }
}

impl ArtifactContentEncoding {
    pub fn classify(raw_content_encoding: Option<&str>) -> Self {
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
    pub enum ArtifactFailureCode {
        BodyReadFailed => "BODY_READ_FAILED",
        BodyDecodeFailed => "BODY_DECODE_FAILED",
        BodyLimitExceeded => "BODY_LIMIT_EXCEEDED",
        BodyBuildFailed => "BODY_BUILD_FAILED",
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
    pub enum ArtifactObjectState {
        Present => "PRESENT",
        NotCreated => "NOT_CREATED",
        Missing => "MISSING",
        Corrupt => "CORRUPT",
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ArtifactObjectKey(String);

impl ArtifactObjectKey {
    pub fn for_request(request_id: &RequestRecordId, kind: ArtifactKind) -> Self {
        let request_id = request_id.as_str();
        Self(format!(
            "objects/{}/{}/{request_id}/{}.body.gz",
            &request_id[0..2],
            &request_id[2..4],
            kind.file_token()
        ))
    }

    pub fn parse_for_request(
        request_id: &RequestRecordId,
        kind: ArtifactKind,
        value: impl Into<String>,
    ) -> Result<Self, ArtifactManifestValidationError> {
        let value = value.into();
        let expected = Self::for_request(request_id, kind);
        if value != expected.0 {
            return Err(ArtifactManifestValidationError::ObjectKeyInvalid);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ArtifactObjectKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactObjectKey(<redacted>)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct CompleteArtifactManifestInput {
    pub request_id: RequestRecordId,
    pub artifact_kind: ArtifactKind,
    pub content_type: ArtifactContentType,
    pub content_encoding: ArtifactContentEncoding,
    pub original_size_bytes: i64,
    pub stored_size_bytes: i64,
    pub content_sha256: String,
    pub object_sha256: String,
    pub storage_backend: ArtifactStorageBackend,
    pub object_key: ArtifactObjectKey,
    pub captured_at: i64,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, PartialEq, Eq)]
pub struct PartialArtifactManifestInput {
    pub request_id: RequestRecordId,
    pub artifact_kind: ArtifactKind,
    pub partial_reason: ArtifactPartialReason,
    pub content_type: ArtifactContentType,
    pub content_encoding: ArtifactContentEncoding,
    pub original_size_bytes: i64,
    pub stored_size_bytes: i64,
    pub content_sha256: String,
    pub object_sha256: String,
    pub storage_backend: ArtifactStorageBackend,
    pub object_key: ArtifactObjectKey,
    pub captured_at: i64,
}

impl fmt::Debug for PartialArtifactManifestInput {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PartialArtifactManifestInput")
            .field("artifact_kind", &self.artifact_kind)
            .field("partial_reason", &self.partial_reason)
            .field("content_type", &self.content_type)
            .field("content_encoding", &self.content_encoding)
            .field("original_size_bytes", &self.original_size_bytes)
            .field("stored_size_bytes", &self.stored_size_bytes)
            .field("captured_at", &self.captured_at)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for CompleteArtifactManifestInput {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CompleteArtifactManifestInput")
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
pub struct FailedArtifactManifestInput {
    pub request_id: RequestRecordId,
    pub artifact_kind: ArtifactKind,
    pub failure_code: ArtifactFailureCode,
    pub content_type: ArtifactContentType,
    pub content_encoding: ArtifactContentEncoding,
    pub original_size_bytes: Option<i64>,
    pub captured_at: i64,
}

/// Immutable initial Artifact manifest persisted in Evidence Envelope V8.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactInitialManifest {
    request_id: RequestRecordId,
    artifact_kind: ArtifactKind,
    capture_outcome: ArtifactCaptureOutcome,
    partial_reason: Option<ArtifactPartialReason>,
    failure_code: Option<ArtifactFailureCode>,
    body_representation: ArtifactBodyRepresentation,
    storage_format: Option<ArtifactStorageFormat>,
    content_type: ArtifactContentType,
    content_encoding: ArtifactContentEncoding,
    original_size_bytes: Option<i64>,
    stored_size_bytes: Option<i64>,
    content_sha256: Option<String>,
    object_sha256: Option<String>,
    storage_backend: Option<ArtifactStorageBackend>,
    object_key: Option<ArtifactObjectKey>,
    captured_at: i64,
    #[serde(skip)]
    _sealed: (),
}

impl ArtifactInitialManifest {
    pub fn try_complete(
        input: CompleteArtifactManifestInput,
    ) -> Result<Self, ArtifactManifestValidationError> {
        let manifest = Self {
            request_id: input.request_id,
            artifact_kind: input.artifact_kind,
            capture_outcome: ArtifactCaptureOutcome::Complete,
            partial_reason: None,
            failure_code: None,
            body_representation: ArtifactBodyRepresentation::ExactApplicationBody,
            storage_format: Some(ArtifactStorageFormat::Gzip),
            content_type: input.content_type,
            content_encoding: input.content_encoding,
            original_size_bytes: Some(input.original_size_bytes),
            stored_size_bytes: Some(input.stored_size_bytes),
            content_sha256: Some(input.content_sha256),
            object_sha256: Some(input.object_sha256),
            storage_backend: Some(input.storage_backend),
            object_key: Some(input.object_key),
            captured_at: input.captured_at,
            _sealed: (),
        };
        manifest.validate()?;
        Ok(manifest)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn try_partial(
        input: PartialArtifactManifestInput,
    ) -> Result<Self, ArtifactManifestValidationError> {
        let manifest = Self {
            request_id: input.request_id,
            artifact_kind: input.artifact_kind,
            capture_outcome: ArtifactCaptureOutcome::Partial,
            partial_reason: Some(input.partial_reason),
            failure_code: None,
            body_representation: ArtifactBodyRepresentation::ExactApplicationBody,
            storage_format: Some(ArtifactStorageFormat::Gzip),
            content_type: input.content_type,
            content_encoding: input.content_encoding,
            original_size_bytes: Some(input.original_size_bytes),
            stored_size_bytes: Some(input.stored_size_bytes),
            content_sha256: Some(input.content_sha256),
            object_sha256: Some(input.object_sha256),
            storage_backend: Some(input.storage_backend),
            object_key: Some(input.object_key),
            captured_at: input.captured_at,
            _sealed: (),
        };
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn try_failed(
        input: FailedArtifactManifestInput,
    ) -> Result<Self, ArtifactManifestValidationError> {
        let manifest = Self {
            request_id: input.request_id,
            artifact_kind: input.artifact_kind,
            capture_outcome: ArtifactCaptureOutcome::Failed,
            partial_reason: None,
            failure_code: Some(input.failure_code),
            body_representation: ArtifactBodyRepresentation::ExactApplicationBody,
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

    pub fn validate(&self) -> Result<(), ArtifactManifestValidationError> {
        RequestRecordId::parse(self.request_id.as_str().to_string())
            .map_err(|_| ArtifactManifestValidationError::RequestIdInvalid)?;
        if self.captured_at < 0 {
            return Err(ArtifactManifestValidationError::CapturedAtInvalid);
        }
        if self.original_size_bytes.is_some_and(|size| size < 0) {
            return Err(ArtifactManifestValidationError::OriginalSizeInvalid);
        }
        if self.artifact_kind.is_response()
            && self.content_encoding != ArtifactContentEncoding::Identity
        {
            return Err(ArtifactManifestValidationError::FieldCombinationInvalid);
        }

        match self.capture_outcome {
            ArtifactCaptureOutcome::Complete | ArtifactCaptureOutcome::Partial => {
                let partial_reason_is_valid = match self.capture_outcome {
                    ArtifactCaptureOutcome::Complete => self.partial_reason.is_none(),
                    ArtifactCaptureOutcome::Partial => self.partial_reason.is_some(),
                    ArtifactCaptureOutcome::Failed => false,
                };
                if !partial_reason_is_valid
                    || self.failure_code.is_some()
                    || self.storage_format != Some(ArtifactStorageFormat::Gzip)
                    || self.original_size_bytes.is_none()
                    || self.stored_size_bytes.is_none_or(|size| size <= 0)
                    || self.storage_backend.is_none()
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
                ArtifactObjectKey::parse_for_request(
                    &self.request_id,
                    self.artifact_kind,
                    object_key.as_str(),
                )?;
            }
            ArtifactCaptureOutcome::Failed => {
                if self.partial_reason.is_some()
                    || self.failure_code.is_none()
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
                        ArtifactFailureCode::BodyReadFailed
                            | ArtifactFailureCode::BodyDecodeFailed
                            | ArtifactFailureCode::BodyLimitExceeded
                            | ArtifactFailureCode::BodyBuildFailed
                    )
                );
                if body_never_formed != self.original_size_bytes.is_none() {
                    return Err(ArtifactManifestValidationError::FieldCombinationInvalid);
                }
                if matches!(
                    self.failure_code,
                    Some(ArtifactFailureCode::BodyDecodeFailed)
                ) && self.artifact_kind != ArtifactKind::UpstreamResponse
                {
                    return Err(ArtifactManifestValidationError::FieldCombinationInvalid);
                }
                if matches!(
                    self.failure_code,
                    Some(ArtifactFailureCode::BodyBuildFailed)
                ) && self.artifact_kind != ArtifactKind::DownstreamResponse
                {
                    return Err(ArtifactManifestValidationError::FieldCombinationInvalid);
                }
            }
        }
        Ok(())
    }

    pub fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub const fn artifact_kind(&self) -> ArtifactKind {
        self.artifact_kind
    }

    pub const fn capture_outcome(&self) -> ArtifactCaptureOutcome {
        self.capture_outcome
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub const fn partial_reason(&self) -> Option<ArtifactPartialReason> {
        self.partial_reason
    }

    pub const fn failure_code(&self) -> Option<ArtifactFailureCode> {
        self.failure_code
    }

    pub const fn body_representation(&self) -> ArtifactBodyRepresentation {
        self.body_representation
    }

    pub const fn storage_format(&self) -> Option<ArtifactStorageFormat> {
        self.storage_format
    }

    pub const fn content_type(&self) -> ArtifactContentType {
        self.content_type
    }

    pub const fn content_encoding(&self) -> ArtifactContentEncoding {
        self.content_encoding
    }

    pub const fn original_size_bytes(&self) -> Option<i64> {
        self.original_size_bytes
    }

    pub const fn stored_size_bytes(&self) -> Option<i64> {
        self.stored_size_bytes
    }

    pub fn content_sha256(&self) -> Option<&str> {
        self.content_sha256.as_deref()
    }

    pub fn object_sha256(&self) -> Option<&str> {
        self.object_sha256.as_deref()
    }

    pub const fn storage_backend(&self) -> Option<ArtifactStorageBackend> {
        self.storage_backend
    }

    pub fn object_key(&self) -> Option<&ArtifactObjectKey> {
        self.object_key.as_ref()
    }

    pub const fn captured_at(&self) -> i64 {
        self.captured_at
    }

    pub const fn initial_object_state(&self) -> ArtifactObjectState {
        match self.capture_outcome {
            ArtifactCaptureOutcome::Complete | ArtifactCaptureOutcome::Partial => {
                ArtifactObjectState::Present
            }
            ArtifactCaptureOutcome::Failed => ArtifactObjectState::NotCreated,
        }
    }

    pub fn failed_with(&self, failure_code: ArtifactFailureCode) -> ArtifactInitialManifest {
        ArtifactInitialManifest::try_failed(FailedArtifactManifestInput {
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

impl fmt::Debug for ArtifactInitialManifest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactInitialManifest")
            .field("artifact_kind", &self.artifact_kind)
            .field("capture_outcome", &self.capture_outcome)
            .field("partial_reason", &self.partial_reason)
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

impl ArtifactObjectState {
    pub const fn can_transition_to(self, next: Self) -> bool {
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
pub enum ArtifactManifestValidationError {
    #[error("artifact request id must be a canonical UUID")]
    RequestIdInvalid,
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

    fn complete_manifest() -> ArtifactInitialManifest {
        let request_id = request_id();
        ArtifactInitialManifest::try_complete(CompleteArtifactManifestInput {
            object_key: ArtifactObjectKey::for_request(
                &request_id,
                ArtifactKind::DownstreamRequest,
            ),
            request_id,
            artifact_kind: ArtifactKind::DownstreamRequest,
            content_type: ArtifactContentType::Json,
            content_encoding: ArtifactContentEncoding::Identity,
            original_size_bytes: 0,
            stored_size_bytes: 20,
            content_sha256: SHA_A.to_string(),
            object_sha256: SHA_B.to_string(),
            storage_backend: ArtifactStorageBackend::Local,
            captured_at: 1_724_000_000_000,
        })
        .expect("complete fixture should be valid")
    }

    fn partial_manifest(reason: ArtifactPartialReason) -> ArtifactInitialManifest {
        let request_id = request_id();
        ArtifactInitialManifest::try_partial(PartialArtifactManifestInput {
            object_key: ArtifactObjectKey::for_request(&request_id, ArtifactKind::UpstreamResponse),
            request_id,
            artifact_kind: ArtifactKind::UpstreamResponse,
            partial_reason: reason,
            content_type: ArtifactContentType::Text,
            content_encoding: ArtifactContentEncoding::Identity,
            original_size_bytes: 0,
            stored_size_bytes: 20,
            content_sha256: SHA_A.to_string(),
            object_sha256: SHA_B.to_string(),
            storage_backend: ArtifactStorageBackend::Local,
            captured_at: 1_724_000_000_002,
        })
        .expect("partial fixture should be valid")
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
            &ArtifactKind::ALL,
            &[
                "DOWNSTREAM_REQUEST",
                "UPSTREAM_REQUEST",
                "UPSTREAM_RESPONSE",
                "DOWNSTREAM_RESPONSE",
            ],
        );
        assert_wire(
            &ArtifactCaptureOutcome::ALL,
            &["COMPLETE", "PARTIAL", "FAILED"],
        );
        assert_wire(
            &ArtifactPartialReason::ALL,
            &[
                "EXECUTION_INTERRUPTED",
                "CLIENT_CANCELLED",
                "TIMEOUT",
                "BODY_LIMIT_EXCEEDED",
                "CAPTURE_CAPACITY_EXHAUSTED",
                "CAPTURE_STORAGE_INTERRUPTED",
                "SHUTDOWN_INTERRUPTED",
            ],
        );
        for reason in ArtifactPartialReason::ALL {
            assert_eq!(ArtifactPartialReason::parse(reason.as_str()), Some(reason));
        }
        assert_wire(
            &ArtifactBodyRepresentation::ALL,
            &["EXACT_APPLICATION_BODY"],
        );
        assert_wire(&ArtifactStorageFormat::ALL, &["GZIP"]);
        assert_wire(&ArtifactStorageBackend::ALL, &["LOCAL", "S3"]);
        assert_wire(
            &ArtifactContentType::ALL,
            &["JSON", "TEXT", "BINARY", "UNKNOWN"],
        );
        assert_wire(
            &ArtifactContentEncoding::ALL,
            &["IDENTITY", "GZIP", "OTHER"],
        );
        assert_wire(
            &ArtifactFailureCode::ALL,
            &[
                "BODY_READ_FAILED",
                "BODY_DECODE_FAILED",
                "BODY_LIMIT_EXCEEDED",
                "BODY_BUILD_FAILED",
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
            &ArtifactObjectState::ALL,
            &["PRESENT", "NOT_CREATED", "MISSING", "CORRUPT"],
        );
    }

    #[test]
    fn unknown_artifact_enum_values_are_rejected() {
        assert_eq!(
            serde_json::from_str::<ArtifactStorageBackend>("\"S3\"").unwrap(),
            ArtifactStorageBackend::S3
        );
        for value in ["TRUNCATED", "GCS", "DELETED", "EXPIRED"] {
            assert!(serde_json::from_str::<ArtifactKind>(&format!("\"{value}\"")).is_err());
            assert!(
                serde_json::from_str::<ArtifactCaptureOutcome>(&format!("\"{value}\"")).is_err()
            );
            assert!(
                serde_json::from_str::<ArtifactStorageBackend>(&format!("\"{value}\"")).is_err()
            );
            assert!(serde_json::from_str::<ArtifactObjectState>(&format!("\"{value}\"")).is_err());
        }
    }

    #[test]
    fn artifact_kind_order_and_file_tokens_are_fixed() {
        for (kind, order, token) in [
            (ArtifactKind::DownstreamRequest, 0, "downstream-request"),
            (ArtifactKind::UpstreamRequest, 1, "upstream-request"),
            (ArtifactKind::UpstreamResponse, 2, "upstream-response"),
            (ArtifactKind::DownstreamResponse, 3, "downstream-response"),
        ] {
            assert_eq!(kind.canonical_order(), order);
            assert_eq!(kind.file_token(), token);
            assert_eq!(kind.path_token(), token);
        }
    }

    #[test]
    fn media_type_and_content_encoding_classification_is_closed() {
        for (raw, expected) in [
            (Some("application/json"), ArtifactContentType::Json),
            (
                Some("application/problem+json; charset=utf-8"),
                ArtifactContentType::Json,
            ),
            (Some("text/plain; charset=utf-8"), ArtifactContentType::Text),
            (Some("image/png"), ArtifactContentType::Binary),
            (Some("not a media type"), ArtifactContentType::Unknown),
            (None, ArtifactContentType::Unknown),
        ] {
            assert_eq!(ArtifactContentType::classify(raw), expected);
        }
        for (raw, expected) in [
            (None, ArtifactContentEncoding::Identity),
            (Some("identity"), ArtifactContentEncoding::Identity),
            (Some(" GZIP "), ArtifactContentEncoding::Gzip),
            (Some("br"), ArtifactContentEncoding::Other),
            (Some("gzip, br"), ArtifactContentEncoding::Other),
            (Some(""), ArtifactContentEncoding::Other),
        ] {
            assert_eq!(ArtifactContentEncoding::classify(raw), expected);
        }
    }

    #[test]
    fn complete_partial_and_failed_manifests_enforce_the_closed_field_matrix() {
        let complete = complete_manifest();
        assert_eq!(complete.capture_outcome(), ArtifactCaptureOutcome::Complete);
        assert_eq!(
            complete.initial_object_state(),
            ArtifactObjectState::Present
        );
        assert_eq!(complete.original_size_bytes(), Some(0));
        assert_eq!(complete.stored_size_bytes(), Some(20));
        assert_eq!(
            complete.storage_backend(),
            Some(ArtifactStorageBackend::Local)
        );
        assert!(complete.validate().is_ok());

        for reason in ArtifactPartialReason::ALL {
            let partial = partial_manifest(reason);
            assert_eq!(partial.capture_outcome(), ArtifactCaptureOutcome::Partial);
            assert_eq!(partial.partial_reason(), Some(reason));
            assert_eq!(partial.failure_code(), None);
            assert_eq!(partial.original_size_bytes(), Some(0));
            assert_eq!(partial.stored_size_bytes(), Some(20));
            assert_eq!(partial.initial_object_state(), ArtifactObjectState::Present);
            assert!(partial.validate().is_ok());
        }

        let failed = ArtifactInitialManifest::try_failed(FailedArtifactManifestInput {
            request_id: request_id(),
            artifact_kind: ArtifactKind::UpstreamRequest,
            failure_code: ArtifactFailureCode::ByteCapacityExhausted,
            content_type: ArtifactContentType::Json,
            content_encoding: ArtifactContentEncoding::Identity,
            original_size_bytes: Some(42),
            captured_at: 1_724_000_000_001,
        })
        .expect("failed fixture should be valid");
        assert_eq!(failed.capture_outcome(), ArtifactCaptureOutcome::Failed);
        assert_eq!(failed.partial_reason(), None);
        assert_eq!(
            failed.initial_object_state(),
            ArtifactObjectState::NotCreated
        );
        assert_eq!(
            failed.failure_code(),
            Some(ArtifactFailureCode::ByteCapacityExhausted)
        );
        assert_eq!(failed.stored_size_bytes(), None);
        assert_eq!(failed.storage_backend(), None);
        assert!(failed.object_key().is_none());

        for failure_code in [
            ArtifactFailureCode::BodyReadFailed,
            ArtifactFailureCode::BodyDecodeFailed,
            ArtifactFailureCode::BodyLimitExceeded,
            ArtifactFailureCode::BodyBuildFailed,
        ] {
            let artifact_kind = match failure_code {
                ArtifactFailureCode::BodyDecodeFailed => ArtifactKind::UpstreamResponse,
                ArtifactFailureCode::BodyBuildFailed => ArtifactKind::DownstreamResponse,
                _ => ArtifactKind::DownstreamRequest,
            };
            ArtifactInitialManifest::try_failed(FailedArtifactManifestInput {
                request_id: request_id(),
                artifact_kind,
                failure_code,
                content_type: ArtifactContentType::Unknown,
                content_encoding: if artifact_kind.is_response() {
                    ArtifactContentEncoding::Identity
                } else {
                    ArtifactContentEncoding::Other
                },
                original_size_bytes: None,
                captured_at: 1,
            })
            .expect("failure before complete Body formation must not carry a size");
        }

        for artifact_kind in [
            ArtifactKind::UpstreamResponse,
            ArtifactKind::DownstreamResponse,
        ] {
            let request_id = request_id();
            let manifest = ArtifactInitialManifest::try_complete(CompleteArtifactManifestInput {
                object_key: ArtifactObjectKey::for_request(&request_id, artifact_kind),
                request_id,
                artifact_kind,
                content_type: ArtifactContentType::Json,
                content_encoding: ArtifactContentEncoding::Identity,
                original_size_bytes: 0,
                stored_size_bytes: 20,
                content_sha256: SHA_A.to_string(),
                object_sha256: SHA_B.to_string(),
                storage_backend: ArtifactStorageBackend::Local,
                captured_at: 1,
            })
            .expect("finite response application bytes should form a COMPLETE manifest");
            assert_eq!(manifest.artifact_kind(), artifact_kind);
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
        manifest.object_key = Some(ArtifactObjectKey("../outside".to_string()));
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
        manifest.failure_code = Some(ArtifactFailureCode::ObjectWriteFailed);
        assert_eq!(
            manifest.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let mut complete_with_reason = complete_manifest();
        complete_with_reason.partial_reason = Some(ArtifactPartialReason::Timeout);
        assert_eq!(
            complete_with_reason.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let mut partial_without_reason = partial_manifest(ArtifactPartialReason::Timeout);
        partial_without_reason.partial_reason = None;
        assert_eq!(
            partial_without_reason.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let mut partial_with_failure = partial_manifest(ArtifactPartialReason::Timeout);
        partial_with_failure.failure_code = Some(ArtifactFailureCode::ObjectWriteFailed);
        assert_eq!(
            partial_with_failure.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let failed_with_unknown_size =
            ArtifactInitialManifest::try_failed(FailedArtifactManifestInput {
                request_id: request_id(),
                artifact_kind: ArtifactKind::DownstreamRequest,
                failure_code: ArtifactFailureCode::WriterUnavailable,
                content_type: ArtifactContentType::Json,
                content_encoding: ArtifactContentEncoding::Identity,
                original_size_bytes: None,
                captured_at: 1,
            });
        assert_eq!(
            failed_with_unknown_size,
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let failed_with_incomplete_body_size =
            ArtifactInitialManifest::try_failed(FailedArtifactManifestInput {
                request_id: request_id(),
                artifact_kind: ArtifactKind::DownstreamRequest,
                failure_code: ArtifactFailureCode::BodyReadFailed,
                content_type: ArtifactContentType::Unknown,
                content_encoding: ArtifactContentEncoding::Identity,
                original_size_bytes: Some(1),
                captured_at: 1,
            });
        assert_eq!(
            failed_with_incomplete_body_size,
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let mut failed = ArtifactInitialManifest::try_failed(FailedArtifactManifestInput {
            request_id: request_id(),
            artifact_kind: ArtifactKind::UpstreamRequest,
            failure_code: ArtifactFailureCode::ObjectWriteFailed,
            content_type: ArtifactContentType::Json,
            content_encoding: ArtifactContentEncoding::Identity,
            original_size_bytes: Some(42),
            captured_at: 1,
        })
        .expect("failed fixture should be valid");
        failed.storage_format = Some(ArtifactStorageFormat::Gzip);
        assert_eq!(
            failed.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let mut failed_with_reason = failed.clone();
        failed_with_reason.storage_format = None;
        failed_with_reason.partial_reason = Some(ArtifactPartialReason::ExecutionInterrupted);
        assert_eq!(
            failed_with_reason.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );
    }

    #[test]
    fn failed_manifest_original_size_and_stage_matrix_is_exhaustive() {
        for failure_code in ArtifactFailureCode::ALL {
            let (artifact_kind, original_size_bytes) = match failure_code {
                ArtifactFailureCode::BodyReadFailed | ArtifactFailureCode::BodyLimitExceeded => {
                    (ArtifactKind::DownstreamRequest, None)
                }
                ArtifactFailureCode::BodyDecodeFailed => (ArtifactKind::UpstreamResponse, None),
                ArtifactFailureCode::BodyBuildFailed => (ArtifactKind::DownstreamResponse, None),
                ArtifactFailureCode::ItemCapacityExhausted
                | ArtifactFailureCode::ByteCapacityExhausted
                | ArtifactFailureCode::DiskReserveExhausted
                | ArtifactFailureCode::WriterUnavailable
                | ArtifactFailureCode::CompressionFailed
                | ArtifactFailureCode::ObjectWriteFailed
                | ArtifactFailureCode::ObjectFinalizeFailed
                | ArtifactFailureCode::ObjectConflict
                | ArtifactFailureCode::CompletionTimeout
                | ArtifactFailureCode::ShutdownInterrupted => {
                    (ArtifactKind::UpstreamResponse, Some(42))
                }
            };
            let input = FailedArtifactManifestInput {
                request_id: request_id(),
                artifact_kind,
                failure_code,
                content_type: ArtifactContentType::Unknown,
                content_encoding: if artifact_kind.is_response() {
                    ArtifactContentEncoding::Identity
                } else {
                    ArtifactContentEncoding::Other
                },
                original_size_bytes,
                captured_at: 1,
            };
            ArtifactInitialManifest::try_failed(input.clone())
                .expect("the canonical failure field combination should be accepted");

            let invalid = FailedArtifactManifestInput {
                original_size_bytes: if original_size_bytes.is_some() {
                    None
                } else {
                    Some(42)
                },
                ..input
            };
            assert_eq!(
                ArtifactInitialManifest::try_failed(invalid),
                Err(ArtifactManifestValidationError::FieldCombinationInvalid),
                "failure code {failure_code:?} accepted the wrong original-size shape"
            );
        }

        for (failure_code, invalid_kind) in [
            (
                ArtifactFailureCode::BodyDecodeFailed,
                ArtifactKind::DownstreamRequest,
            ),
            (
                ArtifactFailureCode::BodyBuildFailed,
                ArtifactKind::UpstreamResponse,
            ),
        ] {
            assert_eq!(
                ArtifactInitialManifest::try_failed(FailedArtifactManifestInput {
                    request_id: request_id(),
                    artifact_kind: invalid_kind,
                    failure_code,
                    content_type: ArtifactContentType::Unknown,
                    content_encoding: ArtifactContentEncoding::Identity,
                    original_size_bytes: None,
                    captured_at: 1,
                }),
                Err(ArtifactManifestValidationError::FieldCombinationInvalid)
            );
        }
    }

    #[test]
    fn response_manifests_only_accept_decoded_identity_application_bytes() {
        let response_request_id = request_id();
        assert_eq!(
            ArtifactInitialManifest::try_complete(CompleteArtifactManifestInput {
                object_key: ArtifactObjectKey::for_request(
                    &response_request_id,
                    ArtifactKind::UpstreamResponse,
                ),
                request_id: response_request_id,
                artifact_kind: ArtifactKind::UpstreamResponse,
                content_type: ArtifactContentType::Json,
                content_encoding: ArtifactContentEncoding::Gzip,
                original_size_bytes: 1,
                stored_size_bytes: 20,
                content_sha256: SHA_A.to_string(),
                object_sha256: SHA_B.to_string(),
                storage_backend: ArtifactStorageBackend::Local,
                captured_at: 1,
            }),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );
        assert_eq!(
            ArtifactInitialManifest::try_failed(FailedArtifactManifestInput {
                request_id: request_id(),
                artifact_kind: ArtifactKind::DownstreamResponse,
                failure_code: ArtifactFailureCode::BodyBuildFailed,
                content_type: ArtifactContentType::Unknown,
                content_encoding: ArtifactContentEncoding::Other,
                original_size_bytes: None,
                captured_at: 1,
            }),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );
        let partial_request_id = request_id();
        assert_eq!(
            ArtifactInitialManifest::try_partial(PartialArtifactManifestInput {
                object_key: ArtifactObjectKey::for_request(
                    &partial_request_id,
                    ArtifactKind::UpstreamResponse,
                ),
                request_id: partial_request_id,
                artifact_kind: ArtifactKind::UpstreamResponse,
                partial_reason: ArtifactPartialReason::ExecutionInterrupted,
                content_type: ArtifactContentType::Text,
                content_encoding: ArtifactContentEncoding::Gzip,
                original_size_bytes: 0,
                stored_size_bytes: 20,
                content_sha256: SHA_A.to_string(),
                object_sha256: SHA_B.to_string(),
                storage_backend: ArtifactStorageBackend::Local,
                captured_at: 1,
            }),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );
    }

    #[test]
    fn object_state_lifecycle_allows_only_the_closed_transitions() {
        for state in ArtifactObjectState::ALL {
            assert!(!state.can_transition_to(state));
        }
        assert!(ArtifactObjectState::Present.can_transition_to(ArtifactObjectState::Missing));
        assert!(ArtifactObjectState::Present.can_transition_to(ArtifactObjectState::Corrupt));
        assert!(ArtifactObjectState::Missing.can_transition_to(ArtifactObjectState::Present));
        assert!(ArtifactObjectState::Missing.can_transition_to(ArtifactObjectState::Corrupt));
        for next in ArtifactObjectState::ALL {
            assert!(!ArtifactObjectState::NotCreated.can_transition_to(next));
            assert!(!ArtifactObjectState::Corrupt.can_transition_to(next));
        }
    }

    #[test]
    fn deterministic_object_key_is_tied_to_typed_request_and_kind() {
        let request_id = request_id();
        let key = ArtifactObjectKey::for_request(&request_id, ArtifactKind::DownstreamRequest);
        assert_eq!(
            key.as_str(),
            "objects/01/8f/018f0f52-9f87-7d6b-bc11-493b7a1a4fb2/downstream-request.body.gz"
        );
        assert!(
            ArtifactObjectKey::parse_for_request(
                &request_id,
                ArtifactKind::UpstreamRequest,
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
        assert!(!debug.contains("objects"));

        let error = ArtifactObjectKey::parse_for_request(
            &request_id(),
            ArtifactKind::DownstreamRequest,
            "objects/secret-path",
        )
        .expect_err("invalid key should fail");
        assert!(!error.to_string().contains("secret-path"));
    }

    #[test]
    fn typed_manifest_round_trips_all_four_kinds_without_an_encoded_json_contract() {
        let manifests = [
            complete_manifest(),
            ArtifactInitialManifest::try_failed(FailedArtifactManifestInput {
                request_id: request_id(),
                artifact_kind: ArtifactKind::UpstreamRequest,
                failure_code: ArtifactFailureCode::WriterUnavailable,
                content_type: ArtifactContentType::Json,
                content_encoding: ArtifactContentEncoding::Identity,
                original_size_bytes: Some(0),
                captured_at: 2,
            })
            .unwrap(),
            partial_manifest(ArtifactPartialReason::ExecutionInterrupted),
            ArtifactInitialManifest::try_failed(FailedArtifactManifestInput {
                request_id: request_id(),
                artifact_kind: ArtifactKind::DownstreamResponse,
                failure_code: ArtifactFailureCode::WriterUnavailable,
                content_type: ArtifactContentType::Json,
                content_encoding: ArtifactContentEncoding::Identity,
                original_size_bytes: Some(0),
                captured_at: 4,
            })
            .unwrap(),
        ];

        for manifest in manifests {
            manifest.validate().unwrap();
            let json = serde_json::to_string(&manifest).unwrap();
            let decoded: ArtifactInitialManifest = serde_json::from_str(&json).unwrap();
            decoded.validate().unwrap();
            assert_eq!(decoded, manifest);
        }
    }
}
