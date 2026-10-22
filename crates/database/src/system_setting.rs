use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use cyder_domain::system_setting::{SystemSetting, SystemSettingError, SystemSettingKey};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Integer, Text},
};
use thiserror::Error;

pub struct SystemSettingRepository;

#[derive(Debug, Error)]
pub enum SystemSettingRepositoryError {
    #[error("business setting is invalid: {0}")]
    Invalid(#[from] SystemSettingError),
    #[error("required business setting {0} is missing or inconsistent")]
    Inconsistent(&'static str),
    #[error("database operation failed: {0}")]
    Database(#[from] diesel::result::Error),
    #[error("database runtime failed: {0}")]
    Runtime(#[from] PersistenceError),
}

#[derive(QueryableByName)]
pub(crate) struct SettingRow {
    #[diesel(sql_type=Text)]
    value_json: String,
    #[diesel(sql_type=Integer)]
    schema_version: i32,
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
}

impl SettingRow {
    pub(crate) fn decode(
        self,
        key: SystemSettingKey,
    ) -> Result<SystemSetting, SystemSettingRepositoryError> {
        SystemSetting::decode(
            key,
            &self.value_json,
            self.schema_version,
            self.revision,
            self.updated_at,
        )
        .map_err(|_| SystemSettingRepositoryError::Inconsistent(key.as_str()))
    }
}

macro_rules! load_setting {
    ($conn:expr, $key:expr) => {{
        let key = $key;
        diesel::OptionalExtension::optional(diesel_async::RunQueryDsl::get_result::<crate::system_setting::SettingRow>(
            diesel::sql_query("SELECT value_json,schema_version,revision,updated_at FROM system_setting WHERE setting_key=$1")
                .bind::<diesel::sql_types::Text,_>(key.as_str()), &mut *$conn,
        ).await)?.ok_or(crate::system_setting::SystemSettingRepositoryError::Inconsistent(key.as_str()))?.decode(key)?
    }};
}
pub(crate) use load_setting;

/// Locks only this setting row. The caller preserves its business lock order.
macro_rules! lock_setting {
    ($conn:expr, $key:expr) => {{
        let key = $key;
        let locked = diesel_async::RunQueryDsl::execute(
            diesel::sql_query("UPDATE system_setting SET revision=revision WHERE setting_key=$1")
                .bind::<diesel::sql_types::Text, _>(key.as_str()),
            &mut *$conn,
        )
        .await?;
        if locked != 1 {
            return Err(
                crate::system_setting::SystemSettingRepositoryError::Inconsistent(key.as_str())
                    .into(),
            );
        }
        crate::system_setting::load_setting!($conn, key)
    }};
}
pub(crate) use lock_setting;

macro_rules! write_setting {
    ($conn:expr, $current:expr, $expected:expr, $now_ms:expr, $value:expr) => {{
        let current = $current;
        let next = current.change($expected, $now_ms, $value).map_err(crate::system_setting::SystemSettingRepositoryError::from)?;
        if next != current {
            let changed = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE system_setting SET value_json=$1,revision=$2,updated_at=$3 WHERE setting_key=$4 AND revision=$5 AND schema_version=1")
                .bind::<diesel::sql_types::Text,_>(next.value().canonical_json())
                .bind::<diesel::sql_types::BigInt,_>(next.revision())
                .bind::<diesel::sql_types::BigInt,_>(next.updated_at())
                .bind::<diesel::sql_types::Text,_>(next.key().as_str())
                .bind::<diesel::sql_types::BigInt,_>(current.revision()), &mut *$conn).await?;
            if changed != 1 { return Err(crate::system_setting::SystemSettingRepositoryError::Invalid(cyder_domain::system_setting::SystemSettingError::RevisionConflict).into()); }
        }
        next
    }};
}
pub(crate) use write_setting;

// Default setting -> selected Group -> newly inserted User is the shared lock order.
// This does not serialize unrelated authorization changes.
macro_rules! creation_default_group {
    ($conn:expr) => {{
        let setting = crate::system_setting::lock_setting!($conn, cyder_domain::system_setting::SystemSettingKey::UserDefaultGroupId);
        let group = cyder_domain::system_setting::DefaultGroupSetting::try_from(setting)
            .map_err(crate::system_setting::SystemSettingRepositoryError::from)?.default_group_id;
        if let Some(id) = group {
            let valid = diesel_async::RunQueryDsl::execute(diesel::sql_query(
                "UPDATE user_group SET revision=revision WHERE id=$1 AND is_enabled=TRUE AND deleted_at IS NULL"
            ).bind::<diesel::sql_types::BigInt,_>(id), &mut *$conn).await?;
            if valid != 1 { return Err(crate::system_setting::SystemSettingRepositoryError::Inconsistent("user.default_group_id").into()); }
        }
        group
    }};
}
pub(crate) use creation_default_group;

impl SystemSettingRepository {
    pub async fn get(
        database: &DatabaseRuntime,
        key: SystemSettingKey,
    ) -> Result<SystemSetting, SystemSettingRepositoryError> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let row = async_db_execute!(connection as conn, no_models, {
                diesel::OptionalExtension::optional(diesel_async::RunQueryDsl::get_result::<SettingRow>(
                    diesel::sql_query("SELECT value_json,schema_version,revision,updated_at FROM system_setting WHERE setting_key=$1")
                        .bind::<Text,_>(key.as_str()), &mut **conn,
                ).await)
            })?.ok_or(SystemSettingRepositoryError::Inconsistent(key.as_str()))?;
            row.decode(key)
        })).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::system_setting::SystemSettingValue;

    #[test]
    fn fx_boolean_uses_existing_five_column_setting_decoder() {
        for (json, expected) in [("true", true), ("false", false)] {
            let decoded = SettingRow {
                value_json: json.into(),
                schema_version: 1,
                revision: 0,
                updated_at: 100,
            }
            .decode(SystemSettingKey::FxAutomaticEnabled)
            .unwrap();
            assert_eq!(
                decoded.value(),
                SystemSettingValue::FxAutomaticEnabled(expected)
            );
            assert_eq!(decoded.revision(), 0);
        }
        for json in ["1", "null", "\"true\"", "{}"] {
            assert!(matches!(
                SettingRow {
                    value_json: json.into(),
                    schema_version: 1,
                    revision: 0,
                    updated_at: 100,
                }
                .decode(SystemSettingKey::FxAutomaticEnabled),
                Err(SystemSettingRepositoryError::Inconsistent(
                    "fx.automatic_enabled"
                ))
            ));
        }
    }
}
