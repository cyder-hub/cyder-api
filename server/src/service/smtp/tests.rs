use super::*;
use lettre::message::header::ContentType;
use std::{sync::atomic::Ordering, time::Duration};
#[path = "../../../tests/fixtures/operations_smtp/mod.rs"]
mod relay;
use relay::{Behavior, Security};
const USER: &str = "PRIVATE_SMTP_USER";
const PASSWORD: &str = "PRIVATE_SMTP_PASSWORD";
const BODY: &str = "PRIVATE_CALLER_BODY";
fn connection(port: u16, security: SmtpSecurity) -> SmtpConnection {
    SmtpConnection {
        host: "127.0.0.1".into(),
        port,
        security,
        credentials: Credentials::new(USER.into(), PASSWORD.into()),
    }
}
fn message(recipient: &str) -> Message {
    Message::builder()
        .from("caller@example.invalid".parse().unwrap())
        .to(recipient.parse().unwrap())
        .subject("Caller-owned subject")
        .message_id(Some("<caller-message-id@fixture.invalid>".into()))
        .header(ContentType::TEXT_PLAIN)
        .body(BODY.to_owned())
        .unwrap()
}
fn trusted(domain: &str) -> TlsParameters {
    TlsParameters::builder(domain.into())
        .add_root_certificate(
            lettre::transport::smtp::client::Certificate::from_pem(relay::CA).unwrap(),
        )
        .build_rustls()
        .unwrap()
}
async fn send(connection: &SmtpConnection, message: &Message, deadline: Instant) -> SmtpResult {
    SmtpTransport::with_test_ca(relay::CA)
        .send(connection, message, deadline)
        .await
}
fn safe(result: SmtpResult) {
    let text = format!("{result:?} {}", serde_json::to_string(&result).unwrap());
    for value in [
        USER,
        PASSWORD,
        BODY,
        "PRIVATE_REMOTE_",
        "127.0.0.1",
        "first@example.invalid",
        "AUTH PLAIN",
        "AUTH LOGIN",
        "smtp://",
    ] {
        assert!(!text.contains(value), "unsafe SMTP summary");
    }
    let value = serde_json::to_value(result).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 3);
}

