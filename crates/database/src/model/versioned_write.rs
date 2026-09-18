use thiserror::Error;

use super::versioned_repository::{ModelCatalogRow, model_catalog_projection, model_from_row};
use crate::error::PersistenceError;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use cyder_domain::enums::BillingMode;
use cyder_domain::model::{
    ModelExecutionMutationPlan, ModelGovernanceMutationPlan, VersionedModelError,
};

mod _postgres_model {}
mod _sqlite_model {}

#[derive(Debug, Error)]
pub enum ModelVersionedWriteError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    Contract(#[from] VersionedModelError),
    #[error("persisted Model aggregate is inconsistent")]
    InconsistentAggregate,
    #[error("Model revision changed before commit")]
    RevisionConflict,
    #[error("Rate Card binding is missing, archived, or has the wrong Model kind")]
    InvalidRateCardBinding,
    #[error("current public name is already in use")]
    PublicNameConflict,
}

impl From<diesel::result::Error> for ModelVersionedWriteError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(PersistenceError::from(error))
    }
}

macro_rules! load_claimed_model_aggregate {
    ($conn:ident, $model_id:expr, $revision:expr) => {{
        let row = diesel_async::RunQueryDsl::first::<ModelCatalogRow>(
            model::table
                .inner_join(
                    model_version::table
                        .on(model_version::dsl::id.eq(model::dsl::current_version_id)),
                )
                .filter(model::dsl::id.eq($model_id))
                .filter(model::dsl::revision.eq($revision))
                .filter(model::dsl::deleted_at.is_null())
                .select(model_catalog_projection!()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(PersistenceError::from)?
        .ok_or(ModelVersionedWriteError::RevisionConflict)?;
        model_from_row(row).map_err(|_| ModelVersionedWriteError::InconsistentAggregate)
    }};
}

macro_rules! reject_name_conflict {
    ($conn:ident, $version:expr) => {{
        let physical = diesel_async::RunQueryDsl::first::<i64>(
            model::table
                .filter(model::dsl::provider_id.eq($version.provider_id))
                .filter(model::dsl::current_public_name.eq(&$version.public_name))
                .filter(model::dsl::id.ne($version.model_id))
                .filter(model::dsl::deleted_at.is_null())
                .select(model::dsl::id),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(PersistenceError::from)?;
        if physical.is_some() {
            Err(ModelVersionedWriteError::PublicNameConflict)
        } else {
            Ok(())
        }
    }};
}

macro_rules! insert_execution_version {
    ($conn:ident, $version:expr) => {{
        diesel_async::RunQueryDsl::execute(
            diesel::insert_into(model_version::table).values((
                model_version::dsl::id.eq($version.id),
                model_version::dsl::model_id.eq($version.model_id),
                model_version::dsl::provider_id.eq($version.provider_id),
                model_version::dsl::version_no.eq($version.version_no),
                model_version::dsl::public_name.eq(&$version.public_name),
                model_version::dsl::upstream_model_name.eq(&$version.upstream_model_name),
                model_version::dsl::is_enabled.eq($version.is_enabled),
                model_version::dsl::direct_access_enabled.eq($version.direct_access_enabled),
                model_version::dsl::created_at.eq($version.created_at),
            )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        Ok::<(), ModelVersionedWriteError>(())
    }};
}

pub struct ModelVersionedWriter;

impl ModelVersionedWriter {
    pub async fn commit_execution(
        database: &DatabaseRuntime,
        plan: ModelExecutionMutationPlan,
        now: i64,
    ) -> Result<Option<i64>, ModelVersionedWriteError> {
        let expected_plan = plan.clone();
        let ModelExecutionMutationPlan::AppendVersion {
            expected_revision,
            new_revision,
            version,
        } = plan
        else {
            return Ok(None);
        };
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let aggregate = load_claimed_model_aggregate!(
                                conn,
                                version.model_id,
                                expected_revision
                            )?;
                            aggregate.validate_execution_plan(&expected_plan, now)?;
                            reject_name_conflict!(conn, &version)?;
                            // Claim the root revision before inserting a version. A
                            // stale concurrent plan must return a CAS conflict, not
                            // collide with the winning version_no unique index.
                            // The owned current-version FK is deferred to commit.
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    model::table
                                        .filter(model::dsl::id.eq(version.model_id))
                                        .filter(model::dsl::provider_id.eq(version.provider_id))
                                        .filter(model::dsl::revision.eq(expected_revision))
                                        .filter(model::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    model::dsl::current_version_id.eq(version.id),
                                    model::dsl::current_public_name.eq(&version.public_name),
                                    model::dsl::revision.eq(new_revision),
                                    model::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if affected != 1 {
                                return Err(ModelVersionedWriteError::RevisionConflict);
                            }
                            insert_execution_version!(conn, &version)?;
                            Ok(Some(version.id))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn commit_governance(
        database: &DatabaseRuntime,
        model_id: i64,
        plan: ModelGovernanceMutationPlan,
        now: i64,
    ) -> Result<bool, ModelVersionedWriteError> {
        let expected_plan = plan.clone();
        let ModelGovernanceMutationPlan::UpdateRoot {
            expected_revision,
            new_revision,
            billing_mode,
            current_rate_card_id,
        } = plan
        else {
            return Ok(false);
        };
        let billing_mode = match billing_mode {
            BillingMode::Free => "FREE",
            BillingMode::Metered => "METERED",
        };
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let aggregate =
                                load_claimed_model_aggregate!(conn, model_id, expected_revision)?;
                            aggregate.validate_governance_plan(&expected_plan)?;
                            let previous_rate_card_id = aggregate.root.current_rate_card_id;
                            let model_kind = match aggregate.root.model_kind {
                                cyder_domain::enums::ModelKind::Chat => "CHAT",
                                cyder_domain::enums::ModelKind::Embedding => "EMBEDDING",
                                cyder_domain::enums::ModelKind::Rerank => "RERANK",
                            };

                            if current_rate_card_id != previous_rate_card_id {
                                if let Some(rate_card_id) = current_rate_card_id {
                                    let valid = diesel_async::RunQueryDsl::first::<i64>(
                                        rate_card::table
                                            .filter(rate_card::dsl::id.eq(rate_card_id))
                                            .filter(rate_card::dsl::archived_at.is_null())
                                            .filter(rate_card::dsl::model_kind.eq(model_kind))
                                            .select(diesel::dsl::count_star()),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(PersistenceError::from)?;
                                    if valid != 1 {
                                        return Err(
                                            ModelVersionedWriteError::InvalidRateCardBinding,
                                        );
                                    }
                                }
                            }

                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    model::table
                                        .filter(model::dsl::id.eq(model_id))
                                        .filter(model::dsl::revision.eq(expected_revision))
                                        .filter(model::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    model::dsl::billing_mode.eq(billing_mode),
                                    model::dsl::current_rate_card_id.eq(current_rate_card_id),
                                    model::dsl::revision.eq(new_revision),
                                    model::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if affected != 1 {
                                return Err(ModelVersionedWriteError::RevisionConflict);
                            }
                            Ok(true)
                        })
                        .await
                    })
                })
            })
            .await
    }
}
