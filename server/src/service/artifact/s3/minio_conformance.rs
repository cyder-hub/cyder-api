use crate::domain::request_evidence::RequestRecordId;
use std::{
    io::Read,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex},
    time::Duration,
};

use aws_sdk_s3::primitives::ByteStream;
use bytes::Bytes;
use futures::FutureExt;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::*;
use crate::service::artifact::{ArtifactKindV4, ArtifactObjectKeyV1, ArtifactObjectWriteSuccess};

const ENDPOINT_ENV: &str = "CYDER_S3_CONFORMANCE_ENDPOINT";
const ACCESS_KEY_ENV: &str = "CYDER_S3_CONFORMANCE_ACCESS_KEY_ID";
const SECRET_KEY_ENV: &str = "CYDER_S3_CONFORMANCE_SECRET_ACCESS_KEY";
const MULTIPART_BODY_BYTES: usize = ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + 512 * 1024;

#[derive(Default)]
struct AccountState {
    current: usize,
    high_water: usize,
}

struct TestMemoryAccount(Mutex<AccountState>);

impl TestMemoryAccount {
    fn new() -> Self {
        Self(Mutex::new(AccountState::default()))
    }

    fn snapshot(&self) -> (usize, usize) {
        let state = self.0.lock().unwrap();
        (state.current, state.high_water)
    }
}

impl ArtifactS3MemoryAccount for TestMemoryAccount {
    fn try_reserve(&self, bytes: usize) -> bool {
        let mut state = self.0.lock().unwrap();
        let Some(updated) = state.current.checked_add(bytes) else {
            return false;
        };
        if updated > 64 * 1024 * 1024 {
            return false;
        }
        state.current = updated;
        state.high_water = state.high_water.max(updated);
        true
    }

    fn release(&self, bytes: usize) {
        let mut state = self.0.lock().unwrap();
        state.current = state.current.checked_sub(bytes).unwrap();
    }
}

struct MinioContext {
    bucket: String,
    prefix: String,
    client: Arc<ArtifactS3Client>,
}

fn required_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is required for ignored MinIO tests"))
}

fn client(
    endpoint: &str,
    access_key: &str,
    secret_key: &str,
    bucket: &str,
    prefix: &str,
) -> Arc<ArtifactS3Client> {
    Arc::new(ArtifactS3Client::new(
        ArtifactS3ClientOptions::try_new(ArtifactS3ClientOptionsInput {
            endpoint_url: endpoint.to_string(),
            region: "us-east-1".to_string(),
            bucket: bucket.to_string(),
            key_prefix: prefix.to_string(),
            access_key_id: ArtifactS3Secret::new(access_key),
            secret_access_key: ArtifactS3Secret::new(secret_key),
            connect_timeout_seconds: 2,
            operation_attempt_timeout_seconds: 5,
            operation_timeout_seconds: 15,
            stream_idle_timeout_seconds: 5,
            completion_timeout_seconds: 30,
        })
        .expect("fixed MinIO options must satisfy production validation"),
    ))
}

async fn create_context(
    endpoint: &str,
    access_key: &str,
    secret_key: &str,
    prefix: String,
) -> MinioContext {
    let bucket = format!("cyder-r48-{}", Uuid::new_v4().simple());
    let client = client(endpoint, access_key, secret_key, &bucket, &prefix);
    client
        .sdk()
        .create_bucket()
        .bucket(&bucket)
        .send()
        .await
        .expect("isolated MinIO bucket creation must succeed");
    MinioContext {
        bucket,
        prefix,
        client,
    }
}

