//! Independent direct HTTPS transport. The durable sender owns retries; a
//! reqwest request never follows a redirect or performs an implicit retry.
use super::message::{NotificationMessage, TransportCode, TransportResult};
use crate::service::secret_encryption::{EncryptedSecret, SecretDomain, SecretEncryptionService};
use cyder_database::operations::{NotificationClaim, NotificationSecretField};
use cyder_domain::operations::*;
use hmac::{Hmac, Mac};
use reqwest::{Client, ClientBuilder, header};
use sha2::Sha256;
use std::time::{Duration, UNIX_EPOCH};
use tokio::time::{Instant, timeout_at};

#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error("operations Webhook client unavailable")]
pub(crate) struct WebhookClientError;

#[derive(Clone)]
pub(crate) struct WebhookTransport {
    client: Result<Client, WebhookClientError>,
}
fn client_builder() -> ClientBuilder {
    Client::builder()
        .use_rustls_tls()
        .https_only(true)
        .min_tls_version(reqwest::tls::Version::TLS_1_2)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .referer(false)
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .connection_verbose(false)
        .pool_max_idle_per_host(SENDER_LIMIT)
        .pool_idle_timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_millis(ATTEMPT_DEADLINE_MS as u64))
}
impl WebhookTransport {
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn with_test_ca(ca: &[u8]) -> Self {
        Self {
            client: client_builder()
                .add_root_certificate(reqwest::Certificate::from_pem(ca).unwrap())
                .build()
                .map_err(|_| WebhookClientError),
        }
    }
    pub(crate) fn new() -> Self {
        Self {
            client: client_builder().build().map_err(|_| WebhookClientError),
        }
    }
    pub(crate) fn is_available(&self) -> bool {
        self.client.is_ok()
    }
    /// The claim's saved settings are the already-admitted I/O version. No
    /// current-config cache or caller-supplied URL/header/body is consulted.
    pub(crate) async fn send_claim(
        &self,
        claim: &NotificationClaim,
        event: Option<&OperationsEvent>,
        crypto: &SecretEncryptionService,
        deadline: Instant,
    ) -> TransportResult {
        if !self.is_available() {
            return unavailable();
        }
        let began = Instant::now();
        let now_ms = chrono::Utc::now().timestamp_millis();
        let Some(lease_deadline) = claim.job.attempt_deadline_ms() else {
            return TransportResult::failed(TransportCode::InvalidClaim);
        };
        if lease_deadline <= now_ms || deadline <= began {
            return TransportResult::uncertain(TransportCode::Deadline);
        }
        let deadline = deadline.min(
            began
                + Duration::from_millis((lease_deadline - now_ms).min(ATTEMPT_DEADLINE_MS) as u64),
        );
        if !matches!(
            claim.job.key().destination,
            NotificationDestination::Webhook {}
        ) {
            return TransportResult::failed(TransportCode::InvalidClaim);
        }
        let message = match NotificationMessage::from_claim(claim, event) {
            Ok(v) => v,
            Err(code) => return TransportResult::failed(code),
        };
        let bytes = match message.bytes() {
            Ok(v) => v,
            Err(code) => return TransportResult::failed(code),
        };
        let url = match decrypt(claim, crypto, NotificationSecretField::WebhookUrl) {
            Ok(v) => v,
            Err(code) => return TransportResult::failed(code),
        };
        let endpoint = match WebhookEndpoint::parse(url.expose()) {
            Ok(v) => v,
            Err(_) => return TransportResult::failed(TransportCode::SecretUnavailable),
        };
        let key = match decrypt(claim, crypto, NotificationSecretField::WebhookSigningKey) {
            Ok(v) => v,
            Err(code) => return TransportResult::failed(code),
        };
        if super::settings::validate_secret(
            NotificationSecretField::WebhookSigningKey,
            key.expose(),
        )
        .is_err()
        {
            return TransportResult::failed(TransportCode::SecretUnavailable);
        }
        self.send_bytes(
            endpoint.as_str(),
            &bytes,
            key.expose().as_bytes(),
            now_ms / 1000,
            deadline,
            claim.job.expires_at_ms().saturating_sub(now_ms),
        )
        .await
    }
    async fn send_bytes(
        &self,
        endpoint: &str,
        bytes: &[u8],
        key: &[u8],
        timestamp: i64,
        deadline: Instant,
        lifetime_remaining_ms: i64,
    ) -> TransportResult {
        if Instant::now() >= deadline {
            return TransportResult::uncertain(TransportCode::Deadline);
        }
        let Ok(client) = &self.client else {
            return unavailable();
        };
        if bytes.len() > PAYLOAD_LIMIT_BYTES {
            return TransportResult::failed(TransportCode::PayloadTooLarge);
        }
        if timestamp < 0 {
            return TransportResult::failed(TransportCode::InvalidPayload);
        }
        let timestamp_text = timestamp.to_string();
        let mut signature = match header::HeaderValue::from_str(&sign(key, &timestamp_text, bytes))
        {
            Ok(v) => v,
            Err(_) => return TransportResult::failed(TransportCode::InvalidPayload),
        };
        signature.set_sensitive(true);
        let mut known = None;
        let work = async {
            if Instant::now() >= deadline {
                return TransportResult::uncertain(TransportCode::Deadline);
            }
            let request = client
                .post(endpoint)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, "application/json")
                .header(header::ACCEPT_ENCODING, "identity")
                .header("X-Cyder-Timestamp", timestamp_text)
                .header("X-Cyder-Signature", signature)
                .body(bytes.to_vec());
            let mut response = match request.send().await {
                Ok(v) => v,
                Err(error) => {
                    return TransportResult::uncertain(if error.is_timeout() {
                        TransportCode::Deadline
                    } else {
                        TransportCode::ConnectionUncertain
                    });
                }
            };
            let status = response.status().as_u16();
            let outcome = match DeliveryOutcome::webhook_status(status) {
                Ok(v) => v,
                Err(_) => return TransportResult::failed(TransportCode::HttpRejected),
            };
            let retry_after_ms = if status == 429 {
                response
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| retry_after(v, timestamp, lifetime_remaining_ms))
            } else {
                None
            };
            let mut result = TransportResult {
                outcome,
                code: match outcome {
                    DeliveryOutcome::Accepted => TransportCode::Accepted,
                    DeliveryOutcome::Retryable => TransportCode::HttpRetryable,
                    _ => TransportCode::HttpRejected,
                },
                http_status: Some(status),
                smtp_status: None,
                retry_after_ms,
            };
            known = Some(result);
            if response
                .headers()
                .get(header::CONTENT_ENCODING)
                .is_some_and(|value| value.as_bytes() != b"identity")
            {
                result.code = TransportCode::UnsupportedEncoding;
                return result;
            }
            if response
                .content_length()
                .is_some_and(|length| length > RESPONSE_LIMIT_BYTES as u64)
            {
                result.code = TransportCode::ResponseTooLarge;
                return result;
            }
            let mut received = 0usize;
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) => {
                        if chunk.len() > RESPONSE_LIMIT_BYTES.saturating_sub(received) {
                            result.code = TransportCode::ResponseTooLarge;
                            return result;
                        }
                        received += chunk.len();
                    }
                    Ok(None) => return result,
                    Err(_) => {
                        result.code = TransportCode::ResponseReadFailed;
                        return result;
                    }
                }
            }
        };
        match timeout_at(deadline, work).await {
            Ok(result) => result,
            Err(_) => known
                .map(|mut v| {
                    v.code = TransportCode::Deadline;
                    v
                })
                .unwrap_or_else(|| TransportResult::uncertain(TransportCode::Deadline)),
        }
    }
}
fn unavailable() -> TransportResult {
    TransportResult {
        outcome: DeliveryOutcome::Retryable,
        code: TransportCode::TransportUnavailable,
        http_status: None,
        smtp_status: None,
        retry_after_ms: None,
    }
}
fn decrypt(
    claim: &NotificationClaim,
    crypto: &SecretEncryptionService,
    field: NotificationSecretField,
) -> Result<crate::service::secret_encryption::SensitiveSecret, TransportCode> {
    let stored = claim
        .settings
        .secrets
        .get(field)
        .ok_or(TransportCode::SecretUnavailable)?;
    let encrypted = EncryptedSecret::from_stored_envelope(stored.clone())
        .map_err(|_| TransportCode::SecretUnavailable)?;
    crypto
        .decrypt_current(SecretDomain::OperationsNotification(field), &encrypted)
        .map_err(|_| TransportCode::SecretUnavailable)
}
fn sign(key: &[u8], timestamp: &str, bytes: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts every key length");
    mac.update(timestamp.as_bytes());
    mac.update(b".");
    mac.update(bytes);
    let mut result = String::with_capacity(71);
    result.push_str("sha256=");
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for b in mac.finalize().into_bytes() {
        result.push(char::from(HEX[(b >> 4) as usize]));
        result.push(char::from(HEX[(b & 15) as usize]));
    }
    result
}
fn retry_after(value: &str, now_seconds: i64, remaining_ms: i64) -> Option<i64> {
    if value.len() > 128 || now_seconds < 0 || remaining_ms < 0 {
        return None;
    }
    let value = value.trim();
    let milliseconds = if !value.is_empty() && value.bytes().all(|v| v.is_ascii_digit()) {
        value
            .parse::<u64>()
            .ok()?
            .min((NOTIFICATION_LIFETIME_MS / 1000) as u64)
            * 1000
    } else {
        let when = httpdate::parse_http_date(value).ok()?;
        let now = UNIX_EPOCH.checked_add(Duration::from_secs(now_seconds as u64))?;
        when.duration_since(now)
            .unwrap_or_default()
            .as_millis()
            .min(NOTIFICATION_LIFETIME_MS as u128) as u64
    };
    Some(
        (milliseconds as i64)
            .min(remaining_ms)
            .min(NOTIFICATION_LIFETIME_MS),
    )
}

#[cfg(test)]
mod tests;
