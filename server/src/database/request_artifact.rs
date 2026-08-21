//! Typed relational mapping for Artifact schema v4 request/response metadata.
//!
//! Initial inserts remain owned by `RequestRecordRepository`; this module does
//! not expose a second writer or an independent transaction boundary.

use std::fmt;

use thiserror::Error;

use crate::schema::enum_def::{ActualResponseMode, RequestOperation};
use crate::service::{
    artifact::{
        ArtifactBodyRepresentationV1, ArtifactCaptureOutcomeV4, ArtifactContentEncodingV4,
        ArtifactContentTypeV4, ArtifactFailureCodeV4, ArtifactInitialManifestV4, ArtifactKindV4,
        ArtifactManifestValidationError, ArtifactObjectKeyV1, ArtifactObjectStateV4,
        ArtifactPartialReasonV4, ArtifactStorageBackendV4, ArtifactStorageFormatV1,
        CompleteArtifactManifestInputV4, FailedArtifactManifestInputV4,
        PartialArtifactManifestInputV4,
    },
    request_evidence::RequestRecordId,
};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RequestArtifactRow {
    pub(crate) request_record_id: i64,
    pub(crate) artifact_kind: String,
    pub(crate) capture_outcome: String,
    pub(crate) partial_reason: Option<String>,
    pub(crate) failure_code: Option<String>,
    pub(crate) body_representation: String,
    pub(crate) storage_format: Option<String>,
    pub(crate) content_type: String,
    pub(crate) content_encoding: String,
    pub(crate) original_size_bytes: Option<i64>,
    pub(crate) stored_size_bytes: Option<i64>,
    pub(crate) content_sha256: Option<String>,
    pub(crate) object_sha256: Option<String>,
    pub(crate) storage_backend: Option<String>,
    pub(crate) object_key: Option<String>,
    pub(crate) object_state: String,
    pub(crate) captured_at: i64,
    pub(crate) object_state_updated_at: i64,
    pub(crate) last_verified_at: Option<i64>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct NewRequestArtifactRow {
    pub(crate) request_record_id: i64,
    pub(crate) artifact_kind: String,
    pub(crate) capture_outcome: String,
    pub(crate) partial_reason: Option<String>,
    pub(crate) failure_code: Option<String>,
    pub(crate) body_representation: String,
    pub(crate) storage_format: Option<String>,
    pub(crate) content_type: String,
    pub(crate) content_encoding: String,
    pub(crate) original_size_bytes: Option<i64>,
    pub(crate) stored_size_bytes: Option<i64>,
    pub(crate) content_sha256: Option<String>,
    pub(crate) object_sha256: Option<String>,
    pub(crate) storage_backend: Option<String>,
    pub(crate) object_key: Option<String>,
    pub(crate) object_state: String,
    pub(crate) captured_at: i64,
    pub(crate) object_state_updated_at: i64,
    pub(crate) last_verified_at: Option<i64>,
}

macro_rules! safe_artifact_row_debug {
    ($type:ty) => {
        impl fmt::Debug for $type {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter
                    .debug_struct(stringify!($type))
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
                    .field("object_state", &self.object_state)
                    .field("captured_at", &self.captured_at)
                    .field("object_state_updated_at", &self.object_state_updated_at)
                    .field("last_verified_at", &self.last_verified_at)
                    .finish_non_exhaustive()
            }
        }
    };
}

safe_artifact_row_debug!(RequestArtifactRow);
safe_artifact_row_debug!(NewRequestArtifactRow);