async fn cleanup_context(context: &MinioContext) {
    let mut key_marker = None;
    let mut upload_id_marker = None;
    loop {
        let page = context
            .client
            .sdk()
            .list_multipart_uploads()
            .bucket(&context.bucket)
            .set_key_marker(key_marker.clone())
            .set_upload_id_marker(upload_id_marker.clone())
            .send()
            .await
            .expect("MinIO multipart cleanup list must succeed");
        for upload in page.uploads() {
            if let (Some(key), Some(upload_id)) = (upload.key(), upload.upload_id()) {
                context
                    .client
                    .sdk()
                    .abort_multipart_upload()
                    .bucket(&context.bucket)
                    .key(key)
                    .upload_id(upload_id)
                    .send()
                    .await
                    .expect("MinIO multipart cleanup abort must succeed");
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
        let page = context
            .client
            .sdk()
            .list_objects_v2()
            .bucket(&context.bucket)
            .set_continuation_token(continuation.clone())
            .send()
            .await
            .expect("MinIO object cleanup list must succeed");
        for object in page.contents() {
            if let Some(key) = object.key() {
                context
                    .client
                    .sdk()
                    .delete_object()
                    .bucket(&context.bucket)
                    .key(key)
                    .send()
                    .await
                    .expect("MinIO object cleanup delete must succeed");
            }
        }
        if !page.is_truncated().unwrap_or(false) {
            break;
        }
        continuation = page.next_continuation_token().map(str::to_string);
    }
    context
        .client
        .sdk()
        .delete_bucket()
        .bucket(&context.bucket)
        .send()
        .await
        .expect("isolated MinIO bucket deletion must succeed");
}

fn physical_key(context: &MinioContext, logical: &ArtifactObjectKeyV1) -> String {
    context
        .client
        .namespace()
        .final_key(logical)
        .as_str()
        .to_string()
}

async fn put_raw(context: &MinioContext, key: &str, body: Bytes) {
    context
        .client
        .sdk()
        .put_object()
        .bucket(&context.bucket)
        .key(key)
        .body(ByteStream::from(body))
        .send()
        .await
        .expect("test-only MinIO raw object write must succeed");
}

async fn delete_raw(context: &MinioContext, key: &str) {
    context
        .client
        .sdk()
        .delete_object()
        .bucket(&context.bucket)
        .key(key)
        .send()
        .await
        .expect("test-only MinIO raw object delete must succeed");
}

async fn collect_object(
    context: &MinioContext,
    request_id: RequestRecordId,
    kind: ArtifactKindV4,
    key: &ArtifactObjectKeyV1,
    stored_size_bytes: u64,
) -> Bytes {
    let read = context
        .client
        .open_sequential_read(
            request_id,
            kind,
            key,
            stored_size_bytes,
            Instant::now() + Duration::from_secs(20),
            &CancellationToken::new(),
        )
        .await
        .expect("production S3 single-Get reader must open against MinIO");
    let (mut bridge, completion) = read.into_parts();
    let bytes = tokio::task::spawn_blocking(move || {
        let mut bytes = Vec::new();
        bridge
            .read_to_end(&mut bytes)
            .expect("MinIO read bridge must finish");
        Bytes::from(bytes)
    })
    .await
    .expect("MinIO read bridge task must join");
    assert_eq!(completion.wait().await, ArtifactS3ReadPumpOutcome::Complete);
    bytes
}

async fn write_stream(
    context: &MinioContext,
    request_id: RequestRecordId,
    kind: ArtifactKindV4,
    body: &Bytes,
) -> Result<(ArtifactObjectWriteSuccess, Arc<TestMemoryAccount>), ArtifactS3StreamWriteError> {
    let account = Arc::new(TestMemoryAccount::new());
    let mut writer = context.client.start_stream_writer(
        request_id,
        kind,
        Arc::clone(&account) as Arc<dyn ArtifactS3MemoryAccount>,
    );
    let cancellation = CancellationToken::new();
    context
        .client
        .append_stream_writer(
            &mut writer,
            body,
            Instant::now() + Duration::from_secs(30),
            &cancellation,
        )
        .await?;
    let success = context
        .client
        .finish_stream_writer(
            writer,
            Instant::now() + Duration::from_secs(30),
            &cancellation,
        )
        .await?;
    Ok((success, account))
}

async fn assert_prefix_contract(context: &MinioContext, seed: u8) {
    let unknown_key = if context.prefix.is_empty() {
        "unknown-before-marker".to_string()
    } else {
        format!("{}/unknown-before-marker", context.prefix)
    };
    put_raw(context, &unknown_key, Bytes::from_static(b"unknown")).await;
    assert!(matches!(
        context.client.claim_namespace().await,
        Err(ArtifactS3NamespaceError::MarkerMissingForNonEmptyNamespace)
    ));
    delete_raw(context, &unknown_key).await;

    let first_claim = context
        .client
        .claim_namespace()
        .await
        .expect("empty namespace must be claimed");
    assert!(first_claim.marker_created);
    let second_claim = context
        .client
        .claim_namespace()
        .await
        .expect("owned namespace must be reusable");
    assert!(!second_claim.marker_created);
    assert!(!second_claim.observation_degraded());
    context
        .client
        .startup_gate()
        .await
        .expect("fixed MinIO must pass strict startup and conditional multipart probes");

    let empty_request =
        RequestRecordId::parse(&format!("7{seed}1cc9e5-12f7-45eb-a020-71a0b742fef1")).unwrap();
    let empty = context
        .client
        .write_finite(
            empty_request,
            ArtifactKindV4::DownstreamRequest,
            &Bytes::new(),
        )
        .await
        .expect("empty conditional Put must succeed");
    assert!(empty.stored_size_bytes > 0);

    let finite_request =
        RequestRecordId::parse(&format!("8{seed}1cc9e5-12f7-45eb-a020-71a0b742fef2")).unwrap();
    let finite_body = Bytes::from_static(br#"{"minio":"finite"}"#);
    let finite = context
        .client
        .write_finite(
            finite_request.clone(),
            ArtifactKindV4::UpstreamRequest,
            &finite_body,
        )
        .await
        .expect("finite conditional Put must succeed");
    let finite_reused = context
        .client
        .write_finite(
            finite_request.clone(),
            ArtifactKindV4::UpstreamRequest,
            &finite_body,
        )
        .await
        .expect("same finite object must converge through full Get");
    assert!(finite_reused.reused_existing);
    assert!(matches!(
        context
            .client
            .write_finite(
                finite_request.clone(),
                ArtifactKindV4::UpstreamRequest,
                &Bytes::from_static(b"different"),
            )
            .await,
        Err(ArtifactS3FiniteWriteError::ObjectConflict(_))
    ));

    let multipart_request =
        RequestRecordId::parse(&format!("9{seed}1cc9e5-12f7-45eb-a020-71a0b742fef3")).unwrap();
    let multipart_body = incompressible_body(MULTIPART_BODY_BYTES, u64::from(seed) + 1);
    let (multipart, account) = write_stream(
        context,
        multipart_request.clone(),
        ArtifactKindV4::UpstreamResponse,
        &multipart_body,
    )
    .await
    .expect("sequential multipart publish must succeed");
    assert_eq!(account.snapshot().0, 0);
    assert!(account.snapshot().1 >= ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES);

    let (multipart_reused, reused_account) = write_stream(
        context,
        multipart_request.clone(),
        ArtifactKindV4::UpstreamResponse,
        &multipart_body,
    )
    .await
    .expect("conditional Complete conflict must converge through abort and full Get");
    assert!(multipart_reused.reused_existing);
    assert_eq!(reused_account.snapshot().0, 0);
    let mut different_multipart = multipart_body.to_vec();
    different_multipart[0] ^= 0xff;
    assert!(matches!(
        write_stream(
            context,
            multipart_request.clone(),
            ArtifactKindV4::UpstreamResponse,
            &Bytes::from(different_multipart),
        )
        .await,
        Err(ArtifactS3StreamWriteError::Runtime(error))
            if error.class == ArtifactRuntimeErrorClass::Conflict
    ));

    let stored_size = u64::try_from(multipart.stored_size_bytes).unwrap();
    let raw = collect_object(
        context,
        multipart_request.clone(),
        ArtifactKindV4::UpstreamResponse,
        &multipart.object_key,
        stored_size,
    )
    .await;
    let concurrent = (0..4).map(|_| {
        collect_object(
            context,
            multipart_request.clone(),
            ArtifactKindV4::UpstreamResponse,
            &multipart.object_key,
            stored_size,
        )
    });
    for observed in futures::future::join_all(concurrent).await {
        assert_eq!(observed, raw);
    }

    let timeout = context
        .client
        .sequential_reader()
        .open(
            context.client.as_ref(),
            multipart_request.clone(),
            ArtifactKindV4::UpstreamResponse,
            &multipart.object_key,
            stored_size,
            Instant::now(),
            &CancellationToken::new(),
        )
        .await;
    assert!(matches!(
        timeout,
        Err(ArtifactS3ReadOpenError::Runtime(error))
            if error.class == ArtifactRuntimeErrorClass::Timeout && error.attempt == 1
    ));

    let multipart_physical = physical_key(context, &multipart.object_key);
    put_raw(context, &multipart_physical, Bytes::from_static(b"corrupt")).await;
    assert!(matches!(
        context
            .client
            .open_sequential_read(
                multipart_request.clone(),
                ArtifactKindV4::UpstreamResponse,
                &multipart.object_key,
                stored_size,
                Instant::now() + Duration::from_secs(10),
                &CancellationToken::new(),
            )
            .await,
        Err(ArtifactS3ReadOpenError::Corrupt)
    ));
    put_raw(context, &multipart_physical, raw).await;

    let cancelled_request =
        RequestRecordId::parse(&format!("c{seed}1cc9e5-12f7-45eb-a020-71a0b742fef5")).unwrap();
    let cancelled_key =
        ArtifactObjectKeyV1::for_request(&cancelled_request, ArtifactKindV4::DownstreamResponse);
    let cancelled_physical = context.client.namespace().final_key(&cancelled_key);
    let cancelled_account = Arc::new(TestMemoryAccount::new());
    let mut cancelled_writer = context.client.start_stream_writer(
        cancelled_request,
        ArtifactKindV4::DownstreamResponse,
        Arc::clone(&cancelled_account) as Arc<dyn ArtifactS3MemoryAccount>,
    );
    let cancellation = CancellationToken::new();
    context
        .client
        .append_stream_writer(
            &mut cancelled_writer,
            &multipart_body,
            Instant::now() + Duration::from_secs(30),
            &cancellation,
        )
        .await
        .expect("failure fixture must upload at least one real multipart part");
    cancellation.cancel();
    assert!(matches!(
        context
            .client
            .finish_stream_writer(
                cancelled_writer,
                Instant::now() + Duration::from_secs(30),
                &cancellation,
            )
            .await,
        Err(ArtifactS3StreamWriteError::Runtime(error))
            if error.class == ArtifactRuntimeErrorClass::Cancelled
    ));
    assert_eq!(cancelled_account.snapshot().0, 0);
    assert!(
        context
            .client
            .sdk()
            .list_multipart_uploads()
            .bucket(&context.bucket)
            .prefix(cancelled_physical.as_str())
            .send()
            .await
            .expect("cancelled multipart exact listing must succeed")
            .uploads()
            .is_empty()
    );

    let orphan_request =
        RequestRecordId::parse(&format!("a{seed}1cc9e5-12f7-45eb-a020-71a0b742fef4")).unwrap();
    let orphan_key =
        ArtifactObjectKeyV1::for_request(&orphan_request, ArtifactKindV4::DownstreamResponse);
    let orphan_physical = context.client.namespace().final_key(&orphan_key);
    let upload_id =
        ArtifactS3MultipartTransport::create_multipart(context.client.as_ref(), &orphan_physical)
            .await
            .expect("orphan multipart create must succeed");
    ArtifactS3MultipartTransport::upload_part(
        context.client.as_ref(),
        &orphan_physical,
        &upload_id,
        1,
        Bytes::from(vec![0xa5; ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES]),
    )
    .await
    .expect("orphan multipart part must upload");
    let orphan_parts = context
        .client
        .sdk()
        .list_parts()
        .bucket(&context.bucket)
        .key(orphan_physical.as_str())
        .upload_id(upload_id.as_str())
        .send()
        .await
        .expect("test-only ListParts must observe the orphan upload");
    assert_eq!(orphan_parts.parts().len(), 1);
    assert!(
        orphan_physical
            .as_str()
            .starts_with(&context.client.namespace().final_list_prefix()),
        "orphan fixture must remain inside the managed final-object prefix"
    );
    let foreign_key = format!("foreign/{}", Uuid::new_v4().simple());
    let foreign_upload_id = context
        .client
        .sdk()
        .create_multipart_upload()
        .bucket(&context.bucket)
        .key(&foreign_key)
        .send()
        .await
        .expect("test-only foreign multipart create must succeed")
        .upload_id()
        .expect("MinIO must return a foreign upload id")
        .to_string();
    context
        .client
        .sdk()
        .upload_part()
        .bucket(&context.bucket)
        .key(&foreign_key)
        .upload_id(&foreign_upload_id)
        .part_number(1)
        .body(ByteStream::from_static(b"foreign-part"))
        .send()
        .await
        .expect("test-only foreign multipart part must upload");
    let direct_multipart_page = context
        .client
        .sdk()
        .list_multipart_uploads()
        .bucket(&context.bucket)
        .send()
        .await
        .expect("direct MinIO multipart listing must succeed");
    assert!(
        direct_multipart_page
            .uploads()
            .iter()
            .any(|candidate| candidate.key() == Some(orphan_physical.as_str())),
        "direct MinIO listing must expose the owned orphan upload for prefix scenario {seed}; observed {} uploads",
        direct_multipart_page.uploads().len()
    );

    for index in 0..5_u8 {
        let request_id = RequestRecordId::parse(&format!(
            "b{seed}1cc9e5-12f7-45eb-a020-71a0b742fe{index:02}"
        ))
        .unwrap();
        context
            .client
            .write_finite(
                request_id,
                ArtifactKindV4::DownstreamRequest,
                &Bytes::from(vec![index; usize::from(index) + 1]),
            )
            .await
            .expect("pagination fixture Put must succeed");
    }
    let reconciler =
        ArtifactS3Reconciler::new(Arc::clone(&context.client), context.client.namespace());
    let mut examined = 0_u64;
    loop {
        let page = reconciler
            .list_final_batch(2)
            .await
            .expect("real ListObjectsV2 pagination must succeed");
        assert!(page.examined <= 2);
        examined += page.examined;
        if page.generation > 0 {
            break;
        }
    }
    assert!(examined >= 8, "all finite/multipart objects must paginate");
    let mut multipart_examined = 0_u64;
    let mut multipart_unknown = 0_u64;
    let mut orphan = None;
    loop {
        let multipart_page = reconciler
            .list_multipart_batch(2)
            .await
            .expect("real multipart listing must succeed");
        assert!(multipart_page.examined <= 2);
        multipart_examined += multipart_page.examined;
        multipart_unknown += multipart_page.unknown;
        if let Some(candidate) = multipart_page
            .items
            .into_iter()
            .find(|candidate| candidate.request_id == orphan_request)
        {
            orphan = Some(candidate);
        }
        if multipart_page.generation > 0 {
            break;
        }
    }
    assert!(multipart_examined >= 2);
    assert!(multipart_unknown >= 1);
    let orphan = orphan.expect("bucket-wide scan must classify the owned orphan upload");
    reconciler
        .abort_upload(&orphan.key, &orphan.upload_id)
        .await
        .expect("owned orphan upload must abort");
    assert_eq!(
        context
            .client
            .sdk()
            .list_parts()
            .bucket(&context.bucket)
            .key(&foreign_key)
            .upload_id(&foreign_upload_id)
            .send()
            .await
            .expect("foreign multipart must remain after managed cleanup")
            .parts()
            .len(),
        1
    );

    let finite_head = reconciler
        .head(
            &finite_request,
            ArtifactKindV4::UpstreamRequest,
            &finite.object_key,
        )
        .await
        .expect("known object HeadObject must succeed");
    assert_eq!(
        finite_head,
        ArtifactS3HeadStatus::Present {
            stored_size_bytes: u64::try_from(finite.stored_size_bytes).unwrap(),
        }
    );
    reconciler
        .delete_object(&context.client.namespace().final_key(&finite.object_key))
        .await
        .expect("known orphan object delete must succeed");
    assert_eq!(
        reconciler
            .head(
                &finite_request,
                ArtifactKindV4::UpstreamRequest,
                &finite.object_key,
            )
            .await
            .expect("deleted object HeadObject must succeed"),
        ArtifactS3HeadStatus::Missing
    );

    context
        .client
        .startup_gate()
        .await
        .expect("strict recovery gate must reopen after orphan cleanup");
}

fn incompressible_body(size: usize, mut state: u64) -> Bytes {
    let mut bytes = vec![0_u8; size];
    for byte in &mut bytes {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = state as u8;
    }
    Bytes::from(bytes)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the fixed loopback-only MinIO conformance container"]
async fn fixed_minio_s3_conformance() {
    let endpoint = required_env(ENDPOINT_ENV);
    let access_key = required_env(ACCESS_KEY_ENV);
    let secret_key = required_env(SECRET_KEY_ENV);
    let contexts = vec![
        create_context(&endpoint, &access_key, &secret_key, String::new()).await,
        create_context(
            &endpoint,
            &access_key,
            &secret_key,
            format!("r48/{}", Uuid::new_v4().simple()),
        )
        .await,
    ];

    let outcome = AssertUnwindSafe(async {
        for (index, context) in contexts.iter().enumerate() {
            assert_prefix_contract(context, u8::try_from(index + 1).unwrap()).await;
        }
    })
    .catch_unwind()
    .await;
    for context in &contexts {
        cleanup_context(context).await;
    }
    if let Err(payload) = outcome {
        std::panic::resume_unwind(payload);
    }
}
