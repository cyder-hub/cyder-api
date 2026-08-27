//! S3 reconciliation cursor and transport boundary.

use crate::domain::request_evidence::RequestRecordId;
use std::{fmt, sync::Arc};

use async_trait::async_trait;
use tokio::sync::Mutex;
use zeroize::Zeroizing;

use super::{
    ArtifactS3Client, ArtifactS3MultipartUploadId, ArtifactS3Namespace, ArtifactS3ObjectKey,
    ArtifactS3RuntimeError,
};
use crate::service::artifact::{ArtifactKindV4, ArtifactObjectKeyV1};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArtifactS3ContinuationToken(Zeroizing<String>);

impl ArtifactS3ContinuationToken {
    pub(crate) fn new(value: impl Into<String>) -> Option<Self> {
        let value = value.into();
        (!value.is_empty()).then(|| Self(Zeroizing::new(value)))
    }

    pub(super) fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for ArtifactS3ContinuationToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactS3ContinuationToken(<redacted>)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArtifactS3MultipartCursorToken {
    key_marker: Option<Zeroizing<String>>,
    upload_id_marker: Option<Zeroizing<String>>,
}

impl ArtifactS3MultipartCursorToken {
    pub(crate) fn new(
        key_marker: Option<String>,
        upload_id_marker: Option<String>,
    ) -> Option<Self> {
        if key_marker.as_deref().is_none_or(str::is_empty)
            && upload_id_marker.as_deref().is_none_or(str::is_empty)
        {
            return None;
        }
        Some(Self {
            key_marker: key_marker
                .filter(|value| !value.is_empty())
                .map(Zeroizing::new),
            upload_id_marker: upload_id_marker
                .filter(|value| !value.is_empty())
                .map(Zeroizing::new),
        })
    }

    pub(super) fn key_marker(&self) -> Option<&str> {
        self.key_marker.as_deref().map(String::as_str)
    }

    pub(super) fn upload_id_marker(&self) -> Option<&str> {
        self.upload_id_marker.as_deref().map(String::as_str)
    }
}

impl fmt::Debug for ArtifactS3MultipartCursorToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactS3MultipartCursorToken(<redacted>)")
    }
}

#[derive(Clone)]
pub(crate) struct ArtifactS3ListedObject {
    pub(crate) physical_key: String,
    pub(crate) modified_at_millis: Option<i64>,
    pub(crate) size_bytes: Option<u64>,
}

impl fmt::Debug for ArtifactS3ListedObject {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3ListedObject")
            .field("physical_key", &"<redacted>")
            .field("modified_at_millis", &self.modified_at_millis)
            .field("size_bytes", &self.size_bytes)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ArtifactS3ObjectPage {
    pub(crate) objects: Vec<ArtifactS3ListedObject>,
    pub(crate) next: Option<ArtifactS3ContinuationToken>,
}

pub(crate) struct ArtifactS3ListedMultipart {
    pub(crate) physical_key: String,
    pub(crate) upload_id: Option<ArtifactS3MultipartUploadId>,
    pub(crate) initiated_at_millis: Option<i64>,
}

impl fmt::Debug for ArtifactS3ListedMultipart {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3ListedMultipart")
            .field("physical_key", &"<redacted>")
            .field("upload_id", &self.upload_id)
            .field("initiated_at_millis", &self.initiated_at_millis)
            .finish()
    }
}

#[derive(Debug)]
pub(crate) struct ArtifactS3MultipartPage {
    pub(crate) uploads: Vec<ArtifactS3ListedMultipart>,
    pub(crate) next: Option<ArtifactS3MultipartCursorToken>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtifactS3HeadStatus {
    Present { stored_size_bytes: u64 },
    Missing,
}

#[async_trait]
pub(crate) trait ArtifactS3ReconcileTransport: Send + Sync {
    async fn list_objects(
        &self,
        prefix: &str,
        continuation: Option<&ArtifactS3ContinuationToken>,
        limit: usize,
    ) -> Result<ArtifactS3ObjectPage, ArtifactS3RuntimeError>;

    async fn list_multipart_uploads(
        &self,
        prefix: &str,
        cursor: Option<&ArtifactS3MultipartCursorToken>,
        limit: usize,
    ) -> Result<ArtifactS3MultipartPage, ArtifactS3RuntimeError>;

