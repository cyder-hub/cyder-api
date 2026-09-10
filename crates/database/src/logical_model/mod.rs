use std::collections::HashMap;

use chrono::Utc;
use diesel::prelude::*;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::schema::db_enum::{DbBillingMode, DbModelKind};
use crate::{
    error::PersistenceError,
    logical_public_name::{
        LogicalPublicNameRepositoryError, build_logical_rename_impact,
        ensure_public_name_available, logical_public_name_transaction, validate_final_state,
        validate_projected_final_state, verify_impact_contract_version, verify_impact_fingerprint,
    },
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use cyder_domain::{
    enums::ModelKind,
    logical_model::{
        CreateLogicalModelInput, LogicalModel, LogicalModelRenamePlan, LogicalModelUpdatePlan,
        LogicalModelValidationError, LogicalPublicNameImpactFingerprint,
        LogicalPublicNameImpactRoot, LogicalPublicNameImpactRootKind, LogicalPublicNameImpactV1,
        RenameLogicalModelInput, UpdateLogicalModelInput,
    },
    model::Model,
};

mod versioned_repository;
mod versioned_write;
pub use versioned_repository::{LogicalModelVersionedReadError, LogicalModelVersionedRepository};
pub use versioned_write::{LogicalModelVersionedWriteError, LogicalModelVersionedWriter};

#[derive(Queryable, Debug, Clone)]
pub struct LogicalModelRow {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) model_kind: DbModelKind,
    pub(crate) target_model_id: i64,
    pub(crate) is_enabled: bool,
    pub(crate) revision: i64,
    pub(crate) deleted_at: Option<i64>,
    pub(crate) created_at: i64,
    pub(crate) updated_at: i64,
}

#[derive(Queryable, Debug, Clone)]
pub struct LogicalTargetModelRow {
    pub(crate) id: i64,
    pub(crate) provider_id: i64,
    pub(crate) current_version_id: i64,
    pub(crate) revision: i64,
    pub(crate) model_name: String,
    pub(crate) real_model_name: String,
    pub(crate) model_kind: DbModelKind,
    pub(crate) source_selection_mode: String,
    pub(crate) billing_mode: DbBillingMode,
    pub(crate) is_enabled: bool,
    pub(crate) is_direct_access_enabled: bool,
    pub(crate) deleted_at: Option<i64>,
    pub(crate) created_at: i64,
    pub(crate) updated_at: i64,
}

#[derive(Queryable, Debug, Clone)]
pub struct LogicalTargetProviderRow {
    pub(crate) id: i64,
    pub(crate) provider_key: String,
    pub(crate) name: String,
    pub(crate) is_enabled: bool,
}

mod _postgres_model {}
mod _sqlite_model {}

macro_rules! logical_projection {
    () => {
        (
            logical_model::dsl::id,
            logical_model::dsl::current_public_name,
            logical_model::dsl::description,
            logical_model::dsl::model_kind,
            logical_model_version::dsl::target_model_id,
            logical_model_version::dsl::is_enabled,
            logical_model::dsl::revision,
            logical_model::dsl::deleted_at,
            logical_model::dsl::created_at,
            logical_model::dsl::updated_at,
        )
    };
}

macro_rules! target_projection {
    () => {
        (
            model::dsl::id,
            model::dsl::provider_id,
            model::dsl::current_version_id,
            model::dsl::revision,
            model_version::dsl::public_name,
            model_version::dsl::upstream_model_name,
            model::dsl::model_kind,
            model_version::dsl::source_selection_mode,
            model::dsl::billing_mode,
            model_version::dsl::is_enabled,
            model_version::dsl::direct_access_enabled,
            model::dsl::deleted_at,
            model::dsl::created_at,
            model::dsl::updated_at,
        )
    };
}

macro_rules! target_provider_projection {
    () => {
        (
            provider::dsl::id,
            provider::dsl::provider_key,
            provider_version::dsl::name,
            provider_version::dsl::is_enabled,
        )
    };
}

