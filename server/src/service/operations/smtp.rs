//! One owned direct TLS connection per claimed mailbox. No connection pool
//! maintenance task or retry can outlive the sender's attempt future.
use super::message::{NotificationMessage, TransportCode, TransportResult};
use crate::service::secret_encryption::{EncryptedSecret, SecretDomain, SecretEncryptionService};
use cyder_database::operations::{NotificationClaim, NotificationSecretField};
use cyder_domain::operations::*;
use lettre::{
    Message,
    message::{Mailbox, header::ContentType},
    transport::smtp::{
        Error,
        authentication::{Credentials, Mechanism},
        client::{AsyncSmtpConnection, TlsParameters, TlsVersion},
        commands::{Data, Mail, Rcpt},
        extension::ClientId,
    },
};
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

#[derive(Default)]
pub(crate) struct SmtpTransport {
    #[cfg(any(test, feature = "test-support"))]
    trust_root: Option<lettre::transport::smtp::client::Certificate>,
}
impl SmtpTransport {
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn with_test_ca(ca: &[u8]) -> Self {
        Self {
            trust_root: Some(lettre::transport::smtp::client::Certificate::from_pem(ca).unwrap()),
        }
    }
    pub(crate) fn new() -> Self {
        Self::default()
    }
    pub(crate) async fn send_claim(
        &self,
        claim: &NotificationClaim,
        event: Option<&OperationsEvent>,
        crypto: &SecretEncryptionService,
        deadline: Instant,
    ) -> TransportResult {
        let began = Instant::now();
        let now = chrono::Utc::now().timestamp_millis();
        let Some(until) = claim.job.attempt_deadline_ms() else {
            return TransportResult::failed(TransportCode::InvalidClaim);
        };
        if deadline <= began || until <= now {
            return TransportResult::uncertain(TransportCode::Deadline);
        }
        let deadline = deadline
            .min(began + Duration::from_millis((until - now).min(ATTEMPT_DEADLINE_MS) as u64));
        let prepared = match prepare(claim, event, crypto) {
            Ok(v) => v,
            Err(code) => return TransportResult::failed(code),
        };
        let builder =
            TlsParameters::builder(prepared.host.clone()).set_min_tls_version(TlsVersion::Tlsv12);
        #[cfg(any(test, feature = "test-support"))]
        let builder = if let Some(root) = &self.trust_root {
            builder.add_root_certificate(root.clone())
        } else {
            builder
        };
        let tls = match builder.build_rustls() {
            Ok(v) => v,
            Err(_) => return TransportResult::failed(TransportCode::TransportUnavailable),
        };
        self.send_prepared(prepared, tls, deadline).await
    }
    async fn send_prepared(
        &self,
        prepared: PreparedSmtp,
        tls: TlsParameters,
        deadline: Instant,
    ) -> TransportResult {
        if deadline <= Instant::now() {
            return TransportResult::uncertain(TransportCode::Deadline);
        }
        let work = async {
            let hello = ClientId::Domain("cyder.invalid".into());
            let implicit_tls = (prepared.security == SmtpSecurity::Smtps).then(|| tls.clone());
            let mut connection = match AsyncSmtpConnection::connect_tokio1(
                (prepared.host.as_str(), prepared.port),
                Some(deadline.saturating_duration_since(Instant::now())),
                &hello,
                implicit_tls,
                None,
            )
            .await
            {
                Ok(v) => v,
                Err(error) => return classify(error),
            };
            if prepared.security == SmtpSecurity::RequiredStarttls {
                if !connection.can_starttls() {
                    return TransportResult::failed(TransportCode::TlsRequired);
                }
                if let Err(error) = connection.starttls(tls, &hello).await {
                    return classify(error);
                }
            }
            if !connection.is_encrypted() {
                return TransportResult::failed(TransportCode::TlsRequired);
            }
            if Instant::now() >= deadline {
                return TransportResult::uncertain(TransportCode::Deadline);
            }
            if let Err(error) = connection
                .auth(&[Mechanism::Plain, Mechanism::Login], &prepared.credentials)
                .await
            {
                return classify(error);
            }
            // Read and classify each reply directly. lettre's send() aborts
            // after a negative reply, and a stalled QUIT could hide that known
            // 4xx/5xx behind a later timeout. Dropping this owned connection
            // closes it without a detached cleanup/pool task.
            let envelope = prepared.message.envelope();
            match connection
                .command(Mail::new(envelope.from().cloned(), vec![]))
                .await
            {
                Ok(response) if (200..=299).contains(&u16::from(response.code())) => {}
                Ok(_) => return TransportResult::uncertain(TransportCode::ResponseReadFailed),
                Err(error) => return classify(error),
            }
            for address in envelope.to() {
                match connection.command(Rcpt::new(address.clone(), vec![])).await {
                    Ok(response) if (200..=299).contains(&u16::from(response.code())) => {}
                    Ok(_) => return TransportResult::uncertain(TransportCode::ResponseReadFailed),
                    Err(error) => return classify(error),
                }
            }
            match connection.command(Data).await {
                Ok(response) if response.has_code(354) => {}
                Ok(_) => return TransportResult::uncertain(TransportCode::ResponseReadFailed),
                Err(error) => return classify(error),
            }
            match connection.message(&prepared.bytes).await {
                Ok(response) => {
                    let status = u16::from(response.code());
                    match DeliveryOutcome::smtp_status(status) {
                        Ok(DeliveryOutcome::Accepted) => TransportResult {
                            outcome: DeliveryOutcome::Accepted,
                            code: TransportCode::Accepted,
                            http_status: None,
                            smtp_status: Some(status),
                            retry_after_ms: None,
                        },
                        _ => TransportResult::uncertain(TransportCode::ResponseReadFailed),
                    }
                }
                Err(error) => classify(error),
            }
        };
        timeout_at(deadline, work)
            .await
            .unwrap_or_else(|_| TransportResult::uncertain(TransportCode::Deadline))
    }
}
struct PreparedSmtp {
    host: String,
    port: u16,
    security: SmtpSecurity,
    credentials: Credentials,
    message: Message,
    bytes: Vec<u8>,
}
fn prepare(
    claim: &NotificationClaim,
    event: Option<&OperationsEvent>,
    crypto: &SecretEncryptionService,
) -> Result<PreparedSmtp, TransportCode> {
    let NotificationDestination::Smtp { recipient } = &claim.job.key().destination else {
        return Err(TransportCode::InvalidClaim);
    };
    let settings = claim
        .settings
        .settings
        .smtp
        .as_ref()
        .ok_or(TransportCode::InvalidClaim)?;
    settings
        .validate()
        .map_err(|_| TransportCode::InvalidClaim)?;
    if !settings.recipients.contains(recipient) {
        return Err(TransportCode::InvalidClaim);
    }
    let text = NotificationMessage::from_claim(claim, event)?.text()?;
    let message = Message::builder()
        .from(
            settings
                .sender
                .as_str()
                .parse::<Mailbox>()
                .map_err(|_| TransportCode::InvalidPayload)?,
        )
        .to(recipient
            .as_str()
            .parse::<Mailbox>()
            .map_err(|_| TransportCode::InvalidPayload)?)
        .subject("Cyder operations notification")
        .message_id(Some(claim.job.message_id()))
        .header(ContentType::TEXT_PLAIN)
        .body(text)
        .map_err(|_| TransportCode::InvalidPayload)?;
    if message.envelope().to().len() != 1 {
        return Err(TransportCode::InvalidPayload);
    }
    let bytes = message.formatted();
    if bytes.len() > PAYLOAD_LIMIT_BYTES {
        return Err(TransportCode::PayloadTooLarge);
    }
    let mut secrets = Vec::with_capacity(2);
    for field in [
        NotificationSecretField::SmtpUsername,
        NotificationSecretField::SmtpPassword,
    ] {
        let stored = claim
            .settings
            .secrets
            .get(field)
            .ok_or(TransportCode::SecretUnavailable)?;
        let encrypted = EncryptedSecret::from_stored_envelope(stored.clone())
            .map_err(|_| TransportCode::SecretUnavailable)?;
        let secret = crypto
            .decrypt_current(SecretDomain::OperationsNotification(field), &encrypted)
            .map_err(|_| TransportCode::SecretUnavailable)?;
        super::settings::validate_secret(field, secret.expose())
            .map_err(|_| TransportCode::SecretUnavailable)?;
        secrets.push(secret);
    }
    let credentials = Credentials::new(
        secrets[0].to_unprotected_string(),
        secrets[1].to_unprotected_string(),
    );
    Ok(PreparedSmtp {
        host: settings.host.clone(),
        port: settings.port,
        security: settings.security,
        credentials,
        message,
        bytes,
    })
}
fn classify(error: Error) -> TransportResult {
    if let Some(status) = error.status().map(u16::from) {
        let outcome = if error.is_transient() {
            DeliveryOutcome::Retryable
        } else {
            DeliveryOutcome::PermanentFailure
        };
        return TransportResult {
            outcome,
            code: if outcome == DeliveryOutcome::Retryable {
                TransportCode::SmtpRetryable
            } else {
                TransportCode::SmtpRejected
            },
            http_status: None,
            smtp_status: Some(status),
            retry_after_ms: None,
        };
    }
    if error.is_tls() || certificate_error(&error, 0) {
        TransportResult::failed(TransportCode::TlsFailed)
    } else if error.is_timeout() {
        TransportResult::uncertain(TransportCode::Deadline)
    } else if error.is_client() {
        TransportResult::failed(TransportCode::AuthenticationUnavailable)
    } else {
        TransportResult::uncertain(TransportCode::ConnectionUncertain)
    }
}
/// lettre labels a rustls handshake failure as Connection. Inspect only
/// concrete error types (including io::Error's boxed inner), never error text.
fn certificate_error(error: &(dyn std::error::Error + 'static), depth: u8) -> bool {
    if depth >= 8 {
        return false;
    }
    if matches!(
        error.downcast_ref::<rustls::Error>(),
        Some(
            rustls::Error::InvalidCertificate(_)
                | rustls::Error::InvalidCertRevocationList(_)
                | rustls::Error::NoCertificatesPresented
        )
    ) {
        return true;
    }
    if let Some(inner) = error
        .downcast_ref::<std::io::Error>()
        .and_then(std::io::Error::get_ref)
    {
        if certificate_error(inner, depth + 1) {
            return true;
        }
    }
    error
        .source()
        .is_some_and(|inner| certificate_error(inner, depth + 1))
}

#[cfg(test)]
mod tests;
