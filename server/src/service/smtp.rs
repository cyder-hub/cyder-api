//! Caller-owned, mandatory-TLS SMTP transport. Dropping the send future closes
//! its connection; there is no queue, pool task, template or persistence.
use lettre::{
    Message,
    transport::smtp::{
        Error,
        authentication::{Credentials, Mechanism},
        client::{AsyncSmtpConnection, TlsParameters, TlsVersion},
        commands::{Data, Mail, Rcpt},
        extension::ClientId,
    },
};
use serde::Serialize;
use tokio::time::{Instant, timeout_at};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SmtpSecurity {
    Smtps,
    RequiredStarttls,
}
pub(crate) struct SmtpConnection {
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    pub credentials: Credentials,
}
impl std::fmt::Debug for SmtpConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpConnection")
            .field("security", &self.security)
            .finish_non_exhaustive()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SmtpOutcome {
    Accepted,
    Retryable,
    PermanentFailure,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SmtpCode {
    Accepted,
    InvalidInput,
    TransportUnavailable,
    TlsRequired,
    TlsFailed,
    Deadline,
    AuthenticationUnavailable,
    ResponseReadFailed,
    ConnectionUncertain,
    Retryable,
    Rejected,
}
/// Acceptance means only that the relay accepted DATA, never final delivery/read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct SmtpResult {
    pub outcome: SmtpOutcome,
    pub code: SmtpCode,
    pub smtp_status: Option<u16>,
}
impl SmtpResult {
    fn failed(code: SmtpCode) -> Self {
        Self {
            outcome: SmtpOutcome::PermanentFailure,
            code,
            smtp_status: None,
        }
    }
    fn uncertain(code: SmtpCode) -> Self {
        Self {
            outcome: SmtpOutcome::Unknown,
            code,
            smtp_status: None,
        }
    }
}
#[derive(Default)]
pub(crate) struct SmtpTransport {
    #[cfg(any(test, feature = "test-support"))]
    trust_root: Option<lettre::transport::smtp::client::Certificate>,
}
impl SmtpTransport {
    pub(crate) fn new() -> Self {
        Self::default()
    }
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn with_test_ca(ca: &[u8]) -> Self {
        Self {
            trust_root: Some(lettre::transport::smtp::client::Certificate::from_pem(ca).unwrap()),
        }
    }
    pub(crate) async fn send(
        &self,
        connection: &SmtpConnection,
        message: &Message,
        deadline: Instant,
    ) -> SmtpResult {
        if deadline <= Instant::now() {
            return SmtpResult::uncertain(SmtpCode::Deadline);
        }
        if connection.port == 0
            || connection.host.is_empty()
            || connection.host.trim() != connection.host
            || connection
                .host
                .chars()
                .any(|c| c.is_control() || matches!(c, '/' | '@' | '\\'))
        {
            return SmtpResult::failed(SmtpCode::InvalidInput);
        }
        let builder =
            TlsParameters::builder(connection.host.clone()).set_min_tls_version(TlsVersion::Tlsv12);
        #[cfg(any(test, feature = "test-support"))]
        let builder = if let Some(root) = &self.trust_root {
            builder.add_root_certificate(root.clone())
        } else {
            builder
        };
        let tls = match builder.build_rustls() {
            Ok(tls) => tls,
            Err(_) => return SmtpResult::failed(SmtpCode::TransportUnavailable),
        };
        self.send_with_tls(connection, message, tls, deadline).await
    }
    async fn send_with_tls(
        &self,
        connection: &SmtpConnection,
        message: &Message,
        tls: TlsParameters,
        deadline: Instant,
    ) -> SmtpResult {
        if deadline <= Instant::now() {
            return SmtpResult::uncertain(SmtpCode::Deadline);
        }
        let bytes = message.formatted();
        if deadline <= Instant::now() {
            return SmtpResult::uncertain(SmtpCode::Deadline);
        }
        let work = async {
            let hello = ClientId::Domain("cyder.invalid".into());
            let implicit_tls = (connection.security == SmtpSecurity::Smtps).then(|| tls.clone());
            let mut smtp = match AsyncSmtpConnection::connect_tokio1(
                (connection.host.as_str(), connection.port),
                Some(deadline.saturating_duration_since(Instant::now())),
                &hello,
                implicit_tls,
                None,
            )
            .await
            {
                Ok(connection) => connection,
                Err(error) => return classify(error),
            };
            if connection.security == SmtpSecurity::RequiredStarttls {
                if !smtp.can_starttls() {
                    return SmtpResult::failed(SmtpCode::TlsRequired);
                }
                if let Err(error) = smtp.starttls(tls, &hello).await {
                    return classify(error);
                }
            }
            if !smtp.is_encrypted() {
                return SmtpResult::failed(SmtpCode::TlsRequired);
            }
            if Instant::now() >= deadline {
                return SmtpResult::uncertain(SmtpCode::Deadline);
            }
            if let Err(error) = smtp
                .auth(
                    &[Mechanism::Plain, Mechanism::Login],
                    &connection.credentials,
                )
                .await
            {
                return classify(error);
            }
            // Classify replies before any cleanup; a stalled QUIT must not hide
            // a known 4xx/5xx. The owned socket closes on every exit/cancellation.
            let envelope = message.envelope();
            match smtp
                .command(Mail::new(envelope.from().cloned(), vec![]))
                .await
            {
                Ok(response) if (200..=299).contains(&u16::from(response.code())) => {}
                Ok(_) => return SmtpResult::uncertain(SmtpCode::ResponseReadFailed),
                Err(error) => return classify(error),
            }
            for address in envelope.to() {
                match smtp.command(Rcpt::new(address.clone(), vec![])).await {
                    Ok(response) if (200..=299).contains(&u16::from(response.code())) => {}
                    Ok(_) => return SmtpResult::uncertain(SmtpCode::ResponseReadFailed),
                    Err(error) => return classify(error),
                }
            }
            match smtp.command(Data).await {
                Ok(response) if response.has_code(354) => {}
                Ok(_) => return SmtpResult::uncertain(SmtpCode::ResponseReadFailed),
                Err(error) => return classify(error),
            }
            match smtp.message(&bytes).await {
                Ok(response) => {
                    let status = u16::from(response.code());
                    if (200..=299).contains(&status) {
                        SmtpResult {
                            outcome: SmtpOutcome::Accepted,
                            code: SmtpCode::Accepted,
                            smtp_status: Some(status),
                        }
                    } else {
                        SmtpResult::uncertain(SmtpCode::ResponseReadFailed)
                    }
                }
                Err(error) => classify(error),
            }
        };
        timeout_at(deadline, work)
            .await
            .unwrap_or_else(|_| SmtpResult::uncertain(SmtpCode::Deadline))
    }
}
fn classify(error: Error) -> SmtpResult {
    if let Some(status) = error.status().map(u16::from) {
        let outcome = if error.is_transient() {
            SmtpOutcome::Retryable
        } else {
            SmtpOutcome::PermanentFailure
        };
        return SmtpResult {
            outcome,
            code: if outcome == SmtpOutcome::Retryable {
                SmtpCode::Retryable
            } else {
                SmtpCode::Rejected
            },
            smtp_status: Some(status),
        };
    }
    if error.is_tls() || certificate_error(&error, 0) {
        SmtpResult::failed(SmtpCode::TlsFailed)
    } else if error.is_timeout() {
        SmtpResult::uncertain(SmtpCode::Deadline)
    } else if error.is_client() {
        SmtpResult::failed(SmtpCode::AuthenticationUnavailable)
    } else {
        SmtpResult::uncertain(SmtpCode::ConnectionUncertain)
    }
}
/// lettre can label a rustls handshake failure as Connection; inspect typed
/// causes (including io::Error's boxed inner), never remote error strings.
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