impl From<&LogicalModel> for LogicalModelRow {
    fn from(value: &LogicalModel) -> Self {
        Self {
            id: value.id,
            name: value.name.clone(),
            description: value.description.clone(),
            model_kind: value.model_kind.into(),
            target_model_id: value.target_model_id,
            is_enabled: value.is_enabled,
            revision: value.revision,
            deleted_at: value.deleted_at,
            created_at: value.created_at,
            updated_at: value.updated_at,
        }
    }
}

impl From<LogicalModelRow> for LogicalModel {
    fn from(value: LogicalModelRow) -> Self {
        Self {
            id: value.id,
            name: value.name,
            description: value.description,
            model_kind: value.model_kind.into(),
            target_model_id: value.target_model_id,
            is_enabled: value.is_enabled,
            revision: value.revision,
            deleted_at: value.deleted_at,
            created_at: value.created_at,
            updated_at: value.updated_at,
        }
    }
}

impl From<LogicalTargetModelRow> for Model {
    fn from(value: LogicalTargetModelRow) -> Self {
        Self {
            id: value.id,
            provider_id: value.provider_id,
            current_version_id: value.current_version_id,
            revision: value.revision,
            model_name: value.model_name,
            real_model_name: Some(value.real_model_name),
            model_kind: value.model_kind.into(),
            source_selection_mode: value.source_selection_mode,
            billing_mode: value.billing_mode.into(),
            deleted_at: value.deleted_at,
            is_enabled: value.is_enabled,
            is_direct_access_enabled: value.is_direct_access_enabled,
            created_at: value.created_at,
            updated_at: value.updated_at,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogicalModelTargetProvider {
    pub id: i64,
    pub provider_key: String,
    pub name: String,
    pub is_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogicalModelTarget {
    pub id: i64,
    pub provider_id: i64,
    pub public_name: String,
    pub upstream_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub is_enabled: bool,
    pub provider: LogicalModelTargetProvider,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredLogicalModelDetail {
    pub logical_model: LogicalModel,
    pub target: LogicalModelTarget,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogicalModelListFilter {
    pub q: Option<String>,
    pub is_enabled: Option<bool>,
    pub model_kind: Option<ModelKind>,
    pub target_model_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogicalModelWriteResult {
    pub detail: StoredLogicalModelDetail,
    pub changed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LogicalModelRenamePreview {
    pub impact: LogicalPublicNameImpactV1,
    pub state_fingerprint: LogicalPublicNameImpactFingerprint,
}

#[derive(Debug, Error)]
pub enum LogicalModelRepositoryError {
    #[error(transparent)]
    Validation(#[from] LogicalModelValidationError),
    #[error("Logical Model {logical_model_id} was not found")]
    NotFound { logical_model_id: i64 },
    #[error("Logical Model target {target_model_id} was not found or was deleted")]
    TargetNotFound { target_model_id: i64 },
    #[error("Logical Model name '{name}' is already active")]
    NameConflict { name: String },
    #[error(
        "Logical Model {logical_model_id} revision conflict; expected {expected}, actual {actual}"
    )]
    RevisionConflict {
        logical_model_id: i64,
        expected: i64,
        actual: i64,
    },
    #[error("Logical Model {logical_model_id} persistence invariant failed: {reason}")]
    Invariant {
        logical_model_id: i64,
        reason: String,
    },
    #[error("Logical Model database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    PublicName(#[from] LogicalPublicNameRepositoryError),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

fn db_error(operation: &'static str, source: diesel::result::Error) -> LogicalModelRepositoryError {
    LogicalModelRepositoryError::Database { operation, source }
}

impl From<diesel::result::Error> for LogicalModelRepositoryError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("transaction", source)
    }
}

fn write_error(
    operation: &'static str,
    name: &str,
    source: diesel::result::Error,
) -> LogicalModelRepositoryError {
    match &source {
        diesel::result::Error::DatabaseError(
            diesel::result::DatabaseErrorKind::UniqueViolation,
            _,
        ) => LogicalModelRepositoryError::NameConflict {
            name: name.to_string(),
        },
        _ => db_error(operation, source),
    }
}

fn map_update_validation(
    logical_model_id: i64,
    error: LogicalModelValidationError,
) -> LogicalModelRepositoryError {
    match error {
        LogicalModelValidationError::RevisionConflict { expected, actual } => {
            LogicalModelRepositoryError::RevisionConflict {
                logical_model_id,
                expected,
                actual,
            }
        }
        other => LogicalModelRepositoryError::Validation(other),
    }
}

fn logical_public_name_root(logical_model_id: i64) -> LogicalPublicNameImpactRoot {
    LogicalPublicNameImpactRoot {
        kind: LogicalPublicNameImpactRootKind::LogicalModel,
        id: logical_model_id,
        affected_logical_model_ids: vec![logical_model_id],
        affected_source_ids: Vec::new(),
        affected_variant_ids: Vec::new(),
    }
}

fn decode_detail(
    logical_row: LogicalModelRow,
    target_row: LogicalTargetModelRow,
    provider_row: LogicalTargetProviderRow,
) -> Result<StoredLogicalModelDetail, LogicalModelRepositoryError> {
    let logical_model = LogicalModel::from(logical_row);
    let target_model = Model::from(target_row);
    if target_model.provider_id != provider_row.id {
        return Err(LogicalModelRepositoryError::Invariant {
            logical_model_id: logical_model.id,
            reason: "physical target provider does not match its joined provider".to_string(),
        });
    }
    logical_model
        .validate_bound_target(&target_model)
        .map_err(|error| LogicalModelRepositoryError::Invariant {
            logical_model_id: logical_model.id,
            reason: error.to_string(),
        })?;
    Ok(StoredLogicalModelDetail {
        logical_model,
        target: LogicalModelTarget {
            id: target_model.id,
            provider_id: target_model.provider_id,
            public_name: target_model.model_name,
            upstream_model_name: target_model.real_model_name,
            model_kind: target_model.model_kind,
            is_enabled: target_model.is_enabled,
            provider: LogicalModelTargetProvider {
                id: provider_row.id,
                provider_key: provider_row.provider_key,
                name: provider_row.name,
                is_enabled: provider_row.is_enabled,
            },
        },
    })
}

macro_rules! load_logical_row {
    ($conn:expr, $logical_model_id:expr) => {{
        diesel_async::RunQueryDsl::first::<LogicalModelRow>(
            logical_model::table
                .inner_join(
                    logical_model_version::table
                        .on(logical_model_version::dsl::id
                            .eq(logical_model::dsl::current_version_id)),
                )
                .filter(logical_model::dsl::id.eq($logical_model_id))
                .filter(logical_model::dsl::deleted_at.is_null())
                .select(logical_projection!()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load Logical Model", source))?
    }};
}

macro_rules! load_target_rows {
    ($conn:expr, $target_model_id:expr) => {{
        diesel_async::RunQueryDsl::first::<(LogicalTargetModelRow, LogicalTargetProviderRow)>(
            model::table
                .inner_join(provider::table.on(provider::dsl::id.eq(model::dsl::provider_id)))
                .inner_join(
                    model_version::table
                        .on(model_version::dsl::id.eq(model::dsl::current_version_id)),
                )
                .inner_join(
                    provider_version::table
                        .on(provider_version::dsl::id.eq(provider::dsl::current_version_id)),
                )
                .filter(model::dsl::id.eq($target_model_id))
                .filter(model::dsl::deleted_at.is_null())
                .filter(provider::dsl::deleted_at.is_null())
                .select((target_projection!(), target_provider_projection!())),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load Logical Model physical target", source))?
    }};
}

macro_rules! load_detail {
    ($conn:expr, $logical_model_id:expr) => {{
        let logical_row = load_logical_row!($conn, $logical_model_id).ok_or(
            LogicalModelRepositoryError::NotFound {
                logical_model_id: $logical_model_id,
            },
        )?;
        let target_model_id = logical_row.target_model_id;
        let (target_row, provider_row) =
            load_target_rows!($conn, target_model_id).ok_or_else(|| {
                LogicalModelRepositoryError::Invariant {
                    logical_model_id: logical_row.id,
                    reason: format!(
                        "physical target {target_model_id} or its provider is deleted or missing"
                    ),
                }
            })?;
        decode_detail(logical_row, target_row, provider_row)?
    }};
}

macro_rules! lock_create_target {
    ($conn:expr, $target_model_id:expr) => {{
        let provider_id = diesel_async::RunQueryDsl::first::<i64>(
            model::table
                .filter(model::dsl::id.eq($target_model_id))
                .filter(model::dsl::deleted_at.is_null())
                .select(model::dsl::provider_id),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load Logical Model target owner", source))?
        .ok_or(LogicalModelRepositoryError::TargetNotFound {
            target_model_id: $target_model_id,
        })?;
        let provider_affected = diesel_async::RunQueryDsl::execute(
            diesel::update(
                provider::table
                    .filter(provider::dsl::id.eq(provider_id))
                    .filter(provider::dsl::deleted_at.is_null()),
            )
            .set(provider::dsl::id.eq(provider_id)),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("lock Logical Model target Provider", source))?;
        if provider_affected != 1 {
            return Err(LogicalModelRepositoryError::TargetNotFound {
                target_model_id: $target_model_id,
            });
        }
        let model_affected = diesel_async::RunQueryDsl::execute(
            diesel::update(
                model::table
                    .filter(model::dsl::id.eq($target_model_id))
                    .filter(model::dsl::provider_id.eq(provider_id))
                    .filter(model::dsl::deleted_at.is_null()),
            )
            .set(model::dsl::id.eq($target_model_id)),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("lock Logical Model physical target", source))?;
        if model_affected != 1 {
            return Err(LogicalModelRepositoryError::TargetNotFound {
                target_model_id: $target_model_id,
            });
        }
        load_target_rows!($conn, $target_model_id).ok_or(
            LogicalModelRepositoryError::TargetNotFound {
                target_model_id: $target_model_id,
            },
        )?
    }};
}

pub struct LogicalModelRepository;

impl LogicalModelRepository {
    pub async fn create(
        database: &DatabaseRuntime,
        input: CreateLogicalModelInput,
    ) -> Result<LogicalModelWriteResult, LogicalModelRepositoryError> {
        Self::create_with_time(database, input, None).await
    }

    #[cfg(test)]
    async fn create_at(
        database: &DatabaseRuntime,
        input: CreateLogicalModelInput,
        now: i64,
    ) -> Result<LogicalModelWriteResult, LogicalModelRepositoryError> {
        Self::create_with_time(database, input, Some(now)).await
    }

    async fn create_with_time(
        database: &DatabaseRuntime,
        input: CreateLogicalModelInput,
        forced_now: Option<i64>,
    ) -> Result<LogicalModelWriteResult, LogicalModelRepositoryError> {
        let logical_model_id = database.id_generator().generate_id();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_transaction!(
                        connection as conn,
                        load_public_names,
                        caller_models,
                        {
                            let before = load_public_names!();
                            let (target_row, provider_row) =
                                lock_create_target!(conn, input.target_model_id);
                            let target_model = Model::from(target_row.clone());
                            let now =
                                forced_now.unwrap_or_else(|| Utc::now().timestamp_millis().max(0));
                            let logical_model = LogicalModel::try_create(
                                logical_model_id,
                                input,
                                &target_model,
                                now,
                            )?;
                            ensure_public_name_available(&before, &logical_model.name, None)?;
                            let row = LogicalModelRow::from(&logical_model);
                            let query = diesel::insert_into(logical_model::table).values((
                                logical_model::dsl::id.eq(row.id),
                                logical_model::dsl::current_version_id.eq(row.id),
                                logical_model::dsl::current_public_name.eq(&row.name),
                                logical_model::dsl::model_kind
                                    .eq(DbModelKind::from(logical_model.model_kind.clone())),
                                logical_model::dsl::description.eq(&row.description),
                                logical_model::dsl::revision.eq(row.revision),
                                logical_model::dsl::deleted_at.eq(row.deleted_at),
                                logical_model::dsl::created_at.eq(row.created_at),
                                logical_model::dsl::updated_at.eq(row.updated_at),
                            ));
                            let affected = diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|source| {
                                    write_error("create Logical Model", &logical_model.name, source)
                                })?;
                            if affected != 1 {
                                return Err(LogicalModelRepositoryError::Invariant {
                                    logical_model_id,
                                    reason: "create did not affect exactly one row".to_string(),
                                });
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(logical_model_version::table).values((
                                    logical_model_version::dsl::id.eq(row.id),
                                    logical_model_version::dsl::logical_model_id.eq(row.id),
                                    logical_model_version::dsl::version_no.eq(1_i64),
                                    logical_model_version::dsl::public_name.eq(&row.name),
                                    logical_model_version::dsl::target_model_id
                                        .eq(row.target_model_id),
                                    logical_model_version::dsl::is_enabled.eq(row.is_enabled),
                                    logical_model_version::dsl::created_at.eq(row.created_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                write_error(
                                    "create Logical Model Version",
                                    &logical_model.name,
                                    source,
                                )
                            })?;
                            let after = load_public_names!();
                            validate_final_state(
                                &logical_public_name_root(logical_model_id),
                                &before,
                                &after,
                            )?;
                            Ok(LogicalModelWriteResult {
                                detail: decode_detail(row, target_row, provider_row)?,
                                changed: true,
                            })
                        }
                    )
                })
            })
            .await
    }

    pub async fn get_by_id(
        database: &DatabaseRuntime,
        logical_model_id: i64,
    ) -> Result<StoredLogicalModelDetail, LogicalModelRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        Ok(load_detail!(conn, logical_model_id))
                    })
                })
            })
            .await
    }

