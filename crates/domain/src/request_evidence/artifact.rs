use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::canonical::{CanonicalJsonCodec, CanonicalJsonError, ContentDigest, ContentDigestError};
pub use crate::payload::MAX_ARTIFACT_MANIFEST_PAYLOAD_BYTES;

use super::RequestRecordId;

pub const ARTIFACT_SCHEMA_VERSION_V4: u32 = 4;
const ARTIFACT_MANIFEST_DIGEST_DOMAIN: &str = "request_artifact.manifest";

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
    /// Canonical payload stages implemented by Artifact schema v4.
    pub enum ArtifactKindV4 {
        DownstreamRequest => "DOWNSTREAM_REQUEST",
        UpstreamRequest => "UPSTREAM_REQUEST",
        UpstreamResponse => "UPSTREAM_RESPONSE",
        DownstreamResponse => "DOWNSTREAM_RESPONSE",
    }
}

impl ArtifactKindV4 {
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
    pub enum ArtifactCaptureOutcomeV4 {
        Complete => "COMPLETE",
        Partial => "PARTIAL",
        Failed => "FAILED",
    }
}

closed_enum! {
    pub enum ArtifactPartialReasonV4 {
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
    pub enum ArtifactBodyRepresentationV1 {
        ExactApplicationBodyV1 => "EXACT_APPLICATION_BODY_V1",
    }
}

closed_enum! {
    pub enum ArtifactStorageFormatV1 {
        GzipV1 => "GZIP_V1",
    }
}

closed_enum! {
    pub enum ArtifactStorageBackendV4 {
        Local => "LOCAL",
        S3 => "S3",
    }
}

closed_enum! {
    pub enum ArtifactContentTypeV4 {
        Json => "JSON",
        Text => "TEXT",
        Binary => "BINARY",
        Unknown => "UNKNOWN",
    }
}

impl ArtifactContentTypeV4 {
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
    pub enum ArtifactContentEncodingV4 {
        Identity => "IDENTITY",
        Gzip => "GZIP",
        Other => "OTHER",
    }
}

impl ArtifactContentEncodingV4 {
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
    pub enum ArtifactFailureCodeV4 {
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
    pub enum ArtifactObjectStateV4 {
        Present => "PRESENT",
        NotCreated => "NOT_CREATED",
        Missing => "MISSING",
        Corrupt => "CORRUPT",
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ArtifactObjectKeyV1(String);

impl ArtifactObjectKeyV1 {
    pub fn for_request(request_id: &RequestRecordId, kind: ArtifactKindV4) -> Self {
        let request_id = request_id.as_str();
        Self(format!(
            "objects/v1/{}/{}/{request_id}/{}.body.gz",
            &request_id[0..2],
            &request_id[2..4],
            kind.file_token()
        ))
    }

    pub fn parse_for_request(
        request_id: &RequestRecordId,
        kind: ArtifactKindV4,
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

impl fmt::Debug for ArtifactObjectKeyV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactObjectKeyV1(<redacted>)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct CompleteArtifactManifestInputV4 {
    pub request_id: RequestRecordId,
    pub artifact_kind: ArtifactKindV4,
    pub content_type: ArtifactContentTypeV4,
    pub content_encoding: ArtifactContentEncodingV4,
    pub original_size_bytes: i64,
    pub stored_size_bytes: i64,
    pub content_sha256: String,
    pub object_sha256: String,
    pub storage_backend: ArtifactStorageBackendV4,
    pub object_key: ArtifactObjectKeyV1,
    pub captured_at: i64,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, PartialEq, Eq)]
pub struct PartialArtifactManifestInputV4 {
    pub request_id: RequestRecordId,
    pub artifact_kind: ArtifactKindV4,
    pub partial_reason: ArtifactPartialReasonV4,
    pub content_type: ArtifactContentTypeV4,
    pub content_encoding: ArtifactContentEncodingV4,
    pub original_size_bytes: i64,
    pub stored_size_bytes: i64,
    pub content_sha256: String,
    pub object_sha256: String,
    pub storage_backend: ArtifactStorageBackendV4,
    pub object_key: ArtifactObjectKeyV1,
    pub captured_at: i64,
}

impl fmt::Debug for PartialArtifactManifestInputV4 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PartialArtifactManifestInputV4")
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

impl fmt::Debug for CompleteArtifactManifestInputV4 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CompleteArtifactManifestInputV4")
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
pub struct FailedArtifactManifestInputV4 {
    pub request_id: RequestRecordId,
    pub artifact_kind: ArtifactKindV4,
    pub failure_code: ArtifactFailureCodeV4,
    pub content_type: ArtifactContentTypeV4,
    pub content_encoding: ArtifactContentEncodingV4,
    pub original_size_bytes: Option<i64>,
    pub captured_at: i64,
}

/// Immutable initial Artifact manifest persisted in Evidence Envelope V8.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactInitialManifestV4 {
    request_id: RequestRecordId,
    artifact_kind: ArtifactKindV4,
    capture_outcome: ArtifactCaptureOutcomeV4,
    partial_reason: Option<ArtifactPartialReasonV4>,
    failure_code: Option<ArtifactFailureCodeV4>,
    body_representation: ArtifactBodyRepresentationV1,
    storage_format: Option<ArtifactStorageFormatV1>,
    content_type: ArtifactContentTypeV4,
    content_encoding: ArtifactContentEncodingV4,
    original_size_bytes: Option<i64>,
    stored_size_bytes: Option<i64>,
    content_sha256: Option<String>,
    object_sha256: Option<String>,
    storage_backend: Option<ArtifactStorageBackendV4>,
    object_key: Option<ArtifactObjectKeyV1>,
    captured_at: i64,
    #[serde(skip)]
    _sealed: (),
}

impl ArtifactInitialManifestV4 {
    pub fn try_complete(
        input: CompleteArtifactManifestInputV4,
    ) -> Result<Self, ArtifactManifestValidationError> {
        let manifest = Self {
            request_id: input.request_id,
            artifact_kind: input.artifact_kind,
            capture_outcome: ArtifactCaptureOutcomeV4::Complete,
            partial_reason: None,
            failure_code: None,
            body_representation: ArtifactBodyRepresentationV1::ExactApplicationBodyV1,
            storage_format: Some(ArtifactStorageFormatV1::GzipV1),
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
        input: PartialArtifactManifestInputV4,
    ) -> Result<Self, ArtifactManifestValidationError> {
        let manifest = Self {
            request_id: input.request_id,
            artifact_kind: input.artifact_kind,
            capture_outcome: ArtifactCaptureOutcomeV4::Partial,
            partial_reason: Some(input.partial_reason),
            failure_code: None,
            body_representation: ArtifactBodyRepresentationV1::ExactApplicationBodyV1,
            storage_format: Some(ArtifactStorageFormatV1::GzipV1),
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
        input: FailedArtifactManifestInputV4,
    ) -> Result<Self, ArtifactManifestValidationError> {
        let manifest = Self {
            request_id: input.request_id,
            artifact_kind: input.artifact_kind,
            capture_outcome: ArtifactCaptureOutcomeV4::Failed,
            partial_reason: None,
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
            && self.content_encoding != ArtifactContentEncodingV4::Identity
        {
            return Err(ArtifactManifestValidationError::FieldCombinationInvalid);
        }

        match self.capture_outcome {
            ArtifactCaptureOutcomeV4::Complete | ArtifactCaptureOutcomeV4::Partial => {
                let partial_reason_is_valid = match self.capture_outcome {
                    ArtifactCaptureOutcomeV4::Complete => self.partial_reason.is_none(),
                    ArtifactCaptureOutcomeV4::Partial => self.partial_reason.is_some(),
                    ArtifactCaptureOutcomeV4::Failed => false,
                };
                if !partial_reason_is_valid
                    || self.failure_code.is_some()
                    || self.storage_format != Some(ArtifactStorageFormatV1::GzipV1)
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
                ArtifactObjectKeyV1::parse_for_request(
                    &self.request_id,
                    self.artifact_kind,
                    object_key.as_str(),
                )?;
            }
            ArtifactCaptureOutcomeV4::Failed => {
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
                        ArtifactFailureCodeV4::BodyReadFailed
                            | ArtifactFailureCodeV4::BodyDecodeFailed
                            | ArtifactFailureCodeV4::BodyLimitExceeded
                            | ArtifactFailureCodeV4::BodyBuildFailed
                    )
                );
                if body_never_formed != self.original_size_bytes.is_none() {
                    return Err(ArtifactManifestValidationError::FieldCombinationInvalid);
                }
                if matches!(
                    self.failure_code,
                    Some(ArtifactFailureCodeV4::BodyDecodeFailed)
                ) && self.artifact_kind != ArtifactKindV4::UpstreamResponse
                {
                    return Err(ArtifactManifestValidationError::FieldCombinationInvalid);
                }
                if matches!(
                    self.failure_code,
                    Some(ArtifactFailureCodeV4::BodyBuildFailed)
                ) && self.artifact_kind != ArtifactKindV4::DownstreamResponse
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

    pub const fn artifact_kind(&self) -> ArtifactKindV4 {
        self.artifact_kind
    }

    pub const fn capture_outcome(&self) -> ArtifactCaptureOutcomeV4 {
        self.capture_outcome
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub const fn partial_reason(&self) -> Option<ArtifactPartialReasonV4> {
        self.partial_reason
    }

    pub const fn failure_code(&self) -> Option<ArtifactFailureCodeV4> {
        self.failure_code
    }

    pub const fn body_representation(&self) -> ArtifactBodyRepresentationV1 {
        self.body_representation
    }

    pub const fn storage_format(&self) -> Option<ArtifactStorageFormatV1> {
        self.storage_format
    }

    pub const fn content_type(&self) -> ArtifactContentTypeV4 {
        self.content_type
    }

    pub const fn content_encoding(&self) -> ArtifactContentEncodingV4 {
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

    pub const fn storage_backend(&self) -> Option<ArtifactStorageBackendV4> {
        self.storage_backend
    }

    pub fn object_key(&self) -> Option<&ArtifactObjectKeyV1> {
        self.object_key.as_ref()
    }

    pub const fn captured_at(&self) -> i64 {
        self.captured_at
    }

    pub const fn initial_object_state(&self) -> ArtifactObjectStateV4 {
        match self.capture_outcome {
            ArtifactCaptureOutcomeV4::Complete | ArtifactCaptureOutcomeV4::Partial => {
                ArtifactObjectStateV4::Present
            }
            ArtifactCaptureOutcomeV4::Failed => ArtifactObjectStateV4::NotCreated,
        }
    }

    pub fn failed_with(&self, failure_code: ArtifactFailureCodeV4) -> ArtifactInitialManifestV4 {
        ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtifactManifestWireV4 {
    schema_version: u32,
    manifest: ArtifactInitialManifestV4,
}

/// Canonical, bounded representation stored by the relational Artifact row.
#[derive(Clone, PartialEq, Eq)]
pub struct EncodedArtifactManifestV4 {
    canonical_payload: String,
    digest: ContentDigest,
}

impl EncodedArtifactManifestV4 {
    pub fn from_manifest(
        manifest: &ArtifactInitialManifestV4,
    ) -> Result<Self, ArtifactManifestCodecError> {
        manifest.validate()?;
        let wire = ArtifactManifestWireV4 {
            schema_version: ARTIFACT_SCHEMA_VERSION_V4,
            manifest: manifest.clone(),
        };
        let canonical = artifact_manifest_codec().encode(&wire)?;
        let digest = ContentDigest::compute(
            ARTIFACT_MANIFEST_DIGEST_DOMAIN,
            ARTIFACT_SCHEMA_VERSION_V4,
            &canonical,
        )?;
        let canonical_payload = String::from_utf8(canonical.into_vec())
            .map_err(|_| ArtifactManifestCodecError::NonCanonicalPayload)?;
        Ok(Self {
            canonical_payload,
            digest,
        })
    }

    pub fn decode(
        schema_version: u32,
        canonical_payload: &str,
        digest: ContentDigest,
    ) -> Result<ArtifactInitialManifestV4, ArtifactManifestCodecError> {
        if schema_version != ARTIFACT_SCHEMA_VERSION_V4 {
            return Err(ArtifactManifestCodecError::UnsupportedSchemaVersion);
        }
        let wire: ArtifactManifestWireV4 =
            artifact_manifest_codec().decode(canonical_payload.as_bytes())?;
        if wire.schema_version != schema_version {
            return Err(ArtifactManifestCodecError::UnsupportedSchemaVersion);
        }
        wire.manifest.validate()?;
        let expected = Self::from_manifest(&wire.manifest)?;
        if expected.canonical_payload != canonical_payload || expected.digest != digest {
            return Err(ArtifactManifestCodecError::IntegrityMismatch);
        }
        Ok(wire.manifest)
    }

    pub fn canonical_payload(&self) -> &str {
        &self.canonical_payload
    }

    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }
}

impl fmt::Debug for EncodedArtifactManifestV4 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EncodedArtifactManifestV4")
            .field("payload_bytes", &self.canonical_payload.len())
            .finish_non_exhaustive()
    }
}

fn artifact_manifest_codec() -> CanonicalJsonCodec {
    CanonicalJsonCodec::try_new(MAX_ARTIFACT_MANIFEST_PAYLOAD_BYTES, 32)
        .expect("Artifact Manifest codec limits are valid")
}

impl fmt::Debug for ArtifactInitialManifestV4 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactInitialManifestV4")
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

impl ArtifactObjectStateV4 {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ArtifactManifestCodecError {
    #[error("Artifact Manifest schema version is unsupported")]
    UnsupportedSchemaVersion,
    #[error("Artifact Manifest payload is not canonical UTF-8 JSON")]
    NonCanonicalPayload,
    #[error("Artifact Manifest payload or digest does not match its immutable authority fields")]
    IntegrityMismatch,
    #[error(transparent)]
    Validation(#[from] ArtifactManifestValidationError),
    #[error(transparent)]
    Canonical(#[from] CanonicalJsonError),
    #[error(transparent)]
    Digest(#[from] ContentDigestError),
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

    fn complete_manifest() -> ArtifactInitialManifestV4 {
        let request_id = request_id();
        ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
            object_key: ArtifactObjectKeyV1::for_request(
                &request_id,
                ArtifactKindV4::DownstreamRequest,
            ),
            request_id,
            artifact_kind: ArtifactKindV4::DownstreamRequest,
            content_type: ArtifactContentTypeV4::Json,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: 0,
            stored_size_bytes: 20,
            content_sha256: SHA_A.to_string(),
            object_sha256: SHA_B.to_string(),
            storage_backend: ArtifactStorageBackendV4::Local,
            captured_at: 1_724_000_000_000,
        })
        .expect("complete fixture should be valid")
    }

    fn partial_manifest(reason: ArtifactPartialReasonV4) -> ArtifactInitialManifestV4 {
        let request_id = request_id();
        ArtifactInitialManifestV4::try_partial(PartialArtifactManifestInputV4 {
            object_key: ArtifactObjectKeyV1::for_request(
                &request_id,
                ArtifactKindV4::UpstreamResponse,
            ),
            request_id,
            artifact_kind: ArtifactKindV4::UpstreamResponse,
            partial_reason: reason,
            content_type: ArtifactContentTypeV4::Text,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: 0,
            stored_size_bytes: 20,
            content_sha256: SHA_A.to_string(),
            object_sha256: SHA_B.to_string(),
            storage_backend: ArtifactStorageBackendV4::Local,
            captured_at: 1_724_000_000_002,
        })
        .expect("partial fixture should be valid")
    }

    #[test]
    fn all_closed_enums_have_stable_exhaustive_wire_values() {
        assert_eq!(ARTIFACT_SCHEMA_VERSION_V4, 4);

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
            &ArtifactKindV4::ALL,
            &[
                "DOWNSTREAM_REQUEST",
                "UPSTREAM_REQUEST",
                "UPSTREAM_RESPONSE",
                "DOWNSTREAM_RESPONSE",
            ],
        );
        assert_wire(
            &ArtifactCaptureOutcomeV4::ALL,
            &["COMPLETE", "PARTIAL", "FAILED"],
        );
        assert_wire(
            &ArtifactPartialReasonV4::ALL,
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
        for reason in ArtifactPartialReasonV4::ALL {
            assert_eq!(
                ArtifactPartialReasonV4::parse(reason.as_str()),
                Some(reason)
            );
        }
        assert_wire(
            &ArtifactBodyRepresentationV1::ALL,
            &["EXACT_APPLICATION_BODY_V1"],
        );
        assert_wire(&ArtifactStorageFormatV1::ALL, &["GZIP_V1"]);
        assert_wire(&ArtifactStorageBackendV4::ALL, &["LOCAL", "S3"]);
        assert_wire(
            &ArtifactContentTypeV4::ALL,
            &["JSON", "TEXT", "BINARY", "UNKNOWN"],
        );
        assert_wire(
            &ArtifactContentEncodingV4::ALL,
            &["IDENTITY", "GZIP", "OTHER"],
        );
        assert_wire(
            &ArtifactFailureCodeV4::ALL,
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
            &ArtifactObjectStateV4::ALL,
            &["PRESENT", "NOT_CREATED", "MISSING", "CORRUPT"],
        );
    }

    #[test]
    fn schema_v4_rejects_future_or_retired_enum_values() {
        assert_eq!(
            serde_json::from_str::<ArtifactStorageBackendV4>("\"S3\"").unwrap(),
            ArtifactStorageBackendV4::S3
        );
        for value in ["TRUNCATED", "GCS", "DELETED", "EXPIRED"] {
            assert!(serde_json::from_str::<ArtifactKindV4>(&format!("\"{value}\"")).is_err());
            assert!(
                serde_json::from_str::<ArtifactCaptureOutcomeV4>(&format!("\"{value}\"")).is_err()
            );
            assert!(
                serde_json::from_str::<ArtifactStorageBackendV4>(&format!("\"{value}\"")).is_err()
            );
            assert!(
                serde_json::from_str::<ArtifactObjectStateV4>(&format!("\"{value}\"")).is_err()
            );
        }
    }

    #[test]
    fn artifact_kind_order_and_file_tokens_are_fixed() {
        for (kind, order, token) in [
            (ArtifactKindV4::DownstreamRequest, 0, "downstream-request"),
            (ArtifactKindV4::UpstreamRequest, 1, "upstream-request"),
            (ArtifactKindV4::UpstreamResponse, 2, "upstream-response"),
            (ArtifactKindV4::DownstreamResponse, 3, "downstream-response"),
        ] {
            assert_eq!(kind.canonical_order(), order);
            assert_eq!(kind.file_token(), token);
            assert_eq!(kind.path_token(), token);
        }
    }

    #[test]
    fn media_type_and_content_encoding_classification_is_closed() {
        for (raw, expected) in [
            (Some("application/json"), ArtifactContentTypeV4::Json),
            (
                Some("application/problem+json; charset=utf-8"),
                ArtifactContentTypeV4::Json,
            ),
            (
                Some("text/plain; charset=utf-8"),
                ArtifactContentTypeV4::Text,
            ),
            (Some("image/png"), ArtifactContentTypeV4::Binary),
            (Some("not a media type"), ArtifactContentTypeV4::Unknown),
            (None, ArtifactContentTypeV4::Unknown),
        ] {
            assert_eq!(ArtifactContentTypeV4::classify(raw), expected);
        }
        for (raw, expected) in [
            (None, ArtifactContentEncodingV4::Identity),
            (Some("identity"), ArtifactContentEncodingV4::Identity),
            (Some(" GZIP "), ArtifactContentEncodingV4::Gzip),
            (Some("br"), ArtifactContentEncodingV4::Other),
            (Some("gzip, br"), ArtifactContentEncodingV4::Other),
            (Some(""), ArtifactContentEncodingV4::Other),
        ] {
            assert_eq!(ArtifactContentEncodingV4::classify(raw), expected);
        }
    }

    #[test]
    fn complete_partial_and_failed_manifests_enforce_the_closed_field_matrix() {
        let complete = complete_manifest();
        assert_eq!(
            complete.capture_outcome(),
            ArtifactCaptureOutcomeV4::Complete
        );
        assert_eq!(
            complete.initial_object_state(),
            ArtifactObjectStateV4::Present
        );
        assert_eq!(complete.original_size_bytes(), Some(0));
        assert_eq!(complete.stored_size_bytes(), Some(20));
        assert_eq!(
            complete.storage_backend(),
            Some(ArtifactStorageBackendV4::Local)
        );
        assert!(complete.validate().is_ok());

        for reason in ArtifactPartialReasonV4::ALL {
            let partial = partial_manifest(reason);
            assert_eq!(partial.capture_outcome(), ArtifactCaptureOutcomeV4::Partial);
            assert_eq!(partial.partial_reason(), Some(reason));
            assert_eq!(partial.failure_code(), None);
            assert_eq!(partial.original_size_bytes(), Some(0));
            assert_eq!(partial.stored_size_bytes(), Some(20));
            assert_eq!(
                partial.initial_object_state(),
                ArtifactObjectStateV4::Present
            );
            assert!(partial.validate().is_ok());
        }

        let failed = ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
            request_id: request_id(),
            artifact_kind: ArtifactKindV4::UpstreamRequest,
            failure_code: ArtifactFailureCodeV4::ByteCapacityExhausted,
            content_type: ArtifactContentTypeV4::Json,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: Some(42),
            captured_at: 1_724_000_000_001,
        })
        .expect("failed fixture should be valid");
        assert_eq!(failed.capture_outcome(), ArtifactCaptureOutcomeV4::Failed);
        assert_eq!(failed.partial_reason(), None);
        assert_eq!(
            failed.initial_object_state(),
            ArtifactObjectStateV4::NotCreated
        );
        assert_eq!(
            failed.failure_code(),
            Some(ArtifactFailureCodeV4::ByteCapacityExhausted)
        );
        assert_eq!(failed.stored_size_bytes(), None);
        assert_eq!(failed.storage_backend(), None);
        assert!(failed.object_key().is_none());

        for failure_code in [
            ArtifactFailureCodeV4::BodyReadFailed,
            ArtifactFailureCodeV4::BodyDecodeFailed,
            ArtifactFailureCodeV4::BodyLimitExceeded,
            ArtifactFailureCodeV4::BodyBuildFailed,
        ] {
            let artifact_kind = match failure_code {
                ArtifactFailureCodeV4::BodyDecodeFailed => ArtifactKindV4::UpstreamResponse,
                ArtifactFailureCodeV4::BodyBuildFailed => ArtifactKindV4::DownstreamResponse,
                _ => ArtifactKindV4::DownstreamRequest,
            };
            ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
                request_id: request_id(),
                artifact_kind,
                failure_code,
                content_type: ArtifactContentTypeV4::Unknown,
                content_encoding: if artifact_kind.is_response() {
                    ArtifactContentEncodingV4::Identity
                } else {
                    ArtifactContentEncodingV4::Other
                },
                original_size_bytes: None,
                captured_at: 1,
            })
            .expect("failure before complete Body formation must not carry a size");
        }

        for artifact_kind in [
            ArtifactKindV4::UpstreamResponse,
            ArtifactKindV4::DownstreamResponse,
        ] {
            let request_id = request_id();
            let manifest =
                ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
                    object_key: ArtifactObjectKeyV1::for_request(&request_id, artifact_kind),
                    request_id,
                    artifact_kind,
                    content_type: ArtifactContentTypeV4::Json,
                    content_encoding: ArtifactContentEncodingV4::Identity,
                    original_size_bytes: 0,
                    stored_size_bytes: 20,
                    content_sha256: SHA_A.to_string(),
                    object_sha256: SHA_B.to_string(),
                    storage_backend: ArtifactStorageBackendV4::Local,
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
        manifest.failure_code = Some(ArtifactFailureCodeV4::ObjectWriteFailed);
        assert_eq!(
            manifest.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let mut complete_with_reason = complete_manifest();
        complete_with_reason.partial_reason = Some(ArtifactPartialReasonV4::Timeout);
        assert_eq!(
            complete_with_reason.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let mut partial_without_reason = partial_manifest(ArtifactPartialReasonV4::Timeout);
        partial_without_reason.partial_reason = None;
        assert_eq!(
            partial_without_reason.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let mut partial_with_failure = partial_manifest(ArtifactPartialReasonV4::Timeout);
        partial_with_failure.failure_code = Some(ArtifactFailureCodeV4::ObjectWriteFailed);
        assert_eq!(
            partial_with_failure.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let failed_with_unknown_size =
            ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
                request_id: request_id(),
                artifact_kind: ArtifactKindV4::DownstreamRequest,
                failure_code: ArtifactFailureCodeV4::WriterUnavailable,
                content_type: ArtifactContentTypeV4::Json,
                content_encoding: ArtifactContentEncodingV4::Identity,
                original_size_bytes: None,
                captured_at: 1,
            });
        assert_eq!(
            failed_with_unknown_size,
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let failed_with_incomplete_body_size =
            ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
                request_id: request_id(),
                artifact_kind: ArtifactKindV4::DownstreamRequest,
                failure_code: ArtifactFailureCodeV4::BodyReadFailed,
                content_type: ArtifactContentTypeV4::Unknown,
                content_encoding: ArtifactContentEncodingV4::Identity,
                original_size_bytes: Some(1),
                captured_at: 1,
            });
        assert_eq!(
            failed_with_incomplete_body_size,
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let mut failed = ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
            request_id: request_id(),
            artifact_kind: ArtifactKindV4::UpstreamRequest,
            failure_code: ArtifactFailureCodeV4::ObjectWriteFailed,
            content_type: ArtifactContentTypeV4::Json,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: Some(42),
            captured_at: 1,
        })
        .expect("failed fixture should be valid");
        failed.storage_format = Some(ArtifactStorageFormatV1::GzipV1);
        assert_eq!(
            failed.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );

        let mut failed_with_reason = failed.clone();
        failed_with_reason.storage_format = None;
        failed_with_reason.partial_reason = Some(ArtifactPartialReasonV4::ExecutionInterrupted);
        assert_eq!(
            failed_with_reason.validate(),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );
    }

    #[test]
    fn failed_manifest_original_size_and_stage_matrix_is_exhaustive() {
        for failure_code in ArtifactFailureCodeV4::ALL {
            let (artifact_kind, original_size_bytes) = match failure_code {
                ArtifactFailureCodeV4::BodyReadFailed
                | ArtifactFailureCodeV4::BodyLimitExceeded => {
                    (ArtifactKindV4::DownstreamRequest, None)
                }
                ArtifactFailureCodeV4::BodyDecodeFailed => (ArtifactKindV4::UpstreamResponse, None),
                ArtifactFailureCodeV4::BodyBuildFailed => {
                    (ArtifactKindV4::DownstreamResponse, None)
                }
                ArtifactFailureCodeV4::ItemCapacityExhausted
                | ArtifactFailureCodeV4::ByteCapacityExhausted
                | ArtifactFailureCodeV4::DiskReserveExhausted
                | ArtifactFailureCodeV4::WriterUnavailable
                | ArtifactFailureCodeV4::CompressionFailed
                | ArtifactFailureCodeV4::ObjectWriteFailed
                | ArtifactFailureCodeV4::ObjectFinalizeFailed
                | ArtifactFailureCodeV4::ObjectConflict
                | ArtifactFailureCodeV4::CompletionTimeout
                | ArtifactFailureCodeV4::ShutdownInterrupted => {
                    (ArtifactKindV4::UpstreamResponse, Some(42))
                }
            };
            let input = FailedArtifactManifestInputV4 {
                request_id: request_id(),
                artifact_kind,
                failure_code,
                content_type: ArtifactContentTypeV4::Unknown,
                content_encoding: if artifact_kind.is_response() {
                    ArtifactContentEncodingV4::Identity
                } else {
                    ArtifactContentEncodingV4::Other
                },
                original_size_bytes,
                captured_at: 1,
            };
            ArtifactInitialManifestV4::try_failed(input.clone())
                .expect("the canonical failure field combination should be accepted");

            let invalid = FailedArtifactManifestInputV4 {
                original_size_bytes: if original_size_bytes.is_some() {
                    None
                } else {
                    Some(42)
                },
                ..input
            };
            assert_eq!(
                ArtifactInitialManifestV4::try_failed(invalid),
                Err(ArtifactManifestValidationError::FieldCombinationInvalid),
                "failure code {failure_code:?} accepted the wrong original-size shape"
            );
        }

        for (failure_code, invalid_kind) in [
            (
                ArtifactFailureCodeV4::BodyDecodeFailed,
                ArtifactKindV4::DownstreamRequest,
            ),
            (
                ArtifactFailureCodeV4::BodyBuildFailed,
                ArtifactKindV4::UpstreamResponse,
            ),
        ] {
            assert_eq!(
                ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
                    request_id: request_id(),
                    artifact_kind: invalid_kind,
                    failure_code,
                    content_type: ArtifactContentTypeV4::Unknown,
                    content_encoding: ArtifactContentEncodingV4::Identity,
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
            ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
                object_key: ArtifactObjectKeyV1::for_request(
                    &response_request_id,
                    ArtifactKindV4::UpstreamResponse,
                ),
                request_id: response_request_id,
                artifact_kind: ArtifactKindV4::UpstreamResponse,
                content_type: ArtifactContentTypeV4::Json,
                content_encoding: ArtifactContentEncodingV4::Gzip,
                original_size_bytes: 1,
                stored_size_bytes: 20,
                content_sha256: SHA_A.to_string(),
                object_sha256: SHA_B.to_string(),
                storage_backend: ArtifactStorageBackendV4::Local,
                captured_at: 1,
            }),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );
        assert_eq!(
            ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
                request_id: request_id(),
                artifact_kind: ArtifactKindV4::DownstreamResponse,
                failure_code: ArtifactFailureCodeV4::BodyBuildFailed,
                content_type: ArtifactContentTypeV4::Unknown,
                content_encoding: ArtifactContentEncodingV4::Other,
                original_size_bytes: None,
                captured_at: 1,
            }),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );
        let partial_request_id = request_id();
        assert_eq!(
            ArtifactInitialManifestV4::try_partial(PartialArtifactManifestInputV4 {
                object_key: ArtifactObjectKeyV1::for_request(
                    &partial_request_id,
                    ArtifactKindV4::UpstreamResponse,
                ),
                request_id: partial_request_id,
                artifact_kind: ArtifactKindV4::UpstreamResponse,
                partial_reason: ArtifactPartialReasonV4::ExecutionInterrupted,
                content_type: ArtifactContentTypeV4::Text,
                content_encoding: ArtifactContentEncodingV4::Gzip,
                original_size_bytes: 0,
                stored_size_bytes: 20,
                content_sha256: SHA_A.to_string(),
                object_sha256: SHA_B.to_string(),
                storage_backend: ArtifactStorageBackendV4::Local,
                captured_at: 1,
            }),
            Err(ArtifactManifestValidationError::FieldCombinationInvalid)
        );
    }

    #[test]
    fn object_state_lifecycle_allows_only_the_r4_5_transitions() {
        for state in ArtifactObjectStateV4::ALL {
            assert!(!state.can_transition_to(state));
        }
        assert!(ArtifactObjectStateV4::Present.can_transition_to(ArtifactObjectStateV4::Missing));
        assert!(ArtifactObjectStateV4::Present.can_transition_to(ArtifactObjectStateV4::Corrupt));
        assert!(ArtifactObjectStateV4::Missing.can_transition_to(ArtifactObjectStateV4::Present));
        assert!(ArtifactObjectStateV4::Missing.can_transition_to(ArtifactObjectStateV4::Corrupt));
        for next in ArtifactObjectStateV4::ALL {
            assert!(!ArtifactObjectStateV4::NotCreated.can_transition_to(next));
            assert!(!ArtifactObjectStateV4::Corrupt.can_transition_to(next));
        }
    }

    #[test]
    fn deterministic_object_key_is_tied_to_typed_request_and_kind() {
        let request_id = request_id();
        let key = ArtifactObjectKeyV1::for_request(&request_id, ArtifactKindV4::DownstreamRequest);
        assert_eq!(
            key.as_str(),
            "objects/v1/01/8f/018f0f52-9f87-7d6b-bc11-493b7a1a4fb2/downstream-request.body.gz"
        );
        assert!(
            ArtifactObjectKeyV1::parse_for_request(
                &request_id,
                ArtifactKindV4::UpstreamRequest,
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
            ArtifactKindV4::DownstreamRequest,
            "objects/v1/secret-path",
        )
        .expect_err("invalid key should fail");
        assert!(!error.to_string().contains("secret-path"));
    }

    #[test]
    fn canonical_manifest_round_trips_all_four_kinds_with_fixed_digest() {
        let manifests = [
            complete_manifest(),
            ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
                request_id: request_id(),
                artifact_kind: ArtifactKindV4::UpstreamRequest,
                failure_code: ArtifactFailureCodeV4::WriterUnavailable,
                content_type: ArtifactContentTypeV4::Json,
                content_encoding: ArtifactContentEncodingV4::Identity,
                original_size_bytes: Some(0),
                captured_at: 2,
            })
            .unwrap(),
            partial_manifest(ArtifactPartialReasonV4::ExecutionInterrupted),
            ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
                request_id: request_id(),
                artifact_kind: ArtifactKindV4::DownstreamResponse,
                failure_code: ArtifactFailureCodeV4::WriterUnavailable,
                content_type: ArtifactContentTypeV4::Json,
                content_encoding: ArtifactContentEncodingV4::Identity,
                original_size_bytes: Some(0),
                captured_at: 4,
            })
            .unwrap(),
        ];

        for manifest in manifests {
            let encoded = EncodedArtifactManifestV4::from_manifest(&manifest).unwrap();
            assert!(encoded.canonical_payload().len() <= MAX_ARTIFACT_MANIFEST_PAYLOAD_BYTES);
            assert_eq!(encoded.digest().as_bytes().len(), 32);
            assert_eq!(
                EncodedArtifactManifestV4::decode(
                    ARTIFACT_SCHEMA_VERSION_V4,
                    encoded.canonical_payload(),
                    encoded.digest(),
                )
                .unwrap(),
                manifest
            );
        }
    }

    #[test]
    fn canonical_manifest_rejects_noncanonical_oversized_and_digest_mismatch() {
        let encoded = EncodedArtifactManifestV4::from_manifest(&complete_manifest()).unwrap();
        let noncanonical = format!(" {}", encoded.canonical_payload());
        assert_eq!(
            EncodedArtifactManifestV4::decode(
                ARTIFACT_SCHEMA_VERSION_V4,
                &noncanonical,
                encoded.digest(),
            ),
            Err(ArtifactManifestCodecError::IntegrityMismatch)
        );
        assert!(matches!(
            EncodedArtifactManifestV4::decode(
                ARTIFACT_SCHEMA_VERSION_V4,
                &" ".repeat(MAX_ARTIFACT_MANIFEST_PAYLOAD_BYTES + 1),
                encoded.digest(),
            ),
            Err(ArtifactManifestCodecError::Canonical(
                CanonicalJsonError::InputTooLarge
            ))
        ));
        let wrong_digest = ContentDigest::try_from_slice(&[0; 32]).unwrap();
        assert_eq!(
            EncodedArtifactManifestV4::decode(
                ARTIFACT_SCHEMA_VERSION_V4,
                encoded.canonical_payload(),
                wrong_digest,
            ),
            Err(ArtifactManifestCodecError::IntegrityMismatch)
        );
    }
}
