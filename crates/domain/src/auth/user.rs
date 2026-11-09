//! Login credential invariants for the shared User identity. This object is
//! intentionally separate from UserRoot and has no serialization contract.

use std::fmt;

use thiserror::Error;
use zeroize::Zeroizing;

use crate::user::UserRole;

use super::{
    PasswordPolicyError, normalize_password, validate_credential_epoch, validate_credential_fields,
};

pub struct UserCredentialRecord {
    pub user_id: i64,
    pub role: UserRole,
    pub is_enabled: bool,
    pub password_verifier: String,
    pub credential_epoch: String,
    pub credential_revision: i64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct UserCredentialState {
    user_id: i64,
    role: UserRole,
    is_enabled: bool,
    password_verifier: String,
    credential_epoch: String,
    credential_revision: i64,
}

impl fmt::Debug for UserCredentialState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UserCredentialState")
            .field("user_id", &self.user_id)
            .field("role", &self.role)
            .field("is_enabled", &self.is_enabled)
            .field("credential_revision", &self.credential_revision)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum UserCredentialStateError {
    #[error("User ID is invalid")]
    InvalidId,
    #[error("the sole administrator cannot be disabled")]
    AdminDisabled,
    #[error("password verifier must be a bounded Argon2id PHC value")]
    InvalidVerifier,
    #[error("credential epoch must be a canonical UUID")]
    InvalidEpoch,
    #[error("credential revision is invalid")]
    InvalidRevision,
    #[error("credential operation timestamp is invalid")]
    InvalidTime,
    #[error("credential revision conflict")]
    RevisionConflict,
    #[error("new credential epoch must differ from the current epoch")]
    EpochUnchanged,
    #[error("credential revision overflow")]
    RevisionOverflow,
}

impl UserCredentialState {
    pub fn new_user(
        user_id: i64,
        verifier: String,
        epoch: String,
        now: i64,
    ) -> Result<Self, UserCredentialStateError> {
        Self::new_with_password(user_id, UserRole::User, verifier, epoch, now, now)
    }

    pub fn bootstrap_admin(
        user_id: i64,
        verifier: String,
        epoch: String,
        now: i64,
    ) -> Result<Self, UserCredentialStateError> {
        Self::new_with_password(user_id, UserRole::Admin, verifier, epoch, now, now)
    }

    fn new_with_password(
        user_id: i64,
        role: UserRole,
        verifier: String,
        epoch: String,
        created_at: i64,
        updated_at: i64,
    ) -> Result<Self, UserCredentialStateError> {
        if created_at < 0 || updated_at < created_at {
            return Err(UserCredentialStateError::InvalidTime);
        }
        if epoch == "00000000-0000-0000-0000-000000000000" {
            return Err(UserCredentialStateError::InvalidEpoch);
        }
        Self::from_record(UserCredentialRecord {
            user_id,
            role,
            is_enabled: true,
            password_verifier: verifier,
            credential_epoch: epoch,
            credential_revision: 1,
        })
    }

    pub fn from_record(record: UserCredentialRecord) -> Result<Self, UserCredentialStateError> {
        if record.user_id <= 0 {
            return Err(UserCredentialStateError::InvalidId);
        }
        if record.role.is_admin() && !record.is_enabled {
            return Err(UserCredentialStateError::AdminDisabled);
        }
        if record.credential_revision < 1 {
            return Err(UserCredentialStateError::InvalidRevision);
        }
        validate_credential_epoch(&record.credential_epoch)
            .map_err(|_| UserCredentialStateError::InvalidEpoch)?;
        validate_credential_fields(&record.password_verifier, &record.credential_epoch)
            .map_err(|_| UserCredentialStateError::InvalidVerifier)?;
        Ok(Self {
            user_id: record.user_id,
            role: record.role,
            is_enabled: record.is_enabled,
            password_verifier: record.password_verifier,
            credential_epoch: record.credential_epoch,
            credential_revision: record.credential_revision,
        })
    }

    pub const fn user_id(&self) -> i64 {
        self.user_id
    }

    pub const fn role(&self) -> UserRole {
        self.role
    }

    pub const fn is_enabled(&self) -> bool {
        self.is_enabled
    }

    pub const fn can_authenticate(&self) -> bool {
        self.is_enabled
    }

    pub const fn credential_revision(&self) -> i64 {
        self.credential_revision
    }

    pub fn credential_epoch(&self) -> &str {
        &self.credential_epoch
    }

    pub fn password_verifier(&self) -> &str {
        &self.password_verifier
    }

