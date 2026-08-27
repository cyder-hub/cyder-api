use std::{
    collections::VecDeque,
    io::Read,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

use super::super::{
    ARTIFACT_S3_PROBE_CONTENT, ArtifactS3LifecycleFilter, ArtifactS3LifecycleRule,
    ArtifactS3StartupTransport,
};
use super::*;
use crate::service::artifact::{
    ArtifactObjectOperation, ArtifactRuntimeErrorClass, ArtifactS3CompletedPart,
    ArtifactS3FailureKind, ArtifactS3FailureObservation, ArtifactS3MultipartTransport,
    ArtifactS3PreparedObject, ArtifactS3ReadPumpOutcome, ArtifactS3RuntimeError,
    ArtifactS3ServiceCode,
};

const ACCESS_KEY: &str = "artifact-test-access";
const SECRET_KEY: &str = "artifact-test-secret-never-log";
const REGION: &str = "test-region-1";
const BUCKET: &str = "test-bucket";

fn options(endpoint_url: String) -> ArtifactS3ClientOptions {
    ArtifactS3ClientOptions::try_new(ArtifactS3ClientOptionsInput {
        endpoint_url,
        region: REGION.to_string(),
        bucket: BUCKET.to_string(),
        key_prefix: String::new(),
        access_key_id: ArtifactS3Secret::new(ACCESS_KEY),
        secret_access_key: ArtifactS3Secret::new(SECRET_KEY),
        connect_timeout_seconds: 5,
        operation_attempt_timeout_seconds: 1,
        operation_timeout_seconds: 3,
        stream_idle_timeout_seconds: 30,
        completion_timeout_seconds: 5,
    })
    .unwrap()
}

#[derive(Default)]
struct FakeNamespaceState {
    pages: VecDeque<Result<ArtifactS3ListPage, ArtifactS3NamespaceError>>,
    marker: Option<Result<Vec<u8>, ArtifactS3NamespaceError>>,
    put: Option<Result<(), ArtifactS3NamespaceError>>,
    list_tokens: Vec<Option<String>>,
    get_calls: usize,
    put_calls: usize,
}

#[derive(Default)]
struct FakeNamespaceTransport(Mutex<FakeNamespaceState>);

impl FakeNamespaceTransport {
    fn scripted(state: FakeNamespaceState) -> Self {
        Self(Mutex::new(state))
    }
}

#[async_trait]
impl ArtifactS3NamespaceTransport for FakeNamespaceTransport {
    async fn list_namespace_page(
        &self,
        continuation_token: Option<String>,
    ) -> Result<ArtifactS3ListPage, ArtifactS3NamespaceError> {
        let mut state = self.0.lock().unwrap();
        state.list_tokens.push(continuation_token);
        state.pages.pop_front().unwrap()
    }

    async fn get_marker(&self) -> Result<Vec<u8>, ArtifactS3NamespaceError> {
        let mut state = self.0.lock().unwrap();
        state.get_calls += 1;
        state.marker.take().unwrap()
    }

    async fn put_marker_if_absent(&self) -> Result<(), ArtifactS3NamespaceError> {
        let mut state = self.0.lock().unwrap();
        state.put_calls += 1;
        state.put.take().unwrap()
    }
}

fn namespace(prefix: &str) -> ArtifactS3Namespace {
    ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse(prefix).unwrap())
}

fn page(
    keys: &[&str],
    is_truncated: bool,
    next_continuation_token: Option<&str>,
) -> Result<ArtifactS3ListPage, ArtifactS3NamespaceError> {
    Ok(ArtifactS3ListPage {
        keys: keys.iter().map(|key| (*key).to_string()).collect(),
        is_truncated,
        next_continuation_token: next_continuation_token.map(str::to_string),
    })
}

fn conflict() -> ArtifactS3NamespaceError {
    ArtifactS3NamespaceError::Runtime(ArtifactS3RuntimeError::classify(
        ArtifactObjectOperation::Put,
        1,
        ArtifactS3FailureObservation {
            kind: ArtifactS3FailureKind::Service,
            http_status: Some(412),
            service_code: ArtifactS3ServiceCode::PreconditionFailed,
        },
    ))
}

