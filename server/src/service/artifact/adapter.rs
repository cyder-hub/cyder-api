//! Application-owned mapping from Artifact identity to generic object transport contracts.

use std::fmt;

use bytes::Bytes;
use cyder_domain::request_evidence::{
    ArtifactKind, ArtifactManifestValidationError, ArtifactObjectKey, RequestRecordId,
};
use cyder_object_store::NamespaceMarker;
use cyder_object_store::{
    ObjectKey, ObjectKeyError, ObjectWriteCondition, ObjectWriteSpec, StagingObjectKey,
};
use thiserror::Error;

use super::{ARTIFACT_ROOT_MARKER_CONTENT, ARTIFACT_ROOT_MARKER_NAME};
use super::{
    ArtifactStagingNonce,
    local::{LocalFinalObjectKey, LocalStagingKey},
};

#[derive(Clone)]
pub(crate) struct ArtifactObjectStoreSpec {
    artifact_key: ArtifactObjectKey,
    write_spec: ObjectWriteSpec,
}

impl ArtifactObjectStoreSpec {
    pub(crate) fn try_for_request(
        request_id: &RequestRecordId,
        artifact_kind: ArtifactKind,
    ) -> Result<Self, ArtifactObjectStoreAdapterError> {
        let artifact_key = ArtifactObjectKey::for_request(request_id, artifact_kind);
        Self::from_artifact_key(artifact_key)
    }

    pub(crate) fn try_from_persisted(
        request_id: &RequestRecordId,
        artifact_kind: ArtifactKind,
        artifact_key: &ArtifactObjectKey,
    ) -> Result<Self, ArtifactObjectStoreAdapterError> {
        let artifact_key =
            ArtifactObjectKey::parse_for_request(request_id, artifact_kind, artifact_key.as_str())
                .map_err(ArtifactObjectStoreAdapterError::ArtifactKey)?;
        Self::from_artifact_key(artifact_key)
    }

    fn from_artifact_key(
        artifact_key: ArtifactObjectKey,
    ) -> Result<Self, ArtifactObjectStoreAdapterError> {
        let object_key = ObjectKey::parse(artifact_key.as_str())
            .map_err(ArtifactObjectStoreAdapterError::ObjectKey)?;
        Ok(Self {
            artifact_key,
            write_spec: ObjectWriteSpec::new(object_key, ObjectWriteCondition::IfAbsent),
        })
    }

    pub(crate) fn artifact_key(&self) -> &ArtifactObjectKey {
        &self.artifact_key
    }

    pub(crate) fn object_key(&self) -> &ObjectKey {
        self.write_spec.key()
    }

    pub(crate) fn write_spec(&self) -> &ObjectWriteSpec {
        &self.write_spec
    }
}

impl fmt::Debug for ArtifactObjectStoreSpec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactObjectStoreSpec")
            .field("artifact_key", &self.artifact_key)
            .field("write_spec", &self.write_spec)
            .finish()
    }
}

#[derive(Clone)]
pub(crate) struct ArtifactLocalObjectStoreSpec {
    generic: ArtifactObjectStoreSpec,
    final_key: LocalFinalObjectKey,
    staging_key: LocalStagingKey,
}

impl ArtifactLocalObjectStoreSpec {
    pub(crate) fn try_for_request(
        request_id: RequestRecordId,
        artifact_kind: ArtifactKind,
        nonce: ArtifactStagingNonce,
    ) -> Result<Self, ArtifactObjectStoreAdapterError> {
        let final_key = LocalFinalObjectKey::for_request(request_id.clone(), artifact_kind);
        let staging_key = LocalStagingKey::for_request(request_id, artifact_kind, nonce);
        let staging_transport_key = StagingObjectKey::parse(staging_key.relative_key_value())
            .map_err(ArtifactObjectStoreAdapterError::StagingKey)?;
        let generic = ArtifactObjectStoreSpec::from_artifact_key(final_key.object_key().clone())?;
        let write_spec = generic
            .write_spec
            .clone()
            .with_staging_key(staging_transport_key);
        Ok(Self {
            generic: ArtifactObjectStoreSpec {
                artifact_key: generic.artifact_key,
                write_spec,
            },
            final_key,
            staging_key,
        })
    }

    pub(crate) fn generic(&self) -> &ArtifactObjectStoreSpec {
        &self.generic
    }

    pub(crate) fn final_key(&self) -> &LocalFinalObjectKey {
        &self.final_key
    }