    async fn delete_object(&self, key: &ArtifactS3ObjectKey) -> Result<(), ArtifactS3RuntimeError>;

    async fn abort_upload(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
    ) -> Result<(), ArtifactS3RuntimeError>;

    async fn head_object(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<ArtifactS3HeadStatus, ArtifactS3RuntimeError>;
}

#[derive(Debug, Clone)]
pub(crate) struct ArtifactS3ProbeCandidate {
    pub(crate) key: ArtifactS3ObjectKey,
    pub(crate) modified_at_millis: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct ArtifactS3FinalCandidate {
    pub(crate) key: ArtifactS3ObjectKey,
    pub(crate) request_id: RequestRecordId,
    pub(crate) artifact_kind: ArtifactKindV4,
    pub(crate) modified_at_millis: i64,
}

pub(crate) struct ArtifactS3MultipartCandidate {
    pub(crate) key: ArtifactS3ObjectKey,
    pub(crate) request_id: RequestRecordId,
    pub(crate) artifact_kind: ArtifactKindV4,
    pub(crate) upload_id: ArtifactS3MultipartUploadId,
    pub(crate) initiated_at_millis: i64,
}

impl fmt::Debug for ArtifactS3MultipartCandidate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3MultipartCandidate")
            .field("artifact_kind", &self.artifact_kind)
            .field("initiated_at_millis", &self.initiated_at_millis)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub(crate) struct ArtifactS3ReconcileBatch<T> {
    pub(crate) items: Vec<T>,
    pub(crate) examined: u64,
    pub(crate) unknown: u64,
    #[cfg(test)]
    pub(crate) generation: u64,
}

#[derive(Default)]
struct ObjectCursor {
    continuation: Option<ArtifactS3ContinuationToken>,
    generation: u64,
}

#[derive(Default)]
struct MultipartCursor {
    token: Option<ArtifactS3MultipartCursorToken>,
    generation: u64,
}

pub(crate) struct ArtifactS3Reconciler<T: ArtifactS3ReconcileTransport = ArtifactS3Client> {
    client: Arc<T>,
    namespace: ArtifactS3Namespace,
    probe_cursor: Mutex<ObjectCursor>,
    final_cursor: Mutex<ObjectCursor>,
    multipart_cursor: Mutex<MultipartCursor>,
}

impl<T: ArtifactS3ReconcileTransport> ArtifactS3Reconciler<T> {
    pub(crate) fn new(client: Arc<T>, namespace: ArtifactS3Namespace) -> Self {
        Self {
            client,
            namespace,
            probe_cursor: Mutex::new(ObjectCursor::default()),
            final_cursor: Mutex::new(ObjectCursor::default()),
            multipart_cursor: Mutex::new(MultipartCursor::default()),
        }
    }

    pub(crate) async fn list_probe_batch(
        &self,
        limit: usize,
    ) -> Result<ArtifactS3ReconcileBatch<ArtifactS3ProbeCandidate>, ArtifactS3RuntimeError> {
        let mut cursor = self.probe_cursor.lock().await;
        let page = self
            .client
            .list_objects(
                &self.namespace.probe_list_prefix(),
                cursor.continuation.as_ref(),
                limit,
            )
            .await?;
        let examined = page.objects.len() as u64;
        let mut unknown = 0_u64;
        let items = page
            .objects
            .into_iter()
            .filter_map(|item| {
                let Some(modified_at_millis) = item.modified_at_millis else {
                    unknown = unknown.saturating_add(1);
                    return None;
                };
                match self.namespace.parse_probe_key(&item.physical_key) {
                    Some(key) => Some(ArtifactS3ProbeCandidate {
                        key,
                        modified_at_millis,
                    }),
                    None => {
                        unknown = unknown.saturating_add(1);
                        None
                    }
                }
            })
            .collect();
        advance_object_cursor(&mut cursor, page.next);
        Ok(ArtifactS3ReconcileBatch {
            items,
            examined,
            unknown,
            #[cfg(test)]
            generation: cursor.generation,
        })
    }

