use cyder_domain::request_evidence::RequestRecordId;
use std::fmt;

use thiserror::Error;

use crate::service::artifact::{ArtifactKind, ArtifactObjectKey, ArtifactStagingNonce};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct LocalFinalObjectKey {
    request_id: RequestRecordId,
    artifact_kind: ArtifactKind,
    object_key: ArtifactObjectKey,
}

impl LocalFinalObjectKey {
    pub(crate) fn for_request(request_id: RequestRecordId, artifact_kind: ArtifactKind) -> Self {
        let object_key = ArtifactObjectKey::for_request(&request_id, artifact_kind);
        Self {
            request_id,
            artifact_kind,
            object_key,
        }
    }

    #[cfg(test)]
    pub(crate) fn parse_for_request(
        request_id: RequestRecordId,
        artifact_kind: ArtifactKind,
        value: impl Into<String>,
    ) -> Result<Self, LocalArtifactKeyError> {
        let object_key = ArtifactObjectKey::parse_for_request(&request_id, artifact_kind, value)
            .map_err(|_| LocalArtifactKeyError::FinalKeyInvalid)?;
        Ok(Self {
            request_id,
            artifact_kind,
            object_key,
        })
    }

    pub(crate) fn parse(value: &str) -> Result<Self, LocalArtifactKeyError> {
        let mut components = value.split('/');
        if components.next() != Some("objects") {
            return Err(LocalArtifactKeyError::FinalKeyInvalid);
        }
        let first_shard = components
            .next()
            .ok_or(LocalArtifactKeyError::FinalKeyInvalid)?;
        let second_shard = components
            .next()
            .ok_or(LocalArtifactKeyError::FinalKeyInvalid)?;
        let request_id = RequestRecordId::parse(
            components
                .next()
                .ok_or(LocalArtifactKeyError::FinalKeyInvalid)?,
        )
        .map_err(|_| LocalArtifactKeyError::FinalKeyInvalid)?;
        let file_name = components
            .next()
            .ok_or(LocalArtifactKeyError::FinalKeyInvalid)?;
        if components.next().is_some()
            || first_shard != &request_id.as_str()[0..2]
            || second_shard != &request_id.as_str()[2..4]
        {
            return Err(LocalArtifactKeyError::FinalKeyInvalid);
        }
        let artifact_kind = match file_name {
            "downstream-request.body.gz" => ArtifactKind::DownstreamRequest,
            "upstream-request.body.gz" => ArtifactKind::UpstreamRequest,
            "upstream-response.body.gz" => ArtifactKind::UpstreamResponse,
            "downstream-response.body.gz" => ArtifactKind::DownstreamResponse,
            _ => return Err(LocalArtifactKeyError::FinalKeyInvalid),
        };
        Ok(Self::for_request(request_id, artifact_kind))
    }

    pub(crate) fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub(crate) const fn artifact_kind(&self) -> ArtifactKind {
        self.artifact_kind
    }

    pub(crate) fn object_key(&self) -> &ArtifactObjectKey {
        &self.object_key
    }

    #[cfg(test)]
    pub(super) fn first_shard(&self) -> &str {
        &self.request_id.as_str()[0..2]
    }

    #[cfg(test)]
    pub(super) fn second_shard(&self) -> &str {
        &self.request_id.as_str()[2..4]
    }
}

impl fmt::Debug for LocalFinalObjectKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LocalFinalObjectKey")
            .field("artifact_kind", &self.artifact_kind)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct LocalStagingKey {
    request_id: RequestRecordId,
    artifact_kind: ArtifactKind,
    nonce: ArtifactStagingNonce,
    file_name: String,
}

impl LocalStagingKey {
    pub(crate) fn for_request(
        request_id: RequestRecordId,
        artifact_kind: ArtifactKind,
        nonce: ArtifactStagingNonce,
    ) -> Self {
        let file_name = format!("{}.{}.tmp", artifact_kind.file_token(), nonce.encode());
        Self {
            request_id,
            artifact_kind,
            nonce,
            file_name,
        }
    }

    pub(crate) fn parse(value: &str) -> Result<Self, LocalArtifactKeyError> {
        let mut components = value.split('/');
        if components.next() != Some("staging") {
            return Err(LocalArtifactKeyError::StagingKeyInvalid);
        }
        let request_id = RequestRecordId::parse(
            components
                .next()
                .ok_or(LocalArtifactKeyError::StagingKeyInvalid)?,
        )
        .map_err(|_| LocalArtifactKeyError::StagingKeyInvalid)?;
        let file_name = components
            .next()
            .ok_or(LocalArtifactKeyError::StagingKeyInvalid)?;
        if components.next().is_some() {
            return Err(LocalArtifactKeyError::StagingKeyInvalid);
        }
        let stem = file_name
            .strip_suffix(".tmp")
            .ok_or(LocalArtifactKeyError::StagingKeyInvalid)?;
        let (kind_token, nonce) = stem
            .split_once('.')
            .ok_or(LocalArtifactKeyError::StagingKeyInvalid)?;
        if nonce.contains('.') {
            return Err(LocalArtifactKeyError::StagingKeyInvalid);
        }
        let artifact_kind = match kind_token {
            "downstream-request" => ArtifactKind::DownstreamRequest,
            "upstream-request" => ArtifactKind::UpstreamRequest,
            "upstream-response" => ArtifactKind::UpstreamResponse,
            "downstream-response" => ArtifactKind::DownstreamResponse,
            _ => return Err(LocalArtifactKeyError::StagingKeyInvalid),
        };
        let nonce = ArtifactStagingNonce::parse(nonce)
            .map_err(|_| LocalArtifactKeyError::StagingNonceInvalid)?;
        Ok(Self::for_request(request_id, artifact_kind, nonce))
    }

