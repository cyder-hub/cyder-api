//! Login credential invariants for the shared User identity. This object is
//! intentionally separate from UserRoot and has no serialization contract.

use std::fmt;

use thiserror::Error;
use zeroize::Zeroizing;

use crate::user::UserRole;

use super::{
    PasswordPolicyError, normalize_password, validate_manager_credential_epoch,
    validate_manager_credential_fields,
};

pub struct UserCredentialRecord {
    pub user_id: i64,
    pub role: UserRole,
    pub is_enabled: bool,
    pub password_verifier: Option<String>,
    pub credential_epoch: String,
    pub credential_revision: i64,
    pub credential_created_at: Option<i64>,
    pub credential_updated_at: Option<i64>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct UserCredentialState {
    user_id: i64,
    role: UserRole,
    is_enabled: bool,
    password_verifier: Option<String>,
    credential_epoch: String,
    credential_revision: i64,
    credential_created_at: Option<i64>,
    credential_updated_at: Option<i64>,
}

impl fmt::Debug for UserCredentialState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UserCredentialState")
            .field("user_id", &self.user_id)
            .field("role", &self.role)
            .field("is_enabled", &self.is_enabled)
            .field("has_password", &self.password_verifier.is_some())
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
    #[error("administrator credentials require a password")]
    AdminWithoutPassword,
    #[error("manager credentials require a password")]
    ManagerWithoutPassword,
    #[error("password verifier must be a bounded Argon2id PHC value")]
    InvalidVerifier,
    #[error("credential epoch must be a canonical UUID")]
    InvalidEpoch,
    #[error("credential revision is invalid")]
    InvalidRevision,
    #[error("credential timestamps are invalid")]
    InvalidTime,
    #[error("credential revision conflict")]
    RevisionConflict,
    #[error("new credential epoch must differ from the current epoch")]
    EpochUnchanged,
    #[error("credential revision overflow")]
    RevisionOverflow,
}

impl UserCredentialState {
    pub fn historical_user(user_id: i64, epoch: String) -> Result<Self, UserCredentialStateError> {
        Self::from_record(UserCredentialRecord {
            user_id,
            role: UserRole::User,
            is_enabled: true,
            password_verifier: None,
            credential_epoch: epoch,
            credential_revision: 0,
            credential_created_at: None,
            credential_updated_at: None,
        })
    }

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

    pub fn migrated_admin(
        user_id: i64,
        verifier: String,
        epoch: String,
        created_at: i64,
        updated_at: i64,
    ) -> Result<Self, UserCredentialStateError> {
        Self::new_with_password(
            user_id,
            UserRole::Admin,
            verifier,
            epoch,
            created_at,
            updated_at,
        )
    }

    fn new_with_password(
        user_id: i64,
        role: UserRole,
        verifier: String,
        epoch: String,
        created_at: i64,
        updated_at: i64,
    ) -> Result<Self, UserCredentialStateError> {
        Self::from_record(UserCredentialRecord {
            user_id,
            role,
            is_enabled: true,
            password_verifier: Some(verifier),
            credential_epoch: epoch,
            credential_revision: 1,
            credential_created_at: Some(created_at),
            credential_updated_at: Some(updated_at),
        })
    }

    pub fn from_record(record: UserCredentialRecord) -> Result<Self, UserCredentialStateError> {
        if record.user_id <= 0 {
            return Err(UserCredentialStateError::InvalidId);
        }
        if record.role.is_admin() && !record.is_enabled {
            return Err(UserCredentialStateError::AdminDisabled);
        }
        if record.role.is_admin() && record.password_verifier.is_none() {
            return Err(UserCredentialStateError::AdminWithoutPassword);
        }
        if record.role == UserRole::Manager && record.password_verifier.is_none() {
            return Err(UserCredentialStateError::ManagerWithoutPassword);
        }
        if record.credential_revision < 0 {
            return Err(UserCredentialStateError::InvalidRevision);
        }
        validate_manager_credential_epoch(&record.credential_epoch)
            .map_err(|_| UserCredentialStateError::InvalidEpoch)?;
        match (
            &record.password_verifier,
            record.credential_created_at,
            record.credential_updated_at,
        ) {
            (None, None, None) if record.credential_revision == 0 => {}
            (Some(verifier), Some(created), Some(updated))
                if record.credential_revision >= 1 && created >= 0 && updated >= created =>
            {
                validate_manager_credential_fields(verifier, &record.credential_epoch)
                    .map_err(|_| UserCredentialStateError::InvalidVerifier)?;
            }
            (None, None, None) => return Err(UserCredentialStateError::InvalidRevision),
            _ => return Err(UserCredentialStateError::InvalidTime),
        }
        Ok(Self {
            user_id: record.user_id,
            role: record.role,
            is_enabled: record.is_enabled,
            password_verifier: record.password_verifier,
            credential_epoch: record.credential_epoch,
            credential_revision: record.credential_revision,
            credential_created_at: record.credential_created_at,
            credential_updated_at: record.credential_updated_at,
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

    pub const fn has_password(&self) -> bool {
        self.password_verifier.is_some()
    }

    pub const fn can_authenticate(&self) -> bool {
        self.is_enabled && self.has_password()
    }

    pub const fn credential_revision(&self) -> i64 {
        self.credential_revision
    }

    pub fn credential_epoch(&self) -> &str {
        &self.credential_epoch
    }

    pub fn password_verifier(&self) -> Option<&str> {
        self.password_verifier.as_deref()
    }

    pub const fn credential_created_at(&self) -> Option<i64> {
        self.credential_created_at
    }

    pub const fn credential_updated_at(&self) -> Option<i64> {
        self.credential_updated_at
    }

    pub fn replace_password(
        &self,
        expected_revision: i64,
        verifier: String,
        epoch: String,
        now: i64,
    ) -> Result<Self, UserCredentialStateError> {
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
            password_verifier: Some(verifier),
            credential_epoch: epoch,
            credential_revision: next_revision,
            credential_created_at: Some(self.credential_created_at.unwrap_or(now)),
            credential_updated_at: Some(now),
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
    fn historical_user_cannot_authenticate_until_password_is_initialized() {
        let old = UserCredentialState::historical_user(7, EPOCH_A.into()).unwrap();
        assert!(!old.can_authenticate());
        assert!(!old.has_password());
        assert_eq!(old.credential_revision(), 0);
        assert_eq!(old.credential_created_at(), None);
        let initialized = old
            .replace_password(0, VERIFIER.into(), EPOCH_B.into(), 100)
            .unwrap();
        assert!(initialized.can_authenticate());
        assert_eq!(initialized.credential_revision(), 1);
        assert_eq!(initialized.credential_created_at(), Some(100));
        assert_eq!(initialized.credential_updated_at(), Some(100));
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
        let migrated =
            UserCredentialState::migrated_admin(8, VERIFIER.into(), EPOCH_A.into(), 10, 100)
                .unwrap();
        assert_eq!(
            (
                migrated.credential_created_at(),
                migrated.credential_updated_at()
            ),
            (Some(10), Some(100))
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
            password_verifier: Some(VERIFIER.into()),
            credential_epoch: EPOCH_A.into(),
            credential_revision: 1,
            credential_created_at: Some(10),
            credential_updated_at: Some(100),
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
        assert_eq!(next.credential_created_at(), Some(100));
        assert_eq!(next.credential_updated_at(), Some(101));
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