async fn response_server(
    status: u16,
    response_headers: &'static str,
    max_requests: usize,
) -> (String, Arc<Mutex<Vec<String>>>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&requests);
    let worker = tokio::spawn(async move {
        for _ in 0..max_requests {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut bytes = Vec::new();
            let mut buffer = [0_u8; 2048];
            loop {
                let count = stream.read(&mut buffer).await.unwrap_or(0);
                if count == 0 {
                    break;
                }
                bytes.extend_from_slice(&buffer[..count]);
                if bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            captured
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&bytes).into_owned());
            let reason = match status {
                200 => "OK",
                307 => "Temporary Redirect",
                409 => "Conflict",
                412 => "Precondition Failed",
                503 => "Service Unavailable",
                _ => "Test",
            };
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n{response_headers}\r\n"
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        }
    });
    (format!("http://{address}"), requests, worker)
}

async fn scripted_response_server(
    responses: Vec<Vec<u8>>,
) -> (
    String,
    Arc<Mutex<Vec<Vec<u8>>>>,
    tokio::task::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&requests);
    let worker = tokio::spawn(async move {
        for response in responses {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let mut buffer = [0_u8; 2048];
            let (header_end, content_length) = loop {
                let count = stream.read(&mut buffer).await.unwrap();
                assert!(count > 0);
                bytes.extend_from_slice(&buffer[..count]);
                if let Some(header_end) = bytes
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                    .map(|position| position + 4)
                {
                    let headers = String::from_utf8_lossy(&bytes[..header_end]);
                    let content_length = headers
                        .lines()
                        .find_map(|line| {
                            line.split_once(':').and_then(|(name, value)| {
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().unwrap())
                            })
                        })
                        .unwrap_or(0);
                    break (header_end, content_length);
                }
            };
            while bytes.len() < header_end + content_length {
                let count = stream.read(&mut buffer).await.unwrap();
                assert!(count > 0);
                bytes.extend_from_slice(&buffer[..count]);
            }
            captured.lock().unwrap().push(bytes);
            stream.write_all(&response).await.unwrap();
        }
    });
    (format!("http://{address}"), requests, worker)
}

#[tokio::test]
async fn explicit_endpoint_path_style_region_credentials_and_checksums_reach_wire() {
    let (endpoint, requests, worker) = response_server(200, "", 1).await;
    let client = ArtifactS3Client::new(options(endpoint));
    client
        .sdk()
        .head_bucket()
        .bucket("test-bucket")
        .send()
        .await
        .unwrap();
    worker.await.unwrap();

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert!(request.starts_with("HEAD /test-bucket"));
    assert!(!request.to_ascii_lowercase().contains("host: test-bucket."));
    let authorization = request
        .lines()
        .find(|line| line.to_ascii_lowercase().starts_with("authorization:"))
        .unwrap();
    assert!(authorization.contains(ACCESS_KEY));
    assert!(authorization.contains(&format!("/{REGION}/s3/aws4_request")));
    assert!(!request.contains(SECRET_KEY));
    assert_eq!(client.timeouts().connect, Duration::from_secs(5));
    assert_eq!(client.timeouts().operation_attempt, Duration::from_secs(1));
    assert_eq!(client.timeouts().operation, Duration::from_secs(3));
    assert_eq!(client.timeouts().stream_idle, Duration::from_secs(30));
}

