use super::*;
use crate::{config::SecretEncryptionConfig, service::secret_encryption::SensitiveSecret};
use cyder_database::operations::{NotificationSecrets, StoredNotificationSettings};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpListener,
    sync::oneshot,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    },
};

const KEY: &str = "01234567890123456789012345678901";
const CA: &[u8] = include_bytes!("../../../../tests/fixtures/operations_tls/ca.pem");
const CERT: &[u8] = include_bytes!("../../../../tests/fixtures/operations_tls/server.der");
const PRIVATE_KEY: &[u8] =
    include_bytes!("../../../../tests/fixtures/operations_tls/server-key.der");

#[derive(Debug)]
struct Captured {
    target: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}
struct Fixture {
    address: std::net::SocketAddr,
    captured: Option<oneshot::Receiver<Captured>>,
    hits: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Fixture {
    fn url(&self, tls: bool) -> String {
        format!(
            "{}://127.0.0.1:{}/hook?token=PRIVATE_ENDPOINT_SECRET",
            if tls { "https" } else { "http" },
            self.address.port()
        )
    }
    async fn capture(&mut self) -> Captured {
        tokio::time::timeout(Duration::from_secs(2), self.captured.take().unwrap())
            .await
            .unwrap()
            .unwrap()
    }
}
async fn read_request<S: AsyncRead + Unpin>(stream: &mut S) -> Option<Captured> {
    let mut head = Vec::with_capacity(1024);
    while !head.ends_with(b"\r\n\r\n") {
        let byte = stream.read_u8().await.ok()?;
        head.push(byte);
        if head.len() > 8192 {
            return None;
        }
    }
    let text = std::str::from_utf8(&head).ok()?;
    let mut lines = text.split("\r\n");
    let target = lines.next()?.to_owned();
    let headers: HashMap<_, _> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let length: usize = headers.get("content-length")?.parse().ok()?;
    if length > PAYLOAD_LIMIT_BYTES {
        return None;
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.ok()?;
    Some(Captured {
        target,
        headers,
        body,
    })
}
async fn handle<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    capture: oneshot::Sender<Captured>,
    response: Vec<u8>,
    header_delay: Duration,
    body_delay: Duration,
) {
    let Some(request) = read_request(&mut stream).await else {
        return;
    };
    let _ = capture.send(request);
    tokio::time::sleep(header_delay).await;
    let split = response.windows(4).position(|v| v == b"\r\n\r\n").unwrap() + 4;
    if stream.write_all(&response[..split]).await.is_err() {
        return;
    }
    let _ = stream.flush().await;
    tokio::time::sleep(body_delay).await;
    let _ = stream.write_all(&response[split..]).await;
    let _ = stream.shutdown().await;
}
async fn fixture(
    tls: bool,
    response: Vec<u8>,
    header_delay: Duration,
    body_delay: Duration,
) -> Fixture {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (sender, receiver) = oneshot::channel();
    let hits = Arc::new(AtomicUsize::new(0));
    let owned_hits = hits.clone();
    let task = tokio::spawn(async move {
        let Ok((stream, _)) = listener.accept().await else {
            return;
        };
        owned_hits.fetch_add(1, Ordering::SeqCst);
        if tls {
            let config = rustls::ServerConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(CERT.to_vec())],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(PRIVATE_KEY.to_vec())),
            )
            .unwrap();
            let Ok(stream) = TlsAcceptor::from(Arc::new(config)).accept(stream).await else {
                return;
            };
            handle(stream, sender, response, header_delay, body_delay).await;
        } else {
            handle(stream, sender, response, header_delay, body_delay).await;
        }
    });
    Fixture {
        address,
        captured: Some(receiver),
        hits,
        task,
    }
}
fn response(status: u16, body: &[u8], extra: &str) -> Vec<u8> {
    let mut bytes = format!("HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\nX-Private-Header: PRIVATE_REMOTE_HEADER\r\n{extra}\r\n",body.len()).into_bytes();
    bytes.extend_from_slice(body);
    bytes
}
fn transport(http: bool, trusted: bool) -> WebhookTransport {
    let mut builder = client_builder().https_only(!http);
    if trusted {
        builder = builder.add_root_certificate(reqwest::Certificate::from_pem(CA).unwrap());
    }
    WebhookTransport {
        client: Ok(builder.build().unwrap()),
    }
}
fn crypto() -> SecretEncryptionService {
    let cfg: SecretEncryptionConfig = serde_yaml::from_str(
        "encryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'",
    )
    .unwrap();
    SecretEncryptionService::from_config(&cfg)
}
fn claimed_fixture(
    endpoint: &str,
    crypto: &SecretEncryptionService,
) -> (NotificationClaim, OperationsEvent) {
    let now = chrono::Utc::now().timestamp_millis();
    let event = OperationsEvent::active(
        EventId::new(7).unwrap(),
        EventKey {
            rule: RuleKind::OwnerFailure,
            scope: EventScope::Owner {
                owner: OperationsOwner::DatabaseRuntime,
            },
        },
        EventEvidence {
            affected_count: 2,
            window_start_ms: now,
            window_end_ms: now,
            sample_requests: vec![],
        },
        false,
        now,
    )
    .unwrap();
    let mut settings = NotificationSettings::default();
    settings.webhook = WebhookSettings {
        enabled: true,
        endpoint_configured: true,
        signing_key_configured: true,
    };
    let mut secrets = NotificationSecrets::default();
    for (field, value) in [
        (NotificationSecretField::WebhookUrl, endpoint),
        (NotificationSecretField::WebhookSigningKey, KEY),
    ] {
        secrets.set(
            field,
            Some(
                crypto
                    .encrypt_current(
                        SecretDomain::OperationsNotification(field),
                        &SensitiveSecret::new(value.into()),
                    )
                    .unwrap()
                    .to_stored_envelope(),
            ),
        );
    }
    let mut job = DeliveryJob::new(
        NotificationId::new(9_007_199_254_740_993).unwrap(),
        NotificationDedupKey {
            subject: NotificationSubject::Event {
                id: event.id(),
                version: event.version(),
            },
            phase: NotificationPhase::First,
            destination: NotificationDestination::Webhook {},
            settings_revision: settings.revision,
            sequence: NotificationSequence::new(1).unwrap(),
        },
        now,
    )
    .unwrap();
    let attempt_id = AttemptId::new(8).unwrap();
    assert_eq!(
        job.begin_attempt(
            DispatchContext {
                settings_revision: settings.revision,
                channel_enabled: true,
                event: Some((event.version(), event.lifecycle())),
                silenced: false
            },
            attempt_id,
            now
        )
        .unwrap(),
        DispatchDecision::Started
    );
    (
        NotificationClaim {
            event: Some(event.clone()),
            job,
            attempt_id,
            settings: StoredNotificationSettings {
                settings,
                secrets,
                updated_at_ms: now,
            },
        },
        event,
    )
}
fn assert_safe(result: TransportResult) {
    let text = format!("{result:?} {}", serde_json::to_string(&result).unwrap());
    for secret in [
        "PRIVATE_ENDPOINT_SECRET",
        "PRIVATE_REMOTE_HEADER",
        "PRIVATE_REMOTE_BODY",
        KEY,
        "http://",
        "https://",
        "X-Cyder-Signature",
    ] {
        assert!(!text.contains(secret), "closed result leaked secret");
    }
}

