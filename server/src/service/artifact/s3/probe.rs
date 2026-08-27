use std::fmt;

use async_trait::async_trait;
use thiserror::Error;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    ArtifactS3Namespace, ArtifactS3ObjectKey, ArtifactS3RuntimeError,
    client::{ArtifactS3NamespaceError, ArtifactS3NamespaceStatus},
};

pub(super) const ARTIFACT_S3_PROBE_CONTENT: &[u8] = b"cyder-artifact-probe:v1\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ArtifactS3BucketVersioningState {
    NeverEnabled,
    Enabled,
    Suspended,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ArtifactS3ObjectLockState {
    Absent,
    Disabled,
    Enabled,
    Unknown,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum ArtifactS3LifecycleFilter {
    PurePrefix(String),
    Complex,
}

impl fmt::Debug for ArtifactS3LifecycleFilter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PurePrefix(_) => formatter.write_str("PurePrefix(<redacted>)"),
            Self::Complex => formatter.write_str("Complex"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ArtifactS3LifecycleRule {
    pub(super) enabled: bool,
    pub(super) filter: ArtifactS3LifecycleFilter,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArtifactS3MultipartUploadId(Zeroizing<String>);

impl ArtifactS3MultipartUploadId {
    pub(crate) fn new(value: impl Into<String>) -> Result<Self, ArtifactS3StartupError> {
        let value = value.into();
        if value.is_empty() {
            Err(ArtifactS3StartupError::MultipartProtocolInvalid)
        } else {
            Ok(Self(Zeroizing::new(value)))
        }
    }

    pub(crate) fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for ArtifactS3MultipartUploadId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactS3MultipartUploadId(<redacted>)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArtifactS3StartupGateStatus {
    pub(crate) namespace: ArtifactS3NamespaceStatus,
}

impl ArtifactS3StartupGateStatus {
    pub(crate) const fn observation_degraded(self) -> bool {
        self.namespace.observation_degraded()
    }

    #[cfg(test)]
    pub(crate) const fn accepting(self) -> bool {
        self.namespace.accepting()
    }
}

#[async_trait]
pub(super) trait ArtifactS3StartupTransport: Send + Sync {
    async fn probe_head_bucket(&self) -> Result<(), ArtifactS3StartupError>;
    async fn probe_versioning(
        &self,
    ) -> Result<ArtifactS3BucketVersioningState, ArtifactS3StartupError>;
    async fn probe_object_lock(&self) -> Result<ArtifactS3ObjectLockState, ArtifactS3StartupError>;
    async fn probe_lifecycle(&self)
    -> Result<Vec<ArtifactS3LifecycleRule>, ArtifactS3StartupError>;
    async fn probe_namespace(&self) -> Result<ArtifactS3NamespaceStatus, ArtifactS3StartupError>;
    async fn probe_put_object(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<(), ArtifactS3StartupError>;
    async fn probe_head_object(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<u64, ArtifactS3StartupError>;
    async fn probe_get_object(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<Vec<u8>, ArtifactS3StartupError>;
    async fn probe_delete_object(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<(), ArtifactS3StartupError>;
    async fn probe_create_multipart(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<ArtifactS3MultipartUploadId, ArtifactS3StartupError>;
    async fn probe_upload_part(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
    ) -> Result<(), ArtifactS3StartupError>;
    async fn probe_list_multipart(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
    ) -> Result<bool, ArtifactS3StartupError>;
    async fn probe_abort_multipart(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
    ) -> Result<(), ArtifactS3StartupError>;
}

pub(super) async fn run_startup_gate<T: ArtifactS3StartupTransport>(
    transport: &T,
    namespace: &ArtifactS3Namespace,
) -> Result<ArtifactS3StartupGateStatus, ArtifactS3StartupError> {
    transport.probe_head_bucket().await?;
    let versioning = transport.probe_versioning().await?;
    if versioning != ArtifactS3BucketVersioningState::NeverEnabled {
        return Err(ArtifactS3StartupError::VersioningUnsupported);
    }
    let object_lock = transport.probe_object_lock().await?;
    if !matches!(
        object_lock,
        ArtifactS3ObjectLockState::Absent | ArtifactS3ObjectLockState::Disabled
    ) {
        return Err(ArtifactS3StartupError::ObjectLockUnsupported);
    }
    let lifecycle = transport.probe_lifecycle().await?;
    validate_lifecycle(namespace, &lifecycle)?;
    let namespace_status = transport.probe_namespace().await?;

    run_ordinary_probe(transport, namespace.probe_key(Uuid::new_v4())).await?;
    run_multipart_probe(transport, namespace.probe_key(Uuid::new_v4())).await?;

    Ok(ArtifactS3StartupGateStatus {
        namespace: namespace_status,
    })
}

fn validate_lifecycle(
    namespace: &ArtifactS3Namespace,
    rules: &[ArtifactS3LifecycleRule],
) -> Result<(), ArtifactS3StartupError> {
    for rule in rules.iter().filter(|rule| rule.enabled) {
        match &rule.filter {
            ArtifactS3LifecycleFilter::PurePrefix(prefix)
                if namespace.lifecycle_prefix_is_disjoint(prefix) => {}
            ArtifactS3LifecycleFilter::PurePrefix(_) | ArtifactS3LifecycleFilter::Complex => {
                return Err(ArtifactS3StartupError::LifecycleUnsafe);
            }
        }
    }
    Ok(())
}

async fn run_ordinary_probe<T: ArtifactS3StartupTransport>(
    transport: &T,
    key: ArtifactS3ObjectKey,
) -> Result<(), ArtifactS3StartupError> {
    if let Err(primary) = transport.probe_put_object(&key).await {
        if !primary.is_conflict() && transport.probe_delete_object(&key).await.is_err() {
            return Err(ArtifactS3StartupError::ObjectCleanupFailed);
        }
        return Err(primary);
    }
    let result = async {
        if transport.probe_head_object(&key).await? != ARTIFACT_S3_PROBE_CONTENT.len() as u64 {
            return Err(ArtifactS3StartupError::ProbeContentInvalid);
        }
        if transport.probe_get_object(&key).await? != ARTIFACT_S3_PROBE_CONTENT {
            return Err(ArtifactS3StartupError::ProbeContentInvalid);
        }
        Ok(())
    }
    .await;
    let cleanup = transport.probe_delete_object(&key).await;
    if cleanup.is_err() {
        return Err(ArtifactS3StartupError::ObjectCleanupFailed);
    }
    result
}

async fn run_multipart_probe<T: ArtifactS3StartupTransport>(
    transport: &T,
    key: ArtifactS3ObjectKey,
) -> Result<(), ArtifactS3StartupError> {
    let upload_id = transport.probe_create_multipart(&key).await?;
    let result = async {
        transport.probe_upload_part(&key, &upload_id).await?;
        if !transport.probe_list_multipart(&key, &upload_id).await? {
            return Err(ArtifactS3StartupError::MultipartUploadNotObserved);
        }
        Ok(())
    }
    .await;
    let cleanup = transport.probe_abort_multipart(&key, &upload_id).await;
    if cleanup.is_err() {
        return Err(ArtifactS3StartupError::MultipartCleanupFailed);
    }
    result
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum ArtifactS3StartupError {
    #[error("Artifact S3 startup operation failed")]
    Runtime(#[source] ArtifactS3RuntimeError),
    #[error("Artifact S3 namespace validation failed")]
    Namespace(#[source] ArtifactS3NamespaceError),
    #[error("Artifact S3 bucket versioning is incompatible")]
    VersioningUnsupported,
    #[error("Artifact S3 Object Lock is incompatible")]
    ObjectLockUnsupported,
    #[error("Artifact S3 Lifecycle policy cannot be proven disjoint")]
    LifecycleUnsafe,
    #[error("Artifact S3 ordinary probe content is invalid")]
    ProbeContentInvalid,
    #[error("Artifact S3 ordinary probe cleanup failed")]
    ObjectCleanupFailed,
    #[error("Artifact S3 multipart protocol response is invalid")]
    MultipartProtocolInvalid,
    #[error("Artifact S3 multipart probe was not observed")]
    MultipartUploadNotObserved,
    #[error("Artifact S3 multipart probe cleanup failed")]
    MultipartCleanupFailed,
}

impl ArtifactS3StartupError {
    fn is_conflict(&self) -> bool {
        matches!(
            self,
            Self::Runtime(error)
                if error.class == super::ArtifactRuntimeErrorClass::Conflict
        )
    }
}

impl From<ArtifactS3RuntimeError> for ArtifactS3StartupError {
    fn from(value: ArtifactS3RuntimeError) -> Self {
        Self::Runtime(value)
    }
}

impl From<ArtifactS3NamespaceError> for ArtifactS3StartupError {
    fn from(value: ArtifactS3NamespaceError) -> Self {
        Self::Namespace(value)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::service::artifact::{
        ArtifactObjectOperation, ArtifactRuntimeErrorClass, ArtifactS3FailureKind,
        ArtifactS3FailureObservation, ArtifactS3KeyPrefix, ArtifactS3ServiceCode,
    };

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Step {
        HeadBucket,
        Versioning,
        ObjectLock,
        Lifecycle,
        Namespace,
        Put,
        Head,
        Get,
        Delete,
        CreateMultipart,
        UploadPart,
        ListMultipart,
        AbortMultipart,
    }

    struct FakeState {
        steps: Vec<Step>,
        fail_at: Option<Step>,
        cleanup_fail_at: Option<Step>,
        versioning: ArtifactS3BucketVersioningState,
        object_lock: ArtifactS3ObjectLockState,
        lifecycle: Vec<ArtifactS3LifecycleRule>,
        namespace: ArtifactS3NamespaceStatus,
        head_size: u64,
        get_body: Vec<u8>,
        multipart_visible: bool,
        object_present: bool,
        upload_present: bool,
    }

    impl Default for FakeState {
        fn default() -> Self {
            Self {
                steps: Vec::new(),
                fail_at: None,
                cleanup_fail_at: None,
                versioning: ArtifactS3BucketVersioningState::NeverEnabled,
                object_lock: ArtifactS3ObjectLockState::Absent,
                lifecycle: Vec::new(),
                namespace: ArtifactS3NamespaceStatus {
                    marker_created: false,
                    observed_objects: 1,
                    managed_objects: 0,
                    reserved_objects: 0,
                    unknown_objects: 0,
                },
                head_size: ARTIFACT_S3_PROBE_CONTENT.len() as u64,
                get_body: ARTIFACT_S3_PROBE_CONTENT.to_vec(),
                multipart_visible: true,
                object_present: false,
                upload_present: false,
            }
        }
    }

    #[derive(Default)]
    struct FakeTransport(Mutex<FakeState>);

    impl FakeTransport {
        fn with_state(state: FakeState) -> Self {
            Self(Mutex::new(state))
        }

        fn enter(state: &mut FakeState, step: Step) -> Result<(), ArtifactS3StartupError> {
            state.steps.push(step);
            if state.fail_at == Some(step) || state.cleanup_fail_at == Some(step) {
                Err(runtime_failure(step))
            } else {
                Ok(())
            }
        }
    }

    fn runtime_failure(step: Step) -> ArtifactS3StartupError {
        let operation = match step {
            Step::HeadBucket | Step::Versioning | Step::ObjectLock | Step::Lifecycle => {
                ArtifactObjectOperation::StartupProbe
            }
            Step::Namespace | Step::ListMultipart => ArtifactObjectOperation::List,
            Step::Put => ArtifactObjectOperation::Put,
            Step::Head => ArtifactObjectOperation::Head,
            Step::Get => ArtifactObjectOperation::Get,
            Step::Delete => ArtifactObjectOperation::Delete,
            Step::CreateMultipart => ArtifactObjectOperation::CreateMultipart,
            Step::UploadPart => ArtifactObjectOperation::UploadPart,
            Step::AbortMultipart => ArtifactObjectOperation::AbortMultipart,
        };
        ArtifactS3StartupError::Runtime(ArtifactS3RuntimeError::classify(
            operation,
            3,
            ArtifactS3FailureObservation {
                kind: ArtifactS3FailureKind::Timeout,
                http_status: None,
                service_code: ArtifactS3ServiceCode::Unknown,
            },
        ))
    }

    #[async_trait]
    impl ArtifactS3StartupTransport for FakeTransport {
        async fn probe_head_bucket(&self) -> Result<(), ArtifactS3StartupError> {
            Self::enter(&mut self.0.lock().unwrap(), Step::HeadBucket)
        }

        async fn probe_versioning(
            &self,
        ) -> Result<ArtifactS3BucketVersioningState, ArtifactS3StartupError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::Versioning)?;
            Ok(state.versioning)
        }

        async fn probe_object_lock(
            &self,
        ) -> Result<ArtifactS3ObjectLockState, ArtifactS3StartupError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::ObjectLock)?;
            Ok(state.object_lock)
        }

        async fn probe_lifecycle(
            &self,
        ) -> Result<Vec<ArtifactS3LifecycleRule>, ArtifactS3StartupError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::Lifecycle)?;
            Ok(state.lifecycle.clone())
        }

        async fn probe_namespace(
            &self,
        ) -> Result<ArtifactS3NamespaceStatus, ArtifactS3StartupError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::Namespace)?;
            Ok(state.namespace)
        }

        async fn probe_put_object(
            &self,
            _key: &ArtifactS3ObjectKey,
        ) -> Result<(), ArtifactS3StartupError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::Put)?;
            state.object_present = true;
            Ok(())
        }

        async fn probe_head_object(
            &self,
            _key: &ArtifactS3ObjectKey,
        ) -> Result<u64, ArtifactS3StartupError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::Head)?;
            Ok(state.head_size)
        }

        async fn probe_get_object(
            &self,
            _key: &ArtifactS3ObjectKey,
        ) -> Result<Vec<u8>, ArtifactS3StartupError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::Get)?;
            Ok(state.get_body.clone())
        }

        async fn probe_delete_object(
            &self,
            _key: &ArtifactS3ObjectKey,
        ) -> Result<(), ArtifactS3StartupError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::Delete)?;
            state.object_present = false;
            Ok(())
        }

        async fn probe_create_multipart(
            &self,
            _key: &ArtifactS3ObjectKey,
        ) -> Result<ArtifactS3MultipartUploadId, ArtifactS3StartupError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::CreateMultipart)?;
            state.upload_present = true;
            ArtifactS3MultipartUploadId::new("opaque-upload-id")
        }

        async fn probe_upload_part(
            &self,
            _key: &ArtifactS3ObjectKey,
            _upload_id: &ArtifactS3MultipartUploadId,
        ) -> Result<(), ArtifactS3StartupError> {
            Self::enter(&mut self.0.lock().unwrap(), Step::UploadPart)
        }

        async fn probe_list_multipart(
            &self,
            _key: &ArtifactS3ObjectKey,
            _upload_id: &ArtifactS3MultipartUploadId,
        ) -> Result<bool, ArtifactS3StartupError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::ListMultipart)?;
            Ok(state.multipart_visible)
        }

        async fn probe_abort_multipart(
            &self,
            _key: &ArtifactS3ObjectKey,
            _upload_id: &ArtifactS3MultipartUploadId,
        ) -> Result<(), ArtifactS3StartupError> {
            let mut state = self.0.lock().unwrap();
            Self::enter(&mut state, Step::AbortMultipart)?;
            state.upload_present = false;
            Ok(())
        }
    }

    fn namespace(prefix: &str) -> ArtifactS3Namespace {
        ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse(prefix).unwrap())
    }

    #[tokio::test]
    async fn successful_gate_runs_every_operation_in_order_and_leaves_no_probe_resource() {
        let transport = FakeTransport::default();
        let status = run_startup_gate(&transport, &namespace("owned"))
            .await
            .unwrap();
        assert!(status.accepting());
        assert!(!status.observation_degraded());
        let state = transport.0.lock().unwrap();
        assert_eq!(
            state.steps,
            [
                Step::HeadBucket,
                Step::Versioning,
                Step::ObjectLock,
                Step::Lifecycle,
                Step::Namespace,
                Step::Put,
                Step::Head,
                Step::Get,
                Step::Delete,
                Step::CreateMultipart,
                Step::UploadPart,
                Step::ListMultipart,
                Step::AbortMultipart,
            ]
        );
        assert!(!state.object_present);
        assert!(!state.upload_present);
    }

    #[tokio::test]
    async fn namespace_unknown_observation_degrades_without_closing_admission() {
        let transport = FakeTransport::with_state(FakeState {
            namespace: ArtifactS3NamespaceStatus {
                marker_created: false,
                observed_objects: 3,
                managed_objects: 1,
                reserved_objects: 0,
                unknown_objects: 1,
            },
            ..Default::default()
        });
        let status = run_startup_gate(&transport, &namespace("owned"))
            .await
            .unwrap();
        assert!(status.observation_degraded());
        assert!(status.accepting());
    }

    #[tokio::test]
    async fn versioning_and_object_lock_accept_only_the_frozen_safe_states() {
        for versioning in [
            ArtifactS3BucketVersioningState::Enabled,
            ArtifactS3BucketVersioningState::Suspended,
            ArtifactS3BucketVersioningState::Unknown,
        ] {
            let transport = FakeTransport::with_state(FakeState {
                versioning,
                ..Default::default()
            });
            assert_eq!(
                run_startup_gate(&transport, &namespace("owned"))
                    .await
                    .unwrap_err(),
                ArtifactS3StartupError::VersioningUnsupported
            );
        }
        for object_lock in [
            ArtifactS3ObjectLockState::Enabled,
            ArtifactS3ObjectLockState::Unknown,
        ] {
            let transport = FakeTransport::with_state(FakeState {
                object_lock,
                ..Default::default()
            });
            assert_eq!(
                run_startup_gate(&transport, &namespace("owned"))
                    .await
                    .unwrap_err(),
                ArtifactS3StartupError::ObjectLockUnsupported
            );
        }
        for object_lock in [
            ArtifactS3ObjectLockState::Absent,
            ArtifactS3ObjectLockState::Disabled,
        ] {
            let transport = FakeTransport::with_state(FakeState {
                object_lock,
                ..Default::default()
            });
            assert!(
                run_startup_gate(&transport, &namespace("owned"))
                    .await
                    .is_ok()
            );
        }
    }

    #[test]
    fn lifecycle_acceptance_requires_disabled_or_provably_disjoint_pure_prefix_rules() {
        let enabled = |filter| ArtifactS3LifecycleRule {
            enabled: true,
            filter,
        };
        let disabled_complex = ArtifactS3LifecycleRule {
            enabled: false,
            filter: ArtifactS3LifecycleFilter::Complex,
        };
        assert!(validate_lifecycle(&namespace(""), &[]).is_ok());
        assert!(validate_lifecycle(&namespace(""), &[disabled_complex.clone()]).is_ok());
        assert!(
            validate_lifecycle(
                &namespace(""),
                &[enabled(ArtifactS3LifecycleFilter::PurePrefix(
                    "other/".to_string()
                ))]
            )
            .is_err()
        );
        assert!(
            validate_lifecycle(
                &namespace("owned"),
                &[
                    disabled_complex,
                    enabled(ArtifactS3LifecycleFilter::PurePrefix("other/".to_string())),
                ]
            )
            .is_ok()
        );
        for filter in [
            ArtifactS3LifecycleFilter::PurePrefix(String::new()),
            ArtifactS3LifecycleFilter::PurePrefix("owned".to_string()),
            ArtifactS3LifecycleFilter::PurePrefix("owned/child".to_string()),
            ArtifactS3LifecycleFilter::Complex,
        ] {
            assert!(validate_lifecycle(&namespace("owned"), &[enabled(filter)]).is_err());
        }
    }

    #[tokio::test]
    async fn every_operation_fault_fails_closed_and_post_create_faults_attempt_cleanup() {
        for fail_at in [
            Step::HeadBucket,
            Step::Versioning,
            Step::ObjectLock,
            Step::Lifecycle,
            Step::Namespace,
            Step::Put,
            Step::Head,
            Step::Get,
            Step::Delete,
            Step::CreateMultipart,
            Step::UploadPart,
            Step::ListMultipart,
            Step::AbortMultipart,
        ] {
            let transport = FakeTransport::with_state(FakeState {
                fail_at: Some(fail_at),
                ..Default::default()
            });
            assert!(
                run_startup_gate(&transport, &namespace("owned"))
                    .await
                    .is_err()
            );
            let state = transport.0.lock().unwrap();
            if matches!(fail_at, Step::Head | Step::Get) {
                assert!(state.steps.contains(&Step::Delete));
                assert!(!state.object_present);
            }
            if matches!(fail_at, Step::UploadPart | Step::ListMultipart) {
                assert!(state.steps.contains(&Step::AbortMultipart));
                assert!(!state.upload_present);
            }
        }
    }

    #[tokio::test]
    async fn cleanup_failure_is_never_hidden_by_the_primary_probe_failure() {
        let transport = FakeTransport::with_state(FakeState {
            fail_at: Some(Step::Get),
            cleanup_fail_at: Some(Step::Delete),
            ..Default::default()
        });
        assert_eq!(
            run_startup_gate(&transport, &namespace("owned"))
                .await
                .unwrap_err(),
            ArtifactS3StartupError::ObjectCleanupFailed
        );
        assert!(transport.0.lock().unwrap().object_present);

        let transport = FakeTransport::with_state(FakeState {
            fail_at: Some(Step::UploadPart),
            cleanup_fail_at: Some(Step::AbortMultipart),
            ..Default::default()
        });
        assert_eq!(
            run_startup_gate(&transport, &namespace("owned"))
                .await
                .unwrap_err(),
            ArtifactS3StartupError::MultipartCleanupFailed
        );
        assert!(transport.0.lock().unwrap().upload_present);
    }

    #[test]
    fn startup_errors_and_opaque_upload_ids_do_not_expose_locator_or_sdk_text() {
        let upload_id = ArtifactS3MultipartUploadId::new("secret-upload-id").unwrap();
        let rendered = format!(
            "{upload_id:?} {:?} {}",
            ArtifactS3StartupError::LifecycleUnsafe,
            ArtifactS3StartupError::MultipartCleanupFailed
        );
        for forbidden in [
            "secret-upload-id",
            "https://s3.secret.internal",
            "secret-bucket",
            "secret/prefix",
            "sdk response text",
        ] {
            assert!(!rendered.contains(forbidden));
        }
        for class in ArtifactRuntimeErrorClass::ALL {
            let error = ArtifactS3StartupError::Runtime(ArtifactS3RuntimeError {
                operation: ArtifactObjectOperation::StartupProbe,
                class,
                http_status: Some(503),
                service_code: ArtifactS3ServiceCode::ServiceUnavailable,
                attempt: 3,
                retryable: class.degrades_storage(),
            });
            assert!(!format!("{error:?}").contains("secret"));
        }
    }
}
