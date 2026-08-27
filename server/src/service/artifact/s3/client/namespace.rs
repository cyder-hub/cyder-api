use async_trait::async_trait;
use thiserror::Error;

use super::super::*;
use super::transport::sdk_runtime_error;
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArtifactS3NamespaceStatus {
    pub(crate) marker_created: bool,
    pub(crate) observed_objects: u64,
    pub(crate) managed_objects: u64,
    pub(crate) reserved_objects: u64,
    pub(crate) unknown_objects: u64,
}

impl ArtifactS3NamespaceStatus {
    pub(crate) const fn observation_degraded(self) -> bool {
        self.unknown_objects > 0
    }

    #[cfg(test)]
    pub(crate) const fn accepting(self) -> bool {
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ArtifactS3ListPage {
    pub(super) keys: Vec<String>,
    pub(super) is_truncated: bool,
    pub(super) next_continuation_token: Option<String>,
}

#[async_trait]
pub(super) trait ArtifactS3NamespaceTransport: Send + Sync {
    async fn list_namespace_page(
        &self,
        continuation_token: Option<String>,
    ) -> Result<ArtifactS3ListPage, ArtifactS3NamespaceError>;

    async fn get_marker(&self) -> Result<Vec<u8>, ArtifactS3NamespaceError>;

    async fn put_marker_if_absent(&self) -> Result<(), ArtifactS3NamespaceError>;
}

#[async_trait]
impl ArtifactS3NamespaceTransport for ArtifactS3Client {
    async fn list_namespace_page(
        &self,
        continuation_token: Option<String>,
    ) -> Result<ArtifactS3ListPage, ArtifactS3NamespaceError> {
        let output = self
            .client
            .list_objects_v2()
            .bucket(self.bucket.as_str())
            .prefix(self.namespace.list_prefix())
            .set_continuation_token(continuation_token)
            .send()
            .await
            .map_err(|error| namespace_sdk_error(ArtifactObjectOperation::List, &error))?;
        let mut keys = Vec::with_capacity(output.contents().len());
        for object in output.contents() {
            let Some(key) = object.key() else {
                return Err(ArtifactS3NamespaceError::ListResponseInvalid);
            };
            keys.push(key.to_string());
        }
        Ok(ArtifactS3ListPage {
            keys,
            is_truncated: output.is_truncated().unwrap_or(false),
            next_continuation_token: output.next_continuation_token().map(str::to_string),
        })
    }

    async fn get_marker(&self) -> Result<Vec<u8>, ArtifactS3NamespaceError> {
        let output = self
            .client
            .get_object()
            .bucket(self.bucket.as_str())
            .key(self.namespace.marker_key().as_str())
            .send()
            .await
            .map_err(|error| namespace_sdk_error(ArtifactObjectOperation::Get, &error))?;
        if output
            .content_length()
            .is_some_and(|length| length != ARTIFACT_ROOT_MARKER_CONTENT.len() as i64)
        {
            return Err(ArtifactS3NamespaceError::MarkerContentInvalid);
        }
        let mut body = output.body;
        let mut marker = Vec::with_capacity(ARTIFACT_ROOT_MARKER_CONTENT.len());
        while let Some(chunk) = tokio::time::timeout(self.timeouts.stream_idle, body.next())
            .await
            .map_err(|_| namespace_stream_timeout(ArtifactObjectOperation::Get))?
        {
            let chunk = chunk.map_err(|_| {
                ArtifactS3NamespaceError::Runtime(ArtifactS3RuntimeError::classify(
                    ArtifactObjectOperation::Get,
                    1,
                    ArtifactS3FailureObservation {
                        kind: ArtifactS3FailureKind::Transport,
                        http_status: None,
                        service_code: ArtifactS3ServiceCode::Unknown,
                    },
                ))
            })?;
            if marker.len().saturating_add(chunk.len()) > ARTIFACT_ROOT_MARKER_CONTENT.len() {
                return Err(ArtifactS3NamespaceError::MarkerContentInvalid);
            }
            marker.extend_from_slice(&chunk);
        }
        Ok(marker)
    }

    async fn put_marker_if_absent(&self) -> Result<(), ArtifactS3NamespaceError> {
        self.client
            .put_object()
            .bucket(self.bucket.as_str())
            .key(self.namespace.marker_key().as_str())
            .if_none_match("*")
            .content_type("application/octet-stream")
            .body(aws_sdk_s3::primitives::ByteStream::from_static(
                ARTIFACT_ROOT_MARKER_CONTENT,
            ))
            .send()
            .await
            .map(|_| ())
            .map_err(|error| namespace_sdk_error(ArtifactObjectOperation::Put, &error))
    }
}

pub(super) async fn claim_namespace_with<T: ArtifactS3NamespaceTransport>(
    transport: &T,
    namespace: &ArtifactS3Namespace,
) -> Result<ArtifactS3NamespaceStatus, ArtifactS3NamespaceError> {
    let mut continuation_token = None;
    let mut marker_exists = false;
    let mut observed_objects = 0_u64;
    let mut managed_objects = 0_u64;
    let mut reserved_objects = 0_u64;
    let mut unknown_objects = 0_u64;
    loop {
        let page = transport
            .list_namespace_page(continuation_token.clone())
            .await?;
        observed_objects = observed_objects.saturating_add(page.keys.len() as u64);
        for physical_key in page.keys {
            match namespace.classify_physical_key(&physical_key) {
                ArtifactS3ObservedKey::Marker => marker_exists = true,
                ArtifactS3ObservedKey::Managed => {
                    managed_objects = managed_objects.saturating_add(1);
                }
                ArtifactS3ObservedKey::Reserved => {
                    reserved_objects = reserved_objects.saturating_add(1);
                }
                ArtifactS3ObservedKey::Unknown => {
                    unknown_objects = unknown_objects.saturating_add(1);
                }
            }
        }
        if !page.is_truncated {
            break;
        }
        let next = page
            .next_continuation_token
            .filter(|token| !token.is_empty())
            .ok_or(ArtifactS3NamespaceError::ListResponseInvalid)?;
        if continuation_token.as_deref() == Some(next.as_str()) {
            return Err(ArtifactS3NamespaceError::ListResponseInvalid);
        }
        continuation_token = Some(next);
    }

    if observed_objects == 0 {
        match transport.put_marker_if_absent().await {
            Ok(()) => {
                return Ok(ArtifactS3NamespaceStatus {
                    marker_created: true,
                    observed_objects: 0,
                    managed_objects: 0,
                    reserved_objects: 0,
                    unknown_objects: 0,
                });
            }
            Err(ArtifactS3NamespaceError::Runtime(error))
                if error.class == ArtifactRuntimeErrorClass::Conflict =>
            {
                validate_marker(transport.get_marker().await?)?;
                return Ok(ArtifactS3NamespaceStatus {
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
        return Err(ArtifactS3NamespaceError::MarkerMissingForNonEmptyNamespace);
    }
    validate_marker(transport.get_marker().await?)?;
    Ok(ArtifactS3NamespaceStatus {
        marker_created: false,
        observed_objects,
        managed_objects,
        reserved_objects,
        unknown_objects,
    })
}

fn validate_marker(bytes: Vec<u8>) -> Result<(), ArtifactS3NamespaceError> {
    if bytes == ARTIFACT_ROOT_MARKER_CONTENT {
        Ok(())
    } else {
        Err(ArtifactS3NamespaceError::MarkerContentInvalid)
    }
}

fn namespace_sdk_error<E>(
    operation: ArtifactObjectOperation,
    error: &aws_sdk_s3::error::SdkError<E>,
) -> ArtifactS3NamespaceError
where
    E: aws_sdk_s3::error::ProvideErrorMetadata,
{
    ArtifactS3NamespaceError::Runtime(sdk_runtime_error(operation, error))
}

fn namespace_stream_timeout(operation: ArtifactObjectOperation) -> ArtifactS3NamespaceError {
    ArtifactS3NamespaceError::Runtime(ArtifactS3RuntimeError::classify(
        operation,
        1,
        ArtifactS3FailureObservation {
            kind: ArtifactS3FailureKind::Timeout,
            http_status: None,
            service_code: ArtifactS3ServiceCode::Unknown,
        },
    ))
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum ArtifactS3NamespaceError {
    #[error("Artifact S3 namespace operation failed")]
    Runtime(#[source] ArtifactS3RuntimeError),
    #[error("non-empty Artifact S3 namespace is missing its ownership marker")]
    MarkerMissingForNonEmptyNamespace,
    #[error("Artifact S3 namespace marker content or version is invalid")]
    MarkerContentInvalid,
    #[error("Artifact S3 namespace list response is invalid")]
    ListResponseInvalid,
}
