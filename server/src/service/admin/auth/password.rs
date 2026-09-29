use uuid::Uuid;
use zeroize::Zeroizing;

use crate::service::admin::auth::totp::validate_manager_totp_secret;
use crate::service::secret_encryption::{EncryptedSecret, SecretDomain, SecretEncryptionService};
use cyder_database::manager_auth::{ManagerCredential, ManagerCredentialRepositoryError};
use cyder_database::runtime::DatabaseRuntime;
use cyder_domain::auth::{MANAGER_ID, MANAGER_SUBJECT};

pub(crate) use crate::service::auth::password::{
    PasswordEngine, PasswordOperationError, validate_verifier,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CredentialUnavailableReason {
    Storage,
    InvalidIdentity,
    InvalidVerifier,
    InvalidEpoch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ManagerTotpUnavailableReason {
    IncompleteStoredSecret,
    InvalidStoredSecret,
    DecryptFailed,
    InvalidSecret,
}

#[derive(Clone)]
pub(crate) struct ReadyManagerTotp {
    encrypted_secret: EncryptedSecret,
    last_accepted_step: i64,
    enabled_at: i64,
}

impl ReadyManagerTotp {
    pub(crate) fn encrypted_secret(&self) -> &EncryptedSecret {
        &self.encrypted_secret
    }

    pub(crate) fn last_accepted_step(&self) -> i64 {
        self.last_accepted_step
    }

    pub(crate) fn enabled_at(&self) -> i64 {
        self.enabled_at
    }
}

#[derive(Clone)]
pub(crate) enum ManagerTotpState {
    Disabled,
    Enabled(ReadyManagerTotp),
    Unavailable {
        reason: ManagerTotpUnavailableReason,
        enabled_at: Option<i64>,
    },
}

pub(crate) struct ReadyManagerCredential {
    password_verifier: Zeroizing<String>,
    credential_epoch: Uuid,
    totp: ManagerTotpState,
}

impl Clone for ReadyManagerCredential {
    fn clone(&self) -> Self {
        Self {
            password_verifier: Zeroizing::new(self.password_verifier.to_string()),
            credential_epoch: self.credential_epoch,
            totp: self.totp.clone(),
        }
    }
}

impl ReadyManagerCredential {
    pub(crate) fn password_verifier(&self) -> Zeroizing<String> {
        Zeroizing::new(self.password_verifier.to_string())
    }

    pub(crate) fn credential_epoch(&self) -> Uuid {
        self.credential_epoch
    }

    pub(crate) fn totp(&self) -> &ManagerTotpState {
        &self.totp
    }
}

#[derive(Clone)]
pub(crate) enum ManagerCredentialSnapshot {
    Uninitialized,
    Ready(ReadyManagerCredential),
    Unavailable(CredentialUnavailableReason),
}

impl ManagerCredentialSnapshot {
    pub(crate) async fn load(
        database: &DatabaseRuntime,
        secret_encryption: &SecretEncryptionService,
    ) -> Self {
        Self::from_repository_result(ManagerCredential::load(database).await, secret_encryption)
    }

    pub(crate) fn from_credential(
        credential: ManagerCredential,
        secret_encryption: &SecretEncryptionService,
    ) -> Self {
        if credential.manager_id != MANAGER_ID || credential.manager_subject != MANAGER_SUBJECT {
            return Self::Unavailable(CredentialUnavailableReason::InvalidIdentity);
        }
        if validate_verifier(&credential.password_verifier).is_err() {
            return Self::Unavailable(CredentialUnavailableReason::InvalidVerifier);
        }
        let Ok(credential_epoch) = Uuid::parse_str(&credential.credential_epoch) else {
            return Self::Unavailable(CredentialUnavailableReason::InvalidEpoch);
        };
        let enabled_at = credential.totp_enabled_at;
        let totp = match (
            credential.totp_secret_ciphertext,
            credential.totp_secret_nonce,
            credential.totp_secret_format_version,
            credential.totp_secret_key_fingerprint,
            credential.totp_last_accepted_step,
            credential.totp_enabled_at,
        ) {
            (None, None, None, None, None, None) => ManagerTotpState::Disabled,
            (
                Some(ciphertext),
                Some(nonce),
                Some(format_version),
                Some(fingerprint),
                Some(last_accepted_step),
                Some(enabled_at),
            ) => {
                let encrypted_secret = match EncryptedSecret::from_parts(
                    ciphertext,
                    nonce,
                    format_version,
                    fingerprint,
                ) {
                    Ok(encrypted_secret) => encrypted_secret,
                    Err(_) => {
                        return Self::Ready(ReadyManagerCredential {
                            password_verifier: Zeroizing::new(credential.password_verifier),
                            credential_epoch,
                            totp: ManagerTotpState::Unavailable {
                                reason: ManagerTotpUnavailableReason::InvalidStoredSecret,
                                enabled_at: Some(enabled_at),
                            },
                        });
                    }
                };
                match secret_encryption
                    .decrypt_current(SecretDomain::ManagerTotp(MANAGER_ID), &encrypted_secret)
                {
                    Ok(secret) if validate_manager_totp_secret(&secret).is_ok() => {
                        ManagerTotpState::Enabled(ReadyManagerTotp {
                            encrypted_secret,
                            last_accepted_step,
                            enabled_at,
                        })
                    }
                    Ok(_) => ManagerTotpState::Unavailable {
                        reason: ManagerTotpUnavailableReason::InvalidSecret,
                        enabled_at: Some(enabled_at),
                    },
                    Err(_) => ManagerTotpState::Unavailable {
                        reason: ManagerTotpUnavailableReason::DecryptFailed,
                        enabled_at: Some(enabled_at),
                    },
                }
            }
            _ => ManagerTotpState::Unavailable {
                reason: ManagerTotpUnavailableReason::IncompleteStoredSecret,
                enabled_at,
            },
        };

        Self::Ready(ReadyManagerCredential {
            password_verifier: Zeroizing::new(credential.password_verifier),
            credential_epoch,
            totp,
        })
    }

    fn from_repository_result(
        result: Result<Option<ManagerCredential>, ManagerCredentialRepositoryError>,
        secret_encryption: &SecretEncryptionService,
    ) -> Self {
        match result {
            Ok(None) => Self::Uninitialized,
            Ok(Some(credential)) => Self::from_credential(credential, secret_encryption),
            Err(_) => Self::Unavailable(CredentialUnavailableReason::Storage),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::auth::normalize_password;

    #[tokio::test]
    async fn manager_password_engine_hashes_verifies_and_rejects_wrong_password() {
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
    async fn frozen_r102_manager_password_verifies_with_the_production_engine() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/database/tests/fixtures/r10_migration/auth_cases.json"
        )))
        .unwrap();
        let manager = &fixture["manager"];
        PasswordEngine::new()
            .verify(
                normalize_password(manager["password"].as_str().unwrap()).unwrap(),
                Zeroizing::new(manager["password_verifier"].as_str().unwrap().to_string()),
            )
            .await
            .expect("the frozen original Manager password must verify");
    }

    #[tokio::test]
    async fn manager_password_engine_rejects_second_operation_without_waiting() {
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

    #[test]
    fn manager_credential_snapshot_distinguishes_missing_and_corrupt_records() {
        let secret_encryption =
            SecretEncryptionService::from_config(&crate::config::SecretEncryptionConfig::default());
        assert!(matches!(
            ManagerCredentialSnapshot::from_repository_result(Ok(None), &secret_encryption),
            ManagerCredentialSnapshot::Uninitialized
        ));
        assert!(matches!(
            ManagerCredentialSnapshot::from_credential(
                ManagerCredential {
                    manager_id: MANAGER_ID,
                    manager_subject: MANAGER_SUBJECT.to_string(),
                    password_verifier: "not-a-phc-but-long-enough".to_string(),
                    credential_epoch: Uuid::new_v4().to_string(),
                    totp_secret_ciphertext: None,
                    totp_secret_nonce: None,
                    totp_secret_format_version: None,
                    totp_secret_key_fingerprint: None,
                    totp_last_accepted_step: None,
                    totp_enabled_at: None,
                    created_at: 1,
                    updated_at: 1,
                },
                &secret_encryption
            ),
            ManagerCredentialSnapshot::Unavailable(CredentialUnavailableReason::InvalidVerifier)
        ));
    }
}