#[test]
fn signature_matches_independent_oracle_and_exact_timestamp_dot_bytes() {
    let bytes = b"{\"message\":\"safe\"}";
    assert_eq!(
        sign(KEY.as_bytes(), "1791124800", bytes),
        "sha256=00ddee6c74464610503e41bdef75d8f26ff53bf1a82f1092ef36c6a7029d4513"
    );
    assert_ne!(
        sign(KEY.as_bytes(), "1791124801", bytes),
        sign(KEY.as_bytes(), "1791124800", bytes)
    );
    assert_ne!(
        sign(KEY.as_bytes(), "1791124800", b"{ \"message\":\"safe\"}"),
        sign(KEY.as_bytes(), "1791124800", bytes)
    );
}
#[test]
fn serialization_has_exact_32k_limit_without_growing_past_the_limit() {
    use super::super::message::bounded_json;
    assert_eq!(
        bounded_json(&"a".repeat(PAYLOAD_LIMIT_BYTES - 2))
            .unwrap()
            .len(),
        PAYLOAD_LIMIT_BYTES
    );
    assert_eq!(
        bounded_json(&"a".repeat(PAYLOAD_LIMIT_BYTES - 1)).unwrap_err(),
        TransportCode::PayloadTooLarge
    );
}
#[test]
fn retry_after_is_closed_bounded_and_only_a_delay() {
    assert_eq!(retry_after("60", 1_700_000_000, 120_000), Some(60_000));
    assert_eq!(
        retry_after("864000000", 1_700_000_000, 90_000),
        Some(90_000)
    );
    assert_eq!(retry_after("0", 1_700_000_000, 90_000), Some(0));
    assert_eq!(retry_after("-1", 1_700_000_000, 90_000), None);
    assert_eq!(
        retry_after("PRIVATE_REMOTE_HEADER", 1_700_000_000, 90_000),
        None
    );
    assert_eq!(
        retry_after("999999999999999999999999999999", 1_700_000_000, 90_000),
        None
    );
    let when = httpdate::fmt_http_date(UNIX_EPOCH + Duration::from_secs(1_700_000_070));
    assert_eq!(retry_after(&when, 1_700_000_000, 120_000), Some(70_000));
}
#[test]
fn body_uses_only_safe_closed_event_fields_and_valid_claim_identity() {
    let crypto = crypto();
    let (mut claim, event) = claimed_fixture("https://127.0.0.1/hook", &crypto);
    let message = NotificationMessage::from_claim(&claim, Some(&event)).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&message.bytes().unwrap()).unwrap();
    assert_eq!(value["notification_id"], "9007199254740993");
    assert_eq!(value["attempt_id"], "8");
    assert_eq!(value["event_id"], "7");
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["event_path"], "/app/operations/events/7");
    assert_eq!(value["console_path"], "/app/operations/events");
    assert!(
        message
            .text()
            .unwrap()
            .ends_with("Console: /app/operations/events/7\n")
    );
    assert_eq!(value["evidence"]["affected_count"], 2);
    for field in [
        "user_id",
        "wallet",
        "body",
        "url",
        "authorization",
        "recipient",
        "upstream_error",
    ] {
        assert!(value.get(field).is_none());
    }
    claim.attempt_id = AttemptId::new(9).unwrap();
    assert_eq!(
        NotificationMessage::from_claim(&claim, Some(&event)).unwrap_err(),
        TransportCode::InvalidClaim
    );
}
#[tokio::test]
async fn trusted_tls_real_claim_sends_signed_fixed_json_without_authentication_headers() {
    let mut server = fixture(
        true,
        response(202, b"PRIVATE_REMOTE_BODY", ""),
        Duration::ZERO,
        Duration::ZERO,
    )
    .await;
    let crypto = crypto();
    let (claim, event) = claimed_fixture(&server.url(true), &crypto);
    let result = transport(false, true)
        .send_claim(
            &claim,
            Some(&event),
            &crypto,
            Instant::now() + Duration::from_secs(15),
        )
        .await;
    assert_eq!(result.outcome, DeliveryOutcome::Accepted);
    assert_eq!(result.http_status, Some(202));
    assert_safe(result);
    let captured = server.capture().await;
    assert!(captured.target.starts_with("POST /hook?"));
    assert_eq!(captured.headers["content-type"], "application/json");
    assert_eq!(captured.headers["accept-encoding"], "identity");
    assert_eq!(
        captured.headers["x-cyder-signature"],
        sign(
            KEY.as_bytes(),
            &captured.headers["x-cyder-timestamp"],
            &captured.body
        )
    );
    assert!(!captured.headers.contains_key("authorization"));
    assert!(!captured.headers.contains_key("proxy-authorization"));
    let decoded: serde_json::Value = serde_json::from_slice(&captured.body).unwrap();
    assert_eq!(decoded["event_id"], "7");
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn untrusted_chain_and_wrong_hostname_fail_without_exposing_url_or_error() {
    let server = fixture(true, response(200, b"", ""), Duration::ZERO, Duration::ZERO).await;
    let crypto = crypto();
    let (claim, event) = claimed_fixture(&server.url(true), &crypto);
    let result = WebhookTransport::new()
        .send_claim(
            &claim,
            Some(&event),
            &crypto,
            Instant::now() + Duration::from_secs(1),
        )
        .await;
    assert_eq!(result.outcome, DeliveryOutcome::Unknown);
    assert_eq!(result.code, TransportCode::ConnectionUncertain);
    assert_safe(result);
    let server = fixture(true, response(200, b"", ""), Duration::ZERO, Duration::ZERO).await;
    let client = client_builder()
        .add_root_certificate(reqwest::Certificate::from_pem(CA).unwrap())
        .resolve("wrong.invalid", server.address)
        .build()
        .unwrap();
    let wrong = WebhookTransport { client: Ok(client) };
    let url = format!(
        "https://wrong.invalid:{}/hook?secret=PRIVATE_ENDPOINT_SECRET",
        server.address.port()
    );
    let (claim, event) = claimed_fixture(&url, &crypto);
    let result = wrong
        .send_claim(
            &claim,
            Some(&event),
            &crypto,
            Instant::now() + Duration::from_secs(1),
        )
        .await;
    assert_eq!(result.outcome, DeliveryOutcome::Unknown);
    assert_eq!(result.code, TransportCode::ConnectionUncertain);
    assert_safe(result);
}
#[tokio::test]
async fn http_statuses_are_classified_and_redirect_targets_are_never_called() {
    if let Ok(endpoint) = std::env::var("CYDER_TEST_OPERATIONS_PROXY_PROBE") {
        let parsed = url::Url::parse(&endpoint).unwrap();
        assert_eq!(parsed.scheme(), "http");
        assert_eq!(parsed.host_str(), Some("127.0.0.1"));
        assert!(parsed.port().is_some());
        let result = transport(true, false)
            .send_bytes(
                &endpoint,
                b"{}",
                KEY.as_bytes(),
                1,
                Instant::now() + Duration::from_secs(1),
                1000,
            )
            .await;
        assert_eq!(result.outcome, DeliveryOutcome::Accepted);
        return;
    }
    let target = fixture(
        false,
        response(200, b"", ""),
        Duration::ZERO,
        Duration::ZERO,
    )
    .await;
    for status in [
        200, 204, 299, 301, 302, 400, 401, 403, 404, 408, 429, 500, 503,
    ] {
        let server = fixture(
            false,
            response(
                status,
                b"PRIVATE_REMOTE_BODY",
                &format!(
                    "Location: {}\r\nRetry-After: 864000000\r\n",
                    target.url(false)
                ),
            ),
            Duration::ZERO,
            Duration::ZERO,
        )
        .await;
        let result = transport(true, false)
            .send_bytes(
                &server.url(false),
                b"{}",
                KEY.as_bytes(),
                1_700_000_000,
                Instant::now() + Duration::from_secs(1),
                90_000,
            )
            .await;
        assert_eq!(
            result.outcome,
            DeliveryOutcome::webhook_status(status).unwrap()
        );
        assert_eq!(result.http_status, Some(status));
        assert_eq!(result.retry_after_ms, (status == 429).then_some(90_000));
        assert_safe(result);
    }
    assert_eq!(
        target.hits.load(Ordering::SeqCst),
        0,
        "redirect must not reach another destination"
    );
}
#[tokio::test]
async fn response_limit_covers_exact_length_chunked_overflow_and_truncated_body() {
    let server = fixture(
        false,
        response(200, &vec![b'x'; RESPONSE_LIMIT_BYTES], ""),
        Duration::ZERO,
        Duration::ZERO,
    )
    .await;
    let result = transport(true, false)
        .send_bytes(
            &server.url(false),
            b"{}",
            KEY.as_bytes(),
            1,
            Instant::now() + Duration::from_secs(1),
            1000,
        )
        .await;
    assert_eq!(result.code, TransportCode::Accepted);
    for status in [200, 503] {
        let server = fixture(
            false,
            response(status, &vec![b'x'; RESPONSE_LIMIT_BYTES + 1], ""),
            Duration::ZERO,
            Duration::ZERO,
        )
        .await;
        let result = transport(true, false)
            .send_bytes(
                &server.url(false),
                b"{}",
                KEY.as_bytes(),
                1,
                Instant::now() + Duration::from_secs(1),
                1000,
            )
            .await;
        assert_eq!(result.code, TransportCode::ResponseTooLarge);
        assert_eq!(
            result.outcome,
            DeliveryOutcome::webhook_status(status).unwrap()
        );
        assert_safe(result);
    }
    let mut raw =
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n2001\r\n"
            .to_vec();
    raw.extend(vec![b'x'; RESPONSE_LIMIT_BYTES + 1]);
    raw.extend_from_slice(b"\r\n0\r\n\r\n");
    let server = fixture(false, raw, Duration::ZERO, Duration::ZERO).await;
    let result = transport(true, false)
        .send_bytes(
            &server.url(false),
            b"{}",
            KEY.as_bytes(),
            1,
            Instant::now() + Duration::from_secs(1),
            1000,
        )
        .await;
    assert_eq!(result.code, TransportCode::ResponseTooLarge);
    assert_eq!(result.outcome, DeliveryOutcome::Accepted);
    let server = fixture(
        false,
        b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nshort".to_vec(),
        Duration::ZERO,
        Duration::ZERO,
    )
    .await;
    let result = transport(true, false)
        .send_bytes(
            &server.url(false),
            b"{}",
            KEY.as_bytes(),
            1,
            Instant::now() + Duration::from_secs(1),
            1000,
        )
        .await;
    assert_eq!(result.code, TransportCode::ResponseReadFailed);
    assert_eq!(result.outcome, DeliveryOutcome::Accepted);
    assert_safe(result);
}
#[tokio::test]
async fn absolute_deadline_retains_known_status_and_does_not_restart_for_body_reads() {
    for (header_delay, body_delay, known) in [
        (Duration::from_millis(200), Duration::ZERO, false),
        (Duration::ZERO, Duration::from_millis(200), true),
    ] {
        let server = fixture(false, response(200, b"slow", ""), header_delay, body_delay).await;
        let began = Instant::now();
        let result = transport(true, false)
            .send_bytes(
                &server.url(false),
                b"{}",
                KEY.as_bytes(),
                1,
                began + Duration::from_millis(60),
                1000,
            )
            .await;
        assert_eq!(result.code, TransportCode::Deadline);
        assert_eq!(
            result.outcome,
            if known {
                DeliveryOutcome::Accepted
            } else {
                DeliveryOutcome::Unknown
            }
        );
        assert_eq!(result.http_status, known.then_some(200));
        assert!(began.elapsed() < Duration::from_millis(180));
        assert_safe(result);
    }
}
#[tokio::test]
async fn oversized_payload_and_invalid_secrets_never_open_a_connection() {
    let server = fixture(true, response(200, b"", ""), Duration::ZERO, Duration::ZERO).await;
    let result = transport(false, true)
        .send_bytes(
            &server.url(true),
            &vec![b'x'; PAYLOAD_LIMIT_BYTES + 1],
            KEY.as_bytes(),
            1,
            Instant::now() + Duration::from_secs(1),
            1000,
        )
        .await;
    assert_eq!(result.code, TransportCode::PayloadTooLarge);
    let crypto = crypto();
    let (mut claim, event) = claimed_fixture(&server.url(true), &crypto);
    claim.settings.secrets.webhook_signing_key = claim.settings.secrets.webhook_url.clone();
    let result = transport(false, true)
        .send_claim(
            &claim,
            Some(&event),
            &crypto,
            Instant::now() + Duration::from_secs(1),
        )
        .await;
    assert_eq!(result.code, TransportCode::SecretUnavailable);
    assert_eq!(server.hits.load(Ordering::SeqCst), 0);
    assert_safe(result);
    let (claim, event) = claimed_fixture(&server.url(false), &crypto);
    let result = transport(false, true)
        .send_claim(
            &claim,
            Some(&event),
            &crypto,
            Instant::now() + Duration::from_secs(1),
        )
        .await;
    assert_eq!(result.code, TransportCode::SecretUnavailable);
    assert_eq!(server.hits.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn retry_keeps_notification_id_but_changes_attempt_id_and_signature() {
    let crypto = crypto();
    let (mut claimed, event) = claimed_fixture("https://127.0.0.1/hook", &crypto);
    let first = NotificationMessage::from_claim(&claimed, Some(&event))
        .unwrap()
        .bytes()
        .unwrap();
    let now = claimed.job.created_at_ms();
    claimed
        .job
        .finish_attempt(claimed.attempt_id, DeliveryOutcome::Unknown, now, 0, None)
        .unwrap();
    claimed.attempt_id = AttemptId::new(9).unwrap();
    claimed
        .job
        .begin_attempt(
            DispatchContext {
                settings_revision: claimed.settings.settings.revision,
                channel_enabled: true,
                event: Some((event.version(), event.lifecycle())),
                silenced: false,
            },
            claimed.attempt_id,
            now + 60_000,
        )
        .unwrap();
    let second = NotificationMessage::from_claim(&claimed, Some(&event))
        .unwrap()
        .bytes()
        .unwrap();
    let a: serde_json::Value = serde_json::from_slice(&first).unwrap();
    let b: serde_json::Value = serde_json::from_slice(&second).unwrap();
    assert_eq!(a["notification_id"], b["notification_id"]);
    assert_ne!(a["attempt_id"], b["attempt_id"]);
    assert_ne!(
        sign(KEY.as_bytes(), "1700000000", &first),
        sign(KEY.as_bytes(), "1700000060", &second)
    );
}
#[tokio::test]
async fn real_tls_attempt_obeys_the_production_fifteen_second_limit() {
    let server = fixture(
        true,
        response(200, b"", ""),
        Duration::from_secs(20),
        Duration::ZERO,
    )
    .await;
    let crypto = crypto();
    let (claim, event) = claimed_fixture(&server.url(true), &crypto);
    let began = Instant::now();
    let result = transport(false, true)
        .send_claim(
            &claim,
            Some(&event),
            &crypto,
            began + Duration::from_secs(60),
        )
        .await;
    assert_eq!(ATTEMPT_DEADLINE_MS, 15_000);
    assert_eq!(result.code, TransportCode::Deadline);
    assert_eq!(result.outcome, DeliveryOutcome::Unknown);
    assert!(began.elapsed() >= Duration::from_secs(14));
    assert!(began.elapsed() < Duration::from_secs(17));
    assert_safe(result);
}

#[tokio::test]
async fn proxy_environment_is_ignored_in_an_isolated_test_process() {
    let target = fixture(
        false,
        response(200, b"", ""),
        Duration::ZERO,
        Duration::ZERO,
    )
    .await;
    let proxy = fixture(
        false,
        response(407, b"", ""),
        Duration::ZERO,
        Duration::ZERO,
    )
    .await;
    let endpoint = target.url(false);
    let proxy_url = proxy.url(false);
    let output = tokio::task::spawn_blocking(move || {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command.args(["--exact","service::operations::webhook::tests::http_statuses_are_classified_and_redirect_targets_are_never_called","--nocapture"])
            .env("CYDER_TEST_OPERATIONS_PROXY_PROBE",endpoint).env("NO_PROXY","").env("no_proxy","");
        for key in ["HTTP_PROXY","HTTPS_PROXY","ALL_PROXY","http_proxy","https_proxy","all_proxy"] { command.env(key,&proxy_url); }
        command.output().unwrap()
    }).await.unwrap();
    assert!(
        output.status.success(),
        "isolated proxy fixture failed: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(target.hits.load(Ordering::SeqCst), 1);
    assert_eq!(proxy.hits.load(Ordering::SeqCst), 0);
}
#[test]
fn safe_scope_identifiers_and_fixed_test_payload_preserve_identity() {
    let crypto = crypto();
    let (mut claimed, event) = claimed_fixture("https://127.0.0.1/hook", &crypto);
    let scoped = OperationsEvent::active(
        event.id(),
        EventKey {
            rule: RuleKind::CredentialAuthentication,
            scope: EventScope::Credential {
                credential_id: 9_007_199_254_740_993,
            },
        },
        event.evidence().clone(),
        false,
        event.occurred_at_ms(),
    )
    .unwrap();
    let value: serde_json::Value = serde_json::from_slice(
        &NotificationMessage::from_claim(&claimed, Some(&scoped))
            .unwrap()
            .bytes()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(value["scope"]["credential_id"], "9007199254740993");
    let now = claimed.job.created_at_ms();
    let mut job = DeliveryJob::new(
        claimed.job.id(),
        NotificationDedupKey {
            subject: NotificationSubject::Test {},
            phase: NotificationPhase::Test,
            destination: NotificationDestination::Webhook {},
            settings_revision: claimed.settings.settings.revision,
            sequence: NotificationSequence::new(1).unwrap(),
        },
        now,
    )
    .unwrap();
    job.begin_attempt(
        DispatchContext {
            settings_revision: claimed.settings.settings.revision,
            channel_enabled: true,
            event: None,
            silenced: false,
        },
        claimed.attempt_id,
        now,
    )
    .unwrap();
    claimed.job = job;
    let message = NotificationMessage::from_claim(&claimed, None).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&message.bytes().unwrap()).unwrap();
    assert_eq!(value["console_path"], "/app/operations/events");
    assert!(value["event_path"].is_null());
    assert!(
        message
            .text()
            .unwrap()
            .ends_with("Console: /app/operations/events\n")
    );
    assert_eq!(value["test"], true);
    assert_eq!(value["phase"], "TEST");
    assert!(value["event_id"].is_null());
    assert!(value["scope"].is_null());
    assert!(value["evidence"].is_null());
}

#[tokio::test]
async fn already_expired_deadline_does_not_start_network_io() {
    let server = fixture(
        false,
        response(200, b"", ""),
        Duration::ZERO,
        Duration::ZERO,
    )
    .await;
    let result = transport(true, false)
        .send_bytes(
            &server.url(false),
            b"{}",
            KEY.as_bytes(),
            1,
            Instant::now() - Duration::from_millis(1),
            1000,
        )
        .await;
    assert_eq!(result.code, TransportCode::Deadline);
    assert_eq!(result.outcome, DeliveryOutcome::Unknown);
    assert_eq!(server.hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn unavailable_client_is_degraded_without_network_or_secret_access() {
    let server = fixture(true, response(200, b"", ""), Duration::ZERO, Duration::ZERO).await;
    let crypto = crypto();
    let (claimed, event) = claimed_fixture(&server.url(true), &crypto);
    let unavailable = WebhookTransport {
        client: Err(WebhookClientError),
    };
    assert!(!unavailable.is_available());
    crypto.reset_decrypt_call_count();
    let result = unavailable
        .send_claim(
            &claimed,
            Some(&event),
            &crypto,
            Instant::now() + Duration::from_secs(1),
        )
        .await;
    assert_eq!(result.code, TransportCode::TransportUnavailable);
    assert_eq!(result.outcome, DeliveryOutcome::Retryable);
    assert_eq!(crypto.decrypt_call_count(), 0);
    assert_eq!(server.hits.load(Ordering::SeqCst), 0);
    assert_safe(result);
    assert!(WebhookTransport::new().is_available());
}