#[tokio::test]
async fn sequential_reader_uses_one_plain_get_without_range_or_business_headers() {
    let body = b"artifact-s3-sequential-read-wire";
    let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes()
        .into_iter()
        .chain(body.iter().copied())
        .collect::<Vec<_>>();
    let (endpoint, requests, worker) = scripted_response_server(vec![response]).await;
    let client = ArtifactS3Client::new(options(endpoint));
    let request_id = RequestRecordId::parse("7f1cc9e5-12f7-45eb-a020-71a0b742fef7").unwrap();
    let logical_key =
        ArtifactObjectKeyV1::for_request(&request_id, ArtifactKindV4::DownstreamResponse);
    let read = client
        .open_sequential_read(
            request_id,
            ArtifactKindV4::DownstreamResponse,
            &logical_key,
            body.len() as u64,
            Instant::now() + Duration::from_secs(3),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    let (mut bridge, completion) = read.into_parts();
    let observed = tokio::task::spawn_blocking(move || {
        let mut observed = Vec::new();
        bridge.read_to_end(&mut observed).unwrap();
        observed
    })
    .await
    .unwrap();
    assert_eq!(observed, body);
    assert_eq!(completion.wait().await, ArtifactS3ReadPumpOutcome::Complete);
    worker.await.unwrap();

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    let request = String::from_utf8_lossy(&requests[0]);
    assert!(request.starts_with("GET /test-bucket/objects/v1/"));
    let lower = request.to_ascii_lowercase();
    for forbidden in [
        "\r\nrange:",
        "\r\nx-amz-acl:",
        "\r\nx-amz-tagging:",
        "\r\nx-amz-meta-",
        "\r\ncontent-encoding:",
        "\r\ncache-control:",
    ] {
        assert!(!lower.contains(forbidden));
    }
}

#[test]
fn sdk_config_contains_the_frozen_timeout_retry_region_and_checksum_policy() {
    let config = build_sdk_config(options("https://s3.test.invalid".to_string()));
    assert_eq!(config.region().unwrap().as_ref(), REGION);
    assert_eq!(
        config.request_checksum_calculation(),
        Some(&RequestChecksumCalculation::WhenRequired)
    );
    assert_eq!(
        config.response_checksum_validation(),
        Some(&ResponseChecksumValidation::WhenRequired)
    );

    let retry = config.retry_config().unwrap();
    assert_eq!(retry.max_attempts(), ARTIFACT_S3_MAX_ATTEMPTS as u32);

    let timeout = config.timeout_config().unwrap();
    assert_eq!(timeout.connect_timeout(), Some(Duration::from_secs(5)));
    assert_eq!(
        timeout.operation_attempt_timeout(),
        Some(Duration::from_secs(1))
    );
    assert_eq!(timeout.operation_timeout(), Some(Duration::from_secs(3)));
}

#[test]
fn sdk_lifecycle_models_normalize_only_disabled_or_pure_prefix_rules() {
    use aws_sdk_s3::types::{ExpirationStatus, LifecycleRule, LifecycleRuleFilter};

    let filtered = LifecycleRule::builder()
        .status(ExpirationStatus::Enabled)
        .filter(LifecycleRuleFilter::builder().prefix("other/").build())
        .build()
        .unwrap();
    assert_eq!(
        normalize_lifecycle_rule(&filtered),
        ArtifactS3LifecycleRule {
            enabled: true,
            filter: ArtifactS3LifecycleFilter::PurePrefix("other/".to_string()),
        }
    );

    let empty_filter = LifecycleRule::builder()
        .status(ExpirationStatus::Enabled)
        .filter(LifecycleRuleFilter::builder().build())
        .build()
        .unwrap();
    assert_eq!(
        normalize_lifecycle_rule(&empty_filter),
        ArtifactS3LifecycleRule {
            enabled: true,
            filter: ArtifactS3LifecycleFilter::Complex,
        }
    );

    let disabled_complex = LifecycleRule::builder()
        .status(ExpirationStatus::Disabled)
        .filter(
            LifecycleRuleFilter::builder()
                .object_size_greater_than(1)
                .build(),
        )
        .build()
        .unwrap();
    assert_eq!(
        normalize_lifecycle_rule(&disabled_complex),
        ArtifactS3LifecycleRule {
            enabled: false,
            filter: ArtifactS3LifecycleFilter::Complex,
        }
    );

    #[expect(
        deprecated,
        reason = "test the read-only compatibility path for legacy S3 Prefix rules"
    )]
    let legacy = LifecycleRule::builder()
        .status(ExpirationStatus::Enabled)
        .prefix("archive/")
        .build()
        .unwrap();
    assert_eq!(
        normalize_lifecycle_rule(&legacy),
        ArtifactS3LifecycleRule {
            enabled: true,
            filter: ArtifactS3LifecycleFilter::PurePrefix("archive/".to_string()),
        }
    );
}

