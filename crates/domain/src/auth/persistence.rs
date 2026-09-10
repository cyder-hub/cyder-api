//! Closed persistence invariants for the three-table manager-auth aggregate.

use thiserror::Error;
use uuid::Uuid;

pub const MANAGER_CREDENTIAL_SINGLETON_ID: i16 = 1;
pub const MANAGER_TOTP_SECRET_FORMAT_VERSION: i32 = 1;
pub const MANAGER_TOTP_NONCE_BYTES: usize = 24;
pub const MANAGER_SECRET_FINGERPRINT_HEX_CHARS: usize = 64;
pub const MANAGER_TOTP_CIPHERTEXT_MAX_BYTES: usize = 4_096;
pub const MANAGER_RECOVERY_CODE_ID_CHARS: usize = 4;
pub const MANAGER_PASSWORD_VERIFIER_MAX_BYTES: usize = 1_024;

const ARGON2ID_PHC_PREFIX: &str = "$argon2id$";
const CROCKFORD_BASE32: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum ManagerAuthPersistenceError {
    #[error("manager credential verifier is not a bounded Argon2id PHC value")]
    InvalidVerifier,
    #[error("manager credential epoch is not a canonical UUID")]
    InvalidCredentialEpoch,
    #[error("manager TOTP encrypted-secret envelope is invalid")]
    InvalidTotpEnvelope,
    #[error("manager TOTP recovery-code record is invalid")]
    InvalidRecoveryCode,
}

pub fn validate_manager_credential_fields(
    password_verifier: &str,
    credential_epoch: &str,
) -> Result<(), ManagerAuthPersistenceError> {
    if password_verifier.len() < 20
        || password_verifier.len() > MANAGER_PASSWORD_VERIFIER_MAX_BYTES
        || !password_verifier.starts_with(ARGON2ID_PHC_PREFIX)
    {
        return Err(ManagerAuthPersistenceError::InvalidVerifier);
    }
    validate_manager_credential_epoch(credential_epoch)
}

pub fn validate_manager_credential_epoch(
    credential_epoch: &str,
) -> Result<(), ManagerAuthPersistenceError> {
    let parsed = Uuid::parse_str(credential_epoch)
        .map_err(|_| ManagerAuthPersistenceError::InvalidCredentialEpoch)?;
    (parsed.hyphenated().to_string() == credential_epoch)
        .then_some(())
        .ok_or(ManagerAuthPersistenceError::InvalidCredentialEpoch)
}

pub fn validate_manager_totp_envelope(
    ciphertext: &[u8],
    nonce: &[u8],
    format_version: i32,
    key_fingerprint: &str,
    last_accepted_step: i64,
    enabled_at: i64,
) -> Result<(), ManagerAuthPersistenceError> {
    if ciphertext.is_empty()
        || ciphertext.len() > MANAGER_TOTP_CIPHERTEXT_MAX_BYTES
        || nonce.len() != MANAGER_TOTP_NONCE_BYTES
        || format_version != MANAGER_TOTP_SECRET_FORMAT_VERSION
        || key_fingerprint.len() != MANAGER_SECRET_FINGERPRINT_HEX_CHARS
        || !key_fingerprint
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || last_accepted_step < 0
        || enabled_at < 0
    {
        return Err(ManagerAuthPersistenceError::InvalidTotpEnvelope);
    }
    Ok(())
}

pub fn validate_manager_recovery_code_record(
    code_id: &str,
    code_verifier: &str,
    created_at: i64,
) -> Result<(), ManagerAuthPersistenceError> {
    if code_id.len() != MANAGER_RECOVERY_CODE_ID_CHARS
        || !code_id.bytes().all(|byte| CROCKFORD_BASE32.contains(&byte))
        || code_verifier.len() < 20
        || code_verifier.len() > MANAGER_PASSWORD_VERIFIER_MAX_BYTES
        || !code_verifier.starts_with(ARGON2ID_PHC_PREFIX)
        || created_at < 0
    {
        return Err(ManagerAuthPersistenceError::InvalidRecoveryCode);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPOCH: &str = "018fa7d8-6a00-7c9a-8f7e-111111111111";
    const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture";

    #[test]
    fn credential_fields_require_argon2id_and_canonical_uuid() {
        assert!(validate_manager_credential_fields(VERIFIER, EPOCH).is_ok());
        assert_eq!(
            validate_manager_credential_fields("pbkdf2-verifier-value", EPOCH),
            Err(ManagerAuthPersistenceError::InvalidVerifier)
        );
        assert_eq!(
            validate_manager_credential_fields(VERIFIER, &EPOCH.to_ascii_uppercase()),
            Err(ManagerAuthPersistenceError::InvalidCredentialEpoch)
        );
    }

    #[test]
    fn totp_envelope_is_closed_to_v1_nonce_and_lowercase_fingerprint() {
        assert!(validate_manager_totp_envelope(&[1], &[2; 24], 1, &"a".repeat(64), 0, 1).is_ok());
        assert!(validate_manager_totp_envelope(&[1], &[2; 23], 1, &"a".repeat(64), 0, 1).is_err());
        assert!(validate_manager_totp_envelope(&[1], &[2; 24], 1, &"A".repeat(64), 0, 1).is_err());
    }

    #[test]
    fn recovery_code_id_uses_exact_crockford_prefix() {
        assert!(validate_manager_recovery_code_record("AB10", VERIFIER, 0).is_ok());
        for invalid in ["ABC", "abc1", "IOU1", "ABCD0"] {
            assert!(validate_manager_recovery_code_record(invalid, VERIFIER, 0).is_err());
        }
    }
}