    pub fn replace_password(
        &self,
        expected_revision: i64,
        verifier: String,
        epoch: String,
        now: i64,
    ) -> Result<Self, UserCredentialStateError> {
        if now < 0 {
            return Err(UserCredentialStateError::InvalidTime);
        }
        if expected_revision != self.credential_revision {
            return Err(UserCredentialStateError::RevisionConflict);
        }
        if epoch == self.credential_epoch {
            return Err(UserCredentialStateError::EpochUnchanged);
        }
        let next_revision = self
            .credential_revision
            .checked_add(1)
            .ok_or(UserCredentialStateError::RevisionOverflow)?;
        Self::from_record(UserCredentialRecord {
            user_id: self.user_id,
            role: self.role,
            is_enabled: self.is_enabled,
            password_verifier: verifier,
            credential_epoch: epoch,
            credential_revision: next_revision,
        })
    }
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum PasswordChangeError {
    #[error("new password does not meet the password policy: {0:?}")]
    Policy(PasswordPolicyError),
    #[error("new password must differ from the current password")]
    SamePassword,
}

pub fn normalize_password_change(
    current: &str,
    next: &str,
) -> Result<Zeroizing<String>, PasswordChangeError> {
    let normalized_next = normalize_password(next).map_err(PasswordChangeError::Policy)?;
    let normalized_current = normalize_password(current).map_err(PasswordChangeError::Policy)?;
    if normalized_next.as_str() == normalized_current.as_str() {
        return Err(PasswordChangeError::SamePassword);
    }
    Ok(normalized_next)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture";
    const EPOCH_A: &str = "018fa7d8-6a00-7c9a-8f7e-111111111111";
    const EPOCH_B: &str = "018fa7d8-6a00-7c9a-8f7e-222222222222";

    #[test]
    fn every_role_requires_a_password_and_positive_credential_revision() {
        for role in [UserRole::Admin, UserRole::Manager, UserRole::User] {
            for revision in [0, -1] {
                assert_eq!(
                    UserCredentialState::from_record(UserCredentialRecord {
                        user_id: 7,
                        role,
                        is_enabled: true,
                        password_verifier: VERIFIER.into(),
                        credential_epoch: EPOCH_A.into(),
                        credential_revision: revision,
                    }),
                    Err(UserCredentialStateError::InvalidRevision)
                );
            }
            assert_eq!(
                UserCredentialState::from_record(UserCredentialRecord {
                    user_id: 7,
                    role,
                    is_enabled: true,
                    password_verifier: String::new(),
                    credential_epoch: EPOCH_A.into(),
                    credential_revision: 1,
                }),
                Err(UserCredentialStateError::InvalidVerifier)
            );
        }
        for role in [UserRole::Manager, UserRole::User] {
            let state = UserCredentialState::from_record(UserCredentialRecord {
                user_id: 7,
                role,
                is_enabled: false,
                password_verifier: VERIFIER.into(),
                credential_epoch: EPOCH_A.into(),
                credential_revision: 1,
            })
            .unwrap();
            assert!(!state.can_authenticate());
            assert_eq!(state.password_verifier(), VERIFIER);
        }
        assert_eq!(
            UserCredentialState::new_user(
                7,
                VERIFIER.into(),
                "00000000-0000-0000-0000-000000000000".into(),
                100
            ),
            Err(UserCredentialStateError::InvalidEpoch)
        );
    }

    #[test]
    fn new_user_and_admin_credentials_require_valid_password_state() {
        assert!(
            UserCredentialState::new_user(7, VERIFIER.into(), EPOCH_A.into(), 100)
                .unwrap()
                .can_authenticate()
        );
        assert_eq!(
            UserCredentialState::bootstrap_admin(8, VERIFIER.into(), EPOCH_A.into(), 100)
                .unwrap()
                .role(),
            UserRole::Admin
        );
        assert_eq!(
            UserCredentialState::new_user(7, "plaintext password".into(), EPOCH_A.into(), 100),
            Err(UserCredentialStateError::InvalidVerifier)
        );
        assert_eq!(
            UserCredentialState::new_user(7, VERIFIER.into(), "bad-epoch".into(), 100),
            Err(UserCredentialStateError::InvalidEpoch)
        );
        assert_eq!(
            UserCredentialState::new_user(0, VERIFIER.into(), EPOCH_A.into(), 100),
            Err(UserCredentialStateError::InvalidId)
        );
        let disabled = UserCredentialState::from_record(UserCredentialRecord {
            user_id: 8,
            role: UserRole::Admin,
            is_enabled: false,
            password_verifier: VERIFIER.into(),
            credential_epoch: EPOCH_A.into(),
            credential_revision: 1,
        });
        assert_eq!(disabled, Err(UserCredentialStateError::AdminDisabled));
    }

    #[test]
    fn credential_revision_and_epoch_cannot_be_reused() {
        let state = UserCredentialState::new_user(7, VERIFIER.into(), EPOCH_A.into(), 100).unwrap();
        assert_eq!(
            state.replace_password(0, VERIFIER.into(), EPOCH_B.into(), 101),
            Err(UserCredentialStateError::RevisionConflict)
        );
        assert_eq!(
            state.replace_password(1, VERIFIER.into(), EPOCH_A.into(), 101),
            Err(UserCredentialStateError::EpochUnchanged)
        );
        let next = state
            .replace_password(1, VERIFIER.into(), EPOCH_B.into(), 101)
            .unwrap();
        assert_eq!(next.credential_revision(), 2);
        assert_eq!(next.credential_epoch(), EPOCH_B);
        assert_eq!(next.password_verifier(), VERIFIER);
        assert!(!format!("{next:?}").contains(VERIFIER));
        assert!(!format!("{next:?}").contains(EPOCH_B));
    }

    #[test]
    fn changed_password_uses_nfc_code_points_preserves_whitespace_and_rejects_same_value() {
        assert_eq!(
            normalize_password_change("abcdefghijklmn\u{e9}", "abcdefghijklmn e\u{301}"),
            Ok(Zeroizing::new("abcdefghijklmn é".into()))
        );
        assert_eq!(
            normalize_password_change("abcdefghijklmn\u{e9}", "abcdefghijklmne\u{301}"),
            Err(PasswordChangeError::SamePassword)
        );
        assert_eq!(
            normalize_password_change("abcdefghijklmno", "abcdefghijklmno ")
                .unwrap()
                .as_str(),
            "abcdefghijklmno "
        );
        assert_eq!(
            normalize_password_change("abcdefghijklmno", "short"),
            Err(PasswordChangeError::Policy(PasswordPolicyError::TooShort))
        );
    }
}