#[tokio::test]
async fn standard_retry_is_exactly_three_but_conflict_and_redirect_are_one_attempt() {
    let (endpoint, requests, worker) = response_server(503, "", 3).await;
    let client = ArtifactS3Client::new(options(endpoint));
    let error = client
        .sdk()
        .head_bucket()
        .bucket("test-bucket")
        .send()
        .await
        .unwrap_err();
    worker.await.unwrap();
    assert_eq!(requests.lock().unwrap().len(), 3);
    let classified =
        ArtifactS3RuntimeError::from_sdk(ArtifactObjectOperation::StartupProbe, 3, &error);
    assert_eq!(
        classified.class,
        ArtifactRuntimeErrorClass::ServiceUnavailable
    );
    assert!(classified.retryable);

    for (status, class) in [
        (409, ArtifactRuntimeErrorClass::Conflict),
        (412, ArtifactRuntimeErrorClass::Conflict),
        (307, ArtifactRuntimeErrorClass::RedirectRejected),
    ] {
        let headers = if status == 307 {
            "Location: http://127.0.0.1:9/must-not-follow\r\n"
        } else {
            ""
        };
        let (endpoint, requests, worker) = response_server(status, headers, 1).await;
        let client = ArtifactS3Client::new(options(endpoint));
        let error = client
            .sdk()
            .head_bucket()
            .bucket("test-bucket")
            .send()
            .await
            .unwrap_err();
        worker.await.unwrap();
        assert_eq!(requests.lock().unwrap().len(), 1);
        let classified = ArtifactS3RuntimeError::from_sdk(ArtifactObjectOperation::Head, 1, &error);
        assert_eq!(classified.class, class);
        assert!(!classified.retryable);
    }
}

#[tokio::test]
async fn operation_timeout_is_bounded_and_classified_without_error_text() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let worker = tokio::spawn(async move {
        let (_stream, _) = listener.accept().await.unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
    });
    let mut input = options(endpoint);
    input.timeouts.operation = Duration::from_secs(1);
    let client = ArtifactS3Client::new(input);
    let error = tokio::time::timeout(
        Duration::from_secs(3),
        client.sdk().head_bucket().bucket("test-bucket").send(),
    )
    .await
    .expect("outer test timeout must exceed the SDK operation timeout")
    .unwrap_err();
    worker.abort();
    let classified = ArtifactS3RuntimeError::from_sdk(ArtifactObjectOperation::Head, 1, &error);
    assert_eq!(classified.class, ArtifactRuntimeErrorClass::Timeout);
    assert!(classified.retryable);
    let safe = format!("{classified:?}");
    assert!(!safe.contains("127.0.0.1"));
    assert!(!safe.contains(SECRET_KEY));
}

#[tokio::test]
async fn probe_body_stream_idle_timeout_is_enforced_after_response_headers() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let worker = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        let mut buffer = [0_u8; 2048];
        while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
            let count = stream.read(&mut buffer).await.unwrap();
            assert!(count > 0);
            bytes.extend_from_slice(&buffer[..count]);
        }
        stream
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    ARTIFACT_S3_PROBE_CONTENT.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
    });
    let mut options = options(endpoint);
    options.namespace = namespace("owned");
    options.timeouts.stream_idle = Duration::from_millis(50);
    let key = options.namespace.probe_key(uuid::Uuid::nil());
    let client = ArtifactS3Client::new(options);
    let error = client.probe_get_object(&key).await.unwrap_err();
    worker.abort();
    assert!(matches!(
        error,
        ArtifactS3StartupError::Runtime(error)
            if error.class == ArtifactRuntimeErrorClass::Timeout
    ));
}

#[tokio::test]
async fn plaintext_on_https_is_classified_as_tls_without_exposing_connector_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("https://{}", listener.local_addr().unwrap());
    let worker = tokio::spawn(async move {
        for _ in 0..ARTIFACT_S3_MAX_ATTEMPTS {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
        }
    });
    let client = ArtifactS3Client::new(options(endpoint));
    let error = client
        .sdk()
        .head_bucket()
        .bucket("test-bucket")
        .send()
        .await
        .unwrap_err();
    worker.abort();
    let classified = ArtifactS3RuntimeError::from_sdk(
        ArtifactObjectOperation::Head,
        ARTIFACT_S3_MAX_ATTEMPTS,
        &error,
    );
    assert_eq!(classified.class, ArtifactRuntimeErrorClass::Tls);
    assert!(!format!("{classified:?}").contains(SECRET_KEY));
}

