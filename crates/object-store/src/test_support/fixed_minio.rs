//! Fixed-container MinIO fixture shared by transport and application tests.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use aws_sdk_s3::{Client, primitives::ByteStream};
use bytes::Bytes;
use tokio::runtime::Handle;

use crate::{ObjectStore, RedactedSecret, S3StoreOptions, S3StoreOptionsInput, S3Timeouts};

const ENDPOINT_ENV: &str = "CYDER_S3_CONFORMANCE_ENDPOINT";
const ACCESS_KEY_ENV: &str = "CYDER_S3_CONFORMANCE_ACCESS_KEY_ID";
const SECRET_KEY_ENV: &str = "CYDER_S3_CONFORMANCE_SECRET_ACCESS_KEY";

static FIXTURE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Isolated real-S3-compatible bucket for ignored fixed MinIO tests.
///
/// SDK access remains inside this feature-gated fixture. Test callers receive
/// only the ordinary concrete [`ObjectStore`] facade.
#[derive(Clone)]
pub struct FixedMinioFixture {
    store: Arc<ObjectStore>,
    client: Client,
    bucket: String,
}

impl FixedMinioFixture {
    pub async fn create(runtime: Handle, key_prefix: String) -> Self {
        let endpoint_url = required_env(ENDPOINT_ENV);
        assert!(
            loopback_endpoint(&endpoint_url),
            "fixed MinIO tests require a loopback endpoint"
        );
        let access_key_id = required_env(ACCESS_KEY_ENV);
        let secret_access_key = required_env(SECRET_KEY_ENV);
        let bucket = unique_bucket_name();
        let options = S3StoreOptions::try_new(S3StoreOptionsInput {
            endpoint_url,
            region: "us-east-1".to_string(),
            bucket: bucket.clone(),
            key_prefix,
            access_key_id: RedactedSecret::new(access_key_id),
            secret_access_key: RedactedSecret::new(secret_access_key),
            timeouts: S3Timeouts {
                connect: Duration::from_secs(2),
                operation_attempt: Duration::from_secs(5),
                operation: Duration::from_secs(15),
                stream_idle: Duration::from_secs(5),
            },
        })
        .expect("fixed MinIO options must satisfy production validation");
        let store = Arc::new(
            ObjectStore::construct_s3(options, runtime)
                .await
                .expect("fixed MinIO store construction must succeed"),
        );
        let backend = match store.as_ref() {
            ObjectStore::S3(store) => Arc::clone(&store.inner),
            ObjectStore::Local(_) => unreachable!("fixed MinIO fixture constructed Local"),
        };
        let client = backend.fixed_minio_client();
        assert_eq!(backend.fixed_minio_bucket(), bucket);
        client
            .create_bucket()
            .bucket(&bucket)
            .send()
            .await
            .expect("isolated fixed MinIO bucket creation must succeed");
        Self {
            store,
            client,
            bucket,
        }
    }

    pub fn store(&self) -> Arc<ObjectStore> {
        Arc::clone(&self.store)
    }

    /// Identifies the fixture-owned bucket when exercising application configuration.
    pub fn bucket_name(&self) -> &str {
        &self.bucket
    }

    /// Seeds a non-contract object for namespace/startup observations only.
    pub async fn put_raw_logical(&self, logical_key: &str, bytes: Bytes) {
        let physical_key = match self.store.as_ref() {
            ObjectStore::S3(store) => store.inner.fixed_minio_physical_key(logical_key),
            ObjectStore::Local(_) => unreachable!("fixed MinIO fixture constructed Local"),
        };
        self.client
            .put_object()
            .bucket(&self.bucket)
            .key(physical_key)
            .body(ByteStream::from(bytes))
            .send()
            .await
            .expect("fixed MinIO raw fixture write must succeed");
    }

    /// Resets only this fixture's isolated bucket between committed rounds.
    pub async fn clear(&self) {
        let mut key_marker = None;
        let mut upload_id_marker = None;
        loop {
            let page = self
                .client
                .list_multipart_uploads()
                .bucket(&self.bucket)
                .set_key_marker(key_marker.clone())
                .set_upload_id_marker(upload_id_marker.clone())
                .send()
                .await
                .expect("fixed MinIO multipart cleanup list must succeed");
            for upload in page.uploads() {
                if let (Some(key), Some(upload_id)) = (upload.key(), upload.upload_id()) {
                    self.client
                        .abort_multipart_upload()
                        .bucket(&self.bucket)
                        .key(key)
                        .upload_id(upload_id)
                        .send()
                        .await
                        .expect("fixed MinIO multipart cleanup abort must succeed");
                }
            }
            if !page.is_truncated().unwrap_or(false) {
                break;
            }
            key_marker = page.next_key_marker().map(str::to_string);
            upload_id_marker = page.next_upload_id_marker().map(str::to_string);
        }

        let mut continuation = None;
        loop {
            let page = self
                .client
                .list_objects_v2()
                .bucket(&self.bucket)
                .set_continuation_token(continuation.clone())
                .send()
                .await
                .expect("fixed MinIO object cleanup list must succeed");
            for object in page.contents() {
                if let Some(key) = object.key() {
                    self.client
                        .delete_object()
                        .bucket(&self.bucket)
                        .key(key)
                        .send()
                        .await
                        .expect("fixed MinIO object cleanup delete must succeed");
                }
            }
            if !page.is_truncated().unwrap_or(false) {
                break;
            }
            continuation = page.next_continuation_token().map(str::to_string);
        }
    }

    pub async fn cleanup(&self) {
        self.clear().await;
        self.client
            .delete_bucket()
            .bucket(&self.bucket)
            .send()
            .await
            .expect("isolated fixed MinIO bucket deletion must succeed");
    }
}

impl std::fmt::Debug for FixedMinioFixture {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("FixedMinioFixture(<redacted>)")
    }
}

fn required_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is required for ignored MinIO tests"))
}

fn unique_bucket_name() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock must follow the Unix epoch")
        .as_nanos();
    let sequence = FIXTURE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!(
        "cyder-test-{:x}-{:x}-{:x}",
        std::process::id(),
        timestamp,
        sequence
    )
}

fn loopback_endpoint(endpoint: &str) -> bool {
    url::Url::parse(endpoint).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

#[test]
fn controlled_minio_fixture_rejects_external_targets_and_unique_buckets() {
    for endpoint in [
        "http://127.0.0.1:19000",
        "http://localhost:9000",
        "http://[::1]:9000",
    ] {
        assert!(loopback_endpoint(endpoint));
    }
    for endpoint in [
        "https://s3.amazonaws.com",
        "http://remote:9000",
        "http://user:secret@localhost:9000",
        "http://127.0.0.1:9000?target=remote",
    ] {
        assert!(!loopback_endpoint(endpoint));
    }
    assert_ne!(unique_bucket_name(), unique_bucket_name());
}
