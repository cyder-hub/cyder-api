use super::*;
use crate::{config::SecretEncryptionConfig, service::secret_encryption::SensitiveSecret};
use cyder_database::operations::{NotificationSecrets, StoredNotificationSettings};
use std::sync::atomic::Ordering;
#[path = "../../../../tests/fixtures/operations_smtp/mod.rs"]
mod relay;
use relay::{Behavior, Security};
const USER: &str = "PRIVATE_SMTP_USER";
const PASSWORD: &str = "PRIVATE_SMTP_PASSWORD";
fn crypto() -> SecretEncryptionService {
    let cfg: SecretEncryptionConfig = serde_yaml::from_str(
        "encryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'",
    )
    .unwrap();
    SecretEncryptionService::from_config(&cfg)
}
fn claimed(
    port: u16,
    security: SmtpSecurity,
    recipient: &str,
    id: i64,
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
    let smtp = SmtpSettings {
        enabled: true,
        host: "127.0.0.1".into(),
        port,
        security,
        username_configured: true,
        password_configured: true,
        sender: OperationsMailbox::parse("ops@example.invalid").unwrap(),
        recipients: vec![
            OperationsMailbox::parse("first@example.invalid").unwrap(),
            OperationsMailbox::parse("second@example.invalid").unwrap(),
        ],
    };
    let settings = NotificationSettings {
        smtp: Some(smtp),
        ..Default::default()
    };
    let mut secrets = NotificationSecrets::default();
    for (field, value) in [
        (NotificationSecretField::SmtpUsername, USER),
        (NotificationSecretField::SmtpPassword, PASSWORD),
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
        NotificationId::new(id).unwrap(),
        NotificationDedupKey {
            subject: NotificationSubject::Event {
                id: event.id(),
                version: event.version(),
            },
            phase: NotificationPhase::First,
            destination: NotificationDestination::Smtp {
                recipient: OperationsMailbox::parse(recipient).unwrap(),
            },
            settings_revision: settings.revision,
            sequence: NotificationSequence::new(1).unwrap(),
        },
        now,
    )
    .unwrap();
    let attempt_id = AttemptId::new(9).unwrap();
    job.begin_attempt(
        DispatchContext {
            settings_revision: settings.revision,
            channel_enabled: true,
            event: Some((event.version(), event.lifecycle())),
            silenced: false,
        },
        attempt_id,
        now,
    )
    .unwrap();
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
fn trusted(domain: &str) -> TlsParameters {
    TlsParameters::builder(domain.into())
        .add_root_certificate(
            lettre::transport::smtp::client::Certificate::from_pem(relay::CA).unwrap(),
        )
        .build_rustls()
        .unwrap()
}
async fn send(
    claim: &NotificationClaim,
    event: &OperationsEvent,
    crypto: &SecretEncryptionService,
    deadline: Instant,
) -> TransportResult {
    SmtpTransport::new()
        .send_prepared(
            prepare(claim, Some(event), crypto).unwrap(),
            trusted("127.0.0.1"),
            deadline,
        )
        .await
}
fn safe(result: TransportResult) {
    let text = format!("{result:?} {}", serde_json::to_string(&result).unwrap());
    for value in [
        USER,
        PASSWORD,
        "PRIVATE_REMOTE_",
        "127.0.0.1",
        "first@example.invalid",
        "AUTH",
        "smtp://",
    ] {
        assert!(!text.contains(value), "unsafe transport summary");
    }
    assert!(result.http_status.is_none());
}
#[tokio::test]
async fn smtps_and_required_starttls_accept_only_encrypted_auth_and_one_mailbox() {
    for (mode, security) in [
        (Security::Smtps, SmtpSecurity::Smtps),
        (Security::Starttls, SmtpSecurity::RequiredStarttls),
    ] {
        let relay = relay::start(Behavior::accepted(mode)).await;
        let crypto = crypto();
        let (claim, event) = claimed(relay.port, security, "first@example.invalid", 41, &crypto);
        let result = send(
            &claim,
            &event,
            &crypto,
            Instant::now() + Duration::from_secs(2),
        )
        .await;
        assert_eq!(result.outcome, DeliveryOutcome::Accepted);
        assert_eq!(result.smtp_status, Some(250));
        safe(result);
        let record = relay.observed.lock().unwrap();
        assert_eq!(record.messages.len(), 1);
        assert_eq!(record.tls_handshakes, 1);
        assert!(
            record
                .plaintext_commands
                .iter()
                .all(|c| c.starts_with("EHLO ") || c == "STARTTLS")
        );
        assert_eq!(
            record
                .encrypted_commands
                .iter()
                .filter(|c| c.starts_with("RCPT TO:"))
                .count(),
            1
        );
        assert!(
            record
                .encrypted_commands
                .contains(&"RCPT TO:<first@example.invalid>".into())
        );
        assert_eq!(
            record.auth_plain,
            vec![format!("\0{USER}\0{PASSWORD}").into_bytes()]
        );
        let text = String::from_utf8_lossy(&record.messages[0]);
        assert!(text.contains("Content-Type: text/plain"));
        assert!(text.contains("Message-ID: <cyder-notification-41@cyder.invalid>"));
        assert!(text.contains("Notification: 41"));
        assert!(text.contains("/app/operations/events/7"));
        assert!(!text.contains(USER));
        assert!(!text.contains(PASSWORD));
        assert!(!text.contains("multipart/"));
        assert!(!text.contains("text/html"));
        assert!(!text.contains("second@example.invalid"));
    }
}
#[tokio::test]
async fn missing_starttls_never_sends_auth_or_message_in_plaintext() {
    let relay = relay::start(Behavior::accepted(Security::MissingStarttls)).await;
    let crypto = crypto();
    let (claim, event) = claimed(
        relay.port,
        SmtpSecurity::RequiredStarttls,
        "first@example.invalid",
        41,
        &crypto,
    );
    let result = send(
        &claim,
        &event,
        &crypto,
        Instant::now() + Duration::from_secs(1),
    )
    .await;
    assert_eq!(result.code, TransportCode::TlsRequired);
    assert_eq!(result.outcome, DeliveryOutcome::PermanentFailure);
    safe(result);
    let record = relay.observed.lock().unwrap();
    assert!(
        record
            .plaintext_commands
            .iter()
            .all(|c| c.starts_with("EHLO "))
    );
    assert!(record.messages.is_empty());
    assert!(record.auth_plain.is_empty());
}
#[tokio::test]
async fn bad_ca_and_hostname_are_rejected_before_authentication() {
    for security in [SmtpSecurity::Smtps, SmtpSecurity::RequiredStarttls] {
        let mode = if security == SmtpSecurity::Smtps {
            Security::Smtps
        } else {
            Security::Starttls
        };
        let relay = relay::start(Behavior::accepted(mode)).await;
        let crypto = crypto();
        let (claim, event) = claimed(relay.port, security, "first@example.invalid", 41, &crypto);
        let result = SmtpTransport::new()
            .send_claim(
                &claim,
                Some(&event),
                &crypto,
                Instant::now() + Duration::from_secs(2),
            )
            .await;
        assert_eq!(result.outcome, DeliveryOutcome::PermanentFailure);
        assert_eq!(result.code, TransportCode::TlsFailed);
        safe(result);
        assert!(relay.observed.lock().unwrap().auth_plain.is_empty());
        let relay = relay::start(Behavior::accepted(mode)).await;
        let (claim, event) = claimed(relay.port, security, "first@example.invalid", 42, &crypto);
        let result = SmtpTransport::new()
            .send_prepared(
                prepare(&claim, Some(&event), &crypto).unwrap(),
                trusted("wrong.invalid"),
                Instant::now() + Duration::from_secs(2),
            )
            .await;
        assert_eq!(result.code, TransportCode::TlsFailed);
        assert!(relay.observed.lock().unwrap().auth_plain.is_empty());
        safe(result);
    }
}
#[tokio::test]
async fn transient_and_permanent_auth_recipient_and_final_replies_keep_known_codes() {
    for stage in ["auth", "rcpt", "data"] {
        for status in [450, 451, 550, 535] {
            let mut behavior = Behavior::accepted(Security::Smtps);
            match stage {
                "auth" => behavior.auth_status = status,
                "rcpt" => behavior.rcpt_status = status,
                _ => behavior.final_status = status,
            };
            let relay = relay::start(behavior).await;
            let crypto = crypto();
            let (claim, event) = claimed(
                relay.port,
                SmtpSecurity::Smtps,
                "first@example.invalid",
                41,
                &crypto,
            );
            let result = send(
                &claim,
                &event,
                &crypto,
                Instant::now() + Duration::from_secs(1),
            )
            .await;
            assert_eq!(result.smtp_status, Some(status));
            assert_eq!(
                result.outcome,
                DeliveryOutcome::smtp_status(status).unwrap()
            );
            safe(result);
        }
    }
}
#[tokio::test]
async fn acceptance_before_disconnect_is_known_but_lost_acceptance_reply_is_unknown() {
    for known in [true, false] {
        let mut behavior = Behavior::accepted(Security::Smtps);
        behavior.close_after_final = known;
        behavior.drop_before_final = !known;
        let relay = relay::start(behavior).await;
        let crypto = crypto();
        let (claim, event) = claimed(
            relay.port,
            SmtpSecurity::Smtps,
            "first@example.invalid",
            41,
            &crypto,
        );
        let result = send(
            &claim,
            &event,
            &crypto,
            Instant::now() + Duration::from_secs(1),
        )
        .await;
        assert_eq!(
            result.outcome,
            if known {
                DeliveryOutcome::Accepted
            } else {
                DeliveryOutcome::Unknown
            }
        );
        assert_eq!(result.smtp_status, known.then_some(250));
        safe(result);
        assert_eq!(relay.observed.lock().unwrap().messages.len(), 1);
    }
}
#[tokio::test]
async fn each_mailbox_has_its_own_envelope_and_delivery_result() {
    let first = relay::start(Behavior::accepted(Security::Smtps)).await;
    let mut rejected = Behavior::accepted(Security::Smtps);
    rejected.rcpt_status = 550;
    let second = relay::start(rejected).await;
    let crypto = crypto();
    let (a, ea) = claimed(
        first.port,
        SmtpSecurity::Smtps,
        "first@example.invalid",
        41,
        &crypto,
    );
    let (b, eb) = claimed(
        second.port,
        SmtpSecurity::Smtps,
        "second@example.invalid",
        42,
        &crypto,
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    let (a_result, b_result) = tokio::join!(
        send(&a, &ea, &crypto, deadline),
        send(&b, &eb, &crypto, deadline)
    );
    assert_eq!(a_result.outcome, DeliveryOutcome::Accepted);
    assert_eq!(b_result.outcome, DeliveryOutcome::PermanentFailure);
    assert!(
        first
            .observed
            .lock()
            .unwrap()
            .encrypted_commands
            .contains(&"RCPT TO:<first@example.invalid>".into())
    );
    assert!(
        second
            .observed
            .lock()
            .unwrap()
            .encrypted_commands
            .contains(&"RCPT TO:<second@example.invalid>".into())
    );
    assert_eq!(first.observed.lock().unwrap().messages.len(), 1);
    assert!(second.observed.lock().unwrap().messages.is_empty());
}
#[tokio::test]
async fn absolute_deadline_covers_greeting_and_final_response_without_reset() {
    for greeting in [true, false] {
        let mut behavior = Behavior::accepted(Security::Smtps);
        if greeting {
            behavior.greeting_delay = Duration::from_millis(300);
        } else {
            behavior.final_delay = Duration::from_millis(300);
        }
        let relay = relay::start(behavior).await;
        let crypto = crypto();
        let (claim, event) = claimed(
            relay.port,
            SmtpSecurity::Smtps,
            "first@example.invalid",
            41,
            &crypto,
        );
        let began = Instant::now();
        let result = send(&claim, &event, &crypto, began + Duration::from_millis(100)).await;
        assert_eq!(result.code, TransportCode::Deadline);
        assert_eq!(result.outcome, DeliveryOutcome::Unknown);
        assert!(began.elapsed() < Duration::from_millis(250));
        safe(result);
    }
}
#[tokio::test]
async fn expired_claim_wrong_secret_domain_and_unconfigured_mailbox_never_connect() {
    let relay = relay::start(Behavior::accepted(Security::Smtps)).await;
    let crypto = crypto();
    let (mut claim, event) = claimed(
        relay.port,
        SmtpSecurity::Smtps,
        "first@example.invalid",
        41,
        &crypto,
    );
    let result = SmtpTransport::new()
        .send_claim(
            &claim,
            Some(&event),
            &crypto,
            Instant::now() - Duration::from_millis(1),
        )
        .await;
    assert_eq!(result.code, TransportCode::Deadline);
    claim.settings.secrets.smtp_password = claim.settings.secrets.smtp_username.clone();
    let result = SmtpTransport::new()
        .send_claim(
            &claim,
            Some(&event),
            &crypto,
            Instant::now() + Duration::from_secs(1),
        )
        .await;
    assert_eq!(result.code, TransportCode::SecretUnavailable);
    safe(result);
    let (claim, event) = claimed(
        relay.port,
        SmtpSecurity::Smtps,
        "not-configured@example.invalid",
        42,
        &crypto,
    );
    let result = SmtpTransport::new()
        .send_claim(
            &claim,
            Some(&event),
            &crypto,
            Instant::now() + Duration::from_secs(1),
        )
        .await;
    assert_eq!(result.code, TransportCode::InvalidClaim);
    assert_eq!(relay.connections.load(Ordering::SeqCst), 0);
}
#[test]
fn fixed_text_and_stable_message_id_do_not_claim_read_receipt_or_allow_header_injection() {
    let crypto = crypto();
    let (mut claim, event) = claimed(
        465,
        SmtpSecurity::Smtps,
        "first@example.invalid",
        41,
        &crypto,
    );
    let first = prepare(&claim, Some(&event), &crypto).unwrap();
    let first = String::from_utf8(first.bytes).unwrap();
    assert!(first.contains("Message-ID: <cyder-notification-41@cyder.invalid>"));
    let now = claim.job.created_at_ms();
    claim
        .job
        .finish_attempt(claim.attempt_id, DeliveryOutcome::Unknown, now, 0, None)
        .unwrap();
    claim.attempt_id = AttemptId::new(10).unwrap();
    claim
        .job
        .begin_attempt(
            DispatchContext {
                settings_revision: claim.settings.settings.revision,
                channel_enabled: true,
                event: Some((event.version(), event.lifecycle())),
                silenced: false,
            },
            claim.attempt_id,
            now + 60_000,
        )
        .unwrap();
    let second = String::from_utf8(prepare(&claim, Some(&event), &crypto).unwrap().bytes).unwrap();
    assert!(second.contains("Message-ID: <cyder-notification-41@cyder.invalid>"));
    assert!(second.contains("Attempt: 10"));
    assert!(!second.contains("Disposition-Notification-To"));
    assert!(!second.contains("Return-Receipt-To"));
    assert!(OperationsMailbox::parse("x@example.invalid\r\nBcc: hidden@example.invalid").is_err());
}
#[tokio::test]
async fn owned_connection_closes_after_cancel_without_detached_pool_work() {
    let mut behavior = Behavior::accepted(Security::Smtps);
    behavior.final_delay = Duration::from_secs(30);
    let relay = relay::start(behavior).await;
    let crypto = crypto();
    let (claim, event) = claimed(
        relay.port,
        SmtpSecurity::Smtps,
        "first@example.invalid",
        41,
        &crypto,
    );
    let prepared = prepare(&claim, Some(&event), &crypto).unwrap();
    let tls = trusted("127.0.0.1");
    let task = tokio::spawn(async move {
        SmtpTransport::new()
            .send_prepared(prepared, tls, Instant::now() + Duration::from_secs(15))
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while relay.observed.lock().unwrap().messages.is_empty() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(2), async {
        while !relay.observed.lock().unwrap().peer_closed {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap();
    assert!(relay.observed.lock().unwrap().completed);
    assert_eq!(relay.connections.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn real_smtp_claim_is_clamped_to_fifteen_seconds_including_tls_and_greeting() {
    let mut behavior = Behavior::accepted(Security::Smtps);
    behavior.greeting_delay = Duration::from_secs(20);
    let relay = relay::start(behavior).await;
    let crypto = crypto();
    let (claim, event) = claimed(
        relay.port,
        SmtpSecurity::Smtps,
        "first@example.invalid",
        41,
        &crypto,
    );
    let sender = SmtpTransport {
        trust_root: Some(
            lettre::transport::smtp::client::Certificate::from_pem(relay::CA).unwrap(),
        ),
    };
    let began = Instant::now();
    let result = sender
        .send_claim(
            &claim,
            Some(&event),
            &crypto,
            began + Duration::from_secs(60),
        )
        .await;
    assert_eq!(result.code, TransportCode::Deadline);
    assert_eq!(result.outcome, DeliveryOutcome::Unknown);
    assert!(began.elapsed() >= Duration::from_secs(14));
    assert!(began.elapsed() < Duration::from_secs(17));
    safe(result);
    assert!(relay.observed.lock().unwrap().auth_plain.is_empty());
}

#[tokio::test]
async fn unexpected_intermediate_recipient_reply_is_not_acceptance() {
    let mut behavior = Behavior::accepted(Security::Smtps);
    behavior.rcpt_status = 354;
    let relay = relay::start(behavior).await;
    let crypto = crypto();
    let (claim, event) = claimed(
        relay.port,
        SmtpSecurity::Smtps,
        "first@example.invalid",
        41,
        &crypto,
    );
    let result = send(
        &claim,
        &event,
        &crypto,
        Instant::now() + Duration::from_secs(1),
    )
    .await;
    assert_eq!(result.code, TransportCode::ResponseReadFailed);
    assert_eq!(result.outcome, DeliveryOutcome::Unknown);
    assert!(relay.observed.lock().unwrap().messages.is_empty());
}

#[test]
fn certificate_classification_uses_typed_causes_and_never_remote_error_strings() {
    let typed = std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer),
    );
    assert!(certificate_error(&typed, 0));
    let text = std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "PRIVATE_REMOTE certificate error and credentials",
    );
    assert!(!certificate_error(&text, 0));
}
