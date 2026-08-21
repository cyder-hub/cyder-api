use std::fmt;

use thiserror::Error;

use crate::service::{
    artifact::{ArtifactKindV3, ArtifactObjectKeyV1},
    request_evidence::RequestRecordId,
};

const STAGING_NONCE_HEX_LEN: usize = 32;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct LocalFinalObjectKeyV1 {
    request_id: RequestRecordId,
    artifact_kind: ArtifactKindV3,
    object_key: ArtifactObjectKeyV1,
}

impl LocalFinalObjectKeyV1 {
    pub(crate) fn for_request(request_id: RequestRecordId, artifact_kind: ArtifactKindV3) -> Self {
        let object_key = ArtifactObjectKeyV1::for_request(&request_id, artifact_kind);
        Self {
            request_id,
            artifact_kind,
            object_key,
        }
    }

    pub(crate) fn parse_for_request(
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV3,
        value: impl Into<String>,
    ) -> Result<Self, LocalArtifactKeyError> {
        let object_key = ArtifactObjectKeyV1::parse_for_request(&request_id, artifact_kind, value)
            .map_err(|_| LocalArtifactKeyError::FinalKeyInvalid)?;
        Ok(Self {
            request_id,
            artifact_kind,
            object_key,
        })
    }

    pub(crate) fn parse(value: &str) -> Result<Self, LocalArtifactKeyError> {
        let mut components = value.split('/');
        if components.next() != Some("objects") || components.next() != Some("v1") {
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
            "downstream-request.body.gz" => ArtifactKindV3::DownstreamRequest,
            "upstream-request.body.gz" => ArtifactKindV3::UpstreamRequest,
            "upstream-response.body.gz" => ArtifactKindV3::UpstreamResponse,
            "downstream-response.body.gz" => ArtifactKindV3::DownstreamResponse,
            _ => return Err(LocalArtifactKeyError::FinalKeyInvalid),
        };
        Ok(Self::for_request(request_id, artifact_kind))
    }

    pub(crate) fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub(crate) const fn artifact_kind(&self) -> ArtifactKindV3 {
        self.artifact_kind
    }

    pub(crate) fn object_key(&self) -> &ArtifactObjectKeyV1 {
        &self.object_key
    }

    pub(super) fn first_shard(&self) -> &str {
        &self.request_id.as_str()[0..2]
    }

    pub(super) fn second_shard(&self) -> &str {
        &self.request_id.as_str()[2..4]
    }

    pub(super) fn request_id_component(&self) -> &str {
        self.request_id.as_str()
    }

    pub(super) const fn file_name(&self) -> &'static str {
        match self.artifact_kind {
            ArtifactKindV3::DownstreamRequest => "downstream-request.body.gz",
            ArtifactKindV3::UpstreamRequest => "upstream-request.body.gz",
            ArtifactKindV3::UpstreamResponse => "upstream-response.body.gz",
            ArtifactKindV3::DownstreamResponse => "downstream-response.body.gz",
        }
    }
}

impl fmt::Debug for LocalFinalObjectKeyV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LocalFinalObjectKeyV1")
            .field("artifact_kind", &self.artifact_kind)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ArtifactStagingNonceV1([u8; 16]);

impl ArtifactStagingNonceV1 {
    pub(crate) const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub(crate) fn parse(value: &str) -> Result<Self, LocalArtifactKeyError> {
        if value.len() != STAGING_NONCE_HEX_LEN
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        {
            return Err(LocalArtifactKeyError::StagingNonceInvalid);
        }
        let mut bytes = [0_u8; 16];
        for (index, byte) in bytes.iter_mut().enumerate() {
            let offset = index * 2;
            *byte = u8::from_str_radix(&value[offset..offset + 2], 16)
                .map_err(|_| LocalArtifactKeyError::StagingNonceInvalid)?;
        }
        Ok(Self(bytes))
    }

