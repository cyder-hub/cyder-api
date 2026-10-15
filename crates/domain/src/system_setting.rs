//! Closed business settings. This registry does not expose arbitrary config keys.
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemSettingKey {
    UserMaxKeysPerUser,
    UserDefaultGroupId,
}

impl SystemSettingKey {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UserMaxKeysPerUser => "user.max_keys_per_user",
            Self::UserDefaultGroupId => "user.default_group_id",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemSettingValue {
    UserMaxKeysPerUser(i32),
    UserDefaultGroupId(Option<i64>),
}

impl SystemSettingValue {
    pub const fn key(self) -> SystemSettingKey {
        match self {
            Self::UserMaxKeysPerUser(_) => SystemSettingKey::UserMaxKeysPerUser,
            Self::UserDefaultGroupId(_) => SystemSettingKey::UserDefaultGroupId,
        }
    }
    pub fn canonical_json(self) -> String {
        match self {
            Self::UserMaxKeysPerUser(value) => value.to_string(),
            Self::UserDefaultGroupId(value) => {
                value.map_or_else(|| "null".into(), |id| id.to_string())
            }
        }
    }
    fn validate(self) -> Result<(), SystemSettingError> {
        match self {
            Self::UserMaxKeysPerUser(limit) if limit <= 0 => Err(SystemSettingError::InvalidValue),
            Self::UserDefaultGroupId(Some(id)) if id <= 0 => Err(SystemSettingError::InvalidValue),
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemSetting {
    value: SystemSettingValue,
    revision: i64,
    updated_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum SystemSettingError {
    #[error("business setting value is invalid")]
    InvalidValue,
    #[error("business setting schema version is unsupported")]
    InvalidSchemaVersion,
    #[error("business setting revision or time is invalid")]
    InvalidState,
    #[error("business setting revision conflict")]
    RevisionConflict,
    #[error("business setting revision exhausted")]
    Overflow,
    #[error("business setting key and value do not match")]
    WrongKind,
}

impl SystemSetting {
    pub fn decode(
        key: SystemSettingKey,
        value_json: &str,
        schema_version: i32,
        revision: i64,
        updated_at: i64,
    ) -> Result<Self, SystemSettingError> {
        if schema_version != 1 {
            return Err(SystemSettingError::InvalidSchemaVersion);
        }
        let value = match key {
            SystemSettingKey::UserMaxKeysPerUser => {
                let number: i64 = serde_json::from_str(value_json)
                    .map_err(|_| SystemSettingError::InvalidValue)?;
                SystemSettingValue::UserMaxKeysPerUser(
                    i32::try_from(number).map_err(|_| SystemSettingError::InvalidValue)?,
                )
            }
            SystemSettingKey::UserDefaultGroupId => SystemSettingValue::UserDefaultGroupId(
                serde_json::from_str(value_json).map_err(|_| SystemSettingError::InvalidValue)?,
            ),
        };
        value.validate()?;
        if revision < 0 || updated_at < 0 {
            return Err(SystemSettingError::InvalidState);
        }
        Ok(Self {
            value,
            revision,
            updated_at,
        })
    }
    pub const fn key(self) -> SystemSettingKey {
        self.value.key()
    }
    pub const fn value(self) -> SystemSettingValue {
        self.value
    }
    pub const fn revision(self) -> i64 {
        self.revision
    }
    pub const fn updated_at(self) -> i64 {
        self.updated_at
    }
    pub fn change(
        self,
        expected_revision: i64,
        now_ms: i64,
        value: SystemSettingValue,
    ) -> Result<Self, SystemSettingError> {
        if self.revision != expected_revision {
            return Err(SystemSettingError::RevisionConflict);
        }
        if now_ms < self.updated_at {
            return Err(SystemSettingError::InvalidState);
        }
        if value.key() != self.key() {
            return Err(SystemSettingError::WrongKind);
        }
        value.validate()?;
        if value == self.value {
            return Ok(self);
        }
        Ok(Self {
            value,
            revision: self
                .revision
                .checked_add(1)
                .ok_or(SystemSettingError::Overflow)?,
            updated_at: now_ms,
        })
    }
}

/// The specialized GroupManagement API exposes only the default-group setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct DefaultGroupSetting {
    pub default_group_id: Option<i64>,
    pub revision: i64,
    pub updated_at: i64,
}

impl TryFrom<SystemSetting> for DefaultGroupSetting {
    type Error = SystemSettingError;
    fn try_from(setting: SystemSetting) -> Result<Self, Self::Error> {
        match setting.value() {
            SystemSettingValue::UserDefaultGroupId(default_group_id) => Ok(Self {
                default_group_id,
                revision: setting.revision(),
                updated_at: setting.updated_at(),
            }),
            _ => Err(SystemSettingError::WrongKind),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_setting_keys_reject_bad_json_types_versions_and_values() {
        for value in [
            "0",
            "-1",
            "2147483648",
            "5.0",
            "\"5\"",
            "null",
            "true",
            "{}",
        ] {
            assert!(
                SystemSetting::decode(SystemSettingKey::UserMaxKeysPerUser, value, 1, 0, 100)
                    .is_err()
            );
        }
        for value in ["0", "-1", "1.0", "\"1\"", "false", "{}"] {
            assert!(
                SystemSetting::decode(SystemSettingKey::UserDefaultGroupId, value, 1, 0, 100)
                    .is_err()
            );
        }
        assert_eq!(
            SystemSetting::decode(SystemSettingKey::UserDefaultGroupId, "null", 1, 3, 100)
                .unwrap()
                .value(),
            SystemSettingValue::UserDefaultGroupId(None)
        );
        assert!(
            SystemSetting::decode(SystemSettingKey::UserMaxKeysPerUser, "5", 2, 0, 100).is_err()
        );
    }
    #[test]
    fn setting_cas_noop_clock_and_overflow_are_independent() {
        let initial =
            SystemSetting::decode(SystemSettingKey::UserMaxKeysPerUser, " 5 ", 1, 3, 100).unwrap();
        assert_eq!(initial.value().canonical_json(), "5");
        assert_eq!(initial.change(3, 101, initial.value()).unwrap(), initial);
        assert_eq!(
            initial.change(2, 101, initial.value()),
            Err(SystemSettingError::RevisionConflict)
        );
        let changed = initial
            .change(3, 101, SystemSettingValue::UserMaxKeysPerUser(6))
            .unwrap();
        assert_eq!((changed.revision(), changed.updated_at()), (4, 101));
        assert_eq!(
            changed.change(4, 100, changed.value()),
            Err(SystemSettingError::InvalidState)
        );
        assert_eq!(
            initial.change(3, 101, SystemSettingValue::UserDefaultGroupId(None)),
            Err(SystemSettingError::WrongKind)
        );
        let exhausted = SystemSetting::decode(
            SystemSettingKey::UserDefaultGroupId,
            "null",
            1,
            i64::MAX,
            100,
        )
        .unwrap();
        assert_eq!(
            exhausted.change(i64::MAX, 101, exhausted.value()).unwrap(),
            exhausted
        );
        assert_eq!(
            exhausted.change(
                i64::MAX,
                101,
                SystemSettingValue::UserDefaultGroupId(Some(9))
            ),
            Err(SystemSettingError::Overflow)
        );
    }
}