    pub(crate) async fn list_final_batch(
        &self,
        limit: usize,
    ) -> Result<ArtifactS3ReconcileBatch<ArtifactS3FinalCandidate>, ArtifactS3RuntimeError> {
        let mut cursor = self.final_cursor.lock().await;
        let page = self
            .client
            .list_objects(
                &self.namespace.final_list_prefix(),
                cursor.continuation.as_ref(),
                limit,
            )
            .await?;
        let examined = page.objects.len() as u64;
        let mut unknown = 0_u64;
        let items = page
            .objects
            .into_iter()
            .filter_map(|item| {
                let Some(modified_at_millis) = item.modified_at_millis else {
                    unknown = unknown.saturating_add(1);
                    return None;
                };
                match self.namespace.parse_final_key(&item.physical_key) {
                    Some((key, request_id, artifact_kind)) => Some(ArtifactS3FinalCandidate {
                        key,
                        request_id,
                        artifact_kind,
                        modified_at_millis,
                    }),
                    None => {
                        unknown = unknown.saturating_add(1);
                        None
                    }
                }
            })
            .collect();
        advance_object_cursor(&mut cursor, page.next);
        Ok(ArtifactS3ReconcileBatch {
            items,
            examined,
            unknown,
            #[cfg(test)]
            generation: cursor.generation,
        })
    }

    pub(crate) async fn list_multipart_batch(
        &self,
        limit: usize,
    ) -> Result<ArtifactS3ReconcileBatch<ArtifactS3MultipartCandidate>, ArtifactS3RuntimeError>
    {
        let mut cursor = self.multipart_cursor.lock().await;
        let page = self
            .client
            .list_multipart_uploads(
                &self.namespace.final_list_prefix(),
                cursor.token.as_ref(),
                limit,
            )
            .await?;
        let examined = page.uploads.len() as u64;
        let mut unknown = 0_u64;
        let items = page
            .uploads
            .into_iter()
            .filter_map(|item| {
                let Some(upload_id) = item.upload_id else {
                    unknown = unknown.saturating_add(1);
                    return None;
                };
                let Some(initiated_at_millis) = item.initiated_at_millis else {
                    unknown = unknown.saturating_add(1);
                    return None;
                };
                match self.namespace.parse_final_key(&item.physical_key) {
                    Some((key, request_id, artifact_kind)) => Some(ArtifactS3MultipartCandidate {
                        key,
                        request_id,
                        artifact_kind,
                        upload_id,
                        initiated_at_millis,
                    }),
                    None => {
                        unknown = unknown.saturating_add(1);
                        None
                    }
                }
            })
            .collect();
        advance_multipart_cursor(&mut cursor, page.next);
        Ok(ArtifactS3ReconcileBatch {
            items,
            examined,
            unknown,
            #[cfg(test)]
            generation: cursor.generation,
        })
    }

