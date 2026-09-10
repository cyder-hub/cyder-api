//! Relational mapping for the bounded, immutable Artifact Manifest V4.
//!
//! The relational row keeps only lifecycle/filter projections beside the
//! canonical manifest. Initial inserts remain owned by `RequestRecordRepository`.

use std::fmt;

use thiserror::Error;

use {
    cyder_domain::canonical::{ContentDigest, ContentDigestError},
    cyder_domain::enums::{ActualResponseMode, RequestOperation},
    cyder_domain::request_evidence::{
        ARTIFACT_SCHEMA_VERSION_V4, ArtifactCaptureOutcomeV4, ArtifactInitialManifestV4,
        ArtifactKindV4, ArtifactManifestCodecError, ArtifactManifestValidationError,
        ArtifactObjectStateV4, ArtifactStorageBackendV4, EncodedArtifactManifestV4,
        RequestRecordId,
    },
};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RequestArtifactRow {
    pub(crate) request_record_id: i64,
    pub(crate) artifact_kind: String,
    pub(crate) capture_outcome: String,
    pub(crate) storage_backend: Option<String>,
    pub(crate) object_state: String,
    pub(crate) object_state_updated_at: i64,
    pub(crate) last_verified_at: Option<i64>,
    pub(crate) manifest_schema_version: i16,
    pub(crate) manifest_payload: String,
    pub(crate) manifest_sha256: Vec<u8>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct NewRequestArtifactRow {
    pub(crate) request_record_id: i64,
    pub(crate) artifact_kind: String,
    pub(crate) capture_outcome: String,
    pub(crate) storage_backend: Option<String>,
    pub(crate) object_state: String,
    pub(crate) object_state_updated_at: i64,
    pub(crate) last_verified_at: Option<i64>,
    pub(crate) manifest_schema_version: i16,
    pub(crate) manifest_payload: String,
    pub(crate) manifest_sha256: Vec<u8>,
}

macro_rules! safe_artifact_row_debug {
    ($type:ty) => {
        impl fmt::Debug for $type {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter
                    .debug_struct(stringify!($type))
                    .field("request_record_id", &self.request_record_id)
                    .field("artifact_kind", &self.artifact_kind)
                    .field("capture_outcome", &self.capture_outcome)
                    .field("storage_backend", &self.storage_backend)
                    .field("object_state", &self.object_state)
                    .field("object_state_updated_at", &self.object_state_updated_at)
                    .field("last_verified_at", &self.last_verified_at)
                    .field("manifest_schema_version", &self.manifest_schema_version)
                    .field("manifest_payload_bytes", &self.manifest_payload.len())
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
            use crate::$schema::request_artifact;

            #[derive(Queryable, Selectable, Identifiable, Clone)]
            #[diesel(table_name = request_artifact)]
            #[diesel(primary_key(request_record_id, artifact_kind))]
            pub(crate) struct RequestArtifactRowDb {
                request_record_id: i64,
                artifact_kind: String,
                capture_outcome: String,
                storage_backend: Option<String>,
                object_state: String,
                object_state_updated_at: i64,
                last_verified_at: Option<i64>,
                manifest_schema_version: i16,
                manifest_payload: String,
                manifest_sha256: Vec<u8>,
            }

            impl RequestArtifactRowDb {
                pub(crate) fn from_db(self) -> RequestArtifactRow {
                    RequestArtifactRow {
                        request_record_id: self.request_record_id,
                        artifact_kind: self.artifact_kind,
                        capture_outcome: self.capture_outcome,
                        storage_backend: self.storage_backend,
                        object_state: self.object_state,
                        object_state_updated_at: self.object_state_updated_at,
                        last_verified_at: self.last_verified_at,
                        manifest_schema_version: self.manifest_schema_version,
                        manifest_payload: self.manifest_payload,
                        manifest_sha256: self.manifest_sha256,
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
                storage_backend: Option<String>,
                object_state: String,
                object_state_updated_at: i64,
                last_verified_at: Option<i64>,
                manifest_schema_version: i16,
                manifest_payload: String,
                manifest_sha256: Vec<u8>,
            }

            impl NewRequestArtifactRowDb {
                pub(crate) fn to_db(row: &NewRequestArtifactRow) -> Self {
                    Self {
                        request_record_id: row.request_record_id,
                        artifact_kind: row.artifact_kind.clone(),
                        capture_outcome: row.capture_outcome.clone(),
                        storage_backend: row.storage_backend.clone(),
                        object_state: row.object_state.clone(),
                        object_state_updated_at: row.object_state_updated_at,
                        last_verified_at: row.last_verified_at,
                        manifest_schema_version: row.manifest_schema_version,
                        manifest_payload: row.manifest_payload.clone(),
                        manifest_sha256: row.manifest_sha256.clone(),
                    }
                }
            }
        }
    };
}

artifact_database_model!(_postgres_model, _postgres_schema);
artifact_database_model!(_sqlite_model, _sqlite_schema);

#[derive(Clone, PartialEq, Eq)]
pub struct PersistedRequestArtifactV4 {
    pub request_record_id: i64,
    pub initial_manifest: ArtifactInitialManifestV4,
    pub object_state: ArtifactObjectStateV4,
    pub object_state_updated_at: i64,
    pub last_verified_at: Option<i64>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct RequestArtifactRecordContext {
    pub operation: RequestOperation,
    pub actual_response_mode: ActualResponseMode,
    pub downstream_http_status: Option<i32>,
    pub artifacts: Vec<PersistedRequestArtifactV4>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactLifecycleCursor {
    pub request_record_id: i64,
    pub artifact_kind: ArtifactKindV4,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ArtifactLifecycleRecord {
    pub request_id: RequestRecordId,
    pub artifact: PersistedRequestArtifactV4,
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
        let encoded = EncodedArtifactManifestV4::from_manifest(manifest)?;
        let object_state = manifest.initial_object_state();
        Ok(Self {
            request_record_id,
            artifact_kind: manifest.artifact_kind().as_str().to_string(),
            capture_outcome: manifest.capture_outcome().as_str().to_string(),
            storage_backend: manifest
                .storage_backend()
                .map(|value| value.as_str().to_string()),
            object_state: object_state.as_str().to_string(),
            object_state_updated_at: manifest.captured_at(),
            last_verified_at: None,
            manifest_schema_version: i16::try_from(ARTIFACT_SCHEMA_VERSION_V4)
                .expect("Artifact schema version fits SMALLINT"),
            manifest_payload: encoded.canonical_payload().to_string(),
            manifest_sha256: encoded.digest().as_bytes().to_vec(),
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
        let storage_backend = self
            .storage_backend
            .as_deref()
            .map(|value| {
                ArtifactStorageBackendV4::parse(value)
                    .ok_or(RequestArtifactMappingError::EnumInvalid)
            })
            .transpose()?;
        let object_state = ArtifactObjectStateV4::parse(&self.object_state)
            .ok_or(RequestArtifactMappingError::EnumInvalid)?;
        let schema_version = u32::try_from(self.manifest_schema_version)
            .map_err(|_| RequestArtifactMappingError::SchemaVersionInvalid)?;
        let digest = ContentDigest::try_from_slice(&self.manifest_sha256)?;
        let initial_manifest =
            EncodedArtifactManifestV4::decode(schema_version, &self.manifest_payload, digest)?;

        if initial_manifest.request_id() != &request_id
            || initial_manifest.artifact_kind() != artifact_kind
            || initial_manifest.capture_outcome() != capture_outcome
            || initial_manifest.storage_backend() != storage_backend
        {
            return Err(RequestArtifactMappingError::ProjectionMismatch);
        }
        let state_matches_outcome = match capture_outcome {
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
            || (capture_outcome == ArtifactCaptureOutcomeV4::Failed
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
    #[error("request Artifact schema version is invalid")]
    SchemaVersionInvalid,
    #[error("request Artifact enum value is invalid")]
    EnumInvalid,
    #[error("request Artifact narrow projection does not match its immutable manifest")]
    ProjectionMismatch,
    #[error("request Artifact lifecycle state is invalid")]
    LifecycleInvalid,
    #[error(transparent)]
    Manifest(#[from] ArtifactManifestValidationError),
    #[error(transparent)]
    Codec(#[from] ArtifactManifestCodecError),
    #[error(transparent)]
    Digest(#[from] ContentDigestError),
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::request_evidence::{
        ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4,
        ArtifactObjectKeyV1, CompleteArtifactManifestInputV4, FailedArtifactManifestInputV4,
    };

    const REQUEST_ID: &str = "018f0f52-9f87-7d6b-bc11-493b7a1a4fb2";
    const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn complete_manifest(backend: ArtifactStorageBackendV4) -> ArtifactInitialManifestV4 {
        let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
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
            storage_backend: backend,
            captured_at: 200,
        })
        .unwrap()
    }

    fn persisted_row(new: NewRequestArtifactRow) -> RequestArtifactRow {
        RequestArtifactRow {
            request_record_id: new.request_record_id,
            artifact_kind: new.artifact_kind,
            capture_outcome: new.capture_outcome,
            storage_backend: new.storage_backend,
            object_state: new.object_state,
            object_state_updated_at: new.object_state_updated_at,
            last_verified_at: new.last_verified_at,
            manifest_schema_version: new.manifest_schema_version,
            manifest_payload: new.manifest_payload,
            manifest_sha256: new.manifest_sha256,
        }
    }

    #[test]
    fn canonical_manifest_and_narrow_projections_round_trip_for_local_and_s3() {
        for backend in [
            ArtifactStorageBackendV4::Local,
            ArtifactStorageBackendV4::S3,
        ] {
            let manifest = complete_manifest(backend);
            let new = NewRequestArtifactRow::try_from_manifest(41, &manifest).unwrap();
            assert_eq!(
                new.capture_outcome,
                ArtifactCaptureOutcomeV4::Complete.as_str()
            );
            assert_eq!(new.storage_backend.as_deref(), Some(backend.as_str()));
            assert_eq!(new.manifest_schema_version, 4);
            assert_eq!(new.manifest_sha256.len(), 32);
            assert_eq!(
                persisted_row(new)
                    .try_into_persisted(REQUEST_ID)
                    .unwrap()
                    .initial_manifest,
                manifest
            );
        }
    }

    #[test]
    fn projection_payload_and_digest_tampering_are_rejected() {
        let valid = NewRequestArtifactRow::try_from_manifest(
            41,
            &complete_manifest(ArtifactStorageBackendV4::Local),
        )
        .unwrap();
        let mut projection = persisted_row(valid.clone());
        projection.storage_backend = Some(ArtifactStorageBackendV4::S3.as_str().to_string());
        assert!(matches!(
            projection.try_into_persisted(REQUEST_ID),
            Err(RequestArtifactMappingError::ProjectionMismatch)
        ));

        let mut payload = persisted_row(valid.clone());
        payload.manifest_payload.push(' ');
        assert!(matches!(
            payload.try_into_persisted(REQUEST_ID),
            Err(RequestArtifactMappingError::Codec(_))
        ));

        let mut digest = persisted_row(valid);
        digest.manifest_sha256 = vec![0; 32];
        assert!(matches!(
            digest.try_into_persisted(REQUEST_ID),
            Err(RequestArtifactMappingError::Codec(_))
        ));
    }

    #[test]
    fn failed_capture_has_no_backend_and_a_terminal_not_created_state() {
        let manifest = ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
            request_id: RequestRecordId::parse(REQUEST_ID).unwrap(),
            artifact_kind: ArtifactKindV4::UpstreamRequest,
            failure_code: ArtifactFailureCodeV4::BodyReadFailed,
            content_type: ArtifactContentTypeV4::Unknown,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: None,
            captured_at: 200,
        })
        .unwrap();
        let new = NewRequestArtifactRow::try_from_manifest(42, &manifest).unwrap();
        assert_eq!(new.storage_backend, None);
        assert_eq!(new.object_state, ArtifactObjectStateV4::NotCreated.as_str());
        assert_eq!(
            persisted_row(new)
                .try_into_persisted(REQUEST_ID)
                .unwrap()
                .initial_manifest,
            manifest
        );
    }

    #[test]
    fn safe_debug_omits_manifest_body_digest_and_object_key() {
        let row = NewRequestArtifactRow::try_from_manifest(
            41,
            &complete_manifest(ArtifactStorageBackendV4::Local),
        )
        .unwrap();
        let debug = format!("{row:?}");
        assert!(!debug.contains(SHA_A));
        assert!(!debug.contains(SHA_B));
        assert!(!debug.contains("objects/v1"));
        assert!(!debug.contains("manifest_payload:"));
    }
}