#[tokio::test]
async fn smtps_and_starttls_encrypt_auth_and_send_the_caller_message_without_business_state() {
    for (mode, security) in [
        (Security::Smtps, SmtpSecurity::Smtps),
        (Security::Starttls, SmtpSecurity::RequiredStarttls),
    ] {
        let relay = relay::start(Behavior::accepted(mode)).await;
        let result = send(
            &connection(relay.port, security),
            &message("first@example.invalid"),
            Instant::now() + Duration::from_secs(2),
        )
        .await;
        assert_eq!(result.outcome, SmtpOutcome::Accepted);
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
        for required in [
            "Content-Type: text/plain",
            "Subject: Caller-owned subject",
            "caller-message-id@fixture.invalid",
            BODY,
        ] {
            assert!(text.contains(required), "{required}");
        }
        assert!(!text.contains(USER));
        assert!(!text.contains(PASSWORD));
        assert!(!text.contains("Cyder operations"));
        assert!(!text.contains("second@example.invalid"));
    }
}
#[tokio::test]
async fn missing_starttls_never_sends_auth_or_message_in_plaintext() {
    let relay = relay::start(Behavior::accepted(Security::MissingStarttls)).await;
    let result = send(
        &connection(relay.port, SmtpSecurity::RequiredStarttls),
        &message("first@example.invalid"),
        Instant::now() + Duration::from_secs(1),
    )
    .await;
    assert_eq!(result.code, SmtpCode::TlsRequired);
    assert_eq!(result.outcome, SmtpOutcome::PermanentFailure);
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
async fn bad_ca_and_hostname_fail_before_authentication_in_both_tls_modes() {
    for (mode, security) in [
        (Security::Smtps, SmtpSecurity::Smtps),
        (Security::Starttls, SmtpSecurity::RequiredStarttls),
    ] {
        let relay = relay::start(Behavior::accepted(mode)).await;
        let result = SmtpTransport::new()
            .send(
                &connection(relay.port, security),
                &message("first@example.invalid"),
                Instant::now() + Duration::from_secs(2),
            )
            .await;
        assert_eq!(result.outcome, SmtpOutcome::PermanentFailure);
        assert_eq!(result.code, SmtpCode::TlsFailed);
        safe(result);
        assert!(relay.observed.lock().unwrap().auth_plain.is_empty());
        let relay = relay::start(Behavior::accepted(mode)).await;
        let result = SmtpTransport::new()
            .send_with_tls(
                &connection(relay.port, security),
                &message("first@example.invalid"),
                trusted("wrong.invalid"),
                Instant::now() + Duration::from_secs(2),
            )
            .await;
        assert_eq!(result.code, SmtpCode::TlsFailed);
        safe(result);
        assert!(relay.observed.lock().unwrap().auth_plain.is_empty());
    }
}
#[tokio::test]
async fn auth_rcpt_and_final_data_rejections_keep_known_4xx_and_5xx_codes() {
    for stage in ["auth", "rcpt", "data-command", "data-final"] {
        for status in [450, 451, 550, 535] {
            let mut behavior = Behavior::accepted(Security::Smtps);
            match stage {
                "auth" => behavior.auth_status = status,
                "rcpt" => behavior.rcpt_status = status,
                "data-command" => behavior.data_status = status,
                _ => behavior.final_status = status,
            }
            let relay = relay::start(behavior).await;
            let result = send(
                &connection(relay.port, SmtpSecurity::Smtps),
                &message("first@example.invalid"),
                Instant::now() + Duration::from_secs(1),
            )
            .await;
            assert_eq!(result.smtp_status, Some(status));
            assert_eq!(
                result.outcome,
                if status < 500 {
                    SmtpOutcome::Retryable
                } else {
                    SmtpOutcome::PermanentFailure
                }
            );
            safe(result);
            if stage == "data-command" {
                assert!(relay.observed.lock().unwrap().messages.is_empty());
            }
        }
    }
}
#[tokio::test]
async fn relay_acceptance_is_known_but_lost_acceptance_reply_is_unknown() {
    for known in [true, false] {
        let mut behavior = Behavior::accepted(Security::Smtps);
        behavior.close_after_final = known;
        behavior.drop_before_final = !known;
        let relay = relay::start(behavior).await;
        let result = send(
            &connection(relay.port, SmtpSecurity::Smtps),
            &message("first@example.invalid"),
            Instant::now() + Duration::from_secs(1),
        )
        .await;
        assert_eq!(
            result.outcome,
            if known {
                SmtpOutcome::Accepted
            } else {
                SmtpOutcome::Unknown
            }
        );
        assert_eq!(result.smtp_status, known.then_some(250));
        safe(result);
        assert_eq!(relay.observed.lock().unwrap().messages.len(), 1);
    }
}
#[tokio::test]
async fn independent_calls_preserve_their_own_envelopes_and_results() {
    let first = relay::start(Behavior::accepted(Security::Smtps)).await;
    let mut behavior = Behavior::accepted(Security::Smtps);
    behavior.rcpt_status = 550;
    let second = relay::start(behavior).await;
    let a = connection(first.port, SmtpSecurity::Smtps);
    let b = connection(second.port, SmtpSecurity::Smtps);
    let ma = message("first@example.invalid");
    let mb = message("second@example.invalid");
    let deadline = Instant::now() + Duration::from_secs(2);
    let (ra, rb) = tokio::join!(send(&a, &ma, deadline), send(&b, &mb, deadline));
    assert_eq!(ra.outcome, SmtpOutcome::Accepted);
    assert_eq!(rb.outcome, SmtpOutcome::PermanentFailure);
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
    safe(ra);
    safe(rb);
}
#[tokio::test]
async fn one_absolute_deadline_covers_greeting_tls_and_final_reply() {
    for greeting in [true, false] {
        let mut behavior = Behavior::accepted(Security::Smtps);
        if greeting {
            behavior.greeting_delay = Duration::from_millis(300)
        } else {
            behavior.final_delay = Duration::from_millis(300)
        }
        let relay = relay::start(behavior).await;
        let began = Instant::now();
        let result = send(
            &connection(relay.port, SmtpSecurity::Smtps),
            &message("first@example.invalid"),
            began + Duration::from_millis(100),
        )
        .await;
        assert_eq!(result.code, SmtpCode::Deadline);
        assert_eq!(result.outcome, SmtpOutcome::Unknown);
        assert!(began.elapsed() < Duration::from_millis(250));
        safe(result);
    }
}
#[tokio::test]
async fn expired_deadline_and_invalid_connection_inputs_never_connect() {
    let relay = relay::start(Behavior::accepted(Security::Smtps)).await;
    let mut config = connection(relay.port, SmtpSecurity::Smtps);
    let mail = message("first@example.invalid");
    let result = send(&config, &mail, Instant::now() - Duration::from_millis(1)).await;
    assert_eq!(result.code, SmtpCode::Deadline);
    safe(result);
    config.port = 0;
    let result = send(&config, &mail, Instant::now() + Duration::from_secs(1)).await;
    assert_eq!(result.code, SmtpCode::InvalidInput);
    safe(result);
    config.port = relay.port;
    for host in [
        "",
        "127.0.0.1/path",
        "user@127.0.0.1",
        " 127.0.0.1",
        "127.0.0.1\r\n",
    ] {
        config.host = host.into();
        let result = send(&config, &mail, Instant::now() + Duration::from_secs(1)).await;
        assert_eq!(result.code, SmtpCode::InvalidInput);
        safe(result);
    }
    assert_eq!(relay.connections.load(Ordering::SeqCst), 0);
    assert!(!format!("{config:?}").contains(PASSWORD));
    assert!(!format!("{config:?}").contains("127.0.0.1"));
}
#[tokio::test]
async fn cancelling_the_send_future_closes_the_owned_connection_without_pool_work() {
    let mut behavior = Behavior::accepted(Security::Smtps);
    behavior.final_delay = Duration::from_secs(30);
    let relay = relay::start(behavior).await;
    let config = connection(relay.port, SmtpSecurity::Smtps);
    let mail = message("first@example.invalid");
    let task = tokio::spawn(async move {
        send(&config, &mail, Instant::now() + Duration::from_secs(15)).await
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while relay.observed.lock().unwrap().messages.is_empty() {
            tokio::time::sleep(Duration::from_millis(2)).await
        }
    })
    .await
    .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(2), async {
        while !relay.observed.lock().unwrap().peer_closed {
            tokio::time::sleep(Duration::from_millis(2)).await
        }
    })
    .await
    .unwrap();
    assert!(relay.observed.lock().unwrap().completed);
    assert_eq!(relay.connections.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn intermediate_recipient_and_final_replies_are_not_terminal_acceptance_or_rejection() {
    for recipient in [true, false] {
        let mut behavior = Behavior::accepted(Security::Smtps);
        if recipient {
            behavior.rcpt_status = 354;
        } else {
            behavior.final_status = 354;
        }
        let relay = relay::start(behavior).await;
        let result = send(
            &connection(relay.port, SmtpSecurity::Smtps),
            &message("first@example.invalid"),
            Instant::now() + Duration::from_secs(1),
        )
        .await;
        assert_eq!(result.code, SmtpCode::ResponseReadFailed);
        assert_eq!(result.outcome, SmtpOutcome::Unknown);
        assert!(result.smtp_status.is_none());
        safe(result);
        assert_eq!(
            relay.observed.lock().unwrap().messages.len(),
            usize::from(!recipient)
        );
    }
}
#[test]
fn certificate_failure_classification_uses_typed_causes_never_remote_error_text() {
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
