use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use aws_sdk_s3::types::{BucketVersioningStatus, ExpirationStatus, ObjectLockEnabled};
use bytes::Bytes;

use super::error::{condition_error, protocol_error, sdk_error, timeout_error, transport_error};
use super::store::S3StoreBackend;
use crate::{
    BackendKind, HealthCheck, HealthCheckKind, HealthCheckStatus, NamespaceMarker, ObjectKey,
    ObjectStoreError, ObjectStoreErrorKind, ObjectStoreOperation, ObjectWriteCondition,
    StoreHealth, StoreHealthStatus,
};

const PROBE_CONTENT: &[u8] = b"cyder-artifact-probe:v1\n";
const PROBE_PREFIX: &str = "staging/v1/probes";
static PROBE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VersioningState {
    NeverEnabled,
    Enabled,
    Suspended,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ObjectLockState {
    Absent,
    Disabled,
    Enabled,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LifecycleFilter {
    PurePrefix(String),
    Complex,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LifecycleRule {
    enabled: bool,
    filter: LifecycleFilter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NamespacePage {
    logical_keys: Vec<Option<String>>,
    truncated: bool,
    next: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NamespaceFacts {
    marker_created: bool,
    observed_objects: u64,
    managed_objects: u64,
    reserved_objects: u64,
    unknown_objects: u64,
}

trait StartupTransport: Sync {
    async fn head_bucket(&self) -> Result<(), ObjectStoreError>;
    async fn versioning(&self) -> Result<VersioningState, ObjectStoreError>;
    async fn object_lock(&self) -> Result<ObjectLockState, ObjectStoreError>;
    async fn lifecycle(&self) -> Result<Vec<LifecycleRule>, ObjectStoreError>;
    fn lifecycle_prefix_is_disjoint(&self, lifecycle_prefix: &str) -> bool;
    async fn namespace_page(
        &self,
        continuation: Option<String>,
    ) -> Result<NamespacePage, ObjectStoreError>;
    async fn get_marker(&self, marker: &NamespaceMarker) -> Result<Bytes, ObjectStoreError>;
    async fn put_marker_if_absent(&self, marker: &NamespaceMarker) -> Result<(), ObjectStoreError>;
    async fn put_probe(&self, key: &ObjectKey) -> Result<(), ObjectStoreError>;
    async fn head_probe(&self, key: &ObjectKey) -> Result<u64, ObjectStoreError>;
    async fn get_probe(&self, key: &ObjectKey) -> Result<Bytes, ObjectStoreError>;
    async fn delete_probe(&self, key: &ObjectKey) -> Result<(), ObjectStoreError>;
    async fn create_probe_multipart(&self, key: &ObjectKey) -> Result<String, ObjectStoreError>;
    async fn upload_probe_part(
        &self,
        key: &ObjectKey,
        upload_id: &str,
    ) -> Result<(), ObjectStoreError>;
    async fn probe_multipart_visible(
        &self,
        key: &ObjectKey,
        upload_id: &str,
    ) -> Result<bool, ObjectStoreError>;
    async fn abort_probe_multipart(
        &self,
        key: &ObjectKey,
        upload_id: &str,
    ) -> Result<(), ObjectStoreError>;
}

pub(super) async fn run_startup_gate(
    transport: &S3StoreBackend,
    marker: &NamespaceMarker,
) -> Result<StoreHealth, ObjectStoreError> {
    run_startup_with(transport, marker).await
}

async fn run_startup_with<T: StartupTransport>(
    transport: &T,
    marker: &NamespaceMarker,
) -> Result<StoreHealth, ObjectStoreError> {
    transport.head_bucket().await?;
    if transport.versioning().await? != VersioningState::NeverEnabled {
        return Err(incompatible());
    }
    if !matches!(
        transport.object_lock().await?,
        ObjectLockState::Absent | ObjectLockState::Disabled
    ) {
        return Err(incompatible());
    }
    validate_lifecycle(transport, &transport.lifecycle().await?)?;
    let namespace = claim_namespace(transport, marker).await?;
    run_ordinary_probe(transport, new_probe_key()?).await?;
    run_multipart_probe(transport, new_probe_key()?).await?;

    let namespace_status = if namespace.unknown_objects == 0 {
        HealthCheckStatus::Passed
    } else {
        HealthCheckStatus::Degraded
    };
    Ok(StoreHealth {
        status: if namespace.unknown_objects == 0 {
            StoreHealthStatus::Ready
        } else {
            StoreHealthStatus::Degraded
        },
        checks: vec![
            HealthCheck {
                kind: HealthCheckKind::Namespace,
                status: namespace_status,
            },
            HealthCheck {
                kind: HealthCheckKind::Connectivity,
                status: HealthCheckStatus::Passed,
            },
            HealthCheck {
                kind: HealthCheckKind::Versioning,
                status: HealthCheckStatus::Passed,
            },
            HealthCheck {
                kind: HealthCheckKind::ObjectLock,
                status: HealthCheckStatus::Passed,
            },
            HealthCheck {
                kind: HealthCheckKind::Lifecycle,
                status: HealthCheckStatus::Passed,
            },
            HealthCheck {
                kind: HealthCheckKind::OrdinaryIo,
                status: HealthCheckStatus::Passed,
            },
            HealthCheck {
                kind: HealthCheckKind::Multipart,
                status: HealthCheckStatus::Passed,
            },
        ],
        marker_created: namespace.marker_created,
        observed_objects: namespace.observed_objects,
        managed_objects: namespace.managed_objects,
        reserved_objects: namespace.reserved_objects,
        unknown_objects: namespace.unknown_objects,
    })
}

fn validate_lifecycle<T: StartupTransport>(
    transport: &T,
    rules: &[LifecycleRule],
) -> Result<(), ObjectStoreError> {
    for rule in rules.iter().filter(|rule| rule.enabled) {
        match &rule.filter {
            LifecycleFilter::PurePrefix(prefix)
                if transport.lifecycle_prefix_is_disjoint(prefix) => {}
            LifecycleFilter::PurePrefix(_) | LifecycleFilter::Complex => {
                return Err(incompatible());
            }
        }
    }
    Ok(())
}

async fn claim_namespace<T: StartupTransport>(
    transport: &T,
    marker: &NamespaceMarker,
) -> Result<NamespaceFacts, ObjectStoreError> {
    let mut continuation = None;
    let mut marker_exists = false;
    let mut observed_objects = 0_u64;
    let mut managed_objects = 0_u64;
    let mut reserved_objects = 0_u64;
    let mut unknown_objects = 0_u64;
    loop {
        let page = transport.namespace_page(continuation.clone()).await?;
        observed_objects = observed_objects.saturating_add(page.logical_keys.len() as u64);
        for logical_key in page.logical_keys {
            match classify_namespace_key(logical_key.as_deref(), marker.name()) {
                NamespaceKeyKind::Marker => marker_exists = true,
                NamespaceKeyKind::Managed => managed_objects = managed_objects.saturating_add(1),
                NamespaceKeyKind::Reserved => reserved_objects = reserved_objects.saturating_add(1),
                NamespaceKeyKind::Unknown => unknown_objects = unknown_objects.saturating_add(1),
            }
        }
        if !page.truncated {
            break;
        }
        let next = page
            .next
            .filter(|value| !value.is_empty())
            .ok_or_else(|| protocol_error(ObjectStoreOperation::Startup))?;
        if continuation.as_deref() == Some(next.as_str()) {
            return Err(protocol_error(ObjectStoreOperation::Startup));
        }
        continuation = Some(next);
    }

    if observed_objects == 0 {
        match transport.put_marker_if_absent(marker).await {
            Ok(()) => {
                return Ok(NamespaceFacts {
                    marker_created: true,
                    observed_objects: 0,
                    managed_objects: 0,
                    reserved_objects: 0,
                    unknown_objects: 0,
                });
            }
            Err(error) if error.kind() == ObjectStoreErrorKind::AlreadyExists => {
                validate_marker(transport.get_marker(marker).await?, marker)?;
                return Ok(NamespaceFacts {
                    marker_created: false,
                    observed_objects: 1,
                    managed_objects: 0,
                    reserved_objects: 0,
                    unknown_objects: 0,
                });
            }
            Err(error) => return Err(error),
        }
    }
    if !marker_exists {
        return Err(ObjectStoreError::new(
            BackendKind::S3,
            ObjectStoreOperation::Startup,
            ObjectStoreErrorKind::PreconditionFailed,
        ));
    }
    validate_marker(transport.get_marker(marker).await?, marker)?;
    Ok(NamespaceFacts {
        marker_created: false,
        observed_objects,
        managed_objects,
        reserved_objects,
        unknown_objects,
    })
}

fn validate_marker(bytes: Bytes, marker: &NamespaceMarker) -> Result<(), ObjectStoreError> {
    if &bytes == marker.content() {
        Ok(())
    } else {
        Err(ObjectStoreError::new(
            BackendKind::S3,
            ObjectStoreOperation::Startup,
            ObjectStoreErrorKind::Corrupt,
        ))
    }
}

async fn run_ordinary_probe<T: StartupTransport>(
    transport: &T,
    key: ObjectKey,
) -> Result<(), ObjectStoreError> {
    if let Err(primary) = transport.put_probe(&key).await {
        if primary.kind() != ObjectStoreErrorKind::AlreadyExists
            && transport.delete_probe(&key).await.is_err()
        {
            return Err(protocol_error(ObjectStoreOperation::Startup));
        }
        return Err(primary);
    }
    let result = async {
        if transport.head_probe(&key).await? != PROBE_CONTENT.len() as u64
            || transport.get_probe(&key).await?.as_ref() != PROBE_CONTENT
        {
            return Err(protocol_error(ObjectStoreOperation::Startup));
        }
        Ok(())
    }
    .await;
    if transport.delete_probe(&key).await.is_err() {
        return Err(protocol_error(ObjectStoreOperation::Startup));
    }
    result
}

async fn run_multipart_probe<T: StartupTransport>(
    transport: &T,
    key: ObjectKey,
) -> Result<(), ObjectStoreError> {
    let upload_id = transport.create_probe_multipart(&key).await?;
    let result = async {
        transport.upload_probe_part(&key, &upload_id).await?;
        if !transport.probe_multipart_visible(&key, &upload_id).await? {
            return Err(protocol_error(ObjectStoreOperation::Startup));
        }
        Ok(())
    }
    .await;
    if transport
        .abort_probe_multipart(&key, &upload_id)
        .await
        .is_err()
    {
        return Err(protocol_error(ObjectStoreOperation::Startup));
    }
    result
}

fn new_probe_key() -> Result<ObjectKey, ObjectStoreError> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| protocol_error(ObjectStoreOperation::Startup))?
        .as_nanos();
    let sequence = u128::from(PROBE_SEQUENCE.fetch_add(1, Ordering::Relaxed));
    let process = u128::from(std::process::id());
    let mut nonce = (now ^ (sequence << 64) ^ (process << 32)).to_be_bytes();
    nonce[6] = (nonce[6] & 0x0f) | 0x40;
    nonce[8] = (nonce[8] & 0x3f) | 0x80;
    let uuid = format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        nonce[0],
        nonce[1],
        nonce[2],
        nonce[3],
        nonce[4],
        nonce[5],
        nonce[6],
        nonce[7],
        nonce[8],
        nonce[9],
        nonce[10],
        nonce[11],
        nonce[12],
        nonce[13],
        nonce[14],
        nonce[15],
    );
    ObjectKey::parse(format!("{PROBE_PREFIX}/{uuid}"))
        .map_err(|_| protocol_error(ObjectStoreOperation::Startup))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NamespaceKeyKind {
    Marker,
    Managed,
    Reserved,
    Unknown,
}

fn classify_namespace_key(logical_key: Option<&str>, marker_name: &str) -> NamespaceKeyKind {
    let Some(logical_key) = logical_key else {
        return NamespaceKeyKind::Unknown;
    };
    if logical_key == marker_name {
        return NamespaceKeyKind::Marker;
    }
    if ObjectKey::parse(logical_key).is_err() {
        return NamespaceKeyKind::Unknown;
    }
    if logical_key.starts_with("objects/v1/") {
        NamespaceKeyKind::Managed
    } else if logical_key.starts_with("staging/v1/") {
        NamespaceKeyKind::Reserved
    } else {
        NamespaceKeyKind::Unknown
    }
}

fn incompatible() -> ObjectStoreError {
    ObjectStoreError::new(
        BackendKind::S3,
        ObjectStoreOperation::Startup,
        ObjectStoreErrorKind::BackendUnavailable,
    )
}

impl StartupTransport for S3StoreBackend {
    async fn head_bucket(&self) -> Result<(), ObjectStoreError> {
        self.client
            .head_bucket()
            .bucket(&self.bucket)
            .send()
            .await
            .map(|_| ())
            .map_err(|error| sdk_error(ObjectStoreOperation::Startup, &error))
    }

    async fn versioning(&self) -> Result<VersioningState, ObjectStoreError> {
        let output = self
            .client
            .get_bucket_versioning()
            .bucket(&self.bucket)
            .send()
            .await
            .map_err(|error| sdk_error(ObjectStoreOperation::Startup, &error))?;
        Ok(match output.status() {
            None => VersioningState::NeverEnabled,
            Some(BucketVersioningStatus::Enabled) => VersioningState::Enabled,
            Some(BucketVersioningStatus::Suspended) => VersioningState::Suspended,
            Some(_) => VersioningState::Unknown,
        })
    }

    async fn object_lock(&self) -> Result<ObjectLockState, ObjectStoreError> {
        let output = match self
            .client
            .get_object_lock_configuration()
            .bucket(&self.bucket)
            .send()
            .await
        {
            Ok(output) => output,
            Err(error) => {
                let error = sdk_error(ObjectStoreOperation::Startup, &error);
                if error.kind() == ObjectStoreErrorKind::NotFound {
                    return Ok(ObjectLockState::Absent);
                }
                return Err(error);
            }
        };
        Ok(
            match output
                .object_lock_configuration()
                .and_then(|configuration| configuration.object_lock_enabled())
            {
                None => ObjectLockState::Disabled,
                Some(ObjectLockEnabled::Enabled) => ObjectLockState::Enabled,
                Some(_) => ObjectLockState::Unknown,
            },
        )
    }

    async fn lifecycle(&self) -> Result<Vec<LifecycleRule>, ObjectStoreError> {
        let output = match self
            .client
            .get_bucket_lifecycle_configuration()
            .bucket(&self.bucket)
            .send()
            .await
        {
            Ok(output) => output,
            Err(error) => {
                let error = sdk_error(ObjectStoreOperation::Startup, &error);
                if error.kind() == ObjectStoreErrorKind::NotFound {
                    return Ok(Vec::new());
                }
                return Err(error);
            }
        };
        Ok(output
            .rules()
            .iter()
            .map(normalize_lifecycle_rule)
            .collect())
    }

    fn lifecycle_prefix_is_disjoint(&self, lifecycle_prefix: &str) -> bool {
        if self.key_prefix.is_empty() {
            return false;
        }
        let namespace_prefix = self.namespace_list_prefix();
        !namespace_prefix.starts_with(lifecycle_prefix)
            && !lifecycle_prefix.starts_with(&namespace_prefix)
    }

    async fn namespace_page(
        &self,
        continuation: Option<String>,
    ) -> Result<NamespacePage, ObjectStoreError> {
        let output = self
            .client
            .list_objects_v2()
            .bucket(&self.bucket)
            .prefix(self.namespace_list_prefix())
            .set_continuation_token(continuation)
            .send()
            .await
            .map_err(|error| sdk_error(ObjectStoreOperation::Startup, &error))?;
        Ok(NamespacePage {
            logical_keys: output
                .contents()
                .iter()
                .map(|object| {
                    object
                        .key()
                        .and_then(|key| self.strip_namespace_prefix(key))
                        .map(str::to_string)
                })
                .collect(),
            truncated: output.is_truncated().unwrap_or(false),
            next: output.next_continuation_token().map(str::to_string),
        })
    }

    async fn get_marker(&self, marker: &NamespaceMarker) -> Result<Bytes, ObjectStoreError> {
        let key = self.physical_logical_key(marker.name(), ObjectStoreOperation::Startup)?;
        let output = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map_err(|error| sdk_error(ObjectStoreOperation::Startup, &error))?;
        let content_length = output.content_length();
        collect_exact(
            output.body,
            content_length,
            marker.content().len(),
            self.stream_idle_timeout,
        )
        .await
    }

    async fn put_marker_if_absent(&self, marker: &NamespaceMarker) -> Result<(), ObjectStoreError> {
        let key = self.physical_logical_key(marker.name(), ObjectStoreOperation::Startup)?;
        self.client
            .put_object()
            .bucket(&self.bucket)
            .key(key)
            .if_none_match("*")
            .content_type("application/octet-stream")
            .body(aws_sdk_s3::primitives::ByteStream::from(
                marker.content().clone(),
            ))
            .send()
            .await
            .map(|_| ())
            .map_err(|error| {
                condition_error(
                    sdk_error(ObjectStoreOperation::Startup, &error),
                    &ObjectWriteCondition::IfAbsent,
                )
            })
    }

    async fn put_probe(&self, key: &ObjectKey) -> Result<(), ObjectStoreError> {
        let key = self.physical_key(key, ObjectStoreOperation::Startup)?;
        self.client
            .put_object()
            .bucket(&self.bucket)
            .key(key)
            .if_none_match("*")
            .content_type("application/octet-stream")
            .body(aws_sdk_s3::primitives::ByteStream::from_static(
                PROBE_CONTENT,
            ))
            .send()
            .await
            .map(|_| ())
            .map_err(|error| {
                condition_error(
                    sdk_error(ObjectStoreOperation::Startup, &error),
                    &ObjectWriteCondition::IfAbsent,
                )
            })
    }

    async fn head_probe(&self, key: &ObjectKey) -> Result<u64, ObjectStoreError> {
        let key = self.physical_key(key, ObjectStoreOperation::Startup)?;
        let output = self
            .client
            .head_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map_err(|error| sdk_error(ObjectStoreOperation::Startup, &error))?;
        output
            .content_length()
            .and_then(|value| u64::try_from(value).ok())
            .ok_or_else(|| protocol_error(ObjectStoreOperation::Startup))
    }

    async fn get_probe(&self, key: &ObjectKey) -> Result<Bytes, ObjectStoreError> {
        let key = self.physical_key(key, ObjectStoreOperation::Startup)?;
        let output = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map_err(|error| sdk_error(ObjectStoreOperation::Startup, &error))?;
        let content_length = output.content_length();
        collect_exact(
            output.body,
            content_length,
            PROBE_CONTENT.len(),
            self.stream_idle_timeout,
        )
        .await
    }

    async fn delete_probe(&self, key: &ObjectKey) -> Result<(), ObjectStoreError> {
        let key = self.physical_key(key, ObjectStoreOperation::Startup)?;
        self.client
            .delete_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map(|_| ())
            .map_err(|error| sdk_error(ObjectStoreOperation::Startup, &error))
    }

    async fn create_probe_multipart(&self, key: &ObjectKey) -> Result<String, ObjectStoreError> {
        let key = self.physical_key(key, ObjectStoreOperation::Startup)?;
        let output = self
            .client
            .create_multipart_upload()
            .bucket(&self.bucket)
            .key(key)
            .content_type("application/octet-stream")
            .send()
            .await
            .map_err(|error| sdk_error(ObjectStoreOperation::Startup, &error))?;
        output
            .upload_id()
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .ok_or_else(|| protocol_error(ObjectStoreOperation::Startup))
    }

    async fn upload_probe_part(
        &self,
        key: &ObjectKey,
        upload_id: &str,
    ) -> Result<(), ObjectStoreError> {
        let key = self.physical_key(key, ObjectStoreOperation::Startup)?;
        let output = self
            .client
            .upload_part()
            .bucket(&self.bucket)
            .key(key)
            .upload_id(upload_id)
            .part_number(1)
            .body(aws_sdk_s3::primitives::ByteStream::from_static(
                PROBE_CONTENT,
            ))
            .send()
            .await
            .map_err(|error| sdk_error(ObjectStoreOperation::Startup, &error))?;
        if output.e_tag().is_none() {
            return Err(protocol_error(ObjectStoreOperation::Startup));
        }
        Ok(())
    }

    async fn probe_multipart_visible(
        &self,
        key: &ObjectKey,
        upload_id: &str,
    ) -> Result<bool, ObjectStoreError> {
        let physical_key = self.physical_key(key, ObjectStoreOperation::Startup)?;
        let mut key_marker = None;
        let mut upload_id_marker = None;
        loop {
            let output = self
                .client
                .list_multipart_uploads()
                .bucket(&self.bucket)
                .prefix(&physical_key)
                .set_key_marker(key_marker.clone())
                .set_upload_id_marker(upload_id_marker.clone())
                .send()
                .await
                .map_err(|error| sdk_error(ObjectStoreOperation::Startup, &error))?;
            if output.uploads().iter().any(|upload| {
                upload.key() == Some(physical_key.as_str()) && upload.upload_id() == Some(upload_id)
            }) {
                return Ok(true);
            }
            if !output.is_truncated().unwrap_or(false) {
                return Ok(false);
            }
            let next_key = output
                .next_key_marker()
                .filter(|value| !value.is_empty())
                .ok_or_else(|| protocol_error(ObjectStoreOperation::Startup))?
                .to_string();
            let next_upload_id = output
                .next_upload_id_marker()
                .filter(|value| !value.is_empty())
                .ok_or_else(|| protocol_error(ObjectStoreOperation::Startup))?
                .to_string();
            if key_marker.as_deref() == Some(next_key.as_str())
                && upload_id_marker.as_deref() == Some(next_upload_id.as_str())
            {
                return Err(protocol_error(ObjectStoreOperation::Startup));
            }
            key_marker = Some(next_key);
            upload_id_marker = Some(next_upload_id);
        }
    }

    async fn abort_probe_multipart(
        &self,
        key: &ObjectKey,
        upload_id: &str,
    ) -> Result<(), ObjectStoreError> {
        let key = self.physical_key(key, ObjectStoreOperation::Startup)?;
        self.client
            .abort_multipart_upload()
            .bucket(&self.bucket)
            .key(key)
            .upload_id(upload_id)
            .send()
            .await
            .map(|_| ())
            .map_err(|error| sdk_error(ObjectStoreOperation::Startup, &error))
    }
}

async fn collect_exact(
    mut body: aws_sdk_s3::primitives::ByteStream,
    content_length: Option<i64>,
    maximum: usize,
    idle_timeout: std::time::Duration,
) -> Result<Bytes, ObjectStoreError> {
    if content_length.is_some_and(|value| value != maximum as i64) {
        return Err(protocol_error(ObjectStoreOperation::Startup));
    }
    let mut bytes = Vec::with_capacity(maximum);
    while let Some(chunk) = tokio::time::timeout(idle_timeout, body.next())
        .await
        .map_err(|_| timeout_error(ObjectStoreOperation::Startup))?
    {
        let chunk = chunk.map_err(|_| transport_error(ObjectStoreOperation::Startup))?;
        if bytes.len().saturating_add(chunk.len()) > maximum {
            return Err(protocol_error(ObjectStoreOperation::Startup));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Bytes::from(bytes))
}

fn normalize_lifecycle_rule(rule: &aws_sdk_s3::types::LifecycleRule) -> LifecycleRule {
    let enabled = match rule.status() {
        ExpirationStatus::Enabled => true,
        ExpirationStatus::Disabled => false,
        _ => true,
    };
    #[expect(
        deprecated,
        reason = "read-only compatibility validation must recognize legacy S3 Prefix rules"
    )]
    let legacy_prefix = rule.prefix();
    let filter = match (legacy_prefix, rule.filter()) {
        (Some(prefix), None) => LifecycleFilter::PurePrefix(prefix.to_string()),
        (None, Some(filter))
            if filter.prefix().is_some()
                && filter.tag().is_none()
                && filter.object_size_greater_than().is_none()
                && filter.object_size_less_than().is_none()
                && filter.and().is_none() =>
        {
            LifecycleFilter::PurePrefix(filter.prefix().unwrap_or_default().to_string())
        }
        _ => LifecycleFilter::Complex,
    };
    LifecycleRule { enabled, filter }
}

#[cfg(test)]
mod tests {
    use std::{
        future::Future,
        pin::pin,
        sync::Mutex,
        task::{Context, Poll, Waker},
    };

    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Step {
        HeadBucket,
        Versioning,
        ObjectLock,
        Lifecycle,
        NamespacePage,
        GetMarker,
        PutMarker,
        PutProbe,
        HeadProbe,
        GetProbe,
        DeleteProbe,
        CreateMultipart,
        UploadPart,
        ListMultipart,
        AbortMultipart,
    }

    struct FakeState {
        steps: Vec<Step>,
        fail_at: Option<Step>,
        cleanup_fail_at: Option<Step>,
        versioning: VersioningState,
        object_lock: ObjectLockState,
        lifecycle: Vec<super::LifecycleRule>,
        lifecycle_disjoint: bool,
        namespace_keys: Vec<Option<String>>,
        marker_bytes: Bytes,
        marker_put_conflict: bool,
        object_present: bool,
        upload_present: bool,
        multipart_visible: bool,
    }

    impl Default for FakeState {
        fn default() -> Self {
            Self {
                steps: Vec::new(),
                fail_at: None,
                cleanup_fail_at: None,
                versioning: VersioningState::NeverEnabled,
                object_lock: ObjectLockState::Absent,
                lifecycle: Vec::new(),
                lifecycle_disjoint: true,
                namespace_keys: vec![Some("owner.marker".to_string())],
                marker_bytes: Bytes::from_static(b"owner:v1\n"),
                marker_put_conflict: false,
                object_present: false,
                upload_present: false,
                multipart_visible: true,
            }
        }
    }

    #[derive(Default)]
    struct FakeTransport(Mutex<FakeState>);

    impl FakeTransport {
        fn with_state(state: FakeState) -> Self {
            Self(Mutex::new(state))
        }

        fn enter(state: &mut FakeState, step: Step) -> Result<(), ObjectStoreError> {
            state.steps.push(step);
            if state.fail_at == Some(step) || state.cleanup_fail_at == Some(step) {
                Err(transport_error(ObjectStoreOperation::Startup))
            } else {
                Ok(())
            }
        }
    }

    impl StartupTransport for FakeTransport {
        async fn head_bucket(&self) -> Result<(), ObjectStoreError> {
            Self::enter(&mut self.0.lock().unwrap(), Step::HeadBucket)
        }

        async fn versioning(&self) -> Result<VersioningState, ObjectStoreError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::Versioning)?;
            Ok(state.versioning)
        }

        async fn object_lock(&self) -> Result<ObjectLockState, ObjectStoreError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::ObjectLock)?;
            Ok(state.object_lock)
        }

        async fn lifecycle(&self) -> Result<Vec<super::LifecycleRule>, ObjectStoreError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::Lifecycle)?;
            Ok(state.lifecycle.clone())
        }

        fn lifecycle_prefix_is_disjoint(&self, _lifecycle_prefix: &str) -> bool {
            self.0.lock().unwrap().lifecycle_disjoint
        }

        async fn namespace_page(
            &self,
            _continuation: Option<String>,
        ) -> Result<NamespacePage, ObjectStoreError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::NamespacePage)?;
            Ok(NamespacePage {
                logical_keys: state.namespace_keys.clone(),
                truncated: false,
                next: None,
            })
        }

        async fn get_marker(&self, _marker: &NamespaceMarker) -> Result<Bytes, ObjectStoreError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::GetMarker)?;
            Ok(state.marker_bytes.clone())
        }

        async fn put_marker_if_absent(
            &self,
            _marker: &NamespaceMarker,
        ) -> Result<(), ObjectStoreError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::PutMarker)?;
            if state.marker_put_conflict {
                Err(ObjectStoreError::new(
                    BackendKind::S3,
                    ObjectStoreOperation::Startup,
                    ObjectStoreErrorKind::AlreadyExists,
                ))
            } else {
                Ok(())
            }
        }

        async fn put_probe(&self, _key: &ObjectKey) -> Result<(), ObjectStoreError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::PutProbe)?;
            state.object_present = true;
            Ok(())
        }

        async fn head_probe(&self, _key: &ObjectKey) -> Result<u64, ObjectStoreError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::HeadProbe)?;
            Ok(PROBE_CONTENT.len() as u64)
        }

        async fn get_probe(&self, _key: &ObjectKey) -> Result<Bytes, ObjectStoreError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::GetProbe)?;
            Ok(Bytes::from_static(PROBE_CONTENT))
        }

        async fn delete_probe(&self, _key: &ObjectKey) -> Result<(), ObjectStoreError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::DeleteProbe)?;
            state.object_present = false;
            Ok(())
        }

        async fn create_probe_multipart(
            &self,
            _key: &ObjectKey,
        ) -> Result<String, ObjectStoreError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::CreateMultipart)?;
            state.upload_present = true;
            Ok("opaque-upload".to_string())
        }

        async fn upload_probe_part(
            &self,
            _key: &ObjectKey,
            _upload_id: &str,
        ) -> Result<(), ObjectStoreError> {
            Self::enter(&mut self.0.lock().unwrap(), Step::UploadPart)
        }

        async fn probe_multipart_visible(
            &self,
            _key: &ObjectKey,
            _upload_id: &str,
        ) -> Result<bool, ObjectStoreError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::ListMultipart)?;
            Ok(state.multipart_visible)
        }

        async fn abort_probe_multipart(
            &self,
            _key: &ObjectKey,
            _upload_id: &str,
        ) -> Result<(), ObjectStoreError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::AbortMultipart)?;
            state.upload_present = false;
            Ok(())
        }
    }

    fn marker() -> NamespaceMarker {
        NamespaceMarker::try_new("owner.marker", Bytes::from_static(b"owner:v1\n")).unwrap()
    }

    fn ready<F: Future>(future: F) -> F::Output {
        let mut future = pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("deterministic startup future unexpectedly yielded"),
        }
    }

    #[test]
    fn startup_gate_runs_all_probes_in_order_and_cleans_temporary_resources() {
        let transport = FakeTransport::default();
        let health = ready(run_startup_with(&transport, &marker())).unwrap();
        assert_eq!(health.status, StoreHealthStatus::Ready);
        assert_eq!(
            transport.0.lock().unwrap().steps,
            [
                Step::HeadBucket,
                Step::Versioning,
                Step::ObjectLock,
                Step::Lifecycle,
                Step::NamespacePage,
                Step::GetMarker,
                Step::PutProbe,
                Step::HeadProbe,
                Step::GetProbe,
                Step::DeleteProbe,
                Step::CreateMultipart,
                Step::UploadPart,
                Step::ListMultipart,
                Step::AbortMultipart,
            ]
        );
        let state = transport.0.lock().unwrap();
        assert!(!state.object_present);
        assert!(!state.upload_present);
    }

    #[test]
    fn namespace_unknowns_degrade_health_and_empty_namespace_claims_marker() {
        let transport = FakeTransport::with_state(FakeState {
            namespace_keys: vec![
                Some("owner.marker".to_string()),
                Some("objects/v1/value.bin".to_string()),
                Some("foreign/value".to_string()),
            ],
            ..FakeState::default()
        });
        let health = ready(run_startup_with(&transport, &marker())).unwrap();
        assert_eq!(health.status, StoreHealthStatus::Degraded);
        assert_eq!(health.observed_objects, 3);
        assert_eq!(health.managed_objects, 1);
        assert_eq!(health.unknown_objects, 1);

        let transport = FakeTransport::with_state(FakeState {
            namespace_keys: Vec::new(),
            ..FakeState::default()
        });
        let health = ready(run_startup_with(&transport, &marker())).unwrap();
        assert!(health.marker_created);
        assert_eq!(transport.0.lock().unwrap().steps[5], Step::PutMarker);
    }

    #[test]
    fn unsafe_bucket_facts_fail_closed_before_io_probes() {
        for versioning in [
            VersioningState::Enabled,
            VersioningState::Suspended,
            VersioningState::Unknown,
        ] {
            let transport = FakeTransport::with_state(FakeState {
                versioning,
                ..FakeState::default()
            });
            assert_eq!(
                ready(run_startup_with(&transport, &marker()))
                    .unwrap_err()
                    .kind(),
                ObjectStoreErrorKind::BackendUnavailable
            );
        }
        for object_lock in [ObjectLockState::Enabled, ObjectLockState::Unknown] {
            let transport = FakeTransport::with_state(FakeState {
                object_lock,
                ..FakeState::default()
            });
            assert_eq!(
                ready(run_startup_with(&transport, &marker()))
                    .unwrap_err()
                    .kind(),
                ObjectStoreErrorKind::BackendUnavailable
            );
        }
        let transport = FakeTransport::with_state(FakeState {
            lifecycle: vec![super::LifecycleRule {
                enabled: true,
                filter: LifecycleFilter::PurePrefix("owned/".to_string()),
            }],
            lifecycle_disjoint: false,
            ..FakeState::default()
        });
        assert_eq!(
            ready(run_startup_with(&transport, &marker()))
                .unwrap_err()
                .kind(),
            ObjectStoreErrorKind::BackendUnavailable
        );
    }

    #[test]
    fn post_create_failures_attempt_cleanup_and_cleanup_failure_wins() {
        for fail_at in [
            Step::HeadProbe,
            Step::GetProbe,
            Step::UploadPart,
            Step::ListMultipart,
        ] {
            let transport = FakeTransport::with_state(FakeState {
                fail_at: Some(fail_at),
                ..FakeState::default()
            });
            assert!(ready(run_startup_with(&transport, &marker())).is_err());
            let state = transport.0.lock().unwrap();
            if matches!(fail_at, Step::HeadProbe | Step::GetProbe) {
                assert!(state.steps.contains(&Step::DeleteProbe));
                assert!(!state.object_present);
            } else {
                assert!(state.steps.contains(&Step::AbortMultipart));
                assert!(!state.upload_present);
            }
        }

        let transport = FakeTransport::with_state(FakeState {
            fail_at: Some(Step::GetProbe),
            cleanup_fail_at: Some(Step::DeleteProbe),
            ..FakeState::default()
        });
        assert_eq!(
            ready(run_startup_with(&transport, &marker()))
                .unwrap_err()
                .kind(),
            ObjectStoreErrorKind::Protocol
        );
        assert!(transport.0.lock().unwrap().object_present);
    }

    #[test]
    fn namespace_classification_is_generic_and_marker_owned() {
        assert_eq!(
            classify_namespace_key(Some("owner.marker"), "owner.marker"),
            NamespaceKeyKind::Marker
        );
        assert_eq!(
            classify_namespace_key(Some("objects/v1/aa/value.bin"), "owner.marker"),
            NamespaceKeyKind::Managed
        );
        assert_eq!(
            classify_namespace_key(Some("staging/v1/value.tmp"), "owner.marker"),
            NamespaceKeyKind::Reserved
        );
        assert_eq!(
            classify_namespace_key(
                Some("staging/v1/probes/5f1cc9e5-12f7-45eb-a020-71a0b742fef5"),
                "owner.marker"
            ),
            NamespaceKeyKind::Reserved
        );
        for value in [None, Some("objects//bad"), Some("business/v1/value")] {
            assert_eq!(
                classify_namespace_key(value, "owner.marker"),
                NamespaceKeyKind::Unknown
            );
        }
    }

    #[test]
    fn lifecycle_filter_normalization_is_fail_closed() {
        use aws_sdk_s3::types::{LifecycleRule, LifecycleRuleFilter};

        let prefix = LifecycleRule::builder()
            .id("prefix")
            .status(ExpirationStatus::Enabled)
            .filter(LifecycleRuleFilter::builder().prefix("other/").build())
            .build()
            .unwrap();
        assert_eq!(
            normalize_lifecycle_rule(&prefix),
            super::LifecycleRule {
                enabled: true,
                filter: LifecycleFilter::PurePrefix("other/".to_string()),
            }
        );

        let complex = LifecycleRule::builder()
            .id("complex")
            .status(ExpirationStatus::Enabled)
            .filter(
                LifecycleRuleFilter::builder()
                    .object_size_greater_than(1)
                    .build(),
            )
            .build()
            .unwrap();
        assert_eq!(
            normalize_lifecycle_rule(&complex).filter,
            LifecycleFilter::Complex
        );
    }
}