    fn encode(self) -> String {
        const LOWER_HEX: &[u8; 16] = b"0123456789abcdef";
        let mut encoded = String::with_capacity(STAGING_NONCE_HEX_LEN);
        for byte in self.0 {
            encoded.push(char::from(LOWER_HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(LOWER_HEX[usize::from(byte & 0x0f)]));
        }
        encoded
    }
}

impl fmt::Debug for ArtifactStagingNonceV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactStagingNonceV1(<redacted>)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct LocalStagingKeyV1 {
    request_id: RequestRecordId,
    artifact_kind: ArtifactKindV3,
    nonce: ArtifactStagingNonceV1,
    file_name: String,
}

impl LocalStagingKeyV1 {
    pub(crate) fn for_request(
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV3,
        nonce: ArtifactStagingNonceV1,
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
        if components.next() != Some("staging") || components.next() != Some("v1") {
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
            "downstream-request" => ArtifactKindV3::DownstreamRequest,
            "upstream-request" => ArtifactKindV3::UpstreamRequest,
            "upstream-response" => ArtifactKindV3::UpstreamResponse,
            "downstream-response" => ArtifactKindV3::DownstreamResponse,
            _ => return Err(LocalArtifactKeyError::StagingKeyInvalid),
        };
        let nonce = ArtifactStagingNonceV1::parse(nonce)?;
        Ok(Self::for_request(request_id, artifact_kind, nonce))
    }

    #[cfg(test)]
    pub(crate) fn relative_key(&self) -> String {
        format!("staging/v1/{}/{}", self.request_id.as_str(), self.file_name)
    }

    pub(crate) fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub(crate) const fn artifact_kind(&self) -> ArtifactKindV3 {
        self.artifact_kind
    }

    pub(super) fn request_id_component(&self) -> &str {
        self.request_id.as_str()
    }

    pub(super) fn file_name(&self) -> &str {
        &self.file_name
    }
}

impl fmt::Debug for LocalStagingKeyV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LocalStagingKeyV1")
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
        let key = LocalFinalObjectKeyV1::for_request(
            request_id.clone(),
            ArtifactKindV3::DownstreamRequest,
        );
        assert_eq!(
            key.object_key().as_str(),
            "objects/v1/5f/1c/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/downstream-request.body.gz"
        );
        assert_eq!(key.first_shard(), "5f");
        assert_eq!(key.second_shard(), "1c");
        assert!(
            LocalFinalObjectKeyV1::parse_for_request(
                request_id.clone(),
                ArtifactKindV3::DownstreamRequest,
                "../outside",
            )
            .is_err()
        );
        assert!(
            LocalFinalObjectKeyV1::parse_for_request(
                request_id,
                ArtifactKindV3::UpstreamRequest,
                key.object_key().as_str(),
            )
            .is_err()
        );

        for artifact_kind in ArtifactKindV3::ALL {
            let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
            let key = LocalFinalObjectKeyV1::for_request(request_id, artifact_kind);
            assert_eq!(
                LocalFinalObjectKeyV1::parse(key.object_key().as_str())
                    .unwrap()
                    .artifact_kind(),
                artifact_kind
            );
        }
    }

    #[test]
    fn staging_key_round_trips_only_the_exact_lower_hex_grammar() {
        let key = LocalStagingKeyV1::for_request(
            RequestRecordId::parse(REQUEST_ID).unwrap(),
            ArtifactKindV3::UpstreamRequest,
            ArtifactStagingNonceV1::from_bytes([0xab; 16]),
        );
        assert_eq!(
            key.relative_key(),
            "staging/v1/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-request.abababababababababababababababab.tmp"
        );
        assert_eq!(LocalStagingKeyV1::parse(&key.relative_key()).unwrap(), key);

        for artifact_kind in ArtifactKindV3::ALL {
            let key = LocalStagingKeyV1::for_request(
                RequestRecordId::parse(REQUEST_ID).unwrap(),
                artifact_kind,
                ArtifactStagingNonceV1::from_bytes([0xef; 16]),
            );
            assert_eq!(
                LocalStagingKeyV1::parse(&key.relative_key())
                    .unwrap()
                    .artifact_kind(),
                artifact_kind
            );
        }

        for invalid in [
            "staging/v1/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/unknown-stage.abababababababababababababababab.tmp",
            "staging/v1/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-request.ABABABABABABABABABABABABABABAB.tmp",
            "staging/v1/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-request.00.tmp",
            "staging/v1/not-a-request/upstream-request.abababababababababababababababab.tmp",
            "staging/v1/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/../upstream-request.abababababababababababababababab.tmp",
            "/staging/v1/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-request.abababababababababababababababab.tmp",
        ] {
            assert!(LocalStagingKeyV1::parse(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn key_debug_and_errors_do_not_expose_identifiers_or_paths() {
        let key = LocalStagingKeyV1::for_request(
            RequestRecordId::parse(REQUEST_ID).unwrap(),
            ArtifactKindV3::DownstreamRequest,
            ArtifactStagingNonceV1::from_bytes([0xcd; 16]),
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
