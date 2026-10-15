use std::fmt;

use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use hmac::{Hmac, Mac};
use rand::{Rng, rng};
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::Zeroizing;

#[cfg(test)]
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use crate::config::{DownstreamSecretMode, SecretEncryptionConfig, SecretEncryptionKey};
use cyder_database::error::PersistenceError;
use cyder_database::startup::{
    DownstreamSecretRotation, ManagerTotpSecretRotation, ProviderSecretRotation,
    StartupDatabaseConnection, StartupSecretTransactionError, StoredManagerTotpSecret,
    StoredUserTotpSecret, UserTotpSecretRotation, with_startup_secret_transaction,
};
use cyder_database::{
    StoredProviderSecretEnvelope, StoredProviderSecretEnvelopeState, StoredSecretEnvelope,
    StoredSecretEnvelopeState,
};
use cyder_domain::auth::MANAGER_ID;
use cyder_domain::auth::validate_manager_totp_secret;

pub const SECRET_FORMAT_VERSION: i32 = 1;
pub const SECRET_NONCE_LEN: usize = 24;
const PROVIDER_SECRET_INDEX_KEY_LABEL: &[u8] = b"cyder-secret-index-key:v1:provider-api-key";

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SecretRotationSummary {
    pub current: usize,
    pub rotated: usize,
    pub unavailable_preserved: usize,
}

