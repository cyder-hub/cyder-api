use crate::domain::request_evidence::RequestRecordId;
use std::{fmt, net::IpAddr};

use thiserror::Error;
use url::{Host, Url};
use uuid::Uuid;

use crate::service::artifact::{ARTIFACT_ROOT_MARKER_NAME, ArtifactKindV4, ArtifactObjectKeyV1};

const ARTIFACT_S3_KEY_PREFIX_MAX_BYTES: usize = 512;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArtifactS3Endpoint(String);

impl ArtifactS3Endpoint {
    pub(crate) fn parse(value: impl Into<String>) -> Result<Self, ArtifactS3LocatorError> {
        let value = value.into();
        let parsed = Url::parse(&value).map_err(|_| ArtifactS3LocatorError::EndpointInvalid)?;
        if !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || parsed.path() != "/"
            || parsed.host().is_none()
        {
            return Err(ArtifactS3LocatorError::EndpointInvalid);
        }
        match parsed.scheme() {
            "https" => {}
            "http" if endpoint_host_is_literal_loopback(&parsed) => {}
            _ => return Err(ArtifactS3LocatorError::EndpointInvalid),
        }
        Ok(Self(value))
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ArtifactS3Endpoint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactS3Endpoint(<redacted>)")
    }
}

fn endpoint_host_is_literal_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain("localhost")) => true,
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        Some(Host::Domain(_)) | None => false,
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArtifactS3Bucket(String);

impl ArtifactS3Bucket {
    pub(crate) fn parse(value: impl Into<String>) -> Result<Self, ArtifactS3LocatorError> {
        let value = value.into();
        let valid_length = (3..=63).contains(&value.len());
        let valid_bytes = value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b".-".contains(&byte)
        });
        let valid_edges = value
            .as_bytes()
            .first()
            .zip(value.as_bytes().last())
            .is_some_and(|(first, last)| {
                first.is_ascii_alphanumeric() && last.is_ascii_alphanumeric()
            });
        let reserved = value.starts_with("xn--")
            || value.starts_with("sthree-")
            || value.starts_with("amzn-s3-demo-")
            || value.ends_with("-s3alias")
            || value.ends_with("--ol-s3")
            || value.ends_with(".mrap")
            || value.ends_with("--x-s3")
            || value.ends_with("--table-s3");
        if !valid_length
            || !valid_bytes
            || !valid_edges
            || value.contains("..")
            || value.parse::<IpAddr>().is_ok()
            || reserved
        {
            return Err(ArtifactS3LocatorError::BucketInvalid);
        }
        Ok(Self(value))
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ArtifactS3Bucket {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactS3Bucket(<redacted>)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArtifactS3Region(String);

impl ArtifactS3Region {
    pub(crate) fn parse(value: impl Into<String>) -> Result<Self, ArtifactS3LocatorError> {
        let value = value.into();
        let valid_edges = value
            .as_bytes()
            .first()
            .zip(value.as_bytes().last())
            .is_some_and(|(first, last)| {
                first.is_ascii_alphanumeric() && last.is_ascii_alphanumeric()
            });
        if !(1..=64).contains(&value.len())
            || !valid_edges
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err(ArtifactS3LocatorError::RegionInvalid);
        }
        Ok(Self(value))
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ArtifactS3Region {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactS3Region(<redacted>)")
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct ArtifactS3KeyPrefix(String);

impl ArtifactS3KeyPrefix {
    pub(crate) fn parse(value: impl Into<String>) -> Result<Self, ArtifactS3LocatorError> {
        let value = value.into();
        if value.is_empty() {
            return Ok(Self(value));
        }
        if value.len() > ARTIFACT_S3_KEY_PREFIX_MAX_BYTES
            || !value.is_ascii()
            || value.starts_with('/')
            || value.ends_with('/')
            || value.contains("//")
            || !value.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/')
            })
            || value
                .split('/')
                .any(|segment| matches!(segment, "." | ".."))
        {
            return Err(ArtifactS3LocatorError::KeyPrefixInvalid);
        }
        Ok(Self(value))
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn join(&self, logical_key: &str) -> String {
        if self.is_empty() {
            logical_key.to_string()
        } else {
            format!("{}/{logical_key}", self.0)
        }
    }

    fn list_prefix(&self) -> String {
        if self.is_empty() {
            String::new()
        } else {
            format!("{}/", self.0)
        }
    }

    fn strip_physical<'a>(&self, physical_key: &'a str) -> Option<&'a str> {
        if self.is_empty() {
            Some(physical_key)
        } else {
            physical_key.strip_prefix(&self.list_prefix())
        }
    }
}

