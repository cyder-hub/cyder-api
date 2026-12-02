use std::{
    fmt,
    net::IpAddr,
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use thiserror::Error;
use url::Url;
use zeroize::Zeroizing;

const KEY_PREFIX_MAX_BYTES: usize = 512;
const CONNECT_TIMEOUT_RANGE: std::ops::RangeInclusive<u64> = 1..=60;
const ATTEMPT_TIMEOUT_RANGE: std::ops::RangeInclusive<u64> = 1..=300;
const OPERATION_TIMEOUT_RANGE: std::ops::RangeInclusive<u64> = 1..=3_600;
const STREAM_IDLE_TIMEOUT_RANGE: std::ops::RangeInclusive<u64> = 5..=300;

#[derive(Clone)]
pub struct RedactedSecret(Arc<Zeroizing<String>>);

impl RedactedSecret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(Arc::new(Zeroizing::new(value.into())))
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn expose(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for RedactedSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("RedactedSecret(<redacted>)")
    }
}

impl fmt::Display for RedactedSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted>")
    }
}

pub struct LocalStoreOptionsInput {
    pub root: PathBuf,
    pub protected_roots: Vec<PathBuf>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct LocalStoreOptions {
    _root: PathBuf,
    _protected_roots: Vec<PathBuf>,
}

impl LocalStoreOptions {
    pub fn try_new(input: LocalStoreOptionsInput) -> Result<Self, OptionsError> {
        validate_absolute_path(&input.root)?;
        if input.root.parent().is_none() {
            return Err(OptionsError::UnsafeLocalRoot);
        }
        for protected in &input.protected_roots {
            validate_absolute_path(protected)?;
            if input.root == *protected {
                return Err(OptionsError::UnsafeLocalRoot);
            }
        }
        Ok(Self {
            _root: input.root,
            _protected_roots: input.protected_roots,
        })
    }

    pub(crate) fn root(&self) -> &Path {
        &self._root
    }
}

impl fmt::Debug for LocalStoreOptions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LocalStoreOptions")
            .field("root", &"<redacted>")
            .field("protected_roots", &"<redacted>")
            .finish()
    }
}

pub struct S3StoreOptionsInput {
    pub endpoint_url: String,
    pub region: String,
    pub bucket: String,
    pub key_prefix: String,
    pub access_key_id: RedactedSecret,
    pub secret_access_key: RedactedSecret,
    pub timeouts: S3Timeouts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct S3Timeouts {
    pub connect: Duration,
    pub operation_attempt: Duration,
    pub operation: Duration,
    pub stream_idle: Duration,
}

#[derive(Clone)]
pub struct S3StoreOptions {
    _endpoint_url: String,
    _region: String,
    _bucket: String,
    _key_prefix: String,
    _access_key_id: RedactedSecret,
    _secret_access_key: RedactedSecret,
    timeouts: S3Timeouts,
}

impl S3StoreOptions {
    pub fn try_new(input: S3StoreOptionsInput) -> Result<Self, OptionsError> {
        validate_endpoint(&input.endpoint_url)?;
        validate_region(&input.region)?;
        validate_bucket(&input.bucket)?;
        validate_key_prefix(&input.key_prefix)?;
        if input.access_key_id.is_empty() || input.secret_access_key.is_empty() {
            return Err(OptionsError::CredentialsRequired);
        }
        validate_timeout(
            input.timeouts.connect,
            CONNECT_TIMEOUT_RANGE,
            OptionsError::ConnectTimeoutOutOfRange,
        )?;
        validate_timeout(
            input.timeouts.operation_attempt,
            ATTEMPT_TIMEOUT_RANGE,
            OptionsError::AttemptTimeoutOutOfRange,
        )?;
        validate_timeout(
            input.timeouts.operation,
            OPERATION_TIMEOUT_RANGE,
            OptionsError::OperationTimeoutOutOfRange,
        )?;
        validate_timeout(
            input.timeouts.stream_idle,
            STREAM_IDLE_TIMEOUT_RANGE,
            OptionsError::StreamIdleTimeoutOutOfRange,
        )?;
        if input.timeouts.operation < input.timeouts.operation_attempt {
            return Err(OptionsError::OperationShorterThanAttempt);
        }
        Ok(Self {
            _endpoint_url: input.endpoint_url,
            _region: input.region,
            _bucket: input.bucket,
            _key_prefix: input.key_prefix,
            _access_key_id: input.access_key_id,
            _secret_access_key: input.secret_access_key,
            timeouts: input.timeouts,
        })
    }

    pub(crate) fn endpoint_url(&self) -> &str {
        &self._endpoint_url
    }

    pub(crate) fn region(&self) -> &str {
        &self._region
    }