    #[cfg(test)]
    pub(crate) fn staging_key(&self) -> &LocalStagingKey {
        &self.staging_key
    }
}

impl fmt::Debug for ArtifactLocalObjectStoreSpec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactLocalObjectStoreSpec")
            .field("generic", &self.generic)
            .field("final_key", &self.final_key)
            .field("staging_key", &self.staging_key)
            .finish()
    }
}

pub(crate) fn artifact_namespace_marker() -> Result<NamespaceMarker, ArtifactObjectStoreAdapterError>
{
    NamespaceMarker::try_new(
        ARTIFACT_ROOT_MARKER_NAME,
        Bytes::from_static(ARTIFACT_ROOT_MARKER_CONTENT),
    )
    .map_err(|_| ArtifactObjectStoreAdapterError::NamespaceMarker)
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactObjectStoreAdapterError {
    #[error("Artifact Object Key is invalid")]
    ArtifactKey(#[source] ArtifactManifestValidationError),
    #[error("Artifact final key cannot be represented by the object transport")]
    ObjectKey(#[source] ObjectKeyError),
    #[error("Artifact staging key cannot be represented by the object transport")]
    StagingKey(#[source] ObjectKeyError),
    #[error("Artifact namespace marker cannot be represented by the object transport")]
    NamespaceMarker,
}

#[cfg(test)]
mod tests {
    use cyder_object_store::ObjectWriteCondition;

    use super::*;
    use crate::service::artifact::ArtifactCodecWriter;

    const REQUEST_ID: &str = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";

    fn request_id() -> RequestRecordId {
        RequestRecordId::parse(REQUEST_ID).unwrap()
    }

    #[test]
    fn adapter_locks_existing_final_and_staging_keys() {
        let expected_files = [
            "downstream-request.body.gz",
            "upstream-request.body.gz",
            "upstream-response.body.gz",
            "downstream-response.body.gz",
        ];
        for (kind, expected_file) in ArtifactKind::ALL.into_iter().zip(expected_files) {
            let local = ArtifactLocalObjectStoreSpec::try_for_request(
                request_id(),
                kind,
                ArtifactStagingNonce::from_bytes([0xab; 16]),
            )
            .unwrap();
            let expected_final = format!("objects/5f/1c/{REQUEST_ID}/{expected_file}");
            assert_eq!(local.final_key().object_key().as_str(), expected_final);
            assert_eq!(local.generic().object_key().as_str(), expected_final);
            assert_eq!(
                local.generic().write_spec().condition(),
                &ObjectWriteCondition::IfAbsent
            );
            assert_eq!(
                local.generic().write_spec().staging_key().unwrap().as_str(),
                format!(
                    "staging/{REQUEST_ID}/{}.abababababababababababababababab.tmp",
                    kind.file_token()
                )
            );
        }
    }

    #[test]
    fn adapter_locks_namespace_marker_name_and_exact_bytes() {
        let marker = artifact_namespace_marker().unwrap();
        assert_eq!(marker.name(), ".cyder-request-artifact-root");
        assert_eq!(marker.content().as_ref(), b"cyder-request-artifact-root\n");
    }

    #[test]
    fn application_codec_locks_empty_object_bytes_hashes_and_sizes() {
        let codec = ArtifactCodecWriter::new(Vec::new());
        let (stored, completion) = codec.finish().unwrap();
        let expected = [
            0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff, 0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(stored, expected);
        assert_eq!(completion.original_size_bytes, 0);
        assert_eq!(completion.stored_size_bytes, 20);
        assert_eq!(
            completion.content_sha256,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            completion.object_sha256,
            "ac73670af3abed54ac6fb4695131f4099be9fbe39d6076c5d0264a6bbdae9d83"
        );
    }

    #[test]
    fn persisted_business_key_is_validated_before_generic_mapping() {
        let expected =
            ArtifactObjectKey::for_request(&request_id(), ArtifactKind::DownstreamRequest);
        let mapped = ArtifactObjectStoreSpec::try_from_persisted(
            &request_id(),
            ArtifactKind::DownstreamRequest,
            &expected,
        )
        .unwrap();
        assert_eq!(mapped.artifact_key(), &expected);
        assert!(
            ArtifactObjectStoreSpec::try_from_persisted(
                &request_id(),
                ArtifactKind::UpstreamRequest,
                &expected,
            )
            .is_err()
        );
    }
}