impl fmt::Debug for ArtifactS3KeyPrefix {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactS3KeyPrefix(<redacted>)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtifactS3ObjectKeyKind {
    Marker,
    Final,
    Probe,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArtifactS3ObjectKey {
    value: String,
    kind: ArtifactS3ObjectKeyKind,
}

impl ArtifactS3ObjectKey {
    #[cfg(test)]
    pub(crate) const fn kind(&self) -> ArtifactS3ObjectKeyKind {
        self.kind
    }

    pub(super) fn as_str(&self) -> &str {
        &self.value
    }
}

impl fmt::Debug for ArtifactS3ObjectKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3ObjectKey")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArtifactS3Namespace {
    prefix: ArtifactS3KeyPrefix,
}

impl ArtifactS3Namespace {
    pub(crate) const fn new(prefix: ArtifactS3KeyPrefix) -> Self {
        Self { prefix }
    }

    pub(crate) fn marker_key(&self) -> ArtifactS3ObjectKey {
        self.key(ARTIFACT_ROOT_MARKER_NAME, ArtifactS3ObjectKeyKind::Marker)
    }

    pub(crate) fn final_key(&self, logical_key: &ArtifactObjectKeyV1) -> ArtifactS3ObjectKey {
        self.key(logical_key.as_str(), ArtifactS3ObjectKeyKind::Final)
    }

    pub(crate) fn probe_key(&self, nonce: Uuid) -> ArtifactS3ObjectKey {
        self.key(
            &format!("staging/v1/probes/{nonce}"),
            ArtifactS3ObjectKeyKind::Probe,
        )
    }

    pub(super) fn list_prefix(&self) -> String {
        self.prefix.list_prefix()
    }

    pub(crate) fn probe_list_prefix(&self) -> String {
        self.prefix.join("staging/v1/probes/")
    }

    pub(crate) fn final_list_prefix(&self) -> String {
        self.prefix.join("objects/v1/")
    }

    pub(crate) fn parse_probe_key(&self, physical_key: &str) -> Option<ArtifactS3ObjectKey> {
        let logical = self.prefix.strip_physical(physical_key)?;
        if !is_canonical_probe_key(logical) {
            return None;
        }
        Some(ArtifactS3ObjectKey {
            value: physical_key.to_string(),
            kind: ArtifactS3ObjectKeyKind::Probe,
        })
    }

    pub(crate) fn parse_final_key(
        &self,
        physical_key: &str,
    ) -> Option<(ArtifactS3ObjectKey, RequestRecordId, ArtifactKindV4)> {
        let logical = self.prefix.strip_physical(physical_key)?;
        let (request_id, artifact_kind) = parse_canonical_final_key(logical)?;
        Some((
            ArtifactS3ObjectKey {
                value: physical_key.to_string(),
                kind: ArtifactS3ObjectKeyKind::Final,
            },
            request_id,
            artifact_kind,
        ))
    }

    pub(super) fn lifecycle_prefix_is_disjoint(&self, lifecycle_prefix: &str) -> bool {
        if self.prefix.is_empty() {
            return false;
        }
        let namespace_prefix = self.prefix.list_prefix();
        !namespace_prefix.starts_with(lifecycle_prefix)
            && !lifecycle_prefix.starts_with(&namespace_prefix)
    }

    pub(super) fn classify_physical_key(&self, physical_key: &str) -> ArtifactS3ObservedKey {
        let Some(logical_key) = self.prefix.strip_physical(physical_key) else {
            return ArtifactS3ObservedKey::Unknown;
        };
        if logical_key == ARTIFACT_ROOT_MARKER_NAME {
            ArtifactS3ObservedKey::Marker
        } else if is_canonical_final_key(logical_key) {
            ArtifactS3ObservedKey::Managed
        } else if is_canonical_probe_key(logical_key) {
            ArtifactS3ObservedKey::Reserved
        } else {
            ArtifactS3ObservedKey::Unknown
        }
    }