    pub(crate) fn relative_key_value(&self) -> String {
        format!("staging/{}/{}", self.request_id.as_str(), self.file_name)
    }

    #[cfg(test)]
    pub(crate) fn relative_key(&self) -> String {
        self.relative_key_value()
    }

    pub(crate) fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub(crate) const fn artifact_kind(&self) -> ArtifactKind {
        self.artifact_kind
    }
}

impl fmt::Debug for LocalStagingKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LocalStagingKey")
            .field("artifact_kind", &self.artifact_kind)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub(crate) enum LocalArtifactKeyError {
    #[error("Local Artifact final Object Key is invalid")]
    FinalKeyInvalid,
    #[error("Local Artifact staging key is invalid")]
    StagingKeyInvalid,
    #[error("Local Artifact staging nonce is invalid")]
    StagingNonceInvalid,
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST_ID: &str = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";

    #[test]
    fn final_key_is_deterministic_typed_and_rejects_arbitrary_paths() {
        let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
        let key =
            LocalFinalObjectKey::for_request(request_id.clone(), ArtifactKind::DownstreamRequest);
        assert_eq!(
            key.object_key().as_str(),
            "objects/5f/1c/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/downstream-request.body.gz"
        );
        assert_eq!(key.first_shard(), "5f");
        assert_eq!(key.second_shard(), "1c");
        assert!(
            LocalFinalObjectKey::parse_for_request(
                request_id.clone(),
                ArtifactKind::DownstreamRequest,
                "../outside",
            )
            .is_err()
        );
        assert!(
            LocalFinalObjectKey::parse_for_request(
                request_id,
                ArtifactKind::UpstreamRequest,
                key.object_key().as_str(),
            )
            .is_err()
        );

        for artifact_kind in ArtifactKind::ALL {
            let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
            let key = LocalFinalObjectKey::for_request(request_id, artifact_kind);
            assert_eq!(
                LocalFinalObjectKey::parse(key.object_key().as_str())
                    .unwrap()
                    .artifact_kind(),
                artifact_kind
            );
        }
    }

    #[test]
    fn staging_key_round_trips_only_the_exact_lower_hex_grammar() {
        let key = LocalStagingKey::for_request(
            RequestRecordId::parse(REQUEST_ID).unwrap(),
            ArtifactKind::UpstreamRequest,
            ArtifactStagingNonce::from_bytes([0xab; 16]),
        );
        assert_eq!(
            key.relative_key(),
            "staging/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-request.abababababababababababababababab.tmp"
        );
        assert_eq!(LocalStagingKey::parse(&key.relative_key()).unwrap(), key);

        for artifact_kind in ArtifactKind::ALL {
            let key = LocalStagingKey::for_request(
                RequestRecordId::parse(REQUEST_ID).unwrap(),
                artifact_kind,
                ArtifactStagingNonce::from_bytes([0xef; 16]),
            );
            assert_eq!(
                LocalStagingKey::parse(&key.relative_key())
                    .unwrap()
                    .artifact_kind(),
                artifact_kind
            );
        }

        for invalid in [
            "staging/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/unknown-stage.abababababababababababababababab.tmp",
            "staging/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-request.ABABABABABABABABABABABABABABAB.tmp",
            "staging/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-request.00.tmp",
            "staging/not-a-request/upstream-request.abababababababababababababababab.tmp",
            "staging/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/../upstream-request.abababababababababababababababab.tmp",
            "/staging/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-request.abababababababababababababababab.tmp",
        ] {
            assert!(LocalStagingKey::parse(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn key_debug_and_errors_do_not_expose_identifiers_or_paths() {
        let key = LocalStagingKey::for_request(
            RequestRecordId::parse(REQUEST_ID).unwrap(),
            ArtifactKind::DownstreamRequest,
            ArtifactStagingNonce::from_bytes([0xcd; 16]),
        );
        let debug = format!("{key:?}");
        assert!(!debug.contains(REQUEST_ID));
        assert!(!debug.contains("cdcd"));
        assert!(
            !LocalArtifactKeyError::StagingKeyInvalid
                .to_string()
                .contains('/')
        );
    }
}