    pub async fn get_by_name(
        database: &DatabaseRuntime,
        name: &str,
    ) -> Result<Option<StoredLogicalModelDetail>, LogicalModelRepositoryError> {
        let name = name.to_string();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let row = diesel_async::RunQueryDsl::first::<LogicalModelRow>(
                            logical_model::table
                                .inner_join(logical_model_version::table.on(
                                    logical_model_version::dsl::id
                                        .eq(logical_model::dsl::current_version_id),
                                ))
                                .filter(logical_model::dsl::current_public_name.eq(&name))
                                .filter(logical_model::dsl::deleted_at.is_null())
                                .select(logical_projection!()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load Logical Model by name", source))?;
                        let Some(row) = row else {
                            return Ok(None);
                        };
                        let target_model_id = row.target_model_id;
                        let (target, provider) = load_target_rows!(conn, target_model_id)
                            .ok_or_else(|| LogicalModelRepositoryError::Invariant {
                                logical_model_id: row.id,
                                reason: format!(
                                    "physical target {target_model_id} or its provider is deleted or missing"
                                ),
                            })?;
                        Ok(Some(decode_detail(row, target, provider)?))
                    })
                })
            })
            .await
    }

    pub async fn list(
        database: &DatabaseRuntime,
        filter: LogicalModelListFilter,
    ) -> Result<Vec<StoredLogicalModelDetail>, LogicalModelRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let logical_rows = diesel_async::RunQueryDsl::load::<LogicalModelRow>(
                            logical_model::table
                                .inner_join(logical_model_version::table.on(
                                    logical_model_version::dsl::id
                                        .eq(logical_model::dsl::current_version_id),
                                ))
                                .filter(logical_model::dsl::deleted_at.is_null())
                                .select(logical_projection!()),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("list Logical Models", source))?;
                        if logical_rows.is_empty() {
                            return Ok(Vec::new());
                        }
                        let target_ids = logical_rows
                            .iter()
                            .map(|row| row.target_model_id)
                            .collect::<Vec<_>>();
                        let target_rows = diesel_async::RunQueryDsl::load::<(
                            LogicalTargetModelRow,
                            LogicalTargetProviderRow,
                        )>(
                            model::table
                                .inner_join(
                                    provider::table
                                        .on(provider::dsl::id.eq(model::dsl::provider_id)),
                                )
                                .inner_join(model_version::table.on(
                                    model_version::dsl::id.eq(model::dsl::current_version_id),
                                ))
                                .inner_join(provider_version::table.on(
                                    provider_version::dsl::id
                                        .eq(provider::dsl::current_version_id),
                                ))
                                .filter(model::dsl::id.eq_any(target_ids))
                                .filter(model::dsl::deleted_at.is_null())
                                .filter(provider::dsl::deleted_at.is_null())
                                .select((
                                    target_projection!(),
                                    target_provider_projection!(),
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("list Logical Model targets", source))?;
                        let targets = target_rows
                            .into_iter()
                            .map(|(target, provider)| (target.id, (target, provider)))
                            .collect::<HashMap<_, _>>();
                        let mut details = logical_rows
                            .into_iter()
                            .map(|logical| {
                                let (target, provider) = targets
                                    .get(&logical.target_model_id)
                                    .cloned()
                                    .ok_or_else(|| LogicalModelRepositoryError::Invariant {
                                        logical_model_id: logical.id,
                                        reason: format!(
                                            "physical target {} or its provider is deleted or missing",
                                            logical.target_model_id
                                        ),
                                    })?;
                                decode_detail(logical, target, provider)
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        let q = filter
                            .q
                            .as_deref()
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                            .map(str::to_lowercase);
                        details.retain(|detail| {
                            filter.is_enabled.is_none_or(|value| {
                                detail.logical_model.is_enabled == value
                            }) && filter.model_kind.is_none_or(|value| {
                                detail.logical_model.model_kind == value
                            }) && filter.target_model_id.is_none_or(|value| {
                                detail.logical_model.target_model_id == value
                            }) && q.as_ref().is_none_or(|needle| {
                                [
                                    Some(detail.logical_model.name.as_str()),
                                    detail.logical_model.description.as_deref(),
                                    Some(detail.target.public_name.as_str()),
                                    detail.target.upstream_model_name.as_deref(),
                                    Some(detail.target.provider.provider_key.as_str()),
                                    Some(detail.target.provider.name.as_str()),
                                ]
                                .into_iter()
                                .flatten()
                                .any(|value| value.to_lowercase().contains(needle))
                            })
                        });
                        details.sort_by(|left, right| {
                            left.logical_model
                                .name
                                .cmp(&right.logical_model.name)
                                .then_with(|| {
                                    left.logical_model.id.cmp(&right.logical_model.id)
                                })
                        });
                        Ok(details)
                    })
                })
            })
            .await
    }

    pub async fn update(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        input: UpdateLogicalModelInput,
    ) -> Result<LogicalModelWriteResult, LogicalModelRepositoryError> {
        Self::update_with_time(database, logical_model_id, input, None).await
    }

    #[cfg(test)]
    async fn update_at(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        input: UpdateLogicalModelInput,
        now: i64,
    ) -> Result<LogicalModelWriteResult, LogicalModelRepositoryError> {
        Self::update_with_time(database, logical_model_id, input, Some(now)).await
    }

    async fn update_with_time(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        input: UpdateLogicalModelInput,
        forced_now: Option<i64>,
    ) -> Result<LogicalModelWriteResult, LogicalModelRepositoryError> {
        let new_version_id = database.id_generator().generate_id();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_transaction!(
                        connection as conn,
                        load_public_names,
                        caller_models,
                        {
                            let before = load_public_names!();
                            let current = load_detail!(conn, logical_model_id);
                            let plan = current
                                .logical_model
                                .plan_update(input.clone())
                                .map_err(|error| map_update_validation(logical_model_id, error))?;
                            let LogicalModelUpdatePlan::Changed {
                                description,
                                is_enabled,
                                next_revision,
                            } = plan
                            else {
                                return Ok(LogicalModelWriteResult {
                                    detail: current,
                                    changed: false,
                                });
                            };
                            let now =
                                forced_now.unwrap_or_else(|| Utc::now().timestamp_millis().max(0));
                            let name = current.logical_model.name.clone();
                            let current_version = diesel_async::RunQueryDsl::first::<(
                                i64,
                                i64,
                                i64,
                                String,
                                i64,
                                bool,
                            )>(
                                logical_model::table
                                    .inner_join(
                                        logical_model_version::table
                                            .on(logical_model_version::dsl::id
                                                .eq(logical_model::dsl::current_version_id)),
                                    )
                                    .filter(logical_model::dsl::id.eq(logical_model_id))
                                    .select((
                                        logical_model::dsl::current_version_id,
                                        logical_model_version::dsl::logical_model_id,
                                        logical_model_version::dsl::version_no,
                                        logical_model_version::dsl::public_name,
                                        logical_model_version::dsl::target_model_id,
                                        logical_model_version::dsl::is_enabled,
                                    )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("load current Logical Model Version", source)
                            })?;
                            let current_version_id = if current_version.5 != is_enabled {
                                let version_no = current_version.2.checked_add(1).ok_or(
                                    LogicalModelRepositoryError::Invariant {
                                        logical_model_id,
                                        reason: "version number overflow".to_string(),
                                    },
                                )?;
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(logical_model_version::table).values((
                                        logical_model_version::dsl::id.eq(new_version_id),
                                        logical_model_version::dsl::logical_model_id
                                            .eq(logical_model_id),
                                        logical_model_version::dsl::version_no.eq(version_no),
                                        logical_model_version::dsl::public_name
                                            .eq(&current_version.3),
                                        logical_model_version::dsl::target_model_id
                                            .eq(current_version.4),
                                        logical_model_version::dsl::is_enabled.eq(is_enabled),
                                        logical_model_version::dsl::created_at.eq(now),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    write_error("append Logical Model Version", &name, source)
                                })?;
                                new_version_id
                            } else {
                                current_version.0
                            };
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    logical_model::table
                                        .filter(logical_model::dsl::id.eq(logical_model_id))
                                        .filter(
                                            logical_model::dsl::revision
                                                .eq(input.expected_revision),
                                        )
                                        .filter(logical_model::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    logical_model::dsl::description.eq(&description),
                                    logical_model::dsl::current_version_id.eq(current_version_id),
                                    logical_model::dsl::revision.eq(next_revision),
                                    logical_model::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| write_error("update Logical Model", &name, source))?;
                            if affected == 1 {
                                let after = load_public_names!();
                                validate_final_state(
                                    &logical_public_name_root(logical_model_id),
                                    &before,
                                    &after,
                                )?;
                                return Ok(LogicalModelWriteResult {
                                    detail: load_detail!(conn, logical_model_id),
                                    changed: true,
                                });
                            }
                            let latest = load_detail!(conn, logical_model_id);
                            if latest.logical_model.revision == next_revision
                                && latest.logical_model.description == description
                                && latest.logical_model.is_enabled == is_enabled
                            {
                                return Ok(LogicalModelWriteResult {
                                    detail: latest,
                                    changed: false,
                                });
                            }
                            Err(LogicalModelRepositoryError::RevisionConflict {
                                logical_model_id,
                                expected: input.expected_revision,
                                actual: latest.logical_model.revision,
                            })
                        }
                    )
                })
            })
            .await
    }

    pub async fn preview_rename(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        input: RenameLogicalModelInput,
    ) -> Result<LogicalModelRenamePreview, LogicalModelRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_transaction!(
                        connection as conn,
                        load_public_names,
                        caller_models,
                        {
                            let before = load_public_names!();
                            let current = load_detail!(conn, logical_model_id);
                            let plan = current
                                .logical_model
                                .plan_rename(input)
                                .map_err(|error| map_update_validation(logical_model_id, error))?;
                            let name = match plan {
                                LogicalModelRenamePlan::Unchanged => {
                                    current.logical_model.name.clone()
                                }
                                LogicalModelRenamePlan::Changed { name, .. } => name,
                            };
                            let impact =
                                build_logical_rename_impact(&before, logical_model_id, name)?;
                            let state_fingerprint = impact
                                .fingerprint()
                                .map_err(LogicalPublicNameRepositoryError::from)?;
                            Ok(LogicalModelRenamePreview {
                                impact,
                                state_fingerprint,
                            })
                        }
                    )
                })
            })
            .await
    }

    pub async fn apply_rename(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        input: RenameLogicalModelInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<LogicalModelWriteResult, LogicalModelRepositoryError> {
        Self::apply_rename_with_time(
            database,
            logical_model_id,
            input,
            contract_version,
            state_fingerprint,
            None,
        )
        .await
    }

    #[cfg(test)]
    async fn apply_rename_at(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        input: RenameLogicalModelInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
        now: i64,
    ) -> Result<LogicalModelWriteResult, LogicalModelRepositoryError> {
        Self::apply_rename_with_time(
            database,
            logical_model_id,
            input,
            contract_version,
            state_fingerprint,
            Some(now),
        )
        .await
    }

    async fn apply_rename_with_time(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        input: RenameLogicalModelInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
        forced_now: Option<i64>,
    ) -> Result<LogicalModelWriteResult, LogicalModelRepositoryError> {
        let new_version_id = database.id_generator().generate_id();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_transaction!(
                        connection as conn,
                        load_public_names,
                        caller_models,
                        {
                            verify_impact_contract_version(contract_version)?;
                            let before = load_public_names!();
                            let current = load_detail!(conn, logical_model_id);
                            let expected_revision = input.expected_revision;
                            let plan = current
                                .logical_model
                                .plan_rename(input)
                                .map_err(|error| map_update_validation(logical_model_id, error))?;
                            let (name, next_revision) = match plan {
                                LogicalModelRenamePlan::Unchanged => {
                                    let impact = build_logical_rename_impact(
                                        &before,
                                        logical_model_id,
                                        current.logical_model.name.clone(),
                                    )?;
                                    verify_impact_fingerprint(state_fingerprint, &impact)?;
                                    return Ok(LogicalModelWriteResult {
                                        detail: current,
                                        changed: false,
                                    });
                                }
                                LogicalModelRenamePlan::Changed {
                                    name,
                                    next_revision,
                                } => (name, next_revision),
                            };
                            let impact = build_logical_rename_impact(
                                &before,
                                logical_model_id,
                                name.clone(),
                            )?;
                            verify_impact_fingerprint(state_fingerprint, &impact)?;
                            let now =
                                forced_now.unwrap_or_else(|| Utc::now().timestamp_millis().max(0));
                            let (version_no, target_model_id, is_enabled) =
                                diesel_async::RunQueryDsl::first::<(i64, i64, bool)>(
                                    logical_model::table
                                        .inner_join(
                                            logical_model_version::table
                                                .on(logical_model_version::dsl::id
                                                    .eq(logical_model::dsl::current_version_id)),
                                        )
                                        .filter(logical_model::dsl::id.eq(logical_model_id))
                                        .select((
                                            logical_model_version::dsl::version_no,
                                            logical_model_version::dsl::target_model_id,
                                            logical_model_version::dsl::is_enabled,
                                        )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("load current Logical Model Version", source)
                                })?;
                            let next_version_no = version_no.checked_add(1).ok_or(
                                LogicalModelRepositoryError::Invariant {
                                    logical_model_id,
                                    reason: "version number overflow".to_string(),
                                },
                            )?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(logical_model_version::table).values((
                                    logical_model_version::dsl::id.eq(new_version_id),
                                    logical_model_version::dsl::logical_model_id
                                        .eq(logical_model_id),
                                    logical_model_version::dsl::version_no.eq(next_version_no),
                                    logical_model_version::dsl::public_name.eq(&name),
                                    logical_model_version::dsl::target_model_id.eq(target_model_id),
                                    logical_model_version::dsl::is_enabled.eq(is_enabled),
                                    logical_model_version::dsl::created_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                write_error("append renamed Logical Model Version", &name, source)
                            })?;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    logical_model::table
                                        .filter(logical_model::dsl::id.eq(logical_model_id))
                                        .filter(logical_model::dsl::revision.eq(expected_revision))
                                        .filter(logical_model::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    logical_model::dsl::current_version_id.eq(new_version_id),
                                    logical_model::dsl::current_public_name.eq(&name),
                                    logical_model::dsl::revision.eq(next_revision),
                                    logical_model::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| write_error("rename Logical Model", &name, source))?;
                            if affected != 1 {
                                let latest = load_detail!(conn, logical_model_id);
                                return Err(LogicalModelRepositoryError::RevisionConflict {
                                    logical_model_id,
                                    expected: expected_revision,
                                    actual: latest.logical_model.revision,
                                });
                            }
                            let after = load_public_names!();
                            validate_projected_final_state(&impact, &after)?;
                            Ok(LogicalModelWriteResult {
                                detail: load_detail!(conn, logical_model_id),
                                changed: true,
                            })
                        }
                    )
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests;