    fn key(&self, logical_key: &str, kind: ArtifactS3ObjectKeyKind) -> ArtifactS3ObjectKey {
        ArtifactS3ObjectKey {
            value: self.prefix.join(logical_key),
            kind,
        }
    }
}

impl fmt::Debug for ArtifactS3Namespace {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactS3Namespace(<redacted>)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ArtifactS3ObservedKey {
    Marker,
    Managed,
    Reserved,
    Unknown,
}

fn is_canonical_final_key(value: &str) -> bool {
    parse_canonical_final_key(value).is_some()
}

fn parse_canonical_final_key(value: &str) -> Option<(RequestRecordId, ArtifactKindV4)> {
    let mut components = value.split('/');
    if components.next() != Some("objects") || components.next() != Some("v1") {
        return None;
    }
    let Some(first_shard) = components.next() else {
        return None;
    };
    let Some(second_shard) = components.next() else {
        return None;
    };
    let Some(request_id) = components.next() else {
        return None;
    };
    let Some(file_name) = components.next() else {
        return None;
    };
    if components.next().is_some() {
        return None;
    }
    let Ok(request_id) = RequestRecordId::parse(request_id) else {
        return None;
    };
    if first_shard != &request_id.as_str()[0..2] || second_shard != &request_id.as_str()[2..4] {
        return None;
    }
    ArtifactKindV4::ALL.into_iter().find_map(|kind| {
        (ArtifactObjectKeyV1::for_request(&request_id, kind).as_str() == value
            && file_name == format!("{}.body.gz", kind.file_token()))
        .then_some((request_id.clone(), kind))
    })
}

fn is_canonical_probe_key(value: &str) -> bool {
    let Some(nonce) = value.strip_prefix("staging/v1/probes/") else {
        return false;
    };
    Uuid::parse_str(nonce).is_ok_and(|parsed| parsed.to_string() == nonce)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub(crate) enum ArtifactS3LocatorError {
    #[error("Artifact S3 Endpoint is invalid")]
    EndpointInvalid,
    #[error("Artifact S3 Bucket is invalid")]
    BucketInvalid,
    #[error("Artifact S3 Region is invalid")]
    RegionInvalid,
    #[error("Artifact S3 Key Prefix is invalid")]
    KeyPrefixInvalid,
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST_ID: &str = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";

    #[test]
    fn endpoint_matrix_requires_https_except_literal_loopback_and_rejects_url_extras() {
        for valid in [
            "https://s3.example.internal",
            "https://s3.example.internal/",
            "https://10.0.0.1:9443",
            "http://localhost:9000",
            "http://127.0.0.1:9000",
            "http://127.9.8.7",
            "http://[::1]:9000",
        ] {
            assert!(ArtifactS3Endpoint::parse(valid).is_ok(), "{valid}");
        }
        for invalid in [
            "s3.example.internal",
            "ftp://s3.example.internal",
            "http://s3.example.internal",
            "http://localhost.example",
            "http://0.0.0.0:9000",
            "https://user@s3.example.internal",
            "https://user:secret@s3.example.internal",
            "https://s3.example.internal/path",
            "https://s3.example.internal?query",
            "https://s3.example.internal#fragment",
        ] {
            assert!(ArtifactS3Endpoint::parse(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn bucket_region_and_prefix_grammars_are_closed() {
        for valid in ["abc", "cyder-artifacts", "a.b-c9"] {
            assert!(ArtifactS3Bucket::parse(valid).is_ok(), "{valid}");
        }
        for invalid in [
            "ab",
            "A-bucket",
            "-bucket",
            "bucket-",
            "bucket..name",
            "192.168.1.1",
            "xn--bucket",
            "sthree-bucket",
            "amzn-s3-demo-bucket",
            "bucket-s3alias",
            "bucket--ol-s3",
            "bucket.mrap",
            "bucket--x-s3",
            "bucket--table-s3",
        ] {
            assert!(ArtifactS3Bucket::parse(invalid).is_err(), "{invalid}");
        }

        for valid in ["a", "us-east-1", "r9"] {
            assert!(ArtifactS3Region::parse(valid).is_ok(), "{valid}");
        }
        for invalid in ["", "-east", "east-", "US-EAST-1", "east_1"] {
            assert!(ArtifactS3Region::parse(invalid).is_err(), "{invalid}");
        }

        for valid in ["", "tenant", "cyder/artifacts-v1", "a._-9"] {
            assert!(ArtifactS3KeyPrefix::parse(valid).is_ok(), "{valid}");
        }
        for invalid in [
            "/prefix",
            "prefix/",
            "prefix//child",
            ".",
            "..",
            "prefix/./child",
            "prefix/../child",
            "prefix space",
            "prefix%2fchild",
            "前缀",
        ] {
            assert!(ArtifactS3KeyPrefix::parse(invalid).is_err(), "{invalid}");
        }
        assert!(ArtifactS3KeyPrefix::parse("a".repeat(512)).is_ok());
        assert!(ArtifactS3KeyPrefix::parse("a".repeat(513)).is_err());
    }

    #[test]
    fn logical_keys_join_exactly_and_only_typed_reserved_keys_can_be_created() {
        let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
        let logical =
            ArtifactObjectKeyV1::for_request(&request_id, ArtifactKindV4::DownstreamResponse);
        let empty = ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse("").unwrap());
        assert_eq!(empty.final_key(&logical).as_str(), logical.as_str());
        assert_eq!(empty.marker_key().as_str(), ARTIFACT_ROOT_MARKER_NAME);

        let prefixed =
            ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse("cyder/artifacts-v1").unwrap());
        assert_eq!(
            prefixed.final_key(&logical).as_str(),
            format!("cyder/artifacts-v1/{}", logical.as_str())
        );
        assert_eq!(
            prefixed.marker_key().as_str(),
            "cyder/artifacts-v1/.cyder-request-artifact-root-v1"
        );
        assert_eq!(prefixed.list_prefix(), "cyder/artifacts-v1/");
        let probe = prefixed.probe_key(Uuid::nil());
        assert_eq!(probe.kind(), ArtifactS3ObjectKeyKind::Probe);
        assert_eq!(
            probe.as_str(),
            "cyder/artifacts-v1/staging/v1/probes/00000000-0000-0000-0000-000000000000"
        );
    }

    #[test]
    fn namespace_observation_accepts_only_canonical_marker_final_and_probe_keys() {
        let namespace = ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse("owned").unwrap());
        let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
        let final_key =
            ArtifactObjectKeyV1::for_request(&request_id, ArtifactKindV4::UpstreamResponse);
        assert_eq!(
            namespace.classify_physical_key(namespace.marker_key().as_str()),
            ArtifactS3ObservedKey::Marker
        );
        assert_eq!(
            namespace.classify_physical_key(namespace.final_key(&final_key).as_str()),
            ArtifactS3ObservedKey::Managed
        );
        assert_eq!(
            namespace.classify_physical_key(namespace.probe_key(Uuid::nil()).as_str()),
            ArtifactS3ObservedKey::Reserved
        );
        for unknown in [
            "owned",
            "owned/operator-note",
            "owned/objects/v1/5f/1c/not-a-request/upstream-response.body.gz",
            "owned/objects/v1/ff/ff/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-response.body.gz",
            "owned/staging/v1/probes/NOT-A-UUID",
            "other/.cyder-request-artifact-root-v1",
        ] {
            assert_eq!(
                namespace.classify_physical_key(unknown),
                ArtifactS3ObservedKey::Unknown,
                "{unknown}"
            );
        }
    }

    #[test]
    fn lifecycle_prefix_disjointness_uses_the_exact_namespace_slash_boundary() {
        let whole_bucket = ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse("").unwrap());
        assert!(!whole_bucket.lifecycle_prefix_is_disjoint("other/"));

        let namespace = ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse("owned").unwrap());
        for overlapping in ["", "o", "owned", "owned/", "owned/child"] {
            assert!(!namespace.lifecycle_prefix_is_disjoint(overlapping));
        }
        for disjoint in ["other", "other/", "owned-other", "owned0/"] {
            assert!(namespace.lifecycle_prefix_is_disjoint(disjoint));
        }
    }

    #[test]
    fn locator_key_and_error_debug_outputs_never_disclose_values() {
        let values = [
            "https://s3.secret.internal",
            "secret-bucket",
            "secret-region-1",
            "secret/prefix",
            REQUEST_ID,
        ];
        let endpoint = ArtifactS3Endpoint::parse(values[0]).unwrap();
        let bucket = ArtifactS3Bucket::parse(values[1]).unwrap();
        let region = ArtifactS3Region::parse(values[2]).unwrap();
        let namespace = ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse(values[3]).unwrap());
        let object_key = namespace.final_key(&ArtifactObjectKeyV1::for_request(
            &RequestRecordId::parse(REQUEST_ID).unwrap(),
            ArtifactKindV4::DownstreamRequest,
        ));
        let rendered = format!(
            "{endpoint:?} {bucket:?} {region:?} {namespace:?} {object_key:?} {}",
            ArtifactS3LocatorError::EndpointInvalid
        );
        assert!(values.iter().all(|value| !rendered.contains(value)));
    }
}
