use std::collections::BTreeMap;

use thiserror::Error;

use crate::error::PersistenceError;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use crate::schema::db_enum::{DbBillingMode, DbModelKind};
use cyder_domain::model::{
    ModelRoot, ModelVersion, ModelVersionSourceBinding, VersionedModelAggregate,
};

mod _postgres_model {}
mod _sqlite_model {}

#[derive(Debug, Error)]
pub enum ModelVersionedReadError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("persisted Model aggregate is inconsistent")]
    Inconsistent,
}

pub struct ModelVersionedRepository;

impl ModelVersionedRepository {
    pub async fn get(
        database: &DatabaseRuntime,
        model_id: i64,
    ) -> Result<VersionedModelAggregate, ModelVersionedReadError> {
        let mut rows = load(database, Some(model_id)).await?;
        rows.pop().ok_or_else(|| {
            ModelVersionedReadError::Persistence(PersistenceError::NotFound(Some(format!(
                "Model {model_id} was not found"
            ))))
        })
    }

    /// Loads every live Model and its current binding subset with two queries.
    pub async fn list(
        database: &DatabaseRuntime,
    ) -> Result<Vec<VersionedModelAggregate>, ModelVersionedReadError> {
        load(database, None).await
    }
}

async fn load(
    database: &DatabaseRuntime,
    only_model_id: Option<i64>,
) -> Result<Vec<VersionedModelAggregate>, ModelVersionedReadError> {
    database
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let mut query = model::table
                        .inner_join(
                            model_version::table
                                .on(model_version::dsl::id.eq(model::dsl::current_version_id)),
                        )
                        .filter(model::dsl::deleted_at.is_null())
                        .into_boxed();
                    if let Some(model_id) = only_model_id {
                        query = query.filter(model::dsl::id.eq(model_id));
                    }
                    let rows = diesel_async::RunQueryDsl::load::<(
                        i64,
                        i64,
                        i64,
                        String,
                        DbModelKind,
                        DbBillingMode,
                        Option<i64>,
                        i64,
                        Option<i64>,
                        i64,
                        i64,
                        i64,
                        i64,
                        i64,
                        i64,
                        String,
                        String,
                        String,
                        bool,
                        bool,
                        i64,
                    )>(
                        query.order(model::dsl::id.asc()).select((
                            model::dsl::id,
                            model::dsl::provider_id,
                            model::dsl::current_version_id,
                            model::dsl::current_public_name,
                            model::dsl::model_kind,
                            model::dsl::billing_mode,
                            model::dsl::current_rate_card_id,
                            model::dsl::revision,
                            model::dsl::deleted_at,
                            model::dsl::created_at,
                            model::dsl::updated_at,
                            model_version::dsl::id,
                            model_version::dsl::model_id,
                            model_version::dsl::provider_id,
                            model_version::dsl::version_no,
                            model_version::dsl::public_name,
                            model_version::dsl::upstream_model_name,
                            model_version::dsl::source_selection_mode,
                            model_version::dsl::is_enabled,
                            model_version::dsl::direct_access_enabled,
                            model_version::dsl::created_at,
                        )),
                        &mut **conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?;

                    let version_ids = rows.iter().map(|row| row.11).collect::<Vec<_>>();
                    let binding_rows = if version_ids.is_empty() {
                        Vec::new()
                    } else {
                        diesel_async::RunQueryDsl::load::<(i64, i64, i64, bool)>(
                            model_version_source_binding::table
                                .filter(
                                    model_version_source_binding::dsl::model_version_id
                                        .eq_any(&version_ids),
                                )
                                .order((
                                    model_version_source_binding::dsl::model_version_id.asc(),
                                    model_version_source_binding::dsl::source_id.asc(),
                                ))
                                .select((
                                    model_version_source_binding::dsl::model_version_id,
                                    model_version_source_binding::dsl::provider_id,
                                    model_version_source_binding::dsl::source_id,
                                    model_version_source_binding::dsl::is_default,
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?
                    };
                    let mut bindings = BTreeMap::<i64, Vec<ModelVersionSourceBinding>>::new();
                    for row in binding_rows {
                        bindings
                            .entry(row.0)
                            .or_default()
                            .push(ModelVersionSourceBinding {
                                model_version_id: row.0,
                                provider_id: row.1,
                                source_id: row.2,
                                is_default: row.3,
                            });
                    }
                    rows.into_iter()
                        .map(|row| {
                            if row.2 != row.11
                                || row.0 != row.12
                                || row.1 != row.13
                                || row.3 != row.15
                            {
                                return Err(ModelVersionedReadError::Inconsistent);
                            }
                            Ok(VersionedModelAggregate {
                                root: ModelRoot {
                                    id: row.0,
                                    provider_id: row.1,
                                    current_version_id: row.2,
                                    current_public_name: row.3,
                                    model_kind: row.4.into(),
                                    billing_mode: row.5.into(),
                                    current_rate_card_id: row.6,
                                    revision: row.7,
                                    deleted_at: row.8,
                                    created_at: row.9,
                                    updated_at: row.10,
                                },
                                current: ModelVersion {
                                    id: row.11,
                                    model_id: row.12,
                                    provider_id: row.13,
                                    version_no: row.14,
                                    public_name: row.15,
                                    upstream_model_name: row.16,
                                    source_selection_mode: row.17,
                                    is_enabled: row.18,
                                    direct_access_enabled: row.19,
                                    created_at: row.20,
                                },
                                bindings: bindings.remove(&row.11).unwrap_or_default(),
                            })
                        })
                        .collect::<Result<Vec<_>, ModelVersionedReadError>>()
                })
            })
        })
        .await
}
