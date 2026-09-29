//! Per-User Key count policy. Enforcement must still be atomic in persistence.

use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use thiserror::Error;

pub const DEFAULT_MAX_KEYS_PER_USER: i32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct UserKeyPolicy {
    max_keys_per_user: i32,
    revision: i64,
}

impl<'de> Deserialize<'de> for UserKeyPolicy {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            max_keys_per_user: i64,
            revision: i64,
        }
        let wire = Wire::deserialize(deserializer)?;
        Self::try_new(wire.max_keys_per_user, wire.revision).map_err(D::Error::custom)
    }
}

impl Default for UserKeyPolicy {
    fn default() -> Self {
        Self {
            max_keys_per_user: DEFAULT_MAX_KEYS_PER_USER,
            revision: 0,
        }
    }
}

impl UserKeyPolicy {
    pub fn try_new(max_keys_per_user: i64, revision: i64) -> Result<Self, UserKeyPolicyError> {
        let max_keys_per_user =
            i32::try_from(max_keys_per_user).map_err(|_| UserKeyPolicyError::InvalidLimit)?;
        if max_keys_per_user <= 0 {
            return Err(UserKeyPolicyError::InvalidLimit);
        }
        if revision < 0 {
            return Err(UserKeyPolicyError::InvalidRevision);
        }
        Ok(Self {
            max_keys_per_user,
            revision,
        })
    }

    pub const fn max_keys_per_user(self) -> i32 {
        self.max_keys_per_user
    }

    pub const fn revision(self) -> i64 {
        self.revision
    }

    pub fn capacity(self, active_key_roots: u64) -> UserKeyCapacity {
        UserKeyCapacity {
            active_key_roots,
            max_keys_per_user: self.max_keys_per_user,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserKeyCapacity {
    pub active_key_roots: u64,
    pub max_keys_per_user: i32,
}

impl UserKeyCapacity {
    pub fn can_issue(self) -> bool {
        self.active_key_roots < self.max_keys_per_user as u64
    }

    pub fn can_replace_credential(self) -> bool {
        self.active_key_roots <= self.max_keys_per_user as u64
    }

    pub const fn can_revoke(self) -> bool {
        true
    }

    pub const fn existing_credential_retains_lifecycle(self) -> bool {
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum UserKeyPolicyError {
    #[error("max_keys_per_user must be a positive signed 32-bit integer")]
    InvalidLimit,
    #[error("User Key policy revision must be nonnegative")]
    InvalidRevision,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_matrix_preserves_existing_credentials() {
        let policy = UserKeyPolicy::try_new(5, 3).unwrap();
        assert_eq!(policy.max_keys_per_user(), 5);
        assert_eq!(policy.revision(), 3);
        for (count, issue, replace) in [(4, true, true), (5, false, true), (6, false, false)] {
            let capacity = policy.capacity(count);
            assert_eq!(capacity.can_issue(), issue);
            assert_eq!(capacity.can_replace_credential(), replace);
            assert!(capacity.can_revoke());
            assert!(capacity.existing_credential_retains_lifecycle());
        }
    }

    #[test]
    fn limit_must_fit_positive_database_integer() {
        assert_eq!(UserKeyPolicy::default().max_keys_per_user(), 5);
        for limit in [-1, 0, i64::from(i32::MAX) + 1] {
            assert_eq!(
                UserKeyPolicy::try_new(limit, 0),
                Err(UserKeyPolicyError::InvalidLimit)
            );
        }
        assert!(UserKeyPolicy::try_new(i64::from(i32::MAX), 0).is_ok());
        assert_eq!(
            UserKeyPolicy::try_new(5, -1),
            Err(UserKeyPolicyError::InvalidRevision)
        );
        assert!(
            serde_json::from_str::<UserKeyPolicy>(r#"{"max_keys_per_user":0,"revision":0}"#)
                .is_err()
        );
    }
}