    pub(crate) fn bucket(&self) -> &str {
        &self._bucket
    }

    pub(crate) fn key_prefix(&self) -> &str {
        &self._key_prefix
    }

    pub(crate) fn access_key_id(&self) -> &RedactedSecret {
        &self._access_key_id
    }

    pub(crate) fn secret_access_key(&self) -> &RedactedSecret {
        &self._secret_access_key
    }

    pub(crate) const fn timeouts(&self) -> S3Timeouts {
        self.timeouts
    }
}

impl fmt::Debug for S3StoreOptions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("S3StoreOptions")
            .field("endpoint_url", &"<redacted>")
            .field("region", &"<redacted>")
            .field("bucket", &"<redacted>")
            .field("key_prefix", &"<redacted>")
            .field("access_key_id", &"<redacted>")
            .field("secret_access_key", &"<redacted>")
            .field("timeouts", &self.timeouts)
            .finish()
    }
}

fn validate_absolute_path(path: &Path) -> Result<(), OptionsError> {
    if !path.is_absolute() {
        return Err(OptionsError::LocalRootNotAbsolute);
    }
    if path.components().any(|component| {
        matches!(
            component,
            Component::Prefix(_) | Component::CurDir | Component::ParentDir
        )
    }) {
        return Err(OptionsError::LocalRootAmbiguous);
    }
    Ok(())
}

fn validate_endpoint(value: &str) -> Result<(), OptionsError> {
    let parsed = Url::parse(value).map_err(|_| OptionsError::EndpointInvalid)?;
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.path() != "/"
        || parsed.host().is_none()
    {
        return Err(OptionsError::EndpointInvalid);
    }
    match parsed.scheme() {
        "http" | "https" => Ok(()),
        _ => Err(OptionsError::EndpointInvalid),
    }
}

fn validate_region(value: &str) -> Result<(), OptionsError> {
    let valid_edges = value
        .as_bytes()
        .first()
        .zip(value.as_bytes().last())
        .is_some_and(|(first, last)| first.is_ascii_alphanumeric() && last.is_ascii_alphanumeric());
    if !(1..=64).contains(&value.len())
        || !valid_edges
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(OptionsError::RegionInvalid);
    }
    Ok(())
}

fn validate_bucket(value: &str) -> Result<(), OptionsError> {
    let valid_length = (3..=63).contains(&value.len());
    let valid_bytes = value
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b".-".contains(&byte));
    let valid_edges = value
        .as_bytes()
        .first()
        .zip(value.as_bytes().last())
        .is_some_and(|(first, last)| first.is_ascii_alphanumeric() && last.is_ascii_alphanumeric());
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
        return Err(OptionsError::BucketInvalid);
    }
    Ok(())
}

fn validate_key_prefix(value: &str) -> Result<(), OptionsError> {
    if value.is_empty() {
        return Ok(());
    }
    if value.len() > KEY_PREFIX_MAX_BYTES
        || !value.is_ascii()
        || value.starts_with('/')
        || value.ends_with('/')
        || value.contains("//")
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/'))
        || value
            .split('/')
            .any(|segment| matches!(segment, "." | ".."))
    {
        return Err(OptionsError::KeyPrefixInvalid);
    }
    Ok(())
}