impl SecretRotationSummary {
    pub fn total(&self) -> usize {
        self.current + self.rotated + self.unavailable_preserved
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SecretPreparationSummary {
    pub downstream: SecretRotationSummary,
    pub provider: SecretRotationSummary,
    pub manager_totp: ManagerTotpPreparationSummary,
    pub sensitive_content: SecretRotationSummary,
    pub operations_notifications: SecretRotationSummary,
}

#[derive(Error)]
pub enum SecretPreparationError {
    #[error("notification Secret preparation failed for field={field}, reason={reason}")]
    OperationsNotification {
        field: &'static str,
        reason: &'static str,
    },
    #[error("sensitive policy preparation failed for user_id={user_id}, reason={reason}")]
    SensitivePolicy { user_id: i64, reason: &'static str },
    #[error("Secret preparation failed: current key unavailable")]
    CurrentKeyUnavailable,
    #[error("failed to re-encrypt downstream API key secret")]
    DownstreamEncryption,
    #[error("downstream API key secret {id} changed during startup rotation")]
    DownstreamConcurrentChange { id: i64 },
    #[error(
        "Provider secret preparation failed for key_id={id}, provider_id={provider_id}, reason={reason}"
    )]
    Provider {
        id: i64,
        provider_id: i64,
        reason: &'static str,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

impl fmt::Debug for SecretPreparationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

type SecretTransactionError = StartupSecretTransactionError<SecretPreparationError>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ManagerTotpPreparationState {
    #[default]
    Disabled,
    Current,
    Rotated,
    UnavailablePreserved,
}

impl ManagerTotpPreparationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Current => "current",
            Self::Rotated => "rotated",
            Self::UnavailablePreserved => "unavailable_preserved",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManagerTotpPreparationFailure {
    IncompleteFields,
    InvalidFormat,
    UnknownKey,
    DecryptFailed,
    InvalidSecret,
    EncryptFailed,
    ConcurrentChange,
}

impl ManagerTotpPreparationFailure {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IncompleteFields => "incomplete_fields",
            Self::InvalidFormat => "invalid_format",
            Self::UnknownKey => "unknown_key",
            Self::DecryptFailed => "decrypt_failed",
            Self::InvalidSecret => "invalid_secret",
            Self::EncryptFailed => "encrypt_failed",
            Self::ConcurrentChange => "concurrent_change",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ManagerTotpPreparationSummary {
    pub state: ManagerTotpPreparationState,
    pub failure: Option<ManagerTotpPreparationFailure>,
    pub secret_format_version: Option<i32>,
    pub key_fingerprint_short: Option<[u8; 8]>,
}

impl ManagerTotpPreparationSummary {
    pub fn key_fingerprint_short_str(&self) -> Option<&str> {
        self.key_fingerprint_short
            .as_ref()
            .and_then(|value| std::str::from_utf8(value).ok())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct KeyFingerprint(String);

impl KeyFingerprint {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn short(&self) -> &str {
        &self.0[..8]
    }
}

impl fmt::Debug for KeyFingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("KeyFingerprint(<redacted>)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretDomain {
    OperationsNotification(cyder_database::operations::NotificationSecretField),
    DownstreamApiKey(i64),
    ProviderApiKey(i64),
    UserTotp(i64),
    ManagerTotp(i64),
    UserSensitiveContentPolicy {
        user_id: i64,
        policy_revision: i64,
        payload_format_version: u32,
    },
}

impl SecretDomain {
    fn aad(self) -> Result<Zeroizing<Vec<u8>>, SecretEncryptionError> {
        match self {
            Self::OperationsNotification(field) => Ok(Zeroizing::new(format!("cyder-secret:v1:operations-notification:1:{}",field.as_str()).into_bytes())),
            Self::DownstreamApiKey(id) => Ok(Zeroizing::new(
                format!("cyder-secret:v1:downstream-api-key:{id}").into_bytes(),
            )),
            Self::ProviderApiKey(id) => Ok(Zeroizing::new(
                format!("cyder-secret:v1:provider-api-key:{id}").into_bytes(),
            )),
            Self::UserTotp(id) if id > 0 => Ok(Zeroizing::new(
                format!("cyder-secret:v1:user-totp:{id}").into_bytes(),
            )),
            Self::UserTotp(_) => Err(SecretEncryptionError::InvalidDomain),
            Self::ManagerTotp(MANAGER_ID) => {
                Ok(Zeroizing::new(b"cyder-secret:v1:manager-totp:0".to_vec()))
            }
            Self::ManagerTotp(_) => Err(SecretEncryptionError::InvalidDomain),
            Self::UserSensitiveContentPolicy { user_id, policy_revision, payload_format_version }
                if user_id > 0 && policy_revision > 0 && payload_format_version > 0 => Ok(Zeroizing::new(
                    format!("cyder-secret:v1:user-sensitive-content-policy:{user_id}:{policy_revision}:{payload_format_version}").into_bytes()
                )),
            Self::UserSensitiveContentPolicy { .. } => Err(SecretEncryptionError::InvalidDomain),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProviderSecretFingerprint(String);

impl ProviderSecretFingerprint {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ProviderSecretFingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ProviderSecretFingerprint(<redacted>)")
    }
}

pub struct SensitiveSecret(Zeroizing<String>);

impl SensitiveSecret {
    pub fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }

    pub fn expose(&self) -> &str {
        self.0.as_str()
    }

    pub fn to_unprotected_string(&self) -> String {
        self.0.to_string()
    }
}

impl fmt::Debug for SensitiveSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SensitiveSecret(<redacted>)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct EncryptedSecret {
    ciphertext: Vec<u8>,
    nonce: [u8; SECRET_NONCE_LEN],
    format_version: i32,
    key_fingerprint: KeyFingerprint,
}

impl EncryptedSecret {
    pub fn from_parts(
        ciphertext: Vec<u8>,
        nonce: Vec<u8>,
        format_version: i32,
        key_fingerprint: String,
    ) -> Result<Self, SecretEncryptionError> {
        let nonce = nonce
            .try_into()
            .map_err(|_| SecretEncryptionError::InvalidNonce)?;
        if format_version != SECRET_FORMAT_VERSION {
            return Err(SecretEncryptionError::UnsupportedFormat);
        }
        if key_fingerprint.len() != 64
            || !key_fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(SecretEncryptionError::InvalidFingerprint);
        }
        Ok(Self {
            ciphertext,
            nonce,
            format_version,
            key_fingerprint: KeyFingerprint(key_fingerprint.to_ascii_lowercase()),
        })
    }

    pub fn ciphertext(&self) -> &[u8] {
        &self.ciphertext
    }

    pub fn nonce(&self) -> &[u8; SECRET_NONCE_LEN] {
        &self.nonce
    }

    pub fn format_version(&self) -> i32 {
        self.format_version
    }

    pub fn key_fingerprint(&self) -> &KeyFingerprint {
        &self.key_fingerprint
    }

    pub fn to_stored_envelope(&self) -> StoredSecretEnvelope {
        StoredSecretEnvelope::new(
            self.ciphertext.clone(),
            self.nonce.to_vec(),
            self.format_version,
            self.key_fingerprint.as_str().to_string(),
        )
    }

    pub fn from_stored_envelope(
        stored: StoredSecretEnvelope,
    ) -> Result<Self, SecretEncryptionError> {
        let (ciphertext, nonce, format_version, key_fingerprint) = stored.into_parts();
        Self::from_parts(ciphertext, nonce, format_version, key_fingerprint)
    }
}

impl fmt::Debug for EncryptedSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("EncryptedSecret(<redacted>)")
    }
}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum SecretEncryptionError {
    #[error("secret encryption key is not configured")]
    KeyUnavailable,
    #[error("secret encryption format is unsupported")]
    UnsupportedFormat,
    #[error("secret encryption nonce is invalid")]
    InvalidNonce,
    #[error("secret encryption key fingerprint is invalid")]
    InvalidFingerprint,
    #[error("secret encryption key does not match the stored fingerprint")]
    KeyMismatch,
    #[error("failed to encrypt secret")]
    EncryptFailed,
    #[error("failed to decrypt secret")]
    DecryptFailed,
    #[error("decrypted secret is not valid UTF-8")]
    InvalidPlaintext,
    #[error("stored secret fields are incomplete")]
    IncompleteStoredSecret,
    #[error("secret encryption domain is invalid")]
    InvalidDomain,
}

#[derive(Clone)]
pub struct SecretEncryptionService {
    downstream_mode: DownstreamSecretMode,
    current_key: Option<SecretEncryptionKey>,
    current_fingerprint: Option<KeyFingerprint>,
    #[cfg(test)]
    decrypt_calls: Arc<AtomicUsize>,
}

impl fmt::Debug for SecretEncryptionService {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SecretEncryptionService(<redacted>)")
    }
}

impl SecretEncryptionService {
    pub fn from_config(config: &SecretEncryptionConfig) -> Self {
        let current_key = config.encryption_key().cloned();
        let current_fingerprint = current_key.as_ref().map(key_fingerprint);
        Self {
            downstream_mode: config.downstream_mode,
            current_key,
            current_fingerprint,
            #[cfg(test)]
            decrypt_calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn downstream_mode(&self) -> DownstreamSecretMode {
        self.downstream_mode
    }

    pub fn has_current_key(&self) -> bool {
        self.current_key.is_some()
    }

    pub fn current_fingerprint(&self) -> Option<&KeyFingerprint> {
        self.current_fingerprint.as_ref()
    }

    pub fn can_reveal(&self, secret_tuple_complete: bool, fingerprint: Option<&str>) -> bool {
        self.downstream_mode == DownstreamSecretMode::Recoverable
            && secret_tuple_complete
            && self.current_fingerprint.as_ref().is_some_and(|current| {
                fingerprint.is_some_and(|stored| stored.eq_ignore_ascii_case(current.as_str()))
            })
    }

    pub fn encrypt_current(
        &self,
        domain: SecretDomain,
        plaintext: &SensitiveSecret,
    ) -> Result<EncryptedSecret, SecretEncryptionError> {
        let key = self
            .current_key
            .as_ref()
            .ok_or(SecretEncryptionError::KeyUnavailable)?;
        encrypt_with_key(key, domain, plaintext)
    }

    pub fn decrypt_current(
        &self,
        domain: SecretDomain,
        encrypted: &EncryptedSecret,
    ) -> Result<SensitiveSecret, SecretEncryptionError> {
        #[cfg(test)]
        self.decrypt_calls.fetch_add(1, Ordering::SeqCst);
        let key = self
            .current_key
            .as_ref()
            .ok_or(SecretEncryptionError::KeyUnavailable)?;
        decrypt_with_key(key, domain, encrypted)
    }

    #[cfg(test)]
    pub(crate) fn reset_decrypt_call_count(&self) {
        self.decrypt_calls.store(0, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(crate) fn decrypt_call_count(&self) -> usize {
        self.decrypt_calls.load(Ordering::SeqCst)
    }

    pub fn provider_secret_fingerprint(
        &self,
        provider_id: i64,
        plaintext: &SensitiveSecret,
    ) -> Result<ProviderSecretFingerprint, SecretEncryptionError> {
        let key = self
            .current_key
            .as_ref()
            .ok_or(SecretEncryptionError::KeyUnavailable)?;
        Ok(provider_secret_fingerprint_with_key(
            key,
            provider_id,
            plaintext,
        ))
    }
}

struct ManagerTotpInspection {
    summary: ManagerTotpPreparationSummary,
    rotation: Option<ManagerTotpSecretRotation>,
}

fn inspect_manager_totp(
    row: Option<StoredManagerTotpSecret>,
    current_key: &SecretEncryptionKey,
    current_fingerprint: &KeyFingerprint,
    previous_key: Option<&SecretEncryptionKey>,
    previous_fingerprint: Option<&KeyFingerprint>,
) -> ManagerTotpInspection {
    let Some(row) = row else {
        return ManagerTotpInspection {
            summary: ManagerTotpPreparationSummary::default(),
            rotation: None,
        };
    };

    if matches!(row.secret, StoredSecretEnvelopeState::Absent)
        && row.last_accepted_step.is_none()
        && row.enabled_at.is_none()
    {
        return ManagerTotpInspection {
            summary: ManagerTotpPreparationSummary::default(),
            rotation: None,
        };
    }

    let summary_context = ManagerTotpPreparationSummary {
        state: ManagerTotpPreparationState::UnavailablePreserved,
        failure: None,
        secret_format_version: row.format_version_hint,
        key_fingerprint_short: row
            .key_fingerprint_hint
            .as_deref()
            .and_then(short_fingerprint_bytes),
    };
    let StoredSecretEnvelopeState::Complete(stored) = row.secret else {
        return ManagerTotpInspection {
            summary: ManagerTotpPreparationSummary {
                failure: Some(ManagerTotpPreparationFailure::IncompleteFields),
                ..summary_context
            },
            rotation: None,
        };
    };
    let (Some(last_accepted_step), Some(enabled_at)) = (row.last_accepted_step, row.enabled_at)
    else {
        return ManagerTotpInspection {
            summary: ManagerTotpPreparationSummary {
                failure: Some(ManagerTotpPreparationFailure::IncompleteFields),
                ..summary_context
            },
            rotation: None,
        };
    };

    let fingerprint = stored.key_fingerprint().to_string();
    let encrypted = match EncryptedSecret::from_stored_envelope(stored.clone()) {
        Ok(encrypted) => encrypted,
        Err(_) => {
            return ManagerTotpInspection {
                summary: ManagerTotpPreparationSummary {
                    failure: Some(ManagerTotpPreparationFailure::InvalidFormat),
                    ..summary_context
                },
                rotation: None,
            };
        }
    };

    let (plaintext, rotate) = if fingerprint.eq_ignore_ascii_case(current_fingerprint.as_str()) {
        match decrypt_with_key(
            current_key,
            SecretDomain::ManagerTotp(MANAGER_ID),
            &encrypted,
        ) {
            Ok(plaintext) => (plaintext, false),
            Err(_) => {
                return ManagerTotpInspection {
                    summary: ManagerTotpPreparationSummary {
                        failure: Some(ManagerTotpPreparationFailure::DecryptFailed),
                        ..summary_context
                    },
                    rotation: None,
                };
            }
        }
    } else if let Some(previous_key) = previous_key.filter(|_| {
        previous_fingerprint
            .is_some_and(|previous| fingerprint.eq_ignore_ascii_case(previous.as_str()))
    }) {
        match decrypt_with_key(
            previous_key,
            SecretDomain::ManagerTotp(MANAGER_ID),
            &encrypted,
        ) {
            Ok(plaintext) => (plaintext, true),
            Err(_) => {
                return ManagerTotpInspection {
                    summary: ManagerTotpPreparationSummary {
                        failure: Some(ManagerTotpPreparationFailure::DecryptFailed),
                        ..summary_context
                    },
                    rotation: None,
                };
            }
        }
    } else {
        return ManagerTotpInspection {
            summary: ManagerTotpPreparationSummary {
                failure: Some(ManagerTotpPreparationFailure::UnknownKey),
                ..summary_context
            },
            rotation: None,
        };
    };

    if validate_manager_totp_secret(plaintext.expose()).is_err() {
        return ManagerTotpInspection {
            summary: ManagerTotpPreparationSummary {
                failure: Some(ManagerTotpPreparationFailure::InvalidSecret),
                ..summary_context
            },
            rotation: None,
        };
    }
    if !rotate {
        return ManagerTotpInspection {
            summary: ManagerTotpPreparationSummary {
                state: ManagerTotpPreparationState::Current,
                failure: None,
                ..summary_context
            },
            rotation: None,
        };
    }

    let replacement = match encrypt_with_key(
        current_key,
        SecretDomain::ManagerTotp(MANAGER_ID),
        &plaintext,
    ) {
        Ok(replacement) => replacement,
        Err(_) => {
            return ManagerTotpInspection {
                summary: ManagerTotpPreparationSummary {
                    failure: Some(ManagerTotpPreparationFailure::EncryptFailed),
                    ..summary_context
                },
                rotation: None,
            };
        }
    };
    ManagerTotpInspection {
        summary: ManagerTotpPreparationSummary {
            state: ManagerTotpPreparationState::Rotated,
            failure: None,
            secret_format_version: Some(replacement.format_version()),
            key_fingerprint_short: short_fingerprint_bytes(replacement.key_fingerprint().as_str()),
        },
        rotation: Some(ManagerTotpSecretRotation {
            expected_epoch: row.expected_epoch,
            expected: stored,
            expected_last_accepted_step: last_accepted_step,
            expected_enabled_at: enabled_at,
            replacement: replacement.to_stored_envelope(),
        }),
    }
}

fn short_fingerprint_bytes(value: &str) -> Option<[u8; 8]> {
    let prefix = value.as_bytes().get(..8)?;
    if !prefix.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let mut short = [0_u8; 8];
    for (target, source) in short.iter_mut().zip(prefix.iter().copied()) {
        *target = source.to_ascii_lowercase();
    }
    Some(short)
}

pub fn prepare_secrets_before_startup(
    config: &SecretEncryptionConfig,
    connection: &mut StartupDatabaseConnection,
) -> Result<SecretPreparationSummary, SecretPreparationError> {
    #[cfg(test)]
    {
        prepare_secrets_in_transaction(config, connection, false)
    }
    #[cfg(not(test))]
    {
        prepare_secrets_in_transaction(config, connection)
    }
}

/// Explicit archived fixtures without Provider credentials cannot supply a
/// business revision. Verify the real empty set instead of inventing one.
#[cfg(test)]
fn prepare_empty_provider_fixture(
    config: &SecretEncryptionConfig,
    connection: &mut StartupDatabaseConnection,
) -> Result<SecretPreparationSummary, SecretPreparationError> {
    prepare_secrets_in_transaction(config, connection, true)
}

fn prepare_secrets_in_transaction(
    config: &SecretEncryptionConfig,
    connection: &mut StartupDatabaseConnection,
    #[cfg(test)] empty_provider_fixture: bool,
) -> Result<SecretPreparationSummary, SecretPreparationError> {
    let current_key = config
        .encryption_key()
        .cloned()
        .ok_or_else(|| SecretPreparationError::CurrentKeyUnavailable)?;
    let previous_key = config.previous_encryption_key();
    let current_fingerprint = key_fingerprint(&current_key);
    let previous_fingerprint = previous_key.as_ref().map(key_fingerprint);
    let result = with_startup_secret_transaction(connection, |transaction| {
        let rows = transaction.load_downstream_secrets()?;
        let mut downstream = SecretRotationSummary::default();

        for row in rows {
            let id = row.id;
            let StoredSecretEnvelopeState::Complete(stored) = row.secret else {
                downstream.unavailable_preserved += 1;
                continue;
            };
            let fingerprint = stored.key_fingerprint().to_string();

            if fingerprint.eq_ignore_ascii_case(current_fingerprint.as_str()) {
                downstream.current += 1;
                continue;
            }

            let Some(previous_key) = previous_key.as_ref().filter(|_| {
                previous_fingerprint
                    .as_ref()
                    .is_some_and(|previous| fingerprint.eq_ignore_ascii_case(previous.as_str()))
            }) else {
                downstream.unavailable_preserved += 1;
                continue;
            };

            let old_encrypted = match EncryptedSecret::from_stored_envelope(stored.clone()) {
                Ok(encrypted) => encrypted,
                Err(_) => {
                    downstream.unavailable_preserved += 1;
                    continue;
                }
            };
            let plaintext = match decrypt_with_key(
                previous_key,
                SecretDomain::DownstreamApiKey(id),
                &old_encrypted,
            ) {
                Ok(plaintext) => plaintext,
                Err(_) => {
                    downstream.unavailable_preserved += 1;
                    continue;
                }
            };
            let new_encrypted =
                encrypt_with_key(&current_key, SecretDomain::DownstreamApiKey(id), &plaintext)
                    .map_err(|_| {
                        SecretTransactionError::Operation(
                            SecretPreparationError::DownstreamEncryption,
                        )
                    })?;

            let updated = transaction.rotate_downstream_secret(DownstreamSecretRotation {
                id,
                expected: stored,
                replacement: new_encrypted.to_stored_envelope(),
            })?;
            if updated != 1 {
                return Err(SecretTransactionError::Operation(
                    SecretPreparationError::DownstreamConcurrentChange { id },
                ));
            }
            downstream.rotated += 1;
        }

        #[cfg(test)]
        let manager_totp = if transaction.user_login_schema_present()? {
            prepare_user_totp_in_transaction(
                transaction,
                &current_key,
                &current_fingerprint,
                previous_key.as_ref(),
                previous_fingerprint.as_ref(),
            )?
        } else {
            let manager_totp_row = transaction.load_manager_totp_secret()?;
            let mut legacy = inspect_manager_totp(
                manager_totp_row,
                &current_key,
                &current_fingerprint,
                previous_key.as_ref(),
                previous_fingerprint.as_ref(),
            );
            if let Some(rotation) = legacy.rotation.take() {
                let updated = transaction.rotate_manager_totp_secret(rotation)?;
                if updated != 1 {
                    legacy.summary.state = ManagerTotpPreparationState::UnavailablePreserved;
                    legacy.summary.failure = Some(ManagerTotpPreparationFailure::ConcurrentChange);
                }
            }
            legacy.summary
        };
        #[cfg(not(test))]
        let manager_totp = prepare_user_totp_in_transaction(
            transaction,
            &current_key,
            &current_fingerprint,
            previous_key.as_ref(),
            previous_fingerprint.as_ref(),
        )?;

        #[cfg(test)]
        let provider_rows = if empty_provider_fixture {
            transaction.verify_empty_provider_secret_fixture()?;
            Vec::new()
        } else {
            transaction.load_provider_secrets()?
        };
        #[cfg(not(test))]
        let provider_rows = transaction.load_provider_secrets()?;
        let mut provider = SecretRotationSummary::default();

        for row in provider_rows {
            let id = row.id;
            let provider_id = row.provider_id;
            let StoredProviderSecretEnvelopeState::Complete(stored) = row.secret else {
                return Err(provider_secret_startup_error(
                    id,
                    provider_id,
                    "incomplete_fields",
                ));
            };
            let fingerprint = stored.secret().key_fingerprint().to_string();
            let encrypted = EncryptedSecret::from_stored_envelope(stored.secret().clone())
                .map_err(|_| provider_secret_startup_error(id, provider_id, "invalid_format"))?;

            let (plaintext, source_key, rotate) = if fingerprint
                .eq_ignore_ascii_case(current_fingerprint.as_str())
            {
                (
                    decrypt_with_key(&current_key, SecretDomain::ProviderApiKey(id), &encrypted)
                        .map_err(|_| {
                            provider_secret_startup_error(id, provider_id, "decrypt_failed")
                        })?,
                    &current_key,
                    false,
                )
            } else if let Some(previous_key) = previous_key.as_ref().filter(|_| {
                previous_fingerprint
                    .as_ref()
                    .is_some_and(|previous| fingerprint.eq_ignore_ascii_case(previous.as_str()))
            }) {
                (
                    decrypt_with_key(previous_key, SecretDomain::ProviderApiKey(id), &encrypted)
                        .map_err(|_| {
                            provider_secret_startup_error(id, provider_id, "decrypt_failed")
                        })?,
                    previous_key,
                    true,
                )
            } else {
                return Err(provider_secret_startup_error(
                    id,
                    provider_id,
                    "unknown_key",
                ));
            };

            let expected_hmac =
                provider_secret_fingerprint_with_key(source_key, provider_id, &plaintext);
            if stored.hmac() != expected_hmac.as_str() {
                return Err(provider_secret_startup_error(
                    id,
                    provider_id,
                    "hmac_mismatch",
                ));
            }

            if !rotate {
                provider.current += 1;
                continue;
            }

            let new_encrypted =
                encrypt_with_key(&current_key, SecretDomain::ProviderApiKey(id), &plaintext)
                    .map_err(|_| {
                        provider_secret_startup_error(id, provider_id, "encrypt_failed")
                    })?;
            let new_hmac =
                provider_secret_fingerprint_with_key(&current_key, provider_id, &plaintext);
            let updated = transaction
                .rotate_provider_secret(ProviderSecretRotation {
                    id,
                    provider_id,
                    expected_revision: row.revision,
                    expected: stored,
                    replacement: StoredProviderSecretEnvelope::new(
                        new_encrypted.to_stored_envelope(),
                        new_hmac.as_str().to_string(),
                    ),
                })
                .map_err(|_| provider_secret_startup_error(id, provider_id, "write_failed"))?;
            if updated != 1 {
                return Err(provider_secret_startup_error(
                    id,
                    provider_id,
                    "concurrent_change",
                ));
            }
            provider.rotated += 1;
        }

        #[cfg(test)]
        let sensitive_content = if transaction.sensitive_content_schema_present()? {
            prepare_sensitive_content_in_transaction(
                transaction,
                &current_key,
                &current_fingerprint,
                previous_key.as_ref(),
                previous_fingerprint.as_ref(),
            )?
        } else {
            SecretRotationSummary::default()
        };
        #[cfg(not(test))]
        let sensitive_content = prepare_sensitive_content_in_transaction(
            transaction,
            &current_key,
            &current_fingerprint,
            previous_key.as_ref(),
            previous_fingerprint.as_ref(),
        )?;

        #[cfg(test)]
        let operations_notifications = if transaction.operations_notifications_schema_present()? {
            prepare_notification_secrets_in_transaction(
                transaction,
                &current_key,
                &current_fingerprint,
                previous_key.as_ref(),
                previous_fingerprint.as_ref(),
            )?
        } else {
            SecretRotationSummary::default()
        };
        #[cfg(not(test))]
        let operations_notifications = prepare_notification_secrets_in_transaction(
            transaction,
            &current_key,
            &current_fingerprint,
            previous_key.as_ref(),
            previous_fingerprint.as_ref(),
        )?;

        Ok(SecretPreparationSummary {
            downstream,
            provider,
            manager_totp,
            sensitive_content,
            operations_notifications,
        })
    });
    match result {
        Ok(summary) => {
            config.consume_previous_encryption_key();
            Ok(summary)
        }
        Err(StartupSecretTransactionError::Persistence(error)) => Err(error.into()),
        Err(StartupSecretTransactionError::Operation(error)) => Err(error),
    }
}

fn prepare_notification_secrets_in_transaction(
    transaction: &mut cyder_database::startup::StartupSecretStore<'_>,
    current_key: &SecretEncryptionKey,
    current_fingerprint: &KeyFingerprint,
    previous_key: Option<&SecretEncryptionKey>,
    previous_fingerprint: Option<&KeyFingerprint>,
) -> Result<SecretRotationSummary, SecretTransactionError> {
    use cyder_database::operations::NotificationSecretField;
    let stored = transaction.load_notification_secrets()?;
    let mut replacement = stored.secrets.clone();
    let mut summary = SecretRotationSummary::default();
    for field in NotificationSecretField::ALL {
        let Some(envelope) = stored.secrets.get(field) else {
            continue;
        };
        let fail = |reason| {
            StartupSecretTransactionError::Operation(
                SecretPreparationError::OperationsNotification {
                    field: field.as_str(),
                    reason,
                },
            )
        };
        let encrypted = EncryptedSecret::from_stored_envelope(envelope.clone())
            .map_err(|_| fail("invalid_format"))?;
        let (key, rotate) = if envelope
            .key_fingerprint()
            .eq_ignore_ascii_case(current_fingerprint.as_str())
        {
            (current_key, false)
        } else if let Some(previous) = previous_key.filter(|_| {
            previous_fingerprint
                .is_some_and(|fp| envelope.key_fingerprint().eq_ignore_ascii_case(fp.as_str()))
        }) {
            (previous, true)
        } else {
            return Err(fail("unknown_key"));
        };
        let plaintext =
            decrypt_with_key(key, SecretDomain::OperationsNotification(field), &encrypted)
                .map_err(|_| fail("decrypt_failed"))?;
        crate::service::operations::settings::validate_secret(field, plaintext.expose())
            .map_err(|_| fail("invalid_secret"))?;
        if rotate {
            let encrypted = encrypt_with_key(
                current_key,
                SecretDomain::OperationsNotification(field),
                &plaintext,
            )
            .map_err(|_| fail("encrypt_failed"))?;
            replacement.set(field, Some(encrypted.to_stored_envelope()));
            summary.rotated += 1;
        } else {
            summary.current += 1;
        }
    }
    if summary.rotated > 0 && transaction.rotate_notification_secrets(&stored, &replacement)? != 1 {
        return Err(StartupSecretTransactionError::Operation(
            SecretPreparationError::OperationsNotification {
                field: "settings",
                reason: "concurrent_change",
            },
        ));
    }
    Ok(summary)
}

fn prepare_sensitive_content_in_transaction(
    transaction: &mut cyder_database::startup::StartupSecretStore<'_>,
    current_key: &SecretEncryptionKey,
    current_fingerprint: &KeyFingerprint,
    previous_key: Option<&SecretEncryptionKey>,
    previous_fingerprint: Option<&KeyFingerprint>,
) -> Result<SecretRotationSummary, SecretTransactionError> {
    let mut summary = SecretRotationSummary::default();
    let mut last_user_id = 0;
    loop {
        let rows = transaction.load_sensitive_content_policies_after(last_user_id)?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            let user_id = row.user_id;
            last_user_id = user_id;
            let failure = |reason| {
                SecretTransactionError::Operation(SecretPreparationError::SensitivePolicy {
                    user_id,
                    reason,
                })
            };
            let domain = SecretDomain::UserSensitiveContentPolicy {
                user_id,
                policy_revision: row.policy_revision,
                payload_format_version: row.payload_format_version as u32,
            };
            let encrypted = EncryptedSecret::from_stored_envelope(row.secret.clone())
                .map_err(|_| failure("invalid_format"))?;
            let (key, rotate) = if row.secret.key_fingerprint() == current_fingerprint.as_str() {
                (current_key, false)
            } else if let Some(key) = previous_key.filter(|_| {
                previous_fingerprint.is_some_and(|fp| fp.as_str() == row.secret.key_fingerprint())
            }) {
                (key, true)
            } else {
                return Err(failure("unknown_key"));
            };
            let plaintext =
                decrypt_with_key(key, domain, &encrypted).map_err(|_| failure("decrypt_failed"))?;
            // Disabled policies are checked too; corrupt dictionaries never
            // become default-empty policies or unavailable-preserved credentials.
            cyder_domain::sensitive_content::SensitivePolicy::decode(plaintext.expose().as_bytes())
                .map_err(|_| failure("invalid_policy"))?;
            if !rotate {
                summary.current += 1;
                continue;
            }
            let replacement = encrypt_with_key(current_key, domain, &plaintext)
                .map_err(|_| failure("encrypt_failed"))?;
            let changed = transaction
                .rotate_sensitive_content_policy(
                    cyder_database::startup::SensitivePolicySecretRotation {
                        user_id,
                        policy_revision: row.policy_revision,
                        payload_format_version: row.payload_format_version,
                        expected: row.secret,
                        replacement: replacement.to_stored_envelope(),
                    },
                )
                .map_err(|_| failure("write_failed"))?;
            if changed != 1 {
                return Err(failure("concurrent_change"));
            }
            summary.rotated += 1;
        }
    }
    Ok(summary)
}

/// Isolated User TOTP preparation for migration tests. Production runs the
/// same operation inside the combined startup secret transaction.
pub fn prepare_user_totp_before_startup(
    config: &SecretEncryptionConfig,
    connection: &mut StartupDatabaseConnection,
) -> Result<ManagerTotpPreparationSummary, SecretPreparationError> {
    let current_key = config
        .encryption_key()
        .cloned()
        .ok_or(SecretPreparationError::CurrentKeyUnavailable)?;
    let previous_key = config.previous_encryption_key();
    let current_fingerprint = key_fingerprint(&current_key);
    let previous_fingerprint = previous_key.as_ref().map(key_fingerprint);
    let result = with_startup_secret_transaction(connection, |transaction| {
        prepare_user_totp_in_transaction(
            transaction,
            &current_key,
            &current_fingerprint,
            previous_key.as_ref(),
            previous_fingerprint.as_ref(),
        )
    });
    match result {
        Ok(summary) => Ok(summary),
        Err(StartupSecretTransactionError::Persistence(error)) => Err(error.into()),
        Err(StartupSecretTransactionError::Operation(error)) => Err(error),
    }
}

fn prepare_user_totp_in_transaction(
    transaction: &mut cyder_database::startup::StartupSecretStore<'_>,
    current_key: &SecretEncryptionKey,
    current_fingerprint: &KeyFingerprint,
    previous_key: Option<&SecretEncryptionKey>,
    previous_fingerprint: Option<&KeyFingerprint>,
) -> Result<ManagerTotpPreparationSummary, StartupSecretTransactionError<SecretPreparationError>> {
    let mut after_user_id = 0;
    let mut summary = ManagerTotpPreparationSummary::default();
    loop {
        let rows = transaction.load_user_totp_secrets_after(after_user_id, 64)?;
        if rows.is_empty() {
            return Ok(summary);
        }
        for row in rows {
            after_user_id = row.user_id;
            let next = prepare_user_totp_row_in_transaction(
                transaction,
                row,
                current_key,
                current_fingerprint,
                previous_key,
                previous_fingerprint,
            )?;
            let priority = |state| match state {
                ManagerTotpPreparationState::Disabled => 0,
                ManagerTotpPreparationState::Current => 1,
                ManagerTotpPreparationState::Rotated => 2,
                ManagerTotpPreparationState::UnavailablePreserved => 3,
            };
            if priority(next.state) > priority(summary.state) {
                summary = next;
            }
        }
    }
}

fn prepare_user_totp_row_in_transaction(
    transaction: &mut cyder_database::startup::StartupSecretStore<'_>,
    row: StoredUserTotpSecret,
    current_key: &SecretEncryptionKey,
    current_fingerprint: &KeyFingerprint,
    previous_key: Option<&SecretEncryptionKey>,
    previous_fingerprint: Option<&KeyFingerprint>,
) -> Result<ManagerTotpPreparationSummary, StartupSecretTransactionError<SecretPreparationError>> {
    let StoredUserTotpSecret {
        user_id,
        binding_version,
        secret,
        format_version_hint,
        key_fingerprint_hint,
        last_accepted_step,
        enabled_at,
    } = row;
    let unavailable = |failure| ManagerTotpPreparationSummary {
        state: ManagerTotpPreparationState::UnavailablePreserved,
        failure: Some(failure),
        secret_format_version: format_version_hint,
        key_fingerprint_short: key_fingerprint_hint
            .as_deref()
            .and_then(short_fingerprint_bytes),
    };
    if user_id <= 0 || !matches!(binding_version.as_str(), "LEGACY_MANAGER_V1" | "USER_V1") {
        return Ok(unavailable(ManagerTotpPreparationFailure::InvalidFormat));
    }
    let StoredSecretEnvelopeState::Complete(stored) = secret else {
        return Ok(unavailable(ManagerTotpPreparationFailure::IncompleteFields));
    };
    let encrypted = match EncryptedSecret::from_stored_envelope(stored.clone()) {
        Ok(encrypted) => encrypted,
        Err(_) => return Ok(unavailable(ManagerTotpPreparationFailure::InvalidFormat)),
    };
    let fingerprint = stored.key_fingerprint();
    let (key, rotate) = if fingerprint.eq_ignore_ascii_case(current_fingerprint.as_str()) {
        (current_key, binding_version != "USER_V1")
    } else if let Some(previous) = previous_key.filter(|_| {
        previous_fingerprint
            .as_ref()
            .is_some_and(|value| fingerprint.eq_ignore_ascii_case(value.as_str()))
    }) {
        (previous, true)
    } else {
        return Ok(unavailable(ManagerTotpPreparationFailure::UnknownKey));
    };
    let domain = if binding_version == "LEGACY_MANAGER_V1" {
        SecretDomain::ManagerTotp(MANAGER_ID)
    } else {
        SecretDomain::UserTotp(user_id)
    };
    let plaintext = match decrypt_with_key(key, domain, &encrypted) {
        Ok(plaintext) => plaintext,
        Err(_) => return Ok(unavailable(ManagerTotpPreparationFailure::DecryptFailed)),
    };
    if validate_manager_totp_secret(plaintext.expose()).is_err() {
        return Ok(unavailable(ManagerTotpPreparationFailure::InvalidSecret));
    }
    if !rotate {
        return Ok(ManagerTotpPreparationSummary {
            state: ManagerTotpPreparationState::Current,
            failure: None,
            secret_format_version: format_version_hint,
            key_fingerprint_short: key_fingerprint_hint
                .as_deref()
                .and_then(short_fingerprint_bytes),
        });
    }
    let replacement =
        match encrypt_with_key(current_key, SecretDomain::UserTotp(user_id), &plaintext) {
            Ok(replacement) => replacement,
            Err(_) => return Ok(unavailable(ManagerTotpPreparationFailure::EncryptFailed)),
        };
    let summary = ManagerTotpPreparationSummary {
        state: ManagerTotpPreparationState::Rotated,
        failure: None,
        secret_format_version: Some(replacement.format_version()),
        key_fingerprint_short: short_fingerprint_bytes(replacement.key_fingerprint().as_str()),
    };
    let changed = transaction.rotate_user_totp_secret(UserTotpSecretRotation {
        user_id,
        expected_binding_version: binding_version,
        expected: stored,
        expected_last_accepted_step: last_accepted_step,
        expected_enabled_at: enabled_at,
        replacement: replacement.to_stored_envelope(),
    })?;
    if changed != 1 {
        return Ok(unavailable(ManagerTotpPreparationFailure::ConcurrentChange));
    }
    Ok(summary)
}

fn provider_secret_startup_error(
    id: i64,
    provider_id: i64,
    reason: &'static str,
) -> SecretTransactionError {
    SecretTransactionError::Operation(SecretPreparationError::Provider {
        id,
        provider_id,
        reason,
    })
}

fn provider_secret_fingerprint_with_key(
    key: &SecretEncryptionKey,
    provider_id: i64,
    plaintext: &SensitiveSecret,
) -> ProviderSecretFingerprint {
    let index_key = hmac_sha256(key.as_bytes(), PROVIDER_SECRET_INDEX_KEY_LABEL);
    let mut input = Zeroizing::new(Vec::with_capacity(
        std::mem::size_of::<i64>() + plaintext.expose().len(),
    ));
    input.extend_from_slice(&provider_id.to_be_bytes());
    input.extend_from_slice(plaintext.expose().as_bytes());
    ProviderSecretFingerprint(hex_lower(&hmac_sha256(&index_key, &input)))
}

pub(crate) fn key_fingerprint(key: &SecretEncryptionKey) -> KeyFingerprint {
    let digest = Sha256::digest(key.as_bytes());
    KeyFingerprint(hex_lower(&digest))
}

pub(crate) fn encrypt_with_key(
    key: &SecretEncryptionKey,
    domain: SecretDomain,
    plaintext: &SensitiveSecret,
) -> Result<EncryptedSecret, SecretEncryptionError> {
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_bytes())
        .map_err(|_| SecretEncryptionError::EncryptFailed)?;
    let mut nonce = [0_u8; SECRET_NONCE_LEN];
    rng().fill(&mut nonce);
    let aad = domain.aad()?;
    let ciphertext = cipher
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: plaintext.expose().as_bytes(),
                aad: &aad,
            },
        )
        .map_err(|_| SecretEncryptionError::EncryptFailed)?;
    Ok(EncryptedSecret {
        ciphertext,
        nonce,
        format_version: SECRET_FORMAT_VERSION,
        key_fingerprint: key_fingerprint(key),
    })
}

pub(crate) fn decrypt_with_key(
    key: &SecretEncryptionKey,
    domain: SecretDomain,
    encrypted: &EncryptedSecret,
) -> Result<SensitiveSecret, SecretEncryptionError> {
    if encrypted.format_version != SECRET_FORMAT_VERSION {
        return Err(SecretEncryptionError::UnsupportedFormat);
    }
    if encrypted.key_fingerprint != key_fingerprint(key) {
        return Err(SecretEncryptionError::KeyMismatch);
    }
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_bytes())
        .map_err(|_| SecretEncryptionError::DecryptFailed)?;
    let aad = domain.aad()?;
    let plaintext = cipher
        .decrypt(
            &XNonce::from(encrypted.nonce),
            Payload {
                msg: &encrypted.ciphertext,
                aad: &aad,
            },
        )
        .map_err(|_| SecretEncryptionError::DecryptFailed)?;
    let plaintext =
        String::from_utf8(plaintext).map_err(|_| SecretEncryptionError::InvalidPlaintext)?;
    Ok(SensitiveSecret::new(plaintext))
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        write!(&mut encoded, "{byte:02x}").expect("writing to String cannot fail");
    }
    encoded
}

fn hmac_sha256(key: &[u8], input: &[u8]) -> [u8; 32] {
    let mut mac =
        <HmacSha256 as Mac>::new_from_slice(key).expect("HMAC-SHA256 accepts keys of any length");
    mac.update(input);
    mac.finalize().into_bytes().into()
}

#[cfg(test)]
mod startup_tests;

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_A: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    const KEY_B: &str = "101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f";