macro_rules! artifact_database_model {
    ($module:ident, $schema:ident) => {
        pub(crate) mod $module {
            use diesel::prelude::*;

            use super::{NewRequestArtifactRow, RequestArtifactRow};
            use crate::database::$schema::request_artifact;

            #[derive(Queryable, Selectable, Identifiable, Clone)]
            #[diesel(table_name = request_artifact)]
            #[diesel(primary_key(request_record_id, artifact_kind))]
            pub(crate) struct RequestArtifactRowDb {
                request_record_id: i64,
                artifact_kind: String,
                capture_outcome: String,
                partial_reason: Option<String>,
                failure_code: Option<String>,
                body_representation: String,
                storage_format: Option<String>,
                content_type: String,
                content_encoding: String,
                original_size_bytes: Option<i64>,
                stored_size_bytes: Option<i64>,
                content_sha256: Option<String>,
                object_sha256: Option<String>,
                storage_backend: Option<String>,
                object_key: Option<String>,
                object_state: String,
                captured_at: i64,
                object_state_updated_at: i64,
                last_verified_at: Option<i64>,
            }

            impl RequestArtifactRowDb {
                pub(crate) fn from_db(self) -> RequestArtifactRow {
                    RequestArtifactRow {
                        request_record_id: self.request_record_id,
                        artifact_kind: self.artifact_kind,
                        capture_outcome: self.capture_outcome,
                        partial_reason: self.partial_reason,
                        failure_code: self.failure_code,
                        body_representation: self.body_representation,
                        storage_format: self.storage_format,
                        content_type: self.content_type,
                        content_encoding: self.content_encoding,
                        original_size_bytes: self.original_size_bytes,
                        stored_size_bytes: self.stored_size_bytes,
                        content_sha256: self.content_sha256,
                        object_sha256: self.object_sha256,
                        storage_backend: self.storage_backend,
                        object_key: self.object_key,
                        object_state: self.object_state,
                        captured_at: self.captured_at,
                        object_state_updated_at: self.object_state_updated_at,
                        last_verified_at: self.last_verified_at,
                    }
                }
            }

            #[derive(Insertable, Clone)]
            #[diesel(table_name = request_artifact)]
            #[diesel(treat_none_as_default_value = false)]
            pub(crate) struct NewRequestArtifactRowDb {
                request_record_id: i64,
                artifact_kind: String,
                capture_outcome: String,
                partial_reason: Option<String>,
                failure_code: Option<String>,
                body_representation: String,
                storage_format: Option<String>,
                content_type: String,
                content_encoding: String,
                original_size_bytes: Option<i64>,
                stored_size_bytes: Option<i64>,
                content_sha256: Option<String>,
                object_sha256: Option<String>,
                storage_backend: Option<String>,
                object_key: Option<String>,
                object_state: String,
                captured_at: i64,
                object_state_updated_at: i64,
                last_verified_at: Option<i64>,
            }

            impl NewRequestArtifactRowDb {
                pub(crate) fn to_db(row: &NewRequestArtifactRow) -> Self {
                    Self {
                        request_record_id: row.request_record_id,
                        artifact_kind: row.artifact_kind.clone(),
                        capture_outcome: row.capture_outcome.clone(),
                        partial_reason: row.partial_reason.clone(),
                        failure_code: row.failure_code.clone(),
                        body_representation: row.body_representation.clone(),
                        storage_format: row.storage_format.clone(),
                        content_type: row.content_type.clone(),
                        content_encoding: row.content_encoding.clone(),
                        original_size_bytes: row.original_size_bytes,
                        stored_size_bytes: row.stored_size_bytes,
                        content_sha256: row.content_sha256.clone(),
                        object_sha256: row.object_sha256.clone(),
                        storage_backend: row.storage_backend.clone(),
                        object_key: row.object_key.clone(),
                        object_state: row.object_state.clone(),
                        captured_at: row.captured_at,
                        object_state_updated_at: row.object_state_updated_at,
                        last_verified_at: row.last_verified_at,
                    }
                }
            }
        }
    };
}

