use super::*;
use crate::{
    config::SecretEncryptionConfig,
    service::operations::{
        settings::NotificationSettingsUpdate,
        tests::{actor, database, postgres_database},
    },
};
use cyder_database::{TestDatabase, operations::*};
use cyder_domain::user::{UserOperation, UserRole};
use std::sync::{
    Mutex as StdMutex,
    atomic::{AtomicI64, AtomicUsize},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::Notify,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    },
};
#[path = "../../../../tests/fixtures/operations_smtp/mod.rs"]
mod relay;
const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const SIGNING: &str = "PRIVATE_SIGNING_KEY_012345678901234567890123456789";
struct Clock(AtomicI64);
impl Clock {
    fn new() -> Arc<Self> {
        Arc::new(Self(AtomicI64::new(chrono::Utc::now().timestamp_millis())))
    }
    fn set(&self, now: i64) {
        self.0.store(now, Ordering::SeqCst);
    }
}
impl DeliveryClock for Clock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}
struct WebRelay {
    port: u16,
    hits: Arc<AtomicUsize>,
    closed: Arc<AtomicUsize>,
    messages: Arc<StdMutex<Vec<serde_json::Value>>>,
    release: Arc<Notify>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for WebRelay {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl WebRelay {
    fn url(&self) -> String {
        format!(
            "https://127.0.0.1:{}/PRIVATE_PATH?secret=PRIVATE_URL_SECRET",
            self.port
        )
    }
    async fn start(statuses: Vec<u16>, gated: bool, retry_after: Option<u64>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let closed = Arc::new(AtomicUsize::new(0));
        let messages = Arc::new(StdMutex::new(Vec::new()));
        let release = Arc::new(Notify::new());
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(
                include_bytes!("../../../../tests/fixtures/operations_tls/server.der").to_vec(),
            )],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
                include_bytes!("../../../../tests/fixtures/operations_tls/server-key.der").to_vec(),
            )),
        )
        .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let count = hits.clone();
        let done = closed.clone();
        let records = messages.clone();
        let gate = release.clone();
        let task = tokio::spawn(async move {
            let mut jobs = JoinSet::new();
            loop {
                tokio::select! {
                    socket = listener.accept() => {
                        let Ok((socket, _)) = socket else { break; };
                        let acceptor = acceptor.clone(); let count = count.clone(); let done = done.clone(); let records = records.clone(); let gate = gate.clone(); let statuses = statuses.clone();
                        jobs.spawn(async move {
                            let Ok(mut stream) = acceptor.accept(socket).await else { return; };
                            let mut head = Vec::new();
                            while !head.ends_with(b"\r\n\r\n") {
                                let Ok(byte) = stream.read_u8().await else { return; };
                                head.push(byte); if head.len() > 8192 { return; }
                            }
                            let text = String::from_utf8(head).unwrap();
                            let length = text.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap();
                            assert!(length <= PAYLOAD_LIMIT_BYTES);
                            let mut bytes = vec![0; length]; if stream.read_exact(&mut bytes).await.is_err() { return; }
                            let message: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                            records.lock().unwrap().push(message);
                            let index = count.fetch_add(1, Ordering::SeqCst);
                            if gated {
                                tokio::select! {
                                    _ = gate.notified() => {}
                                    _ = stream.read_u8() => { done.fetch_add(1, Ordering::SeqCst); return; }
                                }
                            }
                            let status = *statuses.get(index).unwrap_or_else(|| statuses.last().unwrap());
                            if status == 0 { return; }
                            let retry = retry_after.map(|value| format!("Retry-After: {value}\r\n")).unwrap_or_default();
                            let response = format!("HTTP/1.1 {status} fixture\r\n{retry}Content-Length: 0\r\nConnection: close\r\n\r\n");
                            let _ = stream.write_all(response.as_bytes()).await;
                            let _ = stream.shutdown().await;
                        });
                    }
                    _ = jobs.join_next(), if !jobs.is_empty() => {}
                }
            }
        });
        Self {
            port,
            hits,
            closed,
            messages,
            release,
            task,
        }
    }
}
fn crypto() -> Arc<SecretEncryptionService> {
    Arc::new(SecretEncryptionService::from_config(
        &serde_yaml::from_str::<SecretEncryptionConfig>(&format!("encryption_key: '{KEY}'"))
            .unwrap(),
    ))
}
async fn configure(
    db: &TestDatabase,
    web: &WebRelay,
    smtp: Option<u16>,
    revision: i64,
    enabled: bool,
) -> SettingsRevision {
    let smtp = smtp.map(|port| serde_json::json!({"enabled":enabled,"host":"127.0.0.1","port":port,"security":"SMTPS","sender":"ops@example.invalid","recipients":["first@example.invalid"]}));
    let request: NotificationSettingsUpdate = serde_json::from_value(serde_json::json!({
        "expected_revision":revision,"webhook_enabled":enabled,"smtp":smtp,"rules":[],
        "webhook_url":{"action":"REPLACE","value":web.url()},"webhook_signing_key":{"action":"REPLACE","value":SIGNING},
        "smtp_username": if smtp.is_some() { serde_json::json!({"action":"REPLACE","value":"PRIVATE_SMTP_USER"}) } else {serde_json::json!({"action":"CLEAR"})},
        "smtp_password": if smtp.is_some() { serde_json::json!({"action":"REPLACE","value":"PRIVATE_SMTP_PASSWORD"}) } else {serde_json::json!({"action":"CLEAR"})}
    })).unwrap();
    let audit = Arc::new(crate::service::operation_audit::OperationAuditService::new(
        db.runtime(),
    ));
    let service = super::super::OperationsSettingsService::new(db.runtime(), crypto(), audit);
    service
        .save(
            &actor(UserRole::Admin, UserOperation::SystemGovernance),
            request,
        )
        .await
        .unwrap()
        .revision
}
fn service(db: &TestDatabase, clock: &Arc<Clock>) -> OperationsDeliveryService {
    let mut service = OperationsDeliveryService::new(
        db.runtime(),
        crypto(),
        Arc::new(WebhookTransport::with_test_ca(relay::CA)),
        Arc::new(SmtpTransport::with_test_ca(relay::CA)),
    );
    service.dependencies.clock = clock.clone();
    service
}
async fn admit(
    db: &TestDatabase,
    revision: SettingsRevision,
    id: i64,
    destination: NotificationDestination,
    now: i64,
) -> NotificationId {
    let id = NotificationId::new(id).unwrap();
    assert_eq!(
        OperationsRepository::admit(
            &db.runtime(),
            NotificationRequest {
                id,
                key: NotificationDedupKey {
                    subject: NotificationSubject::Test {},
                    phase: NotificationPhase::Test,
                    destination,
                    settings_revision: revision,
                    sequence: NotificationSequence::new(id.get()).unwrap()
                }
            },
            now
        )
        .await
        .unwrap(),
        AdmissionDecision::Queued
    );
    id
}
async fn wait_hits(web: &WebRelay, count: usize) {
    tokio::time::timeout(Duration::from_secs(3), async {
        while web.hits.load(Ordering::SeqCst) < count {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
async fn settled(service: &OperationsDeliveryService) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if service
                .state
                .lock()
                .await
                .slots
                .iter()
                .all(|slot| !slot.active())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
async fn job(db: &TestDatabase, id: NotificationId) -> DeliveryJob {
    OperationsRepository::job(&db.runtime(), id).await.unwrap()
}
async fn attempts(db: &TestDatabase, id: NotificationId) -> Vec<StoredNotificationAttempt> {
    OperationsRepository::attempts(&db.runtime(), id)
        .await
        .unwrap()
}
async fn close(service: &OperationsDeliveryService, db: &TestDatabase) {
    service.stop_claims().await;
    assert!(
        service
            .cancel_and_join_until(Instant::now() + Duration::from_secs(3))
            .await
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn real_webhook_and_smtp_persist_independent_closed_results() {
    channels(database("delivery-channels.sqlite").await).await;
}
async fn channels(db: TestDatabase) {
    let web = WebRelay::start(vec![503], false, None).await;
    let smtp = relay::start(relay::Behavior::accepted(relay::Security::Smtps)).await;
    let clock = Clock::new();
    let revision = configure(&db, &web, Some(smtp.port), 1, true).await;
    let http = admit(
        &db,
        revision,
        40,
        NotificationDestination::Webhook {},
        clock.now_ms(),
    )
    .await;
    let email = admit(
        &db,
        revision,
        41,
        NotificationDestination::Smtp {
            recipient: OperationsMailbox::parse("first@example.invalid").unwrap(),
        },
        clock.now_ms(),
    )
    .await;
    let sender = service(&db, &clock);
    assert_eq!(sender.tick().await.started, 4);
    settled(&sender).await;
    assert_eq!(job(&db, http).await.state(), DeliveryState::RetryPending);
    assert_eq!(job(&db, email).await.state(), DeliveryState::Accepted);
    let http_attempts = attempts(&db, http).await;
    let smtp_attempts = attempts(&db, email).await;
    assert_eq!(http_attempts[0].result.unwrap().http_status, Some(503));
    assert_eq!(smtp_attempts[0].result.unwrap().smtp_status, Some(250));
    let safe = format!("{http_attempts:?}{smtp_attempts:?}");
    for secret in ["PRIVATE_", "127.0.0.1", "example.invalid", SIGNING] {
        assert!(!safe.contains(secret));
    }
    assert!(
        smtp.observed.lock().unwrap().messages[0]
            .windows(b"Message-ID: <cyder-notification-41@cyder.invalid>".len())
            .any(|v| v == b"Message-ID: <cyder-notification-41@cyder.invalid>")
    );
    close(&sender, &db).await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_database_refactor_phase2_test"]
async fn postgres17_real_channels_persist_independent_results() {
    channels(postgres_database().await).await;
}
#[tokio::test]
async fn four_actual_owners_survive_caller_drop_and_config_change_preserves_inflight() {
    let db = database("delivery-four.sqlite").await;
    let web = WebRelay::start(vec![200], true, None).await;
    let clock = Clock::new();
    let revision = configure(&db, &web, None, 1, true).await;
    let mut ids = Vec::new();
    for id in 100..109 {
        ids.push(
            admit(
                &db,
                revision,
                id,
                NotificationDestination::Webhook {},
                clock.now_ms(),
            )
            .await,
        );
    }
    let sender = Arc::new(service(&db, &clock));
    let caller = tokio::spawn({
        let sender = sender.clone();
        async move { sender.tick().await }
    });
    assert_eq!(caller.await.unwrap().started, 4);
    wait_hits(&web, 4).await;
    for _ in 0..20 {
        let receipt = sender.tick().await;
        assert_eq!(receipt.active, 4);
        assert_eq!(receipt.started, 0);
    }
    assert_eq!(
        OperationsRepository::queue(&db.runtime())
            .await
            .unwrap()
            .dispatching,
        4
    );
    configure(&db, &web, None, revision.get(), false).await;
    web.release.notify_waiters();
    settled(&sender).await;
    assert_eq!(web.hits.load(Ordering::SeqCst), 4);
    let mut states = Vec::new();
    for id in ids {
        states.push(job(&db, id).await.state());
    }
    assert_eq!(
        states
            .iter()
            .filter(|&&v| v == DeliveryState::Accepted)
            .count(),
        4
    );
    assert_eq!(
        states
            .iter()
            .filter(|&&v| v == DeliveryState::Superseded)
            .count(),
        5
    );
    close(&sender, &db).await;
}
#[tokio::test]
async fn retries_are_due_bounded_stable_and_stop_after_five_real_attempts() {
    let db = database("delivery-retries.sqlite").await;
    let web = WebRelay::start(vec![503, 429, 503, 503, 503], false, Some(900)).await;
    let clock = Clock::new();
    let revision = configure(&db, &web, None, 1, true).await;
    let id = admit(
        &db,
        revision,
        50,
        NotificationDestination::Webhook {},
        clock.now_ms(),
    )
    .await;
    let sender = service(&db, &clock);
    for index in 0..5 {
        sender.tick().await;
        settled(&sender).await;
        let current = job(&db, id).await;
        assert_eq!(current.attempt_count(), index + 1);
        let records = attempts(&db, id).await;
        let result = records.last().unwrap().result.unwrap();
        if index < 4 {
            assert_eq!(current.state(), DeliveryState::RetryPending);
            let delay = current.next_attempt_ms() - clock.now_ms();
            let base = [60_000, 300_000, 900_000, 3_600_000][index as usize];
            if index == 1 {
                assert_eq!(result.retry_after_ms, Some(900_000));
                assert!(delay >= 900_000);
            } else {
                assert!((base - base / 5..=base + base / 5).contains(&delay));
            }
            clock.set(current.next_attempt_ms() - 1);
            sender.tick().await;
            settled(&sender).await;
            assert_eq!(web.hits.load(Ordering::SeqCst), usize::from(index) + 1);
            clock.set(current.next_attempt_ms());
        } else {
            assert_eq!(current.state(), DeliveryState::Failed);
        }
    }
    let messages = web.messages.lock().unwrap();
    assert_eq!(messages.len(), 5);
    assert!(messages.iter().all(|m| m["notification_id"] == "50"));
    let ids: std::collections::HashSet<_> = messages
        .iter()
        .map(|m| m["attempt_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids.len(), 5);
    drop(messages);
    sender.tick().await;
    settled(&sender).await;
    assert_eq!(web.hits.load(Ordering::SeqCst), 5);
    close(&sender, &db).await;
}
#[tokio::test]
async fn expired_claim_restart_records_unknown_then_retries_the_same_notification() {
    restart(database("delivery-restart.sqlite").await).await;
}
async fn restart(db: TestDatabase) {
    let web = WebRelay::start(vec![200], false, None).await;
    let clock = Clock::new();
    let revision = configure(&db, &web, None, 1, true).await;
    let id = admit(
        &db,
        revision,
        60,
        NotificationDestination::Webhook {},
        clock.now_ms(),
    )
    .await;
    let first =
        OperationsRepository::claim(&db.runtime(), AttemptId::new(70).unwrap(), clock.now_ms())
            .await
            .unwrap()
            .unwrap();
    assert_eq!(first.job.id(), id);
    clock.set(first.job.attempt_deadline_ms().unwrap());
    let restarted = service(&db, &clock);
    restarted.tick().await;
    settled(&restarted).await;
    let after = job(&db, id).await;
    assert_eq!(after.state(), DeliveryState::RetryPending);
    assert_eq!(after.attempt_count(), 1);
    assert_eq!(web.hits.load(Ordering::SeqCst), 0);
    assert_eq!(
        attempts(&db, id).await[0].result.unwrap().code,
        DeliveryCode::LeaseExpired
    );
    clock.set(after.next_attempt_ms());
    restarted.tick().await;
    settled(&restarted).await;
    assert_eq!(job(&db, id).await.state(), DeliveryState::Accepted);
    assert_eq!(job(&db, id).await.attempt_count(), 2);
    assert_eq!(
        attempts(&db, id).await[0].result.unwrap().outcome,
        DeliveryOutcome::Unknown
    );
    close(&restarted, &db).await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_database_refactor_phase2_test"]
async fn postgres17_expired_lease_restart_uses_finite_retry() {
    restart(postgres_database().await).await;
}
#[tokio::test]
async fn stopped_claims_and_cancellation_join_real_sockets_and_leave_recoverable_leases() {
    let db = database("delivery-stop.sqlite").await;
    let web = WebRelay::start(vec![200], true, None).await;
    let clock = Clock::new();
    let revision = configure(&db, &web, None, 1, true).await;
    let id = admit(
        &db,
        revision,
        80,
        NotificationDestination::Webhook {},
        clock.now_ms(),
    )
    .await;
    let sender = service(&db, &clock);
    sender.tick().await;
    wait_hits(&web, 1).await;
    sender.stop_claims().await;
    assert!(sender.tick().await.stopped);
    assert!(
        sender
            .cancel_and_join_until(Instant::now() + Duration::from_secs(2))
            .await
    );
    tokio::time::timeout(Duration::from_secs(2), async {
        while web.closed.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(job(&db, id).await.state(), DeliveryState::Dispatching);
    assert_eq!(attempts(&db, id).await[0].result, None);
    assert_eq!(sender.tick().await.started, 0);
    assert_eq!(web.hits.load(Ordering::SeqCst), 1);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn unavailable_database_never_uses_saved_credentials_or_recursively_enqueues() {
    let db = database("delivery-db-down.sqlite").await;
    let web = WebRelay::start(vec![200], false, None).await;
    let clock = Clock::new();
    let revision = configure(&db, &web, None, 1, true).await;
    admit(
        &db,
        revision,
        90,
        NotificationDestination::Webhook {},
        clock.now_ms(),
    )
    .await;
    let sender = service(&db, &clock);
    db.runtime().close_and_drain().await;
    sender.tick().await;
    settled(&sender).await;
    sender.stop_claims().await;
    let receipt = sender.tick().await;
    assert_eq!(receipt.active, 0);
    assert_eq!(
        receipt.storage_failures, 1,
        "one read probe fails without spawning claims"
    );
    assert_eq!(receipt.started, 0);
    assert!(!receipt.healthy_idle);
    assert_eq!(web.hits.load(Ordering::SeqCst), 0);
    assert!(
        sender
            .cancel_and_join_until(Instant::now() + Duration::from_secs(1))
            .await
    );
}
#[tokio::test]
async fn a_canceled_database_caller_retains_the_real_backend_slot_until_cleanup() {
    let db = database("delivery-db-owner.sqlite").await;
    let clock = Clock::new();
    let sender = service(&db, &clock);
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let budget = OperationsReadBudget::default();
    let caller = tokio::spawn({
        let runtime = db.runtime();
        let budget = budget.clone();
        let started = started.clone();
        let release = release.clone();
        async move {
            OperationsEvidenceRepository::read_ownership_probe(&runtime, budget, started, release)
                .await
        }
    });
    started.notified().await;
    caller.abort();
    let _ = caller.await;
    sender.state.lock().await.slots.push(Slot {
        claim: budget.clone(),
        finish: Arc::new(std::sync::Mutex::new(None)),
        finished: Arc::new(AtomicBool::new(true)),
    });
    sender.stop_claims().await;
    assert_eq!(sender.tick().await.active, 1);
    assert!(
        !sender
            .cancel_and_join_until(Instant::now() + Duration::from_millis(50))
            .await
    );
    release.notify_one();
    assert!(
        sender
            .cancel_and_join_until(Instant::now() + Duration::from_secs(2))
            .await
    );
    assert!(!budget.has_active_reads());
    db.runtime().close_and_drain().await;
}
#[test]
fn jitter_uses_only_the_four_bounded_delays() {
    for count in 1..=5 {
        for id in 1..2000 {
            let jitter = retry_jitter(AttemptId::new(id).unwrap(), count);
            if count == 5 {
                assert_eq!(jitter, 0);
            } else {
                let delay = [60_000, 300_000, 900_000, 3_600_000][usize::from(count - 1)];
                assert!((-delay / 5..=delay / 5).contains(&jitter));
            }
        }
    }
}

#[tokio::test]
async fn recovery_after_claim_keeps_the_admitted_event_snapshot_and_result() {
    let db = database("delivery-event-race.sqlite").await;
    let web = WebRelay::start(vec![200], true, None).await;
    let clock = Clock::new();
    let revision = configure(&db, &web, None, 1, true).await;
    let now = clock.now_ms();
    let mut event = OperationsEvent::active(
        EventId::new(7).unwrap(),
        EventKey {
            rule: RuleKind::OwnerFailure,
            scope: EventScope::Owner {
                owner: OperationsOwner::DatabaseRuntime,
            },
        },
        EventEvidence {
            affected_count: 1,
            window_start_ms: now,
            window_end_ms: now,
            sample_requests: vec![],
        },
        false,
        now,
    )
    .unwrap();
    let id = NotificationId::new(20).unwrap();
    OperationsRepository::apply_event(
        &db.runtime(),
        event.clone(),
        None,
        vec![NotificationRequest {
            id,
            key: NotificationDedupKey {
                subject: NotificationSubject::Event {
                    id: event.id(),
                    version: event.version(),
                },
                phase: NotificationPhase::First,
                destination: NotificationDestination::Webhook {},
                settings_revision: revision,
                sequence: NotificationSequence::new(1).unwrap(),
            },
        }],
        None,
        now,
    )
    .await
    .unwrap();
    let sender = service(&db, &clock);
    sender.tick().await;
    wait_hits(&web, 1).await;
    event
        .observe(
            RuleEvaluation {
                verdict: RuleVerdict::Healthy,
                observation: ObservationState::Fresh,
                trigger_hold_ms: 0,
                recovery_hold_ms: 0,
                permanent_gap: false,
            },
            Some(event.evidence().clone()),
            now + 1,
        )
        .unwrap();
    OperationsRepository::apply_event(&db.runtime(), event.clone(), Some(1), vec![], None, now + 1)
        .await
        .unwrap();
    assert_eq!(event.lifecycle(), EventLifecycle::Recovered);
    web.release.notify_waiters();
    settled(&sender).await;
    assert_eq!(job(&db, id).await.state(), DeliveryState::Accepted);
    assert_eq!(web.messages.lock().unwrap()[0]["lifecycle"], "ACTIVE");
    assert_eq!(web.messages.lock().unwrap()[0]["event_version"], 1);
    close(&sender, &db).await;
}

#[tokio::test]
async fn cancellation_before_first_poll_releases_all_four_owned_slots() {
    let db = database("delivery-cancel-unpolled.sqlite").await;
    let clock = Clock::new();
    let web = WebRelay::start(vec![200], true, None).await;
    let revision = configure(&db, &web, None, 1, true).await;
    admit(
        &db,
        revision,
        900,
        NotificationDestination::Webhook {},
        clock.now_ms(),
    )
    .await;
    let sender = service(&db, &clock);
    assert_eq!(sender.tick().await.started, 4);
    assert!(
        sender
            .cancel_and_join_until(Instant::now() + Duration::from_secs(2))
            .await
    );
    assert_eq!(sender.tick().await.active, 0);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn idle_probe_recovers_owner_health_without_claims_and_discovers_new_work() {
    let db = database("delivery-idle.sqlite").await;
    let clock = Clock::new();
    let sender = service(&db, &clock);
    sender.state.lock().await.storage_failures = 1;
    for _ in 0..3 {
        let receipt = sender.tick().await;
        assert!(receipt.healthy_idle);
        assert_eq!(receipt.started, 0);
        assert_eq!(receipt.storage_failures, 1);
    }
    let web = WebRelay::start(vec![503], false, None).await;
    let revision = configure(&db, &web, None, 1, true).await;
    admit(
        &db,
        revision,
        901,
        NotificationDestination::Webhook {},
        clock.now_ms(),
    )
    .await;
    assert_eq!(sender.tick().await.started, SENDER_LIMIT);
    settled(&sender).await;
    let receipt = sender.tick().await;
    assert_eq!(receipt.completed, 1);
    assert_eq!(receipt.delivery_failures, 1);
    assert_eq!(
        receipt.storage_failures, 1,
        "remote rejection is not an owner failure"
    );
    assert!(
        receipt.healthy_idle,
        "future retry does not occupy an idle owner"
    );
    close(&sender, &db).await;
}
