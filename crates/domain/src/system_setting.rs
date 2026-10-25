//! Closed business settings. This registry does not expose arbitrary config keys.
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemSettingKey {
    UserMaxKeysPerUser,
    UserDefaultGroupId,
    FxAutomaticEnabled,
    DiagnosticConsumerKeyId,
}

impl SystemSettingKey {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UserMaxKeysPerUser => "user.max_keys_per_user",
            Self::UserDefaultGroupId => "user.default_group_id",
            Self::FxAutomaticEnabled => "fx.automatic_enabled",
            Self::DiagnosticConsumerKeyId => "diagnostic.consumer_key_id",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemSettingValue {
    UserMaxKeysPerUser(i32),
    UserDefaultGroupId(Option<i64>),
    FxAutomaticEnabled(bool),
    DiagnosticConsumerKeyId(Option<i64>),
}

impl SystemSettingValue {
    pub const fn key(self) -> SystemSettingKey {
        match self {
            Self::UserMaxKeysPerUser(_) => SystemSettingKey::UserMaxKeysPerUser,
            Self::UserDefaultGroupId(_) => SystemSettingKey::UserDefaultGroupId,
            Self::FxAutomaticEnabled(_) => SystemSettingKey::FxAutomaticEnabled,
            Self::DiagnosticConsumerKeyId(_) => SystemSettingKey::DiagnosticConsumerKeyId,
        }
    }
    pub fn canonical_json(self) -> String {
        match self {
            Self::UserMaxKeysPerUser(value) => value.to_string(),
            Self::UserDefaultGroupId(value) => {
                value.map_or_else(|| "null".into(), |id| id.to_string())
            }
            Self::FxAutomaticEnabled(value) => value.to_string(),
            Self::DiagnosticConsumerKeyId(value) => {
                value.map_or_else(|| "null".into(), |id| id.to_string())
            }
        }
    }
    fn validate(self) -> Result<(), SystemSettingError> {
        match self {
            Self::UserMaxKeysPerUser(limit) if limit <= 0 => Err(SystemSettingError::InvalidValue),
            Self::UserDefaultGroupId(Some(id)) if id <= 0 => Err(SystemSettingError::InvalidValue),
            Self::DiagnosticConsumerKeyId(Some(id)) if id <= 0 => {
                Err(SystemSettingError::InvalidValue)
            }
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
    /// New keys start at revision zero, independently of any retired source state.
    pub fn initialize(
        value: SystemSettingValue,
        updated_at: i64,
    ) -> Result<Self, SystemSettingError> {
        Self::decode(value.key(), &value.canonical_json(), 1, 0, updated_at)
    }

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
            SystemSettingKey::FxAutomaticEnabled => SystemSettingValue::FxAutomaticEnabled(
                serde_json::from_str(value_json).map_err(|_| SystemSettingError::InvalidValue)?,
            ),
            SystemSettingKey::DiagnosticConsumerKeyId => {
                SystemSettingValue::DiagnosticConsumerKeyId(
                    serde_json::from_str(value_json)
                        .map_err(|_| SystemSettingError::InvalidValue)?,
                )
            }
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
    fn diagnostic_consumer_key_is_empty_at_revision_zero_and_uses_shared_cas() {
        let initial =
            SystemSetting::initialize(SystemSettingValue::DiagnosticConsumerKeyId(None), 100)
                .unwrap();
        assert_eq!(initial.key().as_str(), "diagnostic.consumer_key_id");
        assert_eq!(initial.value().canonical_json(), "null");
        assert_eq!(initial.revision(), 0);
        let selected = initial
            .change(
                0,
                101,
                SystemSettingValue::DiagnosticConsumerKeyId(Some(i64::MAX)),
            )
            .unwrap();
        assert_eq!(selected.value().canonical_json(), i64::MAX.to_string());
        assert_eq!(selected.revision(), 1);
        assert_eq!(selected.change(1, 102, selected.value()).unwrap(), selected);
        assert_eq!(
            selected.change(0, 102, initial.value()),
            Err(SystemSettingError::RevisionConflict)
        );
        assert_eq!(
            selected.change(1, 99, initial.value()),
            Err(SystemSettingError::InvalidState)
        );
        assert_eq!(
            selected.change(1, 102, SystemSettingValue::UserDefaultGroupId(None)),
            Err(SystemSettingError::WrongKind)
        );
        let cleared = selected.change(1, 102, initial.value()).unwrap();
        assert_eq!(cleared.revision(), 2);
        assert_eq!(cleared.value(), initial.value());
        assert!(DefaultGroupSetting::try_from(selected).is_err());
    }
    #[test]
    fn diagnostic_consumer_key_rejects_nonpositive_ids_credentials_and_settings_objects() {
        for raw in [
            "0",
            "-1",
            "1.0",
            "true",
            "\"1\"",
            "\"secret\"",
            "[]",
            "{}",
            "{\"arbitrary.key\":1}",
            "9223372036854775808",
        ] {
            assert!(
                SystemSetting::decode(SystemSettingKey::DiagnosticConsumerKeyId, raw, 1, 0, 100)
                    .is_err(),
                "{raw}"
            );
        }
        assert!(
            SystemSetting::initialize(SystemSettingValue::DiagnosticConsumerKeyId(Some(0)), 100)
                .is_err()
        );
        assert!(
            SystemSetting::initialize(SystemSettingValue::DiagnosticConsumerKeyId(Some(-1)), 100)
                .is_err()
        );
        assert!(
            SystemSetting::decode(SystemSettingKey::DiagnosticConsumerKeyId, "null", 2, 0, 100)
                .is_err()
        );
    }
    #[test]
    fn fx_setting_is_a_strict_boolean_in_the_shared_closed_registry() {
        for enabled in [false, true] {
            let s = SystemSetting::initialize(SystemSettingValue::FxAutomaticEnabled(enabled), 100)
                .unwrap();
            assert_eq!(s.key().as_str(), "fx.automatic_enabled");
            assert_eq!(s.revision(), 0);
            assert_eq!(s.value().canonical_json(), enabled.to_string());
            assert_eq!(
                SystemSetting::decode(s.key(), &format!(" {enabled} "), 1, 0, 100).unwrap(),
                s
            );
            assert_eq!(
                DefaultGroupSetting::try_from(s),
                Err(SystemSettingError::WrongKind)
            );
        }
        for raw in ["1", "0", "null", "\"true\"", "{}", "[]", "true false"] {
            assert_eq!(
                SystemSetting::decode(SystemSettingKey::FxAutomaticEnabled, raw, 1, 0, 100),
                Err(SystemSettingError::InvalidValue)
            );
        }
        assert!(
            SystemSetting::decode(SystemSettingKey::FxAutomaticEnabled, "true", 2, 0, 100).is_err()
        );
        assert!(
            SystemSetting::decode(SystemSettingKey::FxAutomaticEnabled, "true", 1, -1, 100)
                .is_err()
        );
        assert!(
            SystemSetting::initialize(SystemSettingValue::FxAutomaticEnabled(true), -1).is_err()
        );
    }

    #[test]
    fn fx_setting_revision_changes_only_with_boolean_value() {
        let initial =
            SystemSetting::initialize(SystemSettingValue::FxAutomaticEnabled(true), 100).unwrap();
        assert_eq!(initial.change(0, 200, initial.value()).unwrap(), initial);
        let off = initial
            .change(0, 200, SystemSettingValue::FxAutomaticEnabled(false))
            .unwrap();
        assert_eq!((off.revision(), off.updated_at()), (1, 200));
        assert_eq!(
            off.change(0, 300, SystemSettingValue::FxAutomaticEnabled(true)),
            Err(SystemSettingError::RevisionConflict)
        );
        assert_eq!(
            off.change(1, 199, off.value()),
            Err(SystemSettingError::InvalidState)
        );
        assert_eq!(
            off.change(1, 300, SystemSettingValue::UserDefaultGroupId(None)),
            Err(SystemSettingError::WrongKind)
        );
    }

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