#[tokio::test]
async fn empty_namespace_is_taken_over_only_by_conditional_marker_create() {
    let transport = FakeNamespaceTransport::scripted(FakeNamespaceState {
        pages: VecDeque::from([page(&[], false, None)]),
        put: Some(Ok(())),
        ..Default::default()
    });
    let status = claim_namespace_with(&transport, &namespace("owned"))
        .await
        .unwrap();
    assert!(status.marker_created);
    assert_eq!(status.observed_objects, 0);
    assert!(status.accepting());
    assert!(!status.observation_degraded());
    let state = transport.0.lock().unwrap();
    assert_eq!(state.put_calls, 1);
    assert_eq!(state.get_calls, 0);
    assert_eq!(state.list_tokens, [None]);
}

#[tokio::test]
async fn sdk_namespace_takeover_sends_exact_prefix_conditional_marker_and_body() {
    let list_body = "<ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Name>test-bucket</Name><Prefix>owned/</Prefix><KeyCount>0</KeyCount><MaxKeys>1000</MaxKeys><IsTruncated>false</IsTruncated></ListBucketResult>";
    let responses = vec![
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{list_body}",
                list_body.len()
            )
            .into_bytes(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        ];
    let (endpoint, requests, worker) = scripted_response_server(responses).await;
    let mut options = options(endpoint);
    options.namespace = namespace("owned");
    let client = ArtifactS3Client::new(options);
    let status = client.claim_namespace().await.unwrap();
    assert!(status.marker_created);
    worker.await.unwrap();

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    let list = String::from_utf8_lossy(&requests[0]);
    assert!(list.starts_with("GET /test-bucket"));
    assert!(list.contains("list-type=2"));
    assert!(list.contains("prefix=owned%2F"));

    let put = &requests[1];
    let header_end = put
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap()
        + 4;
    let headers = String::from_utf8_lossy(&put[..header_end]);
    assert!(headers.starts_with("PUT /test-bucket/owned/.cyder-request-artifact-root-v1"));
    assert!(
        headers
            .lines()
            .any(|line| line.eq_ignore_ascii_case("if-none-match: *"))
    );
    assert!(
        headers
            .lines()
            .any(|line| { line.eq_ignore_ascii_case("content-type: application/octet-stream") })
    );
    assert_eq!(&put[header_end..], ARTIFACT_ROOT_MARKER_CONTENT);
}

#[tokio::test]
async fn finite_put_wire_has_only_the_allowed_business_headers_and_exact_gzip_body() {
    let (endpoint, requests, worker) = scripted_response_server(vec![
        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
    ])
    .await;
    let mut options = options(endpoint);
    options.namespace = namespace("owned");
    let client = ArtifactS3Client::new(options);
    let body = bytes::Bytes::from_static(b"finite artifact body");
    let prepared = ArtifactS3PreparedObject::encode(&body).unwrap();
    let request_id = RequestRecordId::parse("5f1cc9e5-12f7-45eb-a020-71a0b742fef5").unwrap();
    let success = client
        .write_finite(request_id, ArtifactKindV4::DownstreamResponse, &body)
        .await
        .unwrap();
    worker.await.unwrap();
    assert_eq!(
        success.storage_backend,
        crate::domain::request_evidence::ArtifactStorageBackendV4::S3
    );
    assert!(!success.reused_existing);

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    let header_end = request
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap()
        + 4;
    let headers = String::from_utf8_lossy(&request[..header_end]);
    assert!(headers.starts_with(
            "PUT /test-bucket/owned/objects/v1/5f/1c/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/downstream-response.body.gz"
        ));
    assert!(
        headers
            .lines()
            .any(|line| line.eq_ignore_ascii_case("if-none-match: *"))
    );
    assert!(
        headers
            .lines()
            .any(|line| { line.eq_ignore_ascii_case("content-type: application/octet-stream") })
    );
    let lower_headers = headers.to_ascii_lowercase();
    for forbidden in [
        "content-encoding:",
        "cache-control:",
        "x-amz-acl:",
        "x-amz-tagging:",
        "x-amz-meta-",
    ] {
        assert!(!lower_headers.contains(forbidden));
    }
    assert_eq!(&request[header_end..], prepared.bytes().as_ref());
}