fn validate_timeout(
    value: Duration,
    allowed_seconds: std::ops::RangeInclusive<u64>,
    error: OptionsError,
) -> Result<(), OptionsError> {
    if value.subsec_nanos() == 0 && allowed_seconds.contains(&value.as_secs()) {
        Ok(())
    } else {
        Err(error)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum OptionsError {
    #[error("local object-store root must be an absolute path")]
    LocalRootNotAbsolute,
    #[error("local object-store root is ambiguous")]
    LocalRootAmbiguous,
    #[error("local object-store root is unsafe")]
    UnsafeLocalRoot,
    #[error("S3-compatible endpoint is invalid")]
    EndpointInvalid,
    #[error("S3-compatible region is invalid")]
    RegionInvalid,
    #[error("S3-compatible bucket is invalid")]
    BucketInvalid,
    #[error("S3-compatible key prefix is invalid")]
    KeyPrefixInvalid,
    #[error("S3-compatible credentials are required")]
    CredentialsRequired,
    #[error("S3-compatible connect timeout is out of range")]
    ConnectTimeoutOutOfRange,
    #[error("S3-compatible attempt timeout is out of range")]
    AttemptTimeoutOutOfRange,
    #[error("S3-compatible operation timeout is out of range")]
    OperationTimeoutOutOfRange,
    #[error("S3-compatible stream idle timeout is out of range")]
    StreamIdleTimeoutOutOfRange,
    #[error("S3-compatible operation timeout is shorter than attempt timeout")]
    OperationShorterThanAttempt,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_s3_input() -> S3StoreOptionsInput {
        S3StoreOptionsInput {
            endpoint_url: "https://s3.private.example".to_string(),
            region: "private-region-1".to_string(),
            bucket: "private-bucket".to_string(),
            key_prefix: "private/prefix".to_string(),
            access_key_id: RedactedSecret::new("private-access-key"),
            secret_access_key: RedactedSecret::new("private-secret-key"),
            timeouts: S3Timeouts {
                connect: Duration::from_secs(5),
                operation_attempt: Duration::from_secs(30),
                operation: Duration::from_secs(120),
                stream_idle: Duration::from_secs(30),
            },
        }
    }

    #[test]
    fn options_are_validated_without_disclosing_locators_or_secrets() {
        let options = S3StoreOptions::try_new(valid_s3_input()).unwrap();
        let debug = format!("{options:?}");
        for forbidden in [
            "s3.private.example",
            "private-region-1",
            "private-bucket",
            "private/prefix",
            "private-access-key",
            "private-secret-key",
        ] {
            assert!(!debug.contains(forbidden), "debug leaked {forbidden}");
        }
        assert_eq!(
            format!("{}", RedactedSecret::new("do-not-print")),
            "<redacted>"
        );
        assert!(!format!("{:?}", RedactedSecret::new("do-not-print")).contains("do-not-print"));
    }

    #[test]
    fn endpoint_accepts_http_and_https_without_classifying_the_host() {
        for endpoint_url in [
            "http://minio:9000",
            "http://198.51.100.10:9000",
            "http://[2001:db8::10]:9000",
            "http://localhost:9000",
            "http://127.0.0.1:9000",
            "http://[::1]:9000",
            "https://s3.private.example",
        ] {
            let mut input = valid_s3_input();
            input.endpoint_url = endpoint_url.to_string();
            S3StoreOptions::try_new(input)
                .unwrap_or_else(|error| panic!("{endpoint_url} should be valid: {error}"));
        }
    }

    #[test]
    fn endpoint_rejects_unsupported_schemes_and_non_origin_urls() {
        for endpoint_url in [
            "ftp://s3.private.example",
            "s3.private.example",
            "https://",
            "https://user@s3.private.example",
            "https://user:password@s3.private.example",
            "https://s3.private.example/path",
            "https://s3.private.example?query=value",
            "https://s3.private.example#fragment",
        ] {
            let mut input = valid_s3_input();
            input.endpoint_url = endpoint_url.to_string();
            assert_eq!(
                S3StoreOptions::try_new(input).unwrap_err(),
                OptionsError::EndpointInvalid,
                "{endpoint_url} should be invalid"
            );
        }
    }

    #[test]
    fn validation_errors_are_static_and_redacted() {
        let mut cases = Vec::new();
        let mut endpoint = valid_s3_input();
        endpoint.endpoint_url = "https://user:password@private.example/private-path".to_string();
        cases.push(S3StoreOptions::try_new(endpoint).unwrap_err());
        let mut bucket = valid_s3_input();
        bucket.bucket = "Private_Bucket".to_string();
        cases.push(S3StoreOptions::try_new(bucket).unwrap_err());
        let mut credentials = valid_s3_input();
        credentials.secret_access_key = RedactedSecret::new("");
        cases.push(S3StoreOptions::try_new(credentials).unwrap_err());

        for error in cases {
            let output = format!("{error:?} {error}");
            for forbidden in [
                "user",
                "password",
                "private.example",
                "private-path",
                "Private_Bucket",
            ] {
                assert!(
                    !output.contains(forbidden),
                    "error leaked {forbidden}: {output}"
                );
            }
        }
    }

    #[test]
    fn local_options_reject_ambiguous_and_protected_roots_and_redact_paths() {
        assert_eq!(
            LocalStoreOptions::try_new(LocalStoreOptionsInput {
                root: PathBuf::from("relative"),
                protected_roots: Vec::new(),
            })
            .unwrap_err(),
            OptionsError::LocalRootNotAbsolute
        );
        assert_eq!(
            LocalStoreOptions::try_new(LocalStoreOptionsInput {
                root: PathBuf::from("/srv/private"),
                protected_roots: vec![PathBuf::from("/srv/private")],
            })
            .unwrap_err(),
            OptionsError::UnsafeLocalRoot
        );
        let options = LocalStoreOptions::try_new(LocalStoreOptionsInput {
            root: PathBuf::from("/srv/object-bytes"),
            protected_roots: vec![PathBuf::from("/srv/config")],
        })
        .unwrap();
        let debug = format!("{options:?}");
        assert!(!debug.contains("/srv/object-bytes"));
        assert!(!debug.contains("/srv/config"));
    }
}
