//! Persistence invariants shared by User credentials and factors.

use thiserror::Error;
use uuid::Uuid;

const TOTP_NONCE_BYTES: usize = 24;
const SECRET_FINGERPRINT_HEX_CHARS: usize = 64;
const TOTP_CIPHERTEXT_MAX_BYTES: usize = 4_096;
const RECOVERY_CODE_ID_CHARS: usize = 4;
const PASSWORD_VERIFIER_MAX_BYTES: usize = 1_024;

const ARGON2ID_PHC_PREFIX: &str = "$argon2id$";
const CROCKFORD_BASE32: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum AuthPersistenceError {
    #[error("User credential verifier is not a bounded Argon2id PHC value")]
    InvalidVerifier,
    #[error("User credential epoch is not a canonical UUID")]
    InvalidCredentialEpoch,
    #[error("User TOTP encrypted-secret envelope is invalid")]
    InvalidTotpEnvelope,
    #[error("User TOTP recovery-code record is invalid")]
    InvalidRecoveryCode,
}

pub fn validate_credential_fields(
    password_verifier: &str,
    credential_epoch: &str,
) -> Result<(), AuthPersistenceError> {
    if password_verifier.len() < 20
        || password_verifier.len() > PASSWORD_VERIFIER_MAX_BYTES
        || !password_verifier.starts_with(ARGON2ID_PHC_PREFIX)
    {
        return Err(AuthPersistenceError::InvalidVerifier);
    }
    validate_credential_epoch(credential_epoch)
}

pub fn validate_credential_epoch(credential_epoch: &str) -> Result<(), AuthPersistenceError> {
    let parsed = Uuid::parse_str(credential_epoch)
        .map_err(|_| AuthPersistenceError::InvalidCredentialEpoch)?;
    (parsed.hyphenated().to_string() == credential_epoch)
        .then_some(())
        .ok_or(AuthPersistenceError::InvalidCredentialEpoch)
}

pub fn validate_totp_envelope(
    ciphertext: &[u8],
    nonce: &[u8],
    key_fingerprint: &str,
    last_accepted_step: i64,
    enabled_at: i64,
) -> Result<(), AuthPersistenceError> {
    if ciphertext.is_empty()
        || ciphertext.len() > TOTP_CIPHERTEXT_MAX_BYTES
        || nonce.len() != TOTP_NONCE_BYTES
        || key_fingerprint.len() != SECRET_FINGERPRINT_HEX_CHARS
        || !key_fingerprint
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || last_accepted_step < 0
        || enabled_at < 0
    {
        return Err(AuthPersistenceError::InvalidTotpEnvelope);
    }
    Ok(())
}

pub fn validate_recovery_code_record(
    code_id: &str,
    code_verifier: &str,
) -> Result<(), AuthPersistenceError> {
    if code_id.len() != RECOVERY_CODE_ID_CHARS
        || !code_id.bytes().all(|byte| CROCKFORD_BASE32.contains(&byte))
        || code_verifier.len() < 20
        || code_verifier.len() > PASSWORD_VERIFIER_MAX_BYTES
        || !code_verifier.starts_with(ARGON2ID_PHC_PREFIX)
    {
        return Err(AuthPersistenceError::InvalidRecoveryCode);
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
        assert!(validate_credential_fields(VERIFIER, EPOCH).is_ok());
        assert_eq!(
            validate_credential_fields("pbkdf2-verifier-value", EPOCH),
            Err(AuthPersistenceError::InvalidVerifier)
        );
        assert_eq!(
            validate_credential_fields(VERIFIER, &EPOCH.to_ascii_uppercase()),
            Err(AuthPersistenceError::InvalidCredentialEpoch)
        );
    }

    #[test]
    fn totp_envelope_requires_bounded_ciphertext_nonce_and_lowercase_fingerprint() {
        assert!(validate_totp_envelope(&[1], &[2; 24], &"a".repeat(64), 0, 1).is_ok());
        assert!(validate_totp_envelope(&[1], &[2; 23], &"a".repeat(64), 0, 1).is_err());
        assert!(validate_totp_envelope(&[1], &[2; 24], &"A".repeat(64), 0, 1).is_err());
    }

    #[test]
    fn recovery_code_id_uses_exact_crockford_prefix() {
        assert!(validate_recovery_code_record("AB10", VERIFIER).is_ok());
        for invalid in ["ABC", "abc1", "IOU1", "ABCD0"] {
            assert!(validate_recovery_code_record(invalid, VERIFIER).is_err());
        }
    }
}