#[tokio::test]
async fn finite_conditional_conflict_performs_full_get_and_reuses_only_equal_bytes() {
    let body = bytes::Bytes::from_static(b"idempotent artifact body");
    let prepared = ArtifactS3PreparedObject::encode(&body).unwrap();
    let error_body = "<Error><Code>PreconditionFailed</Code></Error>";
    let put_response = format!(
                "HTTP/1.1 412 Precondition Failed\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{error_body}",
                error_body.len()
            ).into_bytes();
    let mut get_response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                prepared.bytes().len()
            ).into_bytes();
    get_response.extend_from_slice(prepared.bytes());
    let responses = vec![put_response, get_response];
    let (endpoint, requests, worker) = scripted_response_server(responses).await;
    let mut options = options(endpoint);
    options.namespace = namespace("owned");
    let client = ArtifactS3Client::new(options);
    let success = client
        .write_finite(
            RequestRecordId::parse("5f1cc9e5-12f7-45eb-a020-71a0b742fef5").unwrap(),
            ArtifactKindV4::UpstreamRequest,
            &body,
        )
        .await
        .unwrap();
    worker.await.unwrap();
    assert!(success.reused_existing);
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(String::from_utf8_lossy(&requests[0]).starts_with("PUT "));
    assert!(String::from_utf8_lossy(&requests[1]).starts_with("GET "));
}

#[tokio::test]
async fn multipart_wire_is_sequential_and_complete_is_create_only() {
    let create_body = concat!(
        "<InitiateMultipartUploadResult>",
        "<Bucket>test-bucket</Bucket>",
        "<Key>owned/test.body.gz</Key>",
        "<UploadId>private-upload-id</UploadId>",
        "</InitiateMultipartUploadResult>"
    );
    let create_response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{create_body}",
            create_body.len()
        )
        .into_bytes();
    let upload_response =
            b"HTTP/1.1 200 OK\r\nETag: \"private-etag-1\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_vec();
    let complete_body = concat!(
        "<CompleteMultipartUploadResult>",
        "<Bucket>test-bucket</Bucket>",
        "<Key>owned/test.body.gz</Key>",
        "<ETag>\"complete-etag\"</ETag>",
        "</CompleteMultipartUploadResult>"
    );
    let complete_response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{complete_body}",
            complete_body.len()
        )
        .into_bytes();
    let (endpoint, requests, worker) =
        scripted_response_server(vec![create_response, upload_response, complete_response]).await;
    let mut options = options(endpoint);
    options.namespace = namespace("owned");
    let client = ArtifactS3Client::new(options);
    let logical_key = crate::domain::request_evidence::ArtifactObjectKeyV1::for_request(
        &RequestRecordId::parse("5f1cc9e5-12f7-45eb-a020-71a0b742fef5").unwrap(),
        ArtifactKindV4::UpstreamResponse,
    );
    let key = namespace("owned").final_key(&logical_key);
    let upload_id = ArtifactS3MultipartTransport::create_multipart(&client, &key)
        .await
        .unwrap();
    let body = bytes::Bytes::from_static(b"sequential-part-body");
    let etag =
        ArtifactS3MultipartTransport::upload_part(&client, &key, &upload_id, 1, body.clone())
            .await
            .unwrap();
    ArtifactS3MultipartTransport::complete_multipart_if_absent(
        &client,
        &key,
        &upload_id,
        &[ArtifactS3CompletedPart::new(1, etag)],
    )
    .await
    .unwrap();
    worker.await.unwrap();

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    let create = String::from_utf8_lossy(&requests[0]);
    assert!(create.starts_with("POST "));
    assert!(create.contains("uploads"));
    assert!(
        create
            .to_ascii_lowercase()
            .contains("content-type: application/octet-stream")
    );

    let upload = &requests[1];
    let upload_header_end = upload
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap()
        + 4;
    let upload_headers = String::from_utf8_lossy(&upload[..upload_header_end]);
    assert!(upload_headers.starts_with("PUT "));
    assert!(upload_headers.contains("partNumber=1"));
    assert!(upload_headers.contains("uploadId=private-upload-id"));
    assert_eq!(&upload[upload_header_end..], body.as_ref());

    let complete = String::from_utf8_lossy(&requests[2]);
    assert!(complete.starts_with("POST "));
    assert!(complete.contains("uploadId=private-upload-id"));
    assert!(
        complete
            .lines()
            .any(|line| line.eq_ignore_ascii_case("if-none-match: *"))
    );
    assert!(complete.contains("<PartNumber>1</PartNumber>"));
    assert!(complete.contains("<ETag>&quot;private-etag-1&quot;</ETag>"));
    let lower = complete.to_ascii_lowercase();
    for forbidden in [
        "content-encoding:",
        "cache-control:",
        "x-amz-acl:",
        "x-amz-tagging:",
        "x-amz-meta-",
    ] {
        assert!(!lower.contains(forbidden));
    }
}

