//! Shared bounded Argon2id password primitives and User credential generation.

use std::sync::Arc;

use argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{
        PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
        rand_core::{OsRng, RngCore},
    },
};
use cyder_domain::auth::normalize_password;
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use crate::service::secret_encryption::SensitiveSecret;

pub(crate) const ARGON2_MEMORY_KIB: u32 = 65_536;
pub(crate) const ARGON2_ITERATIONS: u32 = 3;
pub(crate) const ARGON2_LANES: u32 = 4;
pub(crate) const ARGON2_OUTPUT_LEN: usize = 32;
pub(crate) const ARGON2_SALT_LEN: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PasswordOperationError {
    Busy,
    IncorrectPassword,
    InvalidVerifier,
    Runtime,
}

pub(crate) struct PasswordEngine {
    #[cfg(test)]
    pub(crate) semaphore: Arc<Semaphore>,
    #[cfg(not(test))]
    semaphore: Arc<Semaphore>,
}

impl Default for PasswordEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PasswordEngine {
    pub(crate) fn new() -> Self {
        Self {
            semaphore: Arc::new(Semaphore::new(1)),
        }
    }

    pub(crate) async fn hash(
        &self,
        password: Zeroizing<String>,
    ) -> Result<Zeroizing<String>, PasswordOperationError> {
        let permit = self
            .semaphore
            .clone()
            .try_acquire_owned()
            .map_err(|_| PasswordOperationError::Busy)?;

        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let salt = SaltString::generate(&mut OsRng);
            let verifier = configured_argon2()
                .hash_password(password.as_bytes(), &salt)
                .map_err(|_| PasswordOperationError::Runtime)?
                .to_string();
            validate_verifier(&verifier)?;
            Ok(Zeroizing::new(verifier))
        })
        .await
        .map_err(|_| PasswordOperationError::Runtime)?
    }

    pub(crate) async fn verify(
        &self,
        password: Zeroizing<String>,
        verifier: Zeroizing<String>,
    ) -> Result<(), PasswordOperationError> {
        validate_verifier(&verifier)?;
        let permit = self
            .semaphore
            .clone()
            .try_acquire_owned()
            .map_err(|_| PasswordOperationError::Busy)?;

        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let parsed = PasswordHash::new(&verifier)
                .map_err(|_| PasswordOperationError::InvalidVerifier)?;
            configured_argon2()
                .verify_password(password.as_bytes(), &parsed)
                .map_err(|error| match error {
                    argon2::password_hash::Error::Password => {
                        PasswordOperationError::IncorrectPassword
                    }
                    _ => PasswordOperationError::Runtime,
                })
        })
        .await
        .map_err(|_| PasswordOperationError::Runtime)?
    }
}

pub(crate) fn validate_verifier(verifier: &str) -> Result<(), PasswordOperationError> {
    let parsed =
        PasswordHash::new(verifier).map_err(|_| PasswordOperationError::InvalidVerifier)?;
    if parsed.algorithm.as_str() != "argon2id"
        || parsed.version != Some(19)
        || parsed.params.get_decimal("m") != Some(ARGON2_MEMORY_KIB)
        || parsed.params.get_decimal("t") != Some(ARGON2_ITERATIONS)
        || parsed.params.get_decimal("p") != Some(ARGON2_LANES)
        || parsed.hash.as_ref().map(|hash| hash.len()) != Some(ARGON2_OUTPUT_LEN)
    {
        return Err(PasswordOperationError::InvalidVerifier);
    }

    let Some(salt) = parsed.salt else {
        return Err(PasswordOperationError::InvalidVerifier);
    };
    let mut decoded_salt = [0_u8; 64];
    let decoded_salt = salt
        .decode_b64(&mut decoded_salt)
        .map_err(|_| PasswordOperationError::InvalidVerifier)?;
    if decoded_salt.len() != ARGON2_SALT_LEN {
        return Err(PasswordOperationError::InvalidVerifier);
    }
    Ok(())
}

fn configured_argon2() -> Argon2<'static> {
    let params = Params::new(
        ARGON2_MEMORY_KIB,
        ARGON2_ITERATIONS,
        ARGON2_LANES,
        Some(ARGON2_OUTPUT_LEN),
    )
    .expect("fixed Argon2id parameters should be valid");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
const PASSWORD_LEN: usize = 24;