    pub(crate) async fn delete_object(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<(), ArtifactS3RuntimeError> {
        self.client.delete_object(key).await
    }

    pub(crate) async fn abort_upload(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
    ) -> Result<(), ArtifactS3RuntimeError> {
        self.client.abort_upload(key, upload_id).await
    }

    pub(crate) async fn head(
        &self,
        request_id: &RequestRecordId,
        artifact_kind: ArtifactKindV4,
        logical_key: &ArtifactObjectKeyV1,
    ) -> Result<ArtifactS3HeadStatus, ArtifactS3RuntimeError> {
        let expected = ArtifactObjectKeyV1::for_request(request_id, artifact_kind);
        if expected != *logical_key {
            return Ok(ArtifactS3HeadStatus::Missing);
        }
        self.client
            .head_object(&self.namespace.final_key(logical_key))
            .await
    }

    pub(crate) async fn generation(&self) -> u64 {
        let probe = self.probe_cursor.lock().await.generation;
        let final_objects = self.final_cursor.lock().await.generation;
        let multipart = self.multipart_cursor.lock().await.generation;
        probe.max(final_objects).max(multipart)
    }
}

fn advance_object_cursor(cursor: &mut ObjectCursor, next: Option<ArtifactS3ContinuationToken>) {
    cursor.continuation = next;
    if cursor.continuation.is_none() {
        cursor.generation = cursor.generation.saturating_add(1);
    }
}

fn advance_multipart_cursor(
    cursor: &mut MultipartCursor,
    next: Option<ArtifactS3MultipartCursorToken>,
) {
    cursor.token = next;
    if cursor.token.is_none() {
        cursor.generation = cursor.generation.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        sync::{Arc, Mutex as StdMutex},
    };

    use super::*;
    use crate::service::artifact::{
        ArtifactObjectOperation, ArtifactRuntimeErrorClass, ArtifactS3FailureKind,
        ArtifactS3FailureObservation, ArtifactS3KeyPrefix, ArtifactS3ServiceCode,
    };

    #[derive(Default)]
    struct FakeTransport {
        objects: StdMutex<VecDeque<Result<ArtifactS3ObjectPage, ArtifactS3RuntimeError>>>,
        multiparts: StdMutex<VecDeque<Result<ArtifactS3MultipartPage, ArtifactS3RuntimeError>>>,
        object_calls: StdMutex<Vec<(String, Option<String>, usize)>>,
        multipart_calls: StdMutex<Vec<(String, Option<String>, Option<String>, usize)>>,
        deleted: StdMutex<Vec<ArtifactS3ObjectKey>>,
        aborted: StdMutex<Vec<ArtifactS3ObjectKey>>,
    }

    #[async_trait]
    impl ArtifactS3ReconcileTransport for FakeTransport {
        async fn list_objects(
            &self,
            prefix: &str,
            continuation: Option<&ArtifactS3ContinuationToken>,
            limit: usize,
        ) -> Result<ArtifactS3ObjectPage, ArtifactS3RuntimeError> {
            self.object_calls.lock().unwrap().push((
                prefix.to_string(),
                continuation.map(|value| value.as_str().to_string()),
                limit,
            ));
            self.objects
                .lock()
                .unwrap()
                .pop_front()
                .expect("fake object page must be configured")
        }

        async fn list_multipart_uploads(
            &self,
            prefix: &str,
            cursor: Option<&ArtifactS3MultipartCursorToken>,
            limit: usize,
        ) -> Result<ArtifactS3MultipartPage, ArtifactS3RuntimeError> {
            self.multipart_calls.lock().unwrap().push((
                prefix.to_string(),
                cursor
                    .and_then(ArtifactS3MultipartCursorToken::key_marker)
                    .map(str::to_string),
                cursor
                    .and_then(ArtifactS3MultipartCursorToken::upload_id_marker)
                    .map(str::to_string),
                limit,
            ));
            self.multiparts
                .lock()
                .unwrap()
                .pop_front()
                .expect("fake multipart page must be configured")
        }

        async fn delete_object(
            &self,
            key: &ArtifactS3ObjectKey,
        ) -> Result<(), ArtifactS3RuntimeError> {
            self.deleted.lock().unwrap().push(key.clone());
            Ok(())
        }

        async fn abort_upload(
            &self,
            key: &ArtifactS3ObjectKey,
            _upload_id: &ArtifactS3MultipartUploadId,
        ) -> Result<(), ArtifactS3RuntimeError> {
            self.aborted.lock().unwrap().push(key.clone());
            Ok(())
        }

        async fn head_object(
            &self,
            _key: &ArtifactS3ObjectKey,
        ) -> Result<ArtifactS3HeadStatus, ArtifactS3RuntimeError> {
            Ok(ArtifactS3HeadStatus::Present {
                stored_size_bytes: 7,
            })
        }
    }

    fn runtime_error() -> ArtifactS3RuntimeError {
        let error = ArtifactS3RuntimeError::classify(
            ArtifactObjectOperation::List,
            1,
            ArtifactS3FailureObservation {
                kind: ArtifactS3FailureKind::Transport,
                http_status: None,
                service_code: ArtifactS3ServiceCode::Unknown,
            },
        );
        assert_eq!(error.class, ArtifactRuntimeErrorClass::Transport);
        error
    }

    fn namespace() -> ArtifactS3Namespace {
        ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse("scope").unwrap())
    }

