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
    DownstreamSecretRotation, ProviderSecretRotation, StartupDatabaseConnection,
    StartupSecretTransactionError, StoredUserTotpSecret, UserTotpSecretRotation,
    with_startup_secret_transaction,
};
use cyder_database::{
    StoredProviderSecretEnvelope, StoredProviderSecretEnvelopeState, StoredSecretEnvelope,
    StoredSecretEnvelopeState,
};
use cyder_domain::auth::validate_totp_secret;

pub const SECRET_NONCE_LEN: usize = 24;
const PROVIDER_SECRET_INDEX_KEY_LABEL: &[u8] = b"cyder-secret-index-key:provider-api-key";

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
    pub user_totp: UserTotpPreparationSummary,
    pub sensitive_content: SecretRotationSummary,
}

#[derive(Error)]
pub enum SecretPreparationError {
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
pub enum UserTotpPreparationState {
    #[default]
    Disabled,
    Current,
    Rotated,
    UnavailablePreserved,
}

impl UserTotpPreparationState {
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
pub enum UserTotpPreparationFailure {
    IncompleteFields,
    InvalidEnvelope,
    UnknownKey,
    DecryptFailed,
    InvalidSecret,
    EncryptFailed,
    ConcurrentChange,
}

impl UserTotpPreparationFailure {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IncompleteFields => "incomplete_fields",
            Self::InvalidEnvelope => "invalid_envelope",
            Self::UnknownKey => "unknown_key",
            Self::DecryptFailed => "decrypt_failed",
            Self::InvalidSecret => "invalid_secret",
            Self::EncryptFailed => "encrypt_failed",
            Self::ConcurrentChange => "concurrent_change",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UserTotpPreparationSummary {
    pub state: UserTotpPreparationState,
    pub failure: Option<UserTotpPreparationFailure>,

    pub key_fingerprint_short: Option<[u8; 8]>,
}

impl UserTotpPreparationSummary {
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
    DownstreamApiKey(i64),
    ProviderApiKey(i64),
    UserTotp(i64),
    UserSensitiveContentPolicy { user_id: i64, policy_revision: i64 },
}

impl SecretDomain {
    fn aad(self) -> Result<Zeroizing<Vec<u8>>, SecretEncryptionError> {
        match self {
            Self::DownstreamApiKey(id) => Ok(Zeroizing::new(
                format!("cyder-secret:downstream-api-key:{id}").into_bytes(),
            )),
            Self::ProviderApiKey(id) => Ok(Zeroizing::new(
                format!("cyder-secret:provider-api-key:{id}").into_bytes(),
            )),
            Self::UserTotp(id) if id > 0 => Ok(Zeroizing::new(
                format!("cyder-secret:user-totp:{id}").into_bytes(),
            )),
            Self::UserTotp(_) => Err(SecretEncryptionError::InvalidDomain),
            Self::UserSensitiveContentPolicy {
                user_id,
                policy_revision,
            } if user_id > 0 && policy_revision > 0 => Ok(Zeroizing::new(
                format!("cyder-secret:user-sensitive-content-policy:{user_id}:{policy_revision}")
                    .into_bytes(),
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
    key_fingerprint: KeyFingerprint,
}

impl EncryptedSecret {
    pub fn from_parts(
        ciphertext: Vec<u8>,
        nonce: Vec<u8>,
        key_fingerprint: String,
    ) -> Result<Self, SecretEncryptionError> {
        let nonce = nonce
            .try_into()
            .map_err(|_| SecretEncryptionError::InvalidNonce)?;
        if key_fingerprint.len() != 64
            || !key_fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(SecretEncryptionError::InvalidFingerprint);
        }
        Ok(Self {
            ciphertext,
            nonce,
            key_fingerprint: KeyFingerprint(key_fingerprint.to_ascii_lowercase()),
        })
    }

    pub fn ciphertext(&self) -> &[u8] {
        &self.ciphertext
    }

    pub fn nonce(&self) -> &[u8; SECRET_NONCE_LEN] {
        &self.nonce
    }

    pub fn key_fingerprint(&self) -> &KeyFingerprint {
        &self.key_fingerprint
    }

    pub fn to_stored_envelope(&self) -> StoredSecretEnvelope {
        StoredSecretEnvelope::new(
            self.ciphertext.clone(),
            self.nonce.to_vec(),
            self.key_fingerprint.as_str().to_string(),
        )
    }

    pub fn from_stored_envelope(
        stored: StoredSecretEnvelope,
    ) -> Result<Self, SecretEncryptionError> {
        let (ciphertext, nonce, key_fingerprint) = stored.into_parts();
        Self::from_parts(ciphertext, nonce, key_fingerprint)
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

        let user_totp = prepare_user_totp_in_transaction(
            transaction,
            &current_key,
            &current_fingerprint,
            previous_key.as_ref(),
            previous_fingerprint.as_ref(),
        )?;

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
                .map_err(|_| provider_secret_startup_error(id, provider_id, "invalid_envelope"))?;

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

        let sensitive_content = prepare_sensitive_content_in_transaction(
            transaction,
            &current_key,
            &current_fingerprint,
            previous_key.as_ref(),
            previous_fingerprint.as_ref(),
        )?;

        Ok(SecretPreparationSummary {
            downstream,
            provider,
            user_totp,
            sensitive_content,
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
            };
            let encrypted = EncryptedSecret::from_stored_envelope(row.secret.clone())
                .map_err(|_| failure("invalid_envelope"))?;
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

/// Runs the same User TOTP preparation as the combined startup transaction.
pub fn prepare_user_totp_before_startup(
    config: &SecretEncryptionConfig,
    connection: &mut StartupDatabaseConnection,
) -> Result<UserTotpPreparationSummary, SecretPreparationError> {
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
) -> Result<UserTotpPreparationSummary, StartupSecretTransactionError<SecretPreparationError>> {
    let mut after_user_id = 0;
    let mut summary = UserTotpPreparationSummary::default();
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
                UserTotpPreparationState::Disabled => 0,
                UserTotpPreparationState::Current => 1,
                UserTotpPreparationState::Rotated => 2,
                UserTotpPreparationState::UnavailablePreserved => 3,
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
) -> Result<UserTotpPreparationSummary, StartupSecretTransactionError<SecretPreparationError>> {
    let StoredUserTotpSecret {
        user_id,

        secret,

        key_fingerprint_hint,
        last_accepted_step,
        enabled_at,
    } = row;
    let unavailable = |failure| UserTotpPreparationSummary {
        state: UserTotpPreparationState::UnavailablePreserved,
        failure: Some(failure),

        key_fingerprint_short: key_fingerprint_hint
            .as_deref()
            .and_then(short_fingerprint_bytes),
    };
    if user_id <= 0 {
        return Ok(unavailable(UserTotpPreparationFailure::InvalidEnvelope));
    }
    let StoredSecretEnvelopeState::Complete(stored) = secret else {
        return Ok(unavailable(UserTotpPreparationFailure::IncompleteFields));
    };
    let encrypted = match EncryptedSecret::from_stored_envelope(stored.clone()) {
        Ok(encrypted) => encrypted,
        Err(_) => return Ok(unavailable(UserTotpPreparationFailure::InvalidEnvelope)),
    };
    let fingerprint = stored.key_fingerprint();
    let (key, rotate) = if fingerprint.eq_ignore_ascii_case(current_fingerprint.as_str()) {
        (current_key, false)
    } else if let Some(previous) = previous_key.filter(|_| {
        previous_fingerprint
            .as_ref()
            .is_some_and(|value| fingerprint.eq_ignore_ascii_case(value.as_str()))
    }) {
        (previous, true)
    } else {
        return Ok(unavailable(UserTotpPreparationFailure::UnknownKey));
    };
    let domain = SecretDomain::UserTotp(user_id);
    let plaintext = match decrypt_with_key(key, domain, &encrypted) {
        Ok(plaintext) => plaintext,
        Err(_) => return Ok(unavailable(UserTotpPreparationFailure::DecryptFailed)),
    };
    if validate_totp_secret(plaintext.expose()).is_err() {
        return Ok(unavailable(UserTotpPreparationFailure::InvalidSecret));
    }
    if !rotate {
        return Ok(UserTotpPreparationSummary {
            state: UserTotpPreparationState::Current,
            failure: None,

            key_fingerprint_short: key_fingerprint_hint
                .as_deref()
                .and_then(short_fingerprint_bytes),
        });
    }
    let replacement =
        match encrypt_with_key(current_key, SecretDomain::UserTotp(user_id), &plaintext) {
            Ok(replacement) => replacement,
            Err(_) => return Ok(unavailable(UserTotpPreparationFailure::EncryptFailed)),
        };
    let summary = UserTotpPreparationSummary {
        state: UserTotpPreparationState::Rotated,
        failure: None,

        key_fingerprint_short: short_fingerprint_bytes(replacement.key_fingerprint().as_str()),
    };
    let changed = transaction.rotate_user_totp_secret(UserTotpSecretRotation {
        user_id,

        expected: stored,
        expected_last_accepted_step: last_accepted_step,
        expected_enabled_at: enabled_at,
        replacement: replacement.to_stored_envelope(),
    })?;
    if changed != 1 {
        return Ok(unavailable(UserTotpPreparationFailure::ConcurrentChange));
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
        key_fingerprint: key_fingerprint(key),
    })
}

pub(crate) fn decrypt_with_key(
    key: &SecretEncryptionKey,
    domain: SecretDomain,
    encrypted: &EncryptedSecret,
) -> Result<SensitiveSecret, SecretEncryptionError> {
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
#[path = "secret_encryption/startup_order_tests.rs"]
mod startup_order_tests;
#[cfg(test)]
#[path = "secret_encryption/startup_tests.rs"]
mod startup_tests;

#[cfg(test)]
#[path = "secret_encryption/crypto_tests.rs"]
mod crypto_tests;