    fn config_for_key(key: &str) -> SecretEncryptionConfig {
        serde_yaml::from_str(&format!(
            "downstream_mode: recoverable\nencryption_key: '{key}'\n"
        ))
        .expect("recoverable secret config should parse")
    }

    fn recoverable_config() -> SecretEncryptionConfig {
        config_for_key(KEY_A)
    }

    fn decode_fixture_hex(value: &str) -> Vec<u8> {
        assert_eq!(value.len() % 2, 0);
        value
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    #[test]
    fn frozen_r102_revealable_key_and_manager_totp_use_original_identity_domains() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/database/tests/fixtures/r10_migration/auth_cases.json"
        )))
        .unwrap();
        let service = SecretEncryptionService::from_config(&config_for_key(
            fixture["encryption_key_hex"].as_str().unwrap(),
        ));
        let decrypt = |domain, envelope: &serde_json::Value| {
            let encrypted = EncryptedSecret::from_parts(
                decode_fixture_hex(envelope["ciphertext_hex"].as_str().unwrap()),
                decode_fixture_hex(envelope["nonce_hex"].as_str().unwrap()),
                envelope["format_version"].as_i64().unwrap() as i32,
                envelope["key_fingerprint"].as_str().unwrap().to_string(),
            )
            .unwrap();
            service.decrypt_current(domain, &encrypted).unwrap()
        };
        let api_key_envelope = &fixture["revealable_key_envelope"];
        assert_eq!(
            decrypt(
                SecretDomain::DownstreamApiKey(api_key_envelope["api_key_id"].as_i64().unwrap()),
                api_key_envelope,
            )
            .expose(),
            "r102-revealable-key"
        );
        assert_eq!(
            decrypt(
                SecretDomain::ManagerTotp(MANAGER_ID),
                &fixture["manager"]["totp_envelope"],
            )
            .expose(),
            fixture["manager"]["totp_secret"].as_str().unwrap()
        );
        let sqlite = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/database/tests/fixtures/r10_migration/sqlite_auth_data.sql"
        ));
        assert!(sqlite.contains(api_key_envelope["ciphertext_hex"].as_str().unwrap()));
        assert!(
            sqlite.contains(
                fixture["manager"]["totp_envelope"]["ciphertext_hex"]
                    .as_str()
                    .unwrap()
            )
        );
    }

    #[test]
    fn encrypt_decrypt_round_trip_uses_random_nonce_and_domain_aad() {
        let service = SecretEncryptionService::from_config(&recoverable_config());
        let plaintext = SensitiveSecret::new("cyder-secret-value".to_string());

        let first = service
            .encrypt_current(SecretDomain::DownstreamApiKey(41), &plaintext)
            .expect("first encryption should succeed");
        let second = service
            .encrypt_current(SecretDomain::DownstreamApiKey(41), &plaintext)
            .expect("second encryption should succeed");

        assert_ne!(first.nonce(), second.nonce());
        assert_ne!(first.ciphertext(), second.ciphertext());
        let decrypted = service
            .decrypt_current(SecretDomain::DownstreamApiKey(41), &first)
            .expect("matching domain should decrypt");
        assert_eq!(decrypted.expose(), plaintext.expose());
        assert_eq!(first.format_version(), SECRET_FORMAT_VERSION);
        assert_eq!(first.key_fingerprint().as_str().len(), 64);
        assert_eq!(first.key_fingerprint().short().len(), 8);

        assert!(matches!(
            service.decrypt_current(SecretDomain::DownstreamApiKey(42), &first),
            Err(SecretEncryptionError::DecryptFailed)
        ));
    }

    #[test]
    fn sensitive_content_aad_binds_user_revision_format_and_secret_domain() {
        let service = SecretEncryptionService::from_config(&recoverable_config());
        let domain = SecretDomain::UserSensitiveContentPolicy {
            user_id: 41,
            policy_revision: 2,
            payload_format_version: 1,
        };
        let plain = SensitiveSecret::new("synthetic-sensitive-policy-payload".into());
        let encrypted = service.encrypt_current(domain, &plain).unwrap();
        assert_eq!(
            service
                .decrypt_current(domain, &encrypted)
                .unwrap()
                .expose(),
            plain.expose()
        );
        for domain in [
            SecretDomain::UserSensitiveContentPolicy {
                user_id: 42,
                policy_revision: 2,
                payload_format_version: 1,
            },
            SecretDomain::UserSensitiveContentPolicy {
                user_id: 41,
                policy_revision: 3,
                payload_format_version: 1,
            },
            SecretDomain::UserSensitiveContentPolicy {
                user_id: 41,
                policy_revision: 2,
                payload_format_version: 2,
            },
            SecretDomain::ProviderApiKey(41),
        ] {
            assert_eq!(
                service.decrypt_current(domain, &encrypted).unwrap_err(),
                SecretEncryptionError::DecryptFailed
            );
        }
        for domain in [
            SecretDomain::UserSensitiveContentPolicy {
                user_id: 0,
                policy_revision: 2,
                payload_format_version: 1,
            },
            SecretDomain::UserSensitiveContentPolicy {
                user_id: 41,
                policy_revision: 0,
                payload_format_version: 1,
            },
            SecretDomain::UserSensitiveContentPolicy {
                user_id: 41,
                policy_revision: 2,
                payload_format_version: 0,
            },
        ] {
            assert_eq!(
                service.encrypt_current(domain, &plain).unwrap_err(),
                SecretEncryptionError::InvalidDomain
            );
        }
        assert!(!format!("{domain:?} {plain:?} {encrypted:?}").contains(plain.expose()));
    }

    #[test]
    fn user_totp_aad_is_bound_to_positive_user_id_and_separate_from_legacy_manager() {
        let service = SecretEncryptionService::from_config(&recoverable_config());
        let secret = SensitiveSecret::new("JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP".into());
        let encrypted = service
            .encrypt_current(SecretDomain::UserTotp(41), &secret)
            .unwrap();
        assert_eq!(
            service
                .decrypt_current(SecretDomain::UserTotp(41), &encrypted)
                .unwrap()
                .expose(),
            secret.expose()
        );
        assert!(matches!(
            service.decrypt_current(SecretDomain::UserTotp(42), &encrypted),
            Err(SecretEncryptionError::DecryptFailed)
        ));
        assert!(matches!(
            service.decrypt_current(SecretDomain::ManagerTotp(MANAGER_ID), &encrypted),
            Err(SecretEncryptionError::DecryptFailed)
        ));
        assert_eq!(
            service.encrypt_current(SecretDomain::UserTotp(0), &secret),
            Err(SecretEncryptionError::InvalidDomain)
        );
    }

    #[test]
    fn tampering_ciphertext_nonce_or_fingerprint_is_rejected() {
        let service = SecretEncryptionService::from_config(&recoverable_config());
        let plaintext = SensitiveSecret::new("cyder-secret-value".to_string());
        let encrypted = service
            .encrypt_current(SecretDomain::DownstreamApiKey(7), &plaintext)
            .expect("encryption should succeed");

        let mut ciphertext = encrypted.clone();
        ciphertext.ciphertext[0] ^= 1;
        assert!(matches!(
            service.decrypt_current(SecretDomain::DownstreamApiKey(7), &ciphertext),
            Err(SecretEncryptionError::DecryptFailed)
        ));

        let mut nonce = encrypted.clone();
        nonce.nonce[0] ^= 1;
        assert!(matches!(
            service.decrypt_current(SecretDomain::DownstreamApiKey(7), &nonce),
            Err(SecretEncryptionError::DecryptFailed)
        ));

        let mut fingerprint = encrypted;
        let replacement = if fingerprint.key_fingerprint.0.starts_with('0') {
            "f"
        } else {
            "0"
        };
        fingerprint
            .key_fingerprint
            .0
            .replace_range(0..1, replacement);
        assert!(matches!(
            service.decrypt_current(SecretDomain::DownstreamApiKey(7), &fingerprint),
            Err(SecretEncryptionError::KeyMismatch)
        ));
    }

    #[test]
    fn storage_conversion_round_trips_and_crypto_rejects_corrupt_envelopes() {
        let service = SecretEncryptionService::from_config(&recoverable_config());
        let encrypted = service
            .encrypt_current(
                SecretDomain::DownstreamApiKey(71),
                &SensitiveSecret::new("stored-round-trip".to_string()),
            )
            .expect("fixture should encrypt");
        assert_eq!(
            EncryptedSecret::from_stored_envelope(encrypted.to_stored_envelope())
                .expect("valid storage envelope should convert"),
            encrypted
        );

        for (stored, expected) in [
            (
                StoredSecretEnvelope::new(
                    vec![1],
                    vec![2; SECRET_NONCE_LEN - 1],
                    1,
                    "a".repeat(64),
                ),
                SecretEncryptionError::InvalidNonce,
            ),
            (
                StoredSecretEnvelope::new(vec![1], vec![2; SECRET_NONCE_LEN], 2, "a".repeat(64)),
                SecretEncryptionError::UnsupportedFormat,
            ),
            (
                StoredSecretEnvelope::new(
                    vec![1],
                    vec![2; SECRET_NONCE_LEN],
                    1,
                    "invalid".to_string(),
                ),
                SecretEncryptionError::InvalidFingerprint,
            ),
        ] {
            assert_eq!(EncryptedSecret::from_stored_envelope(stored), Err(expected));
        }
    }

    #[test]
    fn provider_domain_uses_fixed_aad_and_cannot_cross_decrypt() {
        assert_eq!(
            SecretDomain::ProviderApiKey(41)
                .aad()
                .expect("provider domain should be valid")
                .as_slice(),
            b"cyder-secret:v1:provider-api-key:41"
        );

        let service = SecretEncryptionService::from_config(&recoverable_config());
        let plaintext = SensitiveSecret::new("provider-secret-value".to_string());
        let encrypted = service
            .encrypt_current(SecretDomain::ProviderApiKey(41), &plaintext)
            .expect("provider secret should encrypt");

        assert_eq!(
            service
                .decrypt_current(SecretDomain::ProviderApiKey(41), &encrypted)
                .expect("matching provider domain should decrypt")
                .expose(),
            plaintext.expose()
        );
        assert!(matches!(
            service.decrypt_current(SecretDomain::ProviderApiKey(42), &encrypted),
            Err(SecretEncryptionError::DecryptFailed)
        ));
        assert!(matches!(
            service.decrypt_current(SecretDomain::DownstreamApiKey(41), &encrypted),
            Err(SecretEncryptionError::DecryptFailed)
        ));
    }

    #[test]
    fn manager_totp_domain_uses_fixed_aad_and_rejects_cross_domain_or_manager_id() {
        assert_eq!(
            SecretDomain::ManagerTotp(MANAGER_ID)
                .aad()
                .expect("singleton manager TOTP domain should be valid")
                .as_slice(),
            b"cyder-secret:v1:manager-totp:0"
        );
        assert_eq!(
            SecretDomain::ManagerTotp(1).aad(),
            Err(SecretEncryptionError::InvalidDomain)
        );

        let service = SecretEncryptionService::from_config(&recoverable_config());
        let plaintext = SensitiveSecret::new("JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP".to_string());
        let encrypted = service
            .encrypt_current(SecretDomain::ManagerTotp(MANAGER_ID), &plaintext)
            .expect("manager TOTP secret should encrypt");
        assert_eq!(
            service
                .decrypt_current(SecretDomain::ManagerTotp(MANAGER_ID), &encrypted)
                .expect("matching manager TOTP domain should decrypt")
                .expose(),
            plaintext.expose()
        );
        assert!(matches!(
            service.decrypt_current(SecretDomain::DownstreamApiKey(MANAGER_ID), &encrypted),
            Err(SecretEncryptionError::DecryptFailed)
        ));
        assert!(matches!(
            service.decrypt_current(SecretDomain::ProviderApiKey(MANAGER_ID), &encrypted),
            Err(SecretEncryptionError::DecryptFailed)
        ));
        assert!(matches!(
            service.decrypt_current(SecretDomain::ManagerTotp(1), &encrypted),
            Err(SecretEncryptionError::InvalidDomain)
        ));
    }

    #[test]
    fn provider_secret_fingerprint_is_keyed_stable_and_domain_scoped() {
        let service_a = SecretEncryptionService::from_config(&config_for_key(KEY_A));
        let service_b = SecretEncryptionService::from_config(&config_for_key(KEY_B));
        let exact = SensitiveSecret::new(" provider-secret ".to_string());
        let trimmed = SensitiveSecret::new("provider-secret".to_string());

        let first = service_a
            .provider_secret_fingerprint(7, &exact)
            .expect("provider fingerprint should derive");
        let repeated = service_a
            .provider_secret_fingerprint(7, &exact)
            .expect("provider fingerprint should be stable");
        let different_provider = service_a
            .provider_secret_fingerprint(8, &exact)
            .expect("provider id should scope fingerprint");
        let different_bytes = service_a
            .provider_secret_fingerprint(7, &trimmed)
            .expect("exact UTF-8 bytes should be preserved");
        let different_key = service_b
            .provider_secret_fingerprint(7, &exact)
            .expect("master key should scope fingerprint");

        assert_eq!(first, repeated);
        assert_eq!(first.as_str().len(), 64);
        assert!(
            first
                .as_str()
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        );
        assert_ne!(first, different_provider);
        assert_ne!(first, different_bytes);
        assert_ne!(first, different_key);
        assert!(!format!("{first:?}").contains(exact.expose()));
        assert!(!format!("{first:?}").contains(first.as_str()));
    }

    #[test]
    fn debug_output_redacts_keys_plaintext_and_encrypted_material() {
        let config = recoverable_config();
        let service = SecretEncryptionService::from_config(&config);
        let plaintext = SensitiveSecret::new("cyder-never-log-this".to_string());
        let encrypted = service
            .encrypt_current(SecretDomain::DownstreamApiKey(9), &plaintext)
            .expect("encryption should succeed");
        let config_debug = format!("{config:?}");
        let service_debug = format!("{service:?}");
        let plaintext_debug = format!("{plaintext:?}");
        let encrypted_debug = format!("{encrypted:?}");

        for output in [
            config_debug,
            service_debug,
            plaintext_debug,
            encrypted_debug,
        ] {
            assert!(!output.contains(KEY_A));
            assert!(!output.contains("cyder-never-log-this"));
            assert!(!output.contains(encrypted.key_fingerprint().as_str()));
        }
    }

    #[test]
    fn one_time_without_key_cannot_encrypt() {
        let service = SecretEncryptionService::from_config(&SecretEncryptionConfig::default());
        assert_eq!(service.downstream_mode(), DownstreamSecretMode::OneTime);
        assert!(!service.has_current_key());
        assert_eq!(
            service.encrypt_current(
                SecretDomain::DownstreamApiKey(1),
                &SensitiveSecret::new("secret".to_string())
            ),
            Err(SecretEncryptionError::KeyUnavailable)
        );
    }
}