    #[tokio::test]
    async fn object_cursors_commit_only_successful_pages_and_restart_from_start() {
        let fake = Arc::new(FakeTransport::default());
        let request_id = RequestRecordId::parse("5f1cc9e5-12f7-45eb-a020-71a0b742fef5").unwrap();
        let logical =
            ArtifactObjectKeyV1::for_request(&request_id, ArtifactKindV4::DownstreamResponse);
        fake.objects.lock().unwrap().extend([
            Err(runtime_error()),
            Ok(ArtifactS3ObjectPage {
                objects: vec![ArtifactS3ListedObject {
                    physical_key: format!("scope/{}", logical.as_str()),
                    modified_at_millis: Some(10),
                    size_bytes: Some(7),
                }],
                next: ArtifactS3ContinuationToken::new("page-2"),
            }),
            Ok(ArtifactS3ObjectPage {
                objects: Vec::new(),
                next: None,
            }),
            Ok(ArtifactS3ObjectPage {
                objects: Vec::new(),
                next: None,
            }),
        ]);
        let reconciler = ArtifactS3Reconciler::new(Arc::clone(&fake), namespace());

        assert!(reconciler.list_final_batch(3).await.is_err());
        let first = reconciler.list_final_batch(3).await.unwrap();
        assert_eq!(first.items.len(), 1);
        assert_eq!(first.generation, 0);
        let second = reconciler.list_final_batch(3).await.unwrap();
        assert_eq!(second.generation, 1);
        let third = reconciler.list_final_batch(3).await.unwrap();
        assert_eq!(third.generation, 2);

        let calls = fake.object_calls.lock().unwrap();
        assert_eq!(calls[0].1, None);
        assert_eq!(calls[1].1, None, "failed list must not advance the cursor");
        assert_eq!(calls[2].1.as_deref(), Some("page-2"));
        assert_eq!(
            calls[3].1, None,
            "completed generation must restart at start"
        );
        assert!(calls.iter().all(|call| call.2 == 3));
    }

    #[tokio::test]
    async fn three_s3_cursors_are_independent_and_unknown_items_are_preserved() {
        let fake = Arc::new(FakeTransport::default());
        let request_id = RequestRecordId::parse("5f1cc9e5-12f7-45eb-a020-71a0b742fef5").unwrap();
        let logical =
            ArtifactObjectKeyV1::for_request(&request_id, ArtifactKindV4::UpstreamResponse);
        fake.objects.lock().unwrap().extend([
            Ok(ArtifactS3ObjectPage {
                objects: vec![
                    ArtifactS3ListedObject {
                        physical_key: "scope/staging/v1/probes/not-a-uuid".to_string(),
                        modified_at_millis: Some(1),
                        size_bytes: Some(1),
                    },
                    ArtifactS3ListedObject {
                        physical_key:
                            "scope/staging/v1/probes/11111111-1111-4111-8111-111111111111"
                                .to_string(),
                        modified_at_millis: Some(1),
                        size_bytes: Some(1),
                    },
                ],
                next: None,
            }),
            Ok(ArtifactS3ObjectPage {
                objects: vec![ArtifactS3ListedObject {
                    physical_key: format!("scope/{}", logical.as_str()),
                    modified_at_millis: Some(2),
                    size_bytes: Some(7),
                }],
                next: None,
            }),
        ]);
        fake.multiparts
            .lock()
            .unwrap()
            .push_back(Ok(ArtifactS3MultipartPage {
                uploads: vec![ArtifactS3ListedMultipart {
                    physical_key: format!("scope/{}", logical.as_str()),
                    upload_id: Some(ArtifactS3MultipartUploadId::new("upload-1").unwrap()),
                    initiated_at_millis: Some(3),
                }],
                next: None,
            }));
        let reconciler = ArtifactS3Reconciler::new(Arc::clone(&fake), namespace());

        let probes = reconciler.list_probe_batch(2).await.unwrap();
        let finals = reconciler.list_final_batch(2).await.unwrap();
        let multiparts = reconciler.list_multipart_batch(2).await.unwrap();
        assert_eq!((probes.items.len(), probes.unknown), (1, 1));
        assert_eq!((finals.items.len(), finals.unknown), (1, 0));
        assert_eq!((multiparts.items.len(), multiparts.unknown), (1, 0));
        assert_eq!(reconciler.generation().await, 1);

        let object_calls = fake.object_calls.lock().unwrap();
        assert!(object_calls[0].0.ends_with("staging/v1/probes/"));
        assert!(object_calls[1].0.ends_with("objects/v1/"));
        let multipart_calls = fake.multipart_calls.lock().unwrap();
        assert!(multipart_calls[0].0.ends_with("objects/v1/"));
        assert_eq!(multipart_calls[0].1, None);
        assert_eq!(multipart_calls[0].2, None);
    }
}