/// Rejection sampling gives each character the same probability. Rejecting
/// whole candidates lacking a character class is uniform over valid passwords.
fn uniform_index(next: &mut impl FnMut() -> u32) -> usize {
    let range = ALPHABET.len() as u64;
    let ceiling = (u32::MAX as u64 + 1) / range * range;
    loop {
        let value = u64::from(next());
        if value < ceiling {
            return (value % range) as usize;
        }
    }
}

fn generate_with(next: &mut impl FnMut() -> u32) -> SensitiveSecret {
    loop {
        let mut bytes = Zeroizing::new([0_u8; PASSWORD_LEN]);
        for byte in bytes.iter_mut() {
            *byte = ALPHABET[uniform_index(next)];
        }
        let has_upper = bytes.iter().any(u8::is_ascii_uppercase);
        let has_lower = bytes.iter().any(u8::is_ascii_lowercase);
        let has_digit = bytes.iter().any(u8::is_ascii_digit);
        if has_upper && has_lower && has_digit {
            let password = std::str::from_utf8(&bytes[..])
                .expect("ASCII alphabet")
                .to_owned();
            debug_assert!(normalize_password(&password).is_ok());
            return SensitiveSecret::new(password);
        }
    }
}

pub(crate) fn generate_password() -> SensitiveSecret {
    let mut random = OsRng;
    generate_with(&mut || random.next_u32())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_passwords_obey_policy_and_redact_debug() {
        for _ in 0..32 {
            let password = generate_password();
            assert_eq!(password.expose().len(), 24);
            assert!(
                password
                    .expose()
                    .bytes()
                    .all(|byte| ALPHABET.contains(&byte))
            );
            assert!(normalize_password(password.expose()).is_ok());
            assert!(!format!("{password:?}").contains(password.expose()));
        }
    }

    #[test]
    fn sampling_rejects_out_of_range_words_and_missing_classes() {
        let mut samples = [u32::MAX, 0, 61].into_iter();
        assert_eq!(uniform_index(&mut || samples.next().unwrap()), 0);

        let mut calls = 0;
        let password = generate_with(&mut || {
            calls += 1;
            if calls <= PASSWORD_LEN {
                0 // All uppercase: whole candidate must be rejected.
            } else if calls == PASSWORD_LEN + 1 {
                0
            } else if calls == PASSWORD_LEN + 2 {
                26
            } else if calls == PASSWORD_LEN + 3 {
                52
            } else {
                0
            }
        });
        assert_eq!(calls, PASSWORD_LEN * 2);
        assert!(normalize_password(password.expose()).is_ok());
    }
    #[tokio::test]
    async fn password_engine_hashes_verifies_and_rejects_wrong_password() {
        let engine = PasswordEngine::new();
        let password = normalize_password("correct horse battery staple")
            .expect("password should satisfy policy");
        let verifier = engine
            .hash(password.clone())
            .await
            .expect("hash should succeed");

        validate_verifier(&verifier).expect("generated verifier should match fixed contract");
        engine
            .verify(password, verifier.clone())
            .await
            .expect("correct password should verify");
        assert_eq!(
            engine
                .verify(
                    normalize_password("wrong horse battery staple")
                        .expect("password should satisfy policy"),
                    verifier,
                )
                .await,
            Err(PasswordOperationError::IncorrectPassword)
        );
    }

    #[tokio::test]
    async fn password_engine_rejects_second_operation_without_waiting() {
        let engine = PasswordEngine::new();
        let _occupied = engine
            .semaphore
            .clone()
            .try_acquire_owned()
            .expect("test should acquire only permit");

        assert_eq!(
            engine
                .hash(
                    normalize_password("correct horse battery staple")
                        .expect("password should satisfy policy")
                )
                .await,
            Err(PasswordOperationError::Busy)
        );
    }

    #[tokio::test]
    async fn fixed_argon2_phc_known_answer_verifies_without_installation_fixture() {
        PasswordEngine::new().verify(
            normalize_password("synthetic manager password").unwrap(),
            Zeroizing::new("$argon2id$v=19$m=65536,t=3,p=4$bmF0aXZlLXRlc3Qtc2FsdA$ETyl98CcwkAYt4F1haz4yUN5NUBFwgb56FGx4dpdKmQ".into()),
        ).await.unwrap();
    }
}