#[tokio::test]
async fn paginated_valid_marker_preserves_unknown_objects_as_observation_degradation() {
    let prefix = "owned";
    let namespace = namespace(prefix);
    let request_id = crate::domain::request_evidence::RequestRecordId::parse(
        "5f1cc9e5-12f7-45eb-a020-71a0b742fef5",
    )
    .unwrap();
    let final_key = namespace.final_key(
        &crate::domain::request_evidence::ArtifactObjectKeyV1::for_request(
            &request_id,
            crate::domain::request_evidence::ArtifactKindV4::DownstreamRequest,
        ),
    );
    let marker_key = namespace.marker_key();
    let probe_key = namespace.probe_key(uuid::Uuid::nil());
    let transport = FakeNamespaceTransport::scripted(FakeNamespaceState {
        pages: VecDeque::from([
            page(
                &[marker_key.as_str(), final_key.as_str()],
                true,
                Some("page-2"),
            ),
            page(&[probe_key.as_str(), "owned/operator-note"], false, None),
        ]),
        marker: Some(Ok(ARTIFACT_ROOT_MARKER_CONTENT.to_vec())),
        ..Default::default()
    });
    let status = claim_namespace_with(&transport, &namespace).await.unwrap();
    assert!(!status.marker_created);
    assert_eq!(status.observed_objects, 4);
    assert_eq!(status.managed_objects, 1);
    assert_eq!(status.reserved_objects, 1);
    assert_eq!(status.unknown_objects, 1);
    assert!(status.observation_degraded());
    assert!(status.accepting());
    let state = transport.0.lock().unwrap();
    assert_eq!(state.list_tokens, [None, Some("page-2".to_string())]);
    assert_eq!(state.get_calls, 1);
    assert_eq!(state.put_calls, 0);
}

#[tokio::test]
async fn nonempty_namespace_without_marker_and_wrong_marker_are_rejected() {
    let transport = FakeNamespaceTransport::scripted(FakeNamespaceState {
        pages: VecDeque::from([page(&["owned/operator-note"], false, None)]),
        ..Default::default()
    });
    assert_eq!(
        claim_namespace_with(&transport, &namespace("owned"))
            .await
            .unwrap_err(),
        ArtifactS3NamespaceError::MarkerMissingForNonEmptyNamespace
    );

    let transport = FakeNamespaceTransport::scripted(FakeNamespaceState {
        pages: VecDeque::from([page(
            &["owned/.cyder-request-artifact-root-v1"],
            false,
            None,
        )]),
        marker: Some(Ok(b"wrong-marker\n".to_vec())),
        ..Default::default()
    });
    assert_eq!(
        claim_namespace_with(&transport, &namespace("owned"))
            .await
            .unwrap_err(),
        ArtifactS3NamespaceError::MarkerContentInvalid
    );
}