artifact_database_model!(_postgres_model, _postgres_schema);
artifact_database_model!(_sqlite_model, _sqlite_schema);

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct PersistedRequestArtifactV4 {
    pub(crate) request_record_id: i64,
    pub(crate) initial_manifest: ArtifactInitialManifestV4,
    pub(crate) object_state: ArtifactObjectStateV4,
    pub(crate) object_state_updated_at: i64,
    pub(crate) last_verified_at: Option<i64>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RequestArtifactRecordContext {
    pub(crate) operation: RequestOperation,
    pub(crate) actual_response_mode: ActualResponseMode,
    pub(crate) downstream_http_status: Option<i32>,
    pub(crate) artifacts: Vec<PersistedRequestArtifactV4>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArtifactLifecycleCursor {
    pub(crate) request_record_id: i64,
    pub(crate) artifact_kind: ArtifactKindV4,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArtifactLifecycleRecord {
    pub(crate) request_id: RequestRecordId,
    pub(crate) artifact: PersistedRequestArtifactV4,
}

impl fmt::Debug for ArtifactLifecycleRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactLifecycleRecord")
            .field(
                "artifact_kind",
                &self.artifact.initial_manifest.artifact_kind(),
            )
            .field("object_state", &self.artifact.object_state)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for PersistedRequestArtifactV4 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PersistedRequestArtifactV4")
            .field("request_record_id", &self.request_record_id)
            .field("initial_manifest", &self.initial_manifest)
            .field("object_state", &self.object_state)
            .field("object_state_updated_at", &self.object_state_updated_at)
            .field("last_verified_at", &self.last_verified_at)
            .finish()
    }
}

impl NewRequestArtifactRow {
    pub(crate) fn try_from_manifest(
        request_record_id: i64,
        manifest: &ArtifactInitialManifestV4,
    ) -> Result<Self, RequestArtifactMappingError> {
        if request_record_id <= 0 {
            return Err(RequestArtifactMappingError::RecordIdInvalid);
        }
        manifest.validate()?;
        let object_state = manifest.initial_object_state();
        Ok(Self {
            request_record_id,
            artifact_kind: manifest.artifact_kind().as_str().to_string(),
            capture_outcome: manifest.capture_outcome().as_str().to_string(),
            partial_reason: manifest
                .partial_reason()
                .map(|value| value.as_str().to_string()),
            failure_code: manifest
                .failure_code()
                .map(|value| value.as_str().to_string()),
            body_representation: manifest.body_representation().as_str().to_string(),
            storage_format: manifest
                .storage_format()
                .map(|value| value.as_str().to_string()),
            content_type: manifest.content_type().as_str().to_string(),
            content_encoding: manifest.content_encoding().as_str().to_string(),
            original_size_bytes: manifest.original_size_bytes(),
            stored_size_bytes: manifest.stored_size_bytes(),
            content_sha256: manifest.content_sha256().map(str::to_string),
            object_sha256: manifest.object_sha256().map(str::to_string),
            storage_backend: manifest
                .storage_backend()
                .map(|value| value.as_str().to_string()),
            object_key: manifest
                .object_key()
                .map(|value| value.as_str().to_string()),
            object_state: object_state.as_str().to_string(),
            captured_at: manifest.captured_at(),
            object_state_updated_at: manifest.captured_at(),
            last_verified_at: None,
        })
    }
}

impl RequestArtifactRow {
    pub(crate) fn try_into_persisted(
        self,
        request_id: impl Into<String>,
    ) -> Result<PersistedRequestArtifactV4, RequestArtifactMappingError> {
        if self.request_record_id <= 0 {
            return Err(RequestArtifactMappingError::RecordIdInvalid);
        }
        let request_record_id = self.request_record_id;
        let request_id = RequestRecordId::parse(request_id)
            .map_err(|_| RequestArtifactMappingError::RequestIdInvalid)?;
        let artifact_kind = ArtifactKindV4::parse(&self.artifact_kind)
            .ok_or(RequestArtifactMappingError::EnumInvalid)?;
        let capture_outcome = ArtifactCaptureOutcomeV4::parse(&self.capture_outcome)
            .ok_or(RequestArtifactMappingError::EnumInvalid)?;
        let body_representation = ArtifactBodyRepresentationV1::parse(&self.body_representation)
            .ok_or(RequestArtifactMappingError::EnumInvalid)?;
        if body_representation != ArtifactBodyRepresentationV1::ExactApplicationBodyV1 {
            return Err(RequestArtifactMappingError::EnumInvalid);
        }
        let content_type = ArtifactContentTypeV4::parse(&self.content_type)
            .ok_or(RequestArtifactMappingError::EnumInvalid)?;
        let content_encoding = ArtifactContentEncodingV4::parse(&self.content_encoding)
            .ok_or(RequestArtifactMappingError::EnumInvalid)?;
        let partial_reason = self
            .partial_reason
            .as_deref()
            .map(|value| {
                ArtifactPartialReasonV4::parse(value)
                    .ok_or(RequestArtifactMappingError::EnumInvalid)
            })
            .transpose()?;
        let storage_backend = self
            .storage_backend
            .as_deref()
            .map(|value| {
                ArtifactStorageBackendV4::parse(value)
                    .ok_or(RequestArtifactMappingError::EnumInvalid)
            })
            .transpose()?;

        let initial_manifest = match capture_outcome {
            ArtifactCaptureOutcomeV4::Complete => {
                if partial_reason.is_some()
                    || self.failure_code.is_some()
                    || self
                        .storage_format
                        .as_deref()
                        .and_then(ArtifactStorageFormatV1::parse)
                        != Some(ArtifactStorageFormatV1::GzipV1)
                    || storage_backend.is_none()
                {
                    return Err(RequestArtifactMappingError::FieldCombinationInvalid);
                }
                let object_key = ArtifactObjectKeyV1::parse_for_request(
                    &request_id,
                    artifact_kind,
                    self.object_key
                        .ok_or(RequestArtifactMappingError::FieldCombinationInvalid)?,
                )?;
                ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
                    request_id,
                    artifact_kind,
                    content_type,
                    content_encoding,
                    original_size_bytes: self
                        .original_size_bytes
                        .ok_or(RequestArtifactMappingError::FieldCombinationInvalid)?,
                    stored_size_bytes: self
                        .stored_size_bytes
                        .ok_or(RequestArtifactMappingError::FieldCombinationInvalid)?,
                    content_sha256: self
                        .content_sha256
                        .ok_or(RequestArtifactMappingError::FieldCombinationInvalid)?,
                    object_sha256: self
                        .object_sha256
                        .ok_or(RequestArtifactMappingError::FieldCombinationInvalid)?,
                    storage_backend: storage_backend
                        .ok_or(RequestArtifactMappingError::FieldCombinationInvalid)?,
                    object_key,
                    captured_at: self.captured_at,
                })?
            }
            ArtifactCaptureOutcomeV4::Partial => {
                if self.failure_code.is_some()
                    || self
                        .storage_format
                        .as_deref()
                        .and_then(ArtifactStorageFormatV1::parse)
                        != Some(ArtifactStorageFormatV1::GzipV1)
                    || storage_backend.is_none()
                {
                    return Err(RequestArtifactMappingError::FieldCombinationInvalid);
                }
                let object_key = ArtifactObjectKeyV1::parse_for_request(
                    &request_id,
                    artifact_kind,
                    self.object_key
                        .ok_or(RequestArtifactMappingError::FieldCombinationInvalid)?,
                )?;
                ArtifactInitialManifestV4::try_partial(PartialArtifactManifestInputV4 {
                    request_id,
                    artifact_kind,
                    partial_reason: partial_reason
                        .ok_or(RequestArtifactMappingError::FieldCombinationInvalid)?,
                    content_type,
                    content_encoding,
                    original_size_bytes: self
                        .original_size_bytes
                        .ok_or(RequestArtifactMappingError::FieldCombinationInvalid)?,
                    stored_size_bytes: self
                        .stored_size_bytes
                        .ok_or(RequestArtifactMappingError::FieldCombinationInvalid)?,
                    content_sha256: self
                        .content_sha256
                        .ok_or(RequestArtifactMappingError::FieldCombinationInvalid)?,
                    object_sha256: self
                        .object_sha256
                        .ok_or(RequestArtifactMappingError::FieldCombinationInvalid)?,
                    storage_backend: storage_backend
                        .ok_or(RequestArtifactMappingError::FieldCombinationInvalid)?,
                    object_key,
                    captured_at: self.captured_at,
                })?
            }
            ArtifactCaptureOutcomeV4::Failed => {
                if partial_reason.is_some()
                    || self.storage_format.is_some()
                    || self.stored_size_bytes.is_some()
                    || self.content_sha256.is_some()
                    || self.object_sha256.is_some()
                    || self.storage_backend.is_some()
                    || self.object_key.is_some()
                {
                    return Err(RequestArtifactMappingError::FieldCombinationInvalid);
                }
                ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
                    request_id,
                    artifact_kind,
                    failure_code: ArtifactFailureCodeV4::parse(
                        self.failure_code
                            .as_deref()
                            .ok_or(RequestArtifactMappingError::FieldCombinationInvalid)?,
                    )
                    .ok_or(RequestArtifactMappingError::EnumInvalid)?,
                    content_type,
                    content_encoding,
                    original_size_bytes: self.original_size_bytes,
                    captured_at: self.captured_at,
                })?
            }
        };

        let object_state = ArtifactObjectStateV4::parse(&self.object_state)
            .ok_or(RequestArtifactMappingError::EnumInvalid)?;
        let state_matches_outcome = match initial_manifest.capture_outcome() {
            ArtifactCaptureOutcomeV4::Complete | ArtifactCaptureOutcomeV4::Partial => matches!(
                object_state,
                ArtifactObjectStateV4::Present
                    | ArtifactObjectStateV4::Missing
                    | ArtifactObjectStateV4::Corrupt
            ),
            ArtifactCaptureOutcomeV4::Failed => object_state == ArtifactObjectStateV4::NotCreated,
        };
        if !state_matches_outcome
            || self.object_state_updated_at < initial_manifest.captured_at()
            || self
                .last_verified_at
                .is_some_and(|value| value < initial_manifest.captured_at())
            || (initial_manifest.capture_outcome() == ArtifactCaptureOutcomeV4::Failed
                && self.last_verified_at.is_some())
        {
            return Err(RequestArtifactMappingError::LifecycleInvalid);
        }

        Ok(PersistedRequestArtifactV4 {
            request_record_id,
            initial_manifest,
            object_state,
            object_state_updated_at: self.object_state_updated_at,
            last_verified_at: self.last_verified_at,
        })
    }
}

