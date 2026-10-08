use super::{OperationsRepositoryError, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationSecretField {
    WebhookUrl,
    WebhookSigningKey,
    SmtpUsername,
    SmtpPassword,
}
impl NotificationSecretField {
    pub const ALL: [Self; 4] = [
        Self::WebhookUrl,
        Self::WebhookSigningKey,
        Self::SmtpUsername,
        Self::SmtpPassword,
    ];
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WebhookUrl => "webhook_url",
            Self::WebhookSigningKey => "webhook_signing_key",
            Self::SmtpUsername => "smtp_username",
            Self::SmtpPassword => "smtp_password",
        }
    }
}
use crate::StoredSecretEnvelope;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Typed ciphertext envelopes only. No plaintext, webhook URL or SMTP password
/// can be accepted by the persistence API. Startup rotation shares these types.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct NotificationSecrets {
    pub webhook_url: Option<StoredSecretEnvelope>,
    pub webhook_signing_key: Option<StoredSecretEnvelope>,
    pub smtp_username: Option<StoredSecretEnvelope>,
    pub smtp_password: Option<StoredSecretEnvelope>,
}
impl fmt::Debug for NotificationSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NotificationSecrets([REDACTED])")
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    ciphertext: Vec<u8>,
    nonce: Vec<u8>,
    format_version: i32,
    key_fingerprint: String,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretsWire {
    webhook_url: Option<Envelope>,
    webhook_signing_key: Option<Envelope>,
    smtp_username: Option<Envelope>,
    smtp_password: Option<Envelope>,
}
impl Envelope {
    fn from_stored(value: &StoredSecretEnvelope) -> Self {
        Self {
            ciphertext: value.ciphertext().to_vec(),
            nonce: value.nonce().to_vec(),
            format_version: value.format_version(),
            key_fingerprint: value.key_fingerprint().into(),
        }
    }
    fn stored(self) -> StoredSecretEnvelope {
        StoredSecretEnvelope::new(
            self.ciphertext,
            self.nonce,
            self.format_version,
            self.key_fingerprint,
        )
    }
}
impl NotificationSecrets {
    pub fn get(&self, field: NotificationSecretField) -> Option<&StoredSecretEnvelope> {
        match field {
            NotificationSecretField::WebhookUrl => self.webhook_url.as_ref(),
            NotificationSecretField::WebhookSigningKey => self.webhook_signing_key.as_ref(),
            NotificationSecretField::SmtpUsername => self.smtp_username.as_ref(),
            NotificationSecretField::SmtpPassword => self.smtp_password.as_ref(),
        }
    }
    pub fn set(&mut self, field: NotificationSecretField, value: Option<StoredSecretEnvelope>) {
        match field {
            NotificationSecretField::WebhookUrl => self.webhook_url = value,
            NotificationSecretField::WebhookSigningKey => self.webhook_signing_key = value,
            NotificationSecretField::SmtpUsername => self.smtp_username = value,
            NotificationSecretField::SmtpPassword => self.smtp_password = value,
        }
    }
    pub fn validate(&self) -> Result<()> {
        for value in [
            &self.webhook_url,
            &self.webhook_signing_key,
            &self.smtp_username,
            &self.smtp_password,
        ]
        .into_iter()
        .flatten()
        {
            if !(16..=8192).contains(&value.ciphertext().len())
                || value.nonce().len() != 24
                || value.format_version() != 1
                || value.key_fingerprint().len() != 64
                || !value
                    .key_fingerprint()
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit())
            {
                return Err(OperationsRepositoryError::InvalidStored);
            }
        }
        Ok(())
    }
    pub(crate) fn encode(&self) -> Result<String> {
        self.validate()?;
        serde_json::to_string(&SecretsWire {
            webhook_url: self.webhook_url.as_ref().map(Envelope::from_stored),
            webhook_signing_key: self.webhook_signing_key.as_ref().map(Envelope::from_stored),
            smtp_username: self.smtp_username.as_ref().map(Envelope::from_stored),
            smtp_password: self.smtp_password.as_ref().map(Envelope::from_stored),
        })
        .map_err(|_| OperationsRepositoryError::InvalidStored)
    }
    pub(crate) fn decode(text: &str) -> Result<Self> {
        let s: SecretsWire =
            serde_json::from_str(text).map_err(|_| OperationsRepositoryError::InvalidStored)?;
        let value = Self {
            webhook_url: s.webhook_url.map(Envelope::stored),
            webhook_signing_key: s.webhook_signing_key.map(Envelope::stored),
            smtp_username: s.smtp_username.map(Envelope::stored),
            smtp_password: s.smtp_password.map(Envelope::stored),
        };
        value.validate()?;
        Ok(value)
    }
}