#[tokio::test]
async fn marker_create_race_converges_only_after_full_exact_get() {
    let transport = FakeNamespaceTransport::scripted(FakeNamespaceState {
        pages: VecDeque::from([page(&[], false, None)]),
        marker: Some(Ok(ARTIFACT_ROOT_MARKER_CONTENT.to_vec())),
        put: Some(Err(conflict())),
        ..Default::default()
    });
    let status = claim_namespace_with(&transport, &namespace(""))
        .await
        .unwrap();
    assert!(!status.marker_created);
    assert_eq!(status.observed_objects, 1);
    let state = transport.0.lock().unwrap();
    assert_eq!(state.put_calls, 1);
    assert_eq!(state.get_calls, 1);
}

#[tokio::test]
async fn truncated_list_requires_a_fresh_nonempty_continuation_token() {
    for token in [None, Some(""), Some("same-token")] {
        let initial_token = token.filter(|value| !value.is_empty()).map(str::to_string);
        let pages = if token == Some("same-token") {
            VecDeque::from([
                page(&[], true, Some("same-token")),
                page(&[], true, Some("same-token")),
            ])
        } else {
            VecDeque::from([page(&[], true, token)])
        };
        let transport = FakeNamespaceTransport::scripted(FakeNamespaceState {
            pages,
            ..Default::default()
        });
        let error = claim_namespace_with(&transport, &namespace("owned"))
            .await
            .unwrap_err();
        assert_eq!(error, ArtifactS3NamespaceError::ListResponseInvalid);
        if initial_token.is_some() {
            assert_eq!(transport.0.lock().unwrap().list_tokens.len(), 2);
        }
    }
}

#[test]
fn options_enforce_frozen_timeout_bounds_and_redact_all_locator_and_credentials() {
    let endpoint = "https://s3.secret.internal";
    let mut options = options(endpoint.to_string());
    options.namespace = namespace("secret/prefix");
    let debug = format!("{options:?}");
    for forbidden in [
        endpoint,
        REGION,
        BUCKET,
        "secret/prefix",
        ACCESS_KEY,
        SECRET_KEY,
    ] {
        assert!(!debug.contains(forbidden));
    }
    assert!(debug.contains("<redacted>"));

    let invalid = ArtifactS3ClientOptions::try_new(ArtifactS3ClientOptionsInput {
        endpoint_url: endpoint.to_string(),
        region: REGION.to_string(),
        bucket: BUCKET.to_string(),
        key_prefix: "secret/prefix".to_string(),
        access_key_id: ArtifactS3Secret::new(ACCESS_KEY),
        secret_access_key: ArtifactS3Secret::new(SECRET_KEY),
        connect_timeout_seconds: 0,
        operation_attempt_timeout_seconds: 30,
        operation_timeout_seconds: 20,
        stream_idle_timeout_seconds: 4,
        completion_timeout_seconds: 10,
    });
    assert_eq!(
        invalid.unwrap_err(),
        ArtifactS3ClientOptionsError::ConnectTimeoutOutOfRange
    );
    for error in [
        ArtifactS3ClientOptionsError::Locator(ArtifactS3LocatorError::EndpointInvalid),
        ArtifactS3ClientOptionsError::Locator(ArtifactS3LocatorError::RegionInvalid),
        ArtifactS3ClientOptionsError::Locator(ArtifactS3LocatorError::BucketInvalid),
        ArtifactS3ClientOptionsError::Locator(ArtifactS3LocatorError::KeyPrefixInvalid),
        ArtifactS3ClientOptionsError::CredentialsRequired,
        ArtifactS3ClientOptionsError::ConnectTimeoutOutOfRange,
        ArtifactS3ClientOptionsError::AttemptTimeoutOutOfRange,
        ArtifactS3ClientOptionsError::OperationTimeoutOutOfRange,
        ArtifactS3ClientOptionsError::StreamIdleTimeoutOutOfRange,
        ArtifactS3ClientOptionsError::OperationShorterThanAttempt,
        ArtifactS3ClientOptionsError::OperationExceedsCompletion,
    ] {
        let text = error.to_string();
        assert!(!text.contains(endpoint));
        assert!(!text.contains(ACCESS_KEY));
        assert!(!text.contains(SECRET_KEY));
    }
}