#[derive(Debug, Error)]
pub(crate) enum RequestArtifactMappingError {
    #[error("request Artifact record id is invalid")]
    RecordIdInvalid,
    #[error("request Artifact parent request id is invalid")]
    RequestIdInvalid,
    #[error("request Artifact enum value is invalid")]
    EnumInvalid,
    #[error("request Artifact field combination is invalid")]
    FieldCombinationInvalid,
    #[error("request Artifact lifecycle state is invalid")]
    LifecycleInvalid,
    #[error(transparent)]
    Manifest(#[from] ArtifactManifestValidationError),
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST_ID: &str = "018f0f52-9f87-7d6b-bc11-493b7a1a4fb2";
    const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn complete_manifest() -> ArtifactInitialManifestV4 {
        complete_manifest_with_backend(ArtifactStorageBackendV4::Local)
    }

    fn complete_manifest_with_backend(
        storage_backend: ArtifactStorageBackendV4,
    ) -> ArtifactInitialManifestV4 {
        let request_id = RequestRecordId::parse(REQUEST_ID).expect("request id should parse");
        ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
            object_key: ArtifactObjectKeyV1::for_request(
                &request_id,
                ArtifactKindV4::DownstreamRequest,
            ),
            request_id,
            artifact_kind: ArtifactKindV4::DownstreamRequest,
            content_type: ArtifactContentTypeV4::Json,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: 2,
            stored_size_bytes: 22,
            content_sha256: SHA_A.to_string(),
            object_sha256: SHA_B.to_string(),
            storage_backend,
            captured_at: 100,
        })
        .expect("complete manifest should be valid")
    }

    fn persisted_row(new: NewRequestArtifactRow) -> RequestArtifactRow {
        RequestArtifactRow {
            request_record_id: new.request_record_id,
            artifact_kind: new.artifact_kind,
            capture_outcome: new.capture_outcome,
            partial_reason: new.partial_reason,
            failure_code: new.failure_code,
            body_representation: new.body_representation,
            storage_format: new.storage_format,
            content_type: new.content_type,
            content_encoding: new.content_encoding,
            original_size_bytes: new.original_size_bytes,
            stored_size_bytes: new.stored_size_bytes,
            content_sha256: new.content_sha256,
            object_sha256: new.object_sha256,
            storage_backend: new.storage_backend,
            object_key: new.object_key,
            object_state: new.object_state,
            captured_at: new.captured_at,
            object_state_updated_at: new.object_state_updated_at,
            last_verified_at: new.last_verified_at,
        }
    }

    #[test]
    fn manifest_row_mapping_round_trips_without_reinterpreting_initial_metadata() {
        let manifest = complete_manifest();
        let new = NewRequestArtifactRow::try_from_manifest(41, &manifest)
            .expect("manifest should map to insert row");
        let persisted = persisted_row(new)
            .try_into_persisted(REQUEST_ID)
            .expect("row should reconstruct");

        assert_eq!(persisted.initial_manifest, manifest);
        assert_eq!(persisted.object_state, ArtifactObjectStateV4::Present);
        assert_eq!(persisted.object_state_updated_at, 100);
        assert_eq!(persisted.last_verified_at, None);

        let s3_manifest = complete_manifest_with_backend(ArtifactStorageBackendV4::S3);
        let s3_persisted = persisted_row(
            NewRequestArtifactRow::try_from_manifest(42, &s3_manifest)
                .expect("S3 manifest should map to insert row"),
        )
        .try_into_persisted(REQUEST_ID)
        .expect("S3 row should reconstruct");
        assert_eq!(s3_persisted.initial_manifest, s3_manifest);

        let request_id = RequestRecordId::parse(REQUEST_ID).expect("request id should parse");
        let partial = ArtifactInitialManifestV4::try_partial(PartialArtifactManifestInputV4 {
            object_key: ArtifactObjectKeyV1::for_request(
                &request_id,
                ArtifactKindV4::UpstreamResponse,
            ),
            request_id,
            artifact_kind: ArtifactKindV4::UpstreamResponse,
            partial_reason: ArtifactPartialReasonV4::Timeout,
            content_type: ArtifactContentTypeV4::Text,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: 0,
            stored_size_bytes: 20,
            content_sha256: SHA_A.to_string(),
            object_sha256: SHA_B.to_string(),
            storage_backend: ArtifactStorageBackendV4::Local,
            captured_at: 101,
        })
        .expect("partial manifest should be valid");
        let persisted = persisted_row(
            NewRequestArtifactRow::try_from_manifest(41, &partial)
                .expect("partial manifest should map to insert row"),
        )
        .try_into_persisted(REQUEST_ID)
        .expect("partial row should reconstruct");
        assert_eq!(persisted.initial_manifest, partial);
        assert_eq!(persisted.object_state, ArtifactObjectStateV4::Present);
    }

    #[test]
    fn reconstruction_fails_closed_for_bad_enum_key_state_or_initial_combination() {
        let valid = NewRequestArtifactRow::try_from_manifest(41, &complete_manifest())
            .expect("manifest should map");

        let mut row = persisted_row(valid.clone());
        row.artifact_kind = "UPSTREAM_RESPONSE".to_string();
        assert!(row.try_into_persisted(REQUEST_ID).is_err());

        let mut row = persisted_row(valid.clone());
        row.object_key = Some("../outside".to_string());
        assert!(row.try_into_persisted(REQUEST_ID).is_err());

        let mut row = persisted_row(valid.clone());
        row.object_state = "NOT_CREATED".to_string();
        assert!(row.try_into_persisted(REQUEST_ID).is_err());

        let mut row = persisted_row(valid);
        row.failure_code = Some("OBJECT_WRITE_FAILED".to_string());
        assert!(row.try_into_persisted(REQUEST_ID).is_err());

        let mut row = persisted_row(
            NewRequestArtifactRow::try_from_manifest(41, &complete_manifest())
                .expect("manifest should map"),
        );
        row.partial_reason = Some(ArtifactPartialReasonV4::Timeout.as_str().to_string());
        assert!(row.try_into_persisted(REQUEST_ID).is_err());

        let mut row = persisted_row(
            NewRequestArtifactRow::try_from_manifest(41, &complete_manifest())
                .expect("manifest should map"),
        );
        row.capture_outcome = ArtifactCaptureOutcomeV4::Partial.as_str().to_string();
        assert!(row.try_into_persisted(REQUEST_ID).is_err());
    }

    #[test]
    fn row_debug_and_mapping_errors_do_not_disclose_hashes_or_object_keys() {
        let row = NewRequestArtifactRow::try_from_manifest(41, &complete_manifest())
            .expect("manifest should map");
        let debug = format!("{row:?}");
        assert!(!debug.contains(SHA_A));
        assert!(!debug.contains(SHA_B));
        assert!(!debug.contains("objects/v1"));

        let error = persisted_row(row)
            .try_into_persisted("not-a-request-id")
            .expect_err("bad request id should fail");
        assert!(!error.to_string().contains("not-a-request-id"));
    }
}
