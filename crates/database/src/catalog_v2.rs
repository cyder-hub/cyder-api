//! R10.2 relational persistence for capability models, Logical policies, and
//! scene-owned billing. This module has no retired kind discriminator or single-card
//! projection.

#[cfg(any(test, feature = "test-support"))]
#[path = "test_support/source28_adjustment.rs"]
mod source28_adjustment;
#[cfg(any(test, feature = "test-support"))]
pub use source28_adjustment::Source28AdjustmentRepository;

use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::operation_audit::{AuditSummary, OperationKind, OperationTarget};
use std::collections::BTreeMap;

mod accounting;
#[cfg(any(test, feature = "test-support"))]
pub mod accounting_historical;
mod model_directory;
mod model_versions;
#[cfg(any(test, feature = "test-support"))]
mod rate_card_historical;
pub mod rate_card_json;
pub use model_directory::CurrentModelDirectoryName;
#[cfg(any(test, feature = "test-support"))]
pub use rate_card_historical::RateCardPricingSnapshot;

use cyder_domain::{
    cost::rate_card::v2::PricingAdjustmentV2,
    logical_model::capability::{
        CapabilityLogicalModelMutationPlan, VersionedCapabilityLogicalModel,
    },
    model::{
        BillingScene, CapabilityModelMutationPlan, LogicalCapabilityPolicy, ModelCapability,
        ModelCapabilitySet, VersionedCapabilityModel,
    },
};
#[cfg(any(test, feature = "test-support"))]
use cyder_domain::{
    enums::BillingMode,
    model::{ModelBillingProfileMutationPlan, VersionedModelBillingProfile},
};
use diesel::{
    QueryableByName,
    backend::DieselReserveSpecialization,
    serialize::ToSql,
    sql_types::{BigInt, Binary, Bool, HasSqlType, Nullable, Text},
};
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

#[derive(Debug, Error)]
pub enum CatalogV2PersistenceError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("persisted R10.2 catalog graph is inconsistent")]
    Inconsistent,
    #[error("catalog revision changed before commit")]
    RevisionConflict,
    #[error("catalog ownership or scene binding is invalid")]
    InvalidBinding,
}

impl From<diesel::result::Error> for CatalogV2PersistenceError {
    fn from(value: diesel::result::Error) -> Self {
        Self::Persistence(value.into())
    }
}

#[derive(QueryableByName)]
struct ModelOwnerRow {
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
}
#[derive(QueryableByName)]
struct RevisionRow {
    #[diesel(sql_type = BigInt)]
    revision: i64,
}

#[derive(QueryableByName)]
struct ModelRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = BigInt)]
    current_version_id: i64,
    #[diesel(sql_type = Text)]
    current_public_name: String,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    deleted_at: Option<i64>,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
    #[diesel(sql_type = BigInt)]
    version_id: i64,
    #[diesel(sql_type = Text)]
    public_name: String,
    #[diesel(sql_type = Text)]
    upstream_model_name: String,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Bool)]
    direct_access_enabled: bool,
    #[diesel(sql_type = Nullable<BigInt>)]
    default_image_tool_model_id: Option<i64>,
    #[diesel(sql_type = BigInt)]
    version_created_at: i64,
}

#[derive(QueryableByName)]
struct CapabilityRow {
    #[diesel(sql_type = Text)]
    capability: String,
}

#[derive(QueryableByName)]
struct OwnedCapabilityRow {
    #[diesel(sql_type = BigInt)]
    owner_id: i64,
    #[diesel(sql_type = Text)]
    capability: String,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

#[derive(QueryableByName)]
struct IdRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
}

#[derive(QueryableByName)]
struct LogicalRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    current_version_id: i64,
    #[diesel(sql_type = Text)]
    current_public_name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    deleted_at: Option<i64>,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
    #[diesel(sql_type = BigInt)]
    version_id: i64,
    #[diesel(sql_type = Text)]
    public_name: String,
    #[diesel(sql_type = BigInt)]
    target_model_id: i64,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Text)]
    capability_policy: String,
    #[diesel(sql_type = BigInt)]
    version_created_at: i64,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(QueryableByName)]
struct BillingRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    model_id: i64,
    #[diesel(sql_type = Text)]
    billing_scene: String,
    #[diesel(sql_type = BigInt)]
    current_version_id: i64,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
    #[diesel(sql_type = BigInt)]
    version_id: i64,
    #[diesel(sql_type = BigInt)]
    version_no: i64,
    #[diesel(sql_type = Text)]
    billing_mode: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    rate_card_id: Option<i64>,
    #[diesel(sql_type = BigInt)]
    version_created_at: i64,
}

#[derive(QueryableByName)]
struct AdjustmentRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    model_id: i64,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = BigInt)]
    factor_ppm: i64,
    #[diesel(sql_type = BigInt)]
    starts_at: i64,
    #[diesel(sql_type = BigInt)]
    ends_at: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    stopped_at: Option<i64>,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
}

pub struct CatalogV2Repository;

impl CatalogV2Repository {
    pub async fn list_models(
        database: &DatabaseRuntime,
        include_deleted: bool,
    ) -> Result<Vec<VersionedCapabilityModel>, CatalogV2PersistenceError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let predicate = if include_deleted { "" } else { " WHERE m.deleted_at IS NULL" };
                        let rows = diesel_async::RunQueryDsl::load::<ModelRow>(
                            diesel::sql_query(format!("SELECT m.id,m.provider_id,m.current_version_id,m.current_public_name,m.revision,m.deleted_at,m.created_at,m.updated_at,v.id AS version_id,v.public_name,v.upstream_model_name,v.is_enabled,v.direct_access_enabled,v.default_image_tool_model_id,v.created_at AS version_created_at FROM model m JOIN model_version v ON v.model_id=m.id AND v.id=m.current_version_id{predicate} ORDER BY m.id")),
                            &mut **conn,
                        ).await.map_err(PersistenceError::from)?;
                        let capabilities = diesel_async::RunQueryDsl::load::<OwnedCapabilityRow>(
                            diesel::sql_query("SELECT model_version_id AS owner_id,capability FROM model_version_capability ORDER BY model_version_id,capability"),
                            &mut **conn,
                        ).await.map_err(PersistenceError::from)?;
                        let mut by_version = BTreeMap::<i64, Vec<CapabilityRow>>::new();
                        for row in capabilities {
                            by_version.entry(row.owner_id).or_default().push(CapabilityRow { capability: row.capability });
                        }
                        rows.into_iter().map(|row| {
                            let version_id = row.version_id;
                            model_from_rows(row, by_version.remove(&version_id).unwrap_or_default())
                        }).collect()
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_model(
        database: &DatabaseRuntime,
        aggregate: VersionedCapabilityModel,
    ) -> Result<(), CatalogV2PersistenceError> {
        aggregate
            .validate()
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
        let capabilities = aggregate.current.capabilities.iter().collect::<Vec<_>>();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            insert_model_root_and_version(conn, &aggregate, &capabilities).await
                        })
                        .await
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_model_with_billing_profiles(
        database: &DatabaseRuntime,
        aggregate: VersionedCapabilityModel,
        profiles: Vec<VersionedModelBillingProfile>,
    ) -> Result<(), CatalogV2PersistenceError> {
        aggregate
            .validate()
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
        let mut scenes = std::collections::BTreeSet::new();
        for profile in &profiles {
            profile
                .validate()
                .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
            if profile.root.model_id != aggregate.root.id || !scenes.insert(profile.root.scene) {
                return Err(CatalogV2PersistenceError::InvalidBinding);
            }
        }
        let capabilities = aggregate.current.capabilities.iter().collect::<Vec<_>>();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            insert_model_root_and_version(conn, &aggregate, &capabilities).await?;
                            for profile in &profiles {
                                insert_billing_profile_graph(conn, profile).await?;
                            }
                            Ok(())
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn get_model(
        database: &DatabaseRuntime,
        model_id: i64,
    ) -> Result<VersionedCapabilityModel, CatalogV2PersistenceError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let row = diesel_async::RunQueryDsl::get_result::<ModelRow>(
                            diesel::sql_query(
                                "SELECT m.id,m.provider_id,m.current_version_id,m.current_public_name,m.revision,m.deleted_at,m.created_at,m.updated_at,v.id AS version_id,v.public_name,v.upstream_model_name,v.is_enabled,v.direct_access_enabled,v.default_image_tool_model_id,v.created_at AS version_created_at FROM model m JOIN model_version v ON v.model_id=m.id AND v.id=m.current_version_id WHERE m.id=$1",
                            )
                            .bind::<BigInt, _>(model_id),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| match error {
                            diesel::result::Error::NotFound => PersistenceError::NotFound(None),
                            error => PersistenceError::from(error),
                        })?;
                        let capabilities = diesel_async::RunQueryDsl::load::<CapabilityRow>(
                            diesel::sql_query("SELECT capability FROM model_version_capability WHERE model_version_id=$1 ORDER BY capability")
                                .bind::<BigInt, _>(row.version_id),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        model_from_rows(row, capabilities)
                    })
                })
            })
            .await
    }

    pub async fn list_logical_models(
        database: &DatabaseRuntime,
        include_deleted: bool,
    ) -> Result<Vec<VersionedCapabilityLogicalModel>, CatalogV2PersistenceError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let predicate = if include_deleted { "" } else { " WHERE l.deleted_at IS NULL" };
                        let rows = diesel_async::RunQueryDsl::load::<LogicalRow>(
                            diesel::sql_query(format!("SELECT l.id,l.current_version_id,l.current_public_name,l.description,l.revision,l.deleted_at,l.created_at,l.updated_at,v.id AS version_id,v.public_name,v.target_model_id,v.is_enabled,v.capability_policy,v.created_at AS version_created_at FROM logical_model l JOIN logical_model_version v ON v.logical_model_id=l.id AND v.id=l.current_version_id{predicate} ORDER BY l.id")),
                            &mut **conn,
                        ).await.map_err(PersistenceError::from)?;
                        let capabilities = diesel_async::RunQueryDsl::load::<OwnedCapabilityRow>(
                            diesel::sql_query("SELECT logical_model_version_id AS owner_id,capability FROM logical_model_version_capability ORDER BY logical_model_version_id,capability"),
                            &mut **conn,
                        ).await.map_err(PersistenceError::from)?;
                        let mut by_version = BTreeMap::<i64, Vec<CapabilityRow>>::new();
                        for row in capabilities {
                            by_version.entry(row.owner_id).or_default().push(CapabilityRow { capability: row.capability });
                        }
                        rows.into_iter().map(|row| {
                            let version_id = row.version_id;
                            logical_from_rows(row, by_version.remove(&version_id).unwrap_or_default())
                        }).collect()
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn commit_model(
        database: &DatabaseRuntime,
        plan: CapabilityModelMutationPlan,
        now: i64,
    ) -> Result<Option<i64>, CatalogV2PersistenceError> {
        let CapabilityModelMutationPlan::AppendVersion {
            expected_revision,
            new_revision,
            version,
        } = plan
        else {
            return Ok(None);
        };
        let capabilities = version.capabilities.iter().collect::<Vec<_>>();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::sql_query("UPDATE model SET current_version_id=$1,current_public_name=$2,revision=$3,updated_at=$4 WHERE id=$5 AND provider_id=$6 AND revision=$7 AND deleted_at IS NULL")
                                    .bind::<BigInt, _>(version.id)
                                    .bind::<Text, _>(&version.public_name)
                                    .bind::<BigInt, _>(new_revision)
                                    .bind::<BigInt, _>(now)
                                    .bind::<BigInt, _>(version.model_id)
                                    .bind::<BigInt, _>(version.provider_id)
                                    .bind::<BigInt, _>(expected_revision),
                                &mut *conn,
                            ).await.map_err(PersistenceError::from)?;
                            if affected != 1 { return Err(CatalogV2PersistenceError::RevisionConflict); }
                            insert_model_version(conn, &version, &capabilities).await?;
                            Ok(Some(version.id))
                        }).await
                    })
                })
            })
            .await
    }

    /// Commit a model revision and any billing scenes introduced by that
    /// revision in one transaction. A no-op model update may still repair
    /// missing scene profiles left by an older write path.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn commit_model_with_billing_profiles(
        database: &DatabaseRuntime,
        model_id: i64,
        plan: CapabilityModelMutationPlan,
        profiles: Vec<VersionedModelBillingProfile>,
        now: i64,
    ) -> Result<Option<i64>, CatalogV2PersistenceError> {
        let mut scenes = std::collections::BTreeSet::new();
        for profile in &profiles {
            profile
                .validate()
                .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
            if profile.root.model_id != model_id || !scenes.insert(profile.root.scene) {
                return Err(CatalogV2PersistenceError::InvalidBinding);
            }
        }
        if let CapabilityModelMutationPlan::AppendVersion { version, .. } = &plan
            && version.model_id != model_id
        {
            return Err(CatalogV2PersistenceError::InvalidBinding);
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let version_id = match plan {
                                CapabilityModelMutationPlan::Noop => None,
                                CapabilityModelMutationPlan::AppendVersion {
                                    expected_revision,
                                    new_revision,
                                    version,
                                } => {
                                    let capabilities = version.capabilities.iter().collect::<Vec<_>>();
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        diesel::sql_query("UPDATE model SET current_version_id=$1,current_public_name=$2,revision=$3,updated_at=$4 WHERE id=$5 AND provider_id=$6 AND revision=$7 AND deleted_at IS NULL")
                                            .bind::<BigInt, _>(version.id)
                                            .bind::<Text, _>(&version.public_name)
                                            .bind::<BigInt, _>(new_revision)
                                            .bind::<BigInt, _>(now)
                                            .bind::<BigInt, _>(version.model_id)
                                            .bind::<BigInt, _>(version.provider_id)
                                            .bind::<BigInt, _>(expected_revision),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(PersistenceError::from)?;
                                    if affected != 1 {
                                        return Err(CatalogV2PersistenceError::RevisionConflict);
                                    }
                                    insert_model_version(conn, &version, &capabilities).await?;
                                    Some(version.id)
                                }
                            };
                            for profile in &profiles {
                                insert_billing_profile_graph(conn, profile).await?;
                            }
                            Ok(version_id)
                        })
                        .await
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn delete_model(
        database: &DatabaseRuntime,
        model_id: i64,
        expected_revision: i64,
        now: i64,
    ) -> Result<bool, CatalogV2PersistenceError> {
        Self::delete_model_with_audit(
            database,
            model_id,
            expected_revision,
            now,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn delete_model_audited(
        database: &DatabaseRuntime,
        model_id: i64,
        expected_revision: i64,
        now: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<bool, CatalogV2PersistenceError> {
        Self::delete_model_with_audit(
            database,
            model_id,
            expected_revision,
            now,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn delete_model_with_audit(
        database: &DatabaseRuntime,
        model_id: i64,
        expected_revision: i64,
        now: i64,
        audit: MutationAudit,
    ) -> Result<bool, CatalogV2PersistenceError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let dependencies = diesel_async::RunQueryDsl::get_result::<CountRow>(
                                diesel::sql_query(
                                    "SELECT COUNT(*) AS count FROM (SELECT lm.id FROM logical_model lm JOIN logical_model_version lv ON lv.id=lm.current_version_id WHERE lm.deleted_at IS NULL AND lv.target_model_id=$1 UNION ALL SELECT m.id FROM model m JOIN model_version mv ON mv.id=m.current_version_id WHERE m.deleted_at IS NULL AND m.id<>$1 AND mv.default_image_tool_model_id=$1) dependency",
                                )
                                .bind::<BigInt, _>(model_id),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if dependencies.count != 0 {
                                return Err(CatalogV2PersistenceError::InvalidBinding);
                            }
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::sql_query(
                                    "UPDATE model SET deleted_at=$1,revision=revision+1,updated_at=$1 WHERE id=$2 AND revision=$3 AND deleted_at IS NULL",
                                )
                                .bind::<BigInt, _>(now)
                                .bind::<BigInt, _>(model_id)
                                .bind::<BigInt, _>(expected_revision),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if affected == 0 {
                                return Err(CatalogV2PersistenceError::RevisionConflict);
                            }
                            let owner = diesel_async::RunQueryDsl::get_result::<ModelOwnerRow>(diesel::sql_query("SELECT provider_id FROM model WHERE id=$1").bind::<BigInt,_>(model_id), &mut *conn).await.map_err(PersistenceError::from)?;
                            let revision = expected_revision.checked_add(1).ok_or(CatalogV2PersistenceError::Inconsistent)?;
                            audit.require_one_of(&[OperationKind::ModelDelete], OperationTarget::PhysicalModel { provider_id: owner.provider_id, id: model_id }, Some(revision))?;
                            append_mutation_audit!(conn, audit);
                            Ok(true)
                        })
                        .await
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_logical_model(
        database: &DatabaseRuntime,
        aggregate: VersionedCapabilityLogicalModel,
        target: &VersionedCapabilityModel,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::insert_logical_model_with_audit(
            database,
            aggregate,
            target,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn insert_logical_model_audited(
        database: &DatabaseRuntime,
        aggregate: VersionedCapabilityLogicalModel,
        target: &VersionedCapabilityModel,
        audit: DatabaseMutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::insert_logical_model_with_audit(
            database,
            aggregate,
            target,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn insert_logical_model_with_audit(
        database: &DatabaseRuntime,
        aggregate: VersionedCapabilityLogicalModel,
        target: &VersionedCapabilityModel,
        audit: MutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        audit.require(
            OperationKind::LogicalModelCreate,
            OperationTarget::LogicalModel {
                id: aggregate.root.id,
            },
            Some(aggregate.root.revision),
        )?;
        aggregate
            .validate(target)
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
        let declared = declared_capabilities(&aggregate.current.capability_policy);
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("INSERT INTO logical_model(id,current_version_id,current_public_name,description,revision,deleted_at,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
                            .bind::<BigInt,_>(aggregate.root.id).bind::<BigInt,_>(aggregate.root.current_version_id)
                            .bind::<Text,_>(&aggregate.root.current_public_name).bind::<Nullable<Text>,_>(aggregate.root.description.as_deref())
                            .bind::<BigInt,_>(aggregate.root.revision).bind::<Nullable<BigInt>,_>(aggregate.root.deleted_at)
                            .bind::<BigInt,_>(aggregate.root.created_at).bind::<BigInt,_>(aggregate.root.updated_at), &mut *conn
                    ).await.map_err(PersistenceError::from)?;
                    insert_logical_version(conn, &aggregate.current, &declared).await?;
                    append_mutation_audit!(conn, audit);
                    Ok(())
                }).await
            })
        })).await
    }

    pub async fn get_logical_model(
        database: &DatabaseRuntime,
        logical_model_id: i64,
    ) -> Result<VersionedCapabilityLogicalModel, CatalogV2PersistenceError> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let row = diesel_async::RunQueryDsl::get_result::<LogicalRow>(diesel::sql_query("SELECT m.id,m.current_version_id,m.current_public_name,m.description,m.revision,m.deleted_at,m.created_at,m.updated_at,v.id AS version_id,v.public_name,v.target_model_id,v.is_enabled,v.capability_policy,v.created_at AS version_created_at FROM logical_model m JOIN logical_model_version v ON v.logical_model_id=m.id AND v.id=m.current_version_id WHERE m.id=$1").bind::<BigInt,_>(logical_model_id), &mut **conn).await.map_err(PersistenceError::from)?;
                let capabilities = diesel_async::RunQueryDsl::load::<CapabilityRow>(diesel::sql_query("SELECT capability FROM logical_model_version_capability WHERE logical_model_version_id=$1 ORDER BY capability").bind::<BigInt,_>(row.version_id), &mut **conn).await.map_err(PersistenceError::from)?;
                logical_from_rows(row, capabilities)
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn commit_logical_model(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        plan: CapabilityLogicalModelMutationPlan,
        now: i64,
    ) -> Result<Option<i64>, CatalogV2PersistenceError> {
        Self::commit_logical_model_with_audit(
            database,
            logical_model_id,
            plan,
            now,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn commit_logical_model_audited(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        plan: CapabilityLogicalModelMutationPlan,
        now: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<Option<i64>, CatalogV2PersistenceError> {
        Self::commit_logical_model_with_audit(
            database,
            logical_model_id,
            plan,
            now,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn commit_logical_model_with_audit(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        plan: CapabilityLogicalModelMutationPlan,
        now: i64,
        audit: MutationAudit,
    ) -> Result<Option<i64>, CatalogV2PersistenceError> {
        match plan {
            CapabilityLogicalModelMutationPlan::Noop => Ok(None),
            CapabilityLogicalModelMutationPlan::UpdateRootNote {
                expected_revision,
                new_revision,
                description,
            } => {
                audit.require(
                    OperationKind::LogicalModelUpdate,
                    OperationTarget::LogicalModel {
                        id: logical_model_id,
                    },
                    Some(new_revision),
                )?;
                database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, write_transaction(CatalogV2PersistenceError), async move |conn| {
                        let affected = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE logical_model SET description=$1,revision=$2,updated_at=$3 WHERE id=$4 AND revision=$5 AND deleted_at IS NULL")
                            .bind::<Nullable<Text>,_>(description.as_deref()).bind::<BigInt,_>(new_revision).bind::<BigInt,_>(now).bind::<BigInt,_>(logical_model_id).bind::<BigInt,_>(expected_revision), &mut *conn).await.map_err(PersistenceError::from)?;
                        if affected != 1 { return Err(CatalogV2PersistenceError::RevisionConflict); }
                        append_mutation_audit!(conn, audit);
                        Ok(None)
                    })
                })).await
            }
            CapabilityLogicalModelMutationPlan::AppendVersion {
                expected_revision,
                new_revision,
                description,
                version,
            } => {
                if version.logical_model_id != logical_model_id {
                    return Err(CatalogV2PersistenceError::InvalidBinding);
                }
                audit.require(
                    OperationKind::LogicalModelUpdate,
                    OperationTarget::LogicalModel {
                        id: logical_model_id,
                    },
                    Some(new_revision),
                )?;
                let declared = declared_capabilities(&version.capability_policy);
                database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let affected = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE logical_model SET current_version_id=$1,current_public_name=$2,description=$3,revision=$4,updated_at=$5 WHERE id=$6 AND revision=$7 AND deleted_at IS NULL")
                                .bind::<BigInt,_>(version.id).bind::<Text,_>(&version.public_name).bind::<Nullable<Text>,_>(description.as_deref())
                                .bind::<BigInt,_>(new_revision).bind::<BigInt,_>(now).bind::<BigInt,_>(version.logical_model_id).bind::<BigInt,_>(expected_revision), &mut *conn).await.map_err(PersistenceError::from)?;
                            if affected != 1 { return Err(CatalogV2PersistenceError::RevisionConflict); }
                            insert_logical_version(conn, &version, &declared).await?;
                            append_mutation_audit!(conn, audit);
                            Ok(Some(version.id))
                        }).await
                    })
                })).await
            }
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn delete_logical_model(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        expected_revision: i64,
        now: i64,
    ) -> Result<bool, CatalogV2PersistenceError> {
        Self::delete_logical_model_with_audit(
            database,
            logical_model_id,
            expected_revision,
            now,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn delete_logical_model_audited(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        expected_revision: i64,
        now: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<bool, CatalogV2PersistenceError> {
        Self::delete_logical_model_with_audit(
            database,
            logical_model_id,
            expected_revision,
            now,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn delete_logical_model_with_audit(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        expected_revision: i64,
        now: i64,
        audit: MutationAudit,
    ) -> Result<bool, CatalogV2PersistenceError> {
        let revision = expected_revision
            .checked_add(1)
            .ok_or(CatalogV2PersistenceError::Inconsistent)?;
        audit.require(
            OperationKind::LogicalModelDelete,
            OperationTarget::LogicalModel {
                id: logical_model_id,
            },
            Some(revision),
        )?;
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(CatalogV2PersistenceError), async move |conn| {
                let affected = diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE logical_model SET deleted_at=$1,revision=revision+1,updated_at=$1 WHERE id=$2 AND revision=$3 AND deleted_at IS NULL")
                        .bind::<BigInt,_>(now)
                        .bind::<BigInt,_>(logical_model_id)
                        .bind::<BigInt,_>(expected_revision),
                    &mut *conn,
                ).await.map_err(PersistenceError::from)?;
                if affected != 1 { return Err(CatalogV2PersistenceError::RevisionConflict); }
                append_mutation_audit!(conn, audit);
                Ok(true)
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_billing_profile(
        database: &DatabaseRuntime,
        aggregate: VersionedModelBillingProfile,
    ) -> Result<(), CatalogV2PersistenceError> {
        aggregate
            .validate()
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            insert_billing_profile_graph(conn, &aggregate).await
                        })
                        .await
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn get_billing_profile(
        database: &DatabaseRuntime,
        profile_id: i64,
    ) -> Result<VersionedModelBillingProfile, CatalogV2PersistenceError> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let row = diesel_async::RunQueryDsl::get_result::<BillingRow>(diesel::sql_query("SELECT p.id,p.model_id,p.billing_scene,p.current_version_id,p.revision,p.created_at,p.updated_at,v.id AS version_id,v.version_no,v.billing_mode,v.rate_card_id,v.created_at AS version_created_at FROM model_billing_profile p JOIN model_billing_profile_version v ON v.profile_id=p.id AND v.id=p.current_version_id WHERE p.id=$1").bind::<BigInt,_>(profile_id), &mut **conn).await.map_err(PersistenceError::from)?;
                billing_from_row(row)
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn list_billing_profiles(
        database: &DatabaseRuntime,
        model_id: Option<i64>,
    ) -> Result<Vec<VersionedModelBillingProfile>, CatalogV2PersistenceError> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<BillingRow>(diesel::sql_query("SELECT p.id,p.model_id,p.billing_scene,p.current_version_id,p.revision,p.created_at,p.updated_at,v.id AS version_id,v.version_no,v.billing_mode,v.rate_card_id,v.created_at AS version_created_at FROM model_billing_profile p JOIN model_billing_profile_version v ON v.profile_id=p.id AND v.id=p.current_version_id WHERE ($1 IS NULL OR p.model_id=$1) ORDER BY p.model_id,p.billing_scene")
                    .bind::<Nullable<BigInt>,_>(model_id), &mut **conn).await.map_err(PersistenceError::from)?;
                rows.into_iter().map(billing_from_row).collect()
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn commit_billing_profile(
        database: &DatabaseRuntime,
        plan: ModelBillingProfileMutationPlan,
        now: i64,
    ) -> Result<Option<i64>, CatalogV2PersistenceError> {
        let ModelBillingProfileMutationPlan::AppendVersion {
            expected_revision,
            new_revision,
            version,
        } = plan
        else {
            return Ok(None);
        };
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    let affected = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE model_billing_profile SET current_version_id=$1,revision=$2,updated_at=$3 WHERE id=$4 AND model_id=$5 AND revision=$6")
                        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(new_revision).bind::<BigInt,_>(now).bind::<BigInt,_>(version.profile_id).bind::<BigInt,_>(version.model_id).bind::<BigInt,_>(expected_revision), &mut *conn).await.map_err(PersistenceError::from)?;
                    if affected != 1 { return Err(CatalogV2PersistenceError::RevisionConflict); }
                    insert_billing_version(conn, &version).await?;
                    Ok(Some(version.id))
                }).await
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_adjustment(
        database: &DatabaseRuntime,
        adjustment: PricingAdjustmentV2,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::insert_adjustment_with_audit(database, adjustment, MutationAudit::HistoricalFixture)
            .await
    }

    pub async fn insert_adjustment_audited(
        database: &DatabaseRuntime,
        adjustment: PricingAdjustmentV2,
        audit: DatabaseMutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::insert_adjustment_with_audit(database, adjustment, MutationAudit::Required(audit))
            .await
    }

    async fn insert_adjustment_with_audit(
        database: &DatabaseRuntime,
        adjustment: PricingAdjustmentV2,
        audit: MutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        adjustment
            .validate()
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                let locked=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE model SET revision=revision WHERE id=$1 AND deleted_at IS NULL").bind::<BigInt,_>(adjustment.model_id),&mut *conn).await.map_err(PersistenceError::from)?;
                if locked!=1{return Err(CatalogV2PersistenceError::InvalidBinding);}
                let count = diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO pricing_adjustment(id,model_id,name,description,factor_ppm,starts_at,ends_at,stopped_at,created_at) SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9 WHERE NOT EXISTS (SELECT 1 FROM pricing_adjustment WHERE model_id=$2 AND $6 < COALESCE(stopped_at,ends_at) AND starts_at < COALESCE($8,$7))")
                    .bind::<BigInt,_>(adjustment.id).bind::<BigInt,_>(adjustment.model_id).bind::<Text,_>(&adjustment.name)
                    .bind::<Nullable<Text>,_>(adjustment.description.as_deref()).bind::<BigInt,_>(adjustment.factor_ppm).bind::<BigInt,_>(adjustment.starts_at)
                    .bind::<BigInt,_>(adjustment.ends_at).bind::<Nullable<BigInt>,_>(adjustment.stopped_at).bind::<BigInt,_>(adjustment.created_at), &mut *conn).await.map_err(PersistenceError::from)?;
                if count != 1 { return Err(CatalogV2PersistenceError::InvalidBinding); }
                    audit.require(OperationKind::PricingAdjustmentCreate, OperationTarget::PricingAdjustment { model_id: adjustment.model_id, id: adjustment.id }, None)?;
                    audit.require_summary(&(AuditSummary::Pricing { version_id: None, factor_ppm: Some(u32::try_from(adjustment.factor_ppm).map_err(|_| CatalogV2PersistenceError::Inconsistent)?), currency: None, effective_from: Some(adjustment.starts_at) }))?;
                    append_mutation_audit!(conn, audit);
                    Ok(())
                }).await
            })
        })).await
    }

    pub async fn list_adjustments(
        database: &DatabaseRuntime,
        model_id: Option<i64>,
    ) -> Result<Vec<PricingAdjustmentV2>, CatalogV2PersistenceError> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<AdjustmentRow>(diesel::sql_query("SELECT id,model_id,name,description,factor_ppm,starts_at,ends_at,stopped_at,created_at FROM pricing_adjustment WHERE ($1 IS NULL OR model_id=$1) ORDER BY starts_at,id").bind::<Nullable<BigInt>,_>(model_id), &mut **conn).await.map_err(PersistenceError::from)?;
                let values = rows.into_iter().map(|row| PricingAdjustmentV2 { id: row.id, model_id: row.model_id, name: row.name, description: row.description, factor_ppm: row.factor_ppm, starts_at: row.starts_at, ends_at: row.ends_at, stopped_at: row.stopped_at, created_at: row.created_at }).collect::<Vec<_>>();
                cyder_domain::cost::rate_card::v2::validate_pricing_adjustments_v2(&values).map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
                Ok(values)
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn stop_adjustment(
        database: &DatabaseRuntime,
        adjustment_id: i64,
        stopped_at: i64,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::stop_adjustment_with_audit(
            database,
            adjustment_id,
            stopped_at,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn stop_adjustment_audited(
        database: &DatabaseRuntime,
        adjustment_id: i64,
        stopped_at: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::stop_adjustment_with_audit(
            database,
            adjustment_id,
            stopped_at,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn stop_adjustment_with_audit(
        database: &DatabaseRuntime,
        adjustment_id: i64,
        stopped_at: i64,
        audit: MutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
let locked=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE model SET revision=revision WHERE id=(SELECT model_id FROM pricing_adjustment WHERE id=$1)").bind::<BigInt,_>(adjustment_id),&mut *conn).await.map_err(PersistenceError::from)?;
if locked!=1{return Err(CatalogV2PersistenceError::InvalidBinding);}
let actual = diesel_async::RunQueryDsl::get_result::<AdjustmentRow>(diesel::sql_query("SELECT id,model_id,name,description,factor_ppm,starts_at,ends_at,stopped_at,created_at FROM pricing_adjustment WHERE id=$1").bind::<BigInt,_>(adjustment_id), &mut *conn).await.optional().map_err(PersistenceError::from)?.ok_or(CatalogV2PersistenceError::InvalidBinding)?;
                let affected = diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE pricing_adjustment SET stopped_at=$1 WHERE id=$2 AND stopped_at IS NULL AND starts_at <= $1 AND $1 < ends_at")
                        .bind::<BigInt,_>(stopped_at)
                        .bind::<BigInt,_>(adjustment_id),
                    &mut *conn,
                ).await.map_err(PersistenceError::from)?;
                if affected != 1 { return Err(CatalogV2PersistenceError::InvalidBinding); }
                    audit.require(OperationKind::PricingAdjustmentStop, OperationTarget::PricingAdjustment { model_id: actual.model_id, id: adjustment_id }, None)?;
                    audit.require_summary(&(AuditSummary::Pricing { version_id: None, factor_ppm: Some(u32::try_from(actual.factor_ppm).map_err(|_| CatalogV2PersistenceError::Inconsistent)?), currency: None, effective_from: Some(stopped_at) }))?;
                    append_mutation_audit!(conn, audit);
                    Ok(())
                }).await
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn delete_adjustment(
        database: &DatabaseRuntime,
        adjustment_id: i64,
        now: i64,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::delete_adjustment_with_audit(
            database,
            adjustment_id,
            now,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn delete_adjustment_audited(
        database: &DatabaseRuntime,
        adjustment_id: i64,
        now: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::delete_adjustment_with_audit(
            database,
            adjustment_id,
            now,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn delete_adjustment_with_audit(
        database: &DatabaseRuntime,
        adjustment_id: i64,
        now: i64,
        audit: MutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        let reference_predicate = if database.backend()
            == crate::runtime::DatabaseBackendKind::Postgres
        {
            "billing_json::jsonb->>'pricing_adjustment_id'=CAST($1 AS TEXT) OR billing_json::jsonb->'tool'->>'pricing_adjustment_id'=CAST($1 AS TEXT)"
        } else {
            "CAST(json_extract(billing_json,'$.pricing_adjustment_id') AS TEXT)=CAST($1 AS TEXT) OR CAST(json_extract(billing_json,'$.tool.pricing_adjustment_id') AS TEXT)=CAST($1 AS TEXT)"
        };
        let delete_query = format!(
            "DELETE FROM pricing_adjustment WHERE id=$1 AND starts_at>$2 AND stopped_at IS NULL AND NOT EXISTS (SELECT 1 FROM request_record_data WHERE {reference_predicate})"
        );
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
let locked=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE model SET revision=revision WHERE id=(SELECT model_id FROM pricing_adjustment WHERE id=$1)").bind::<BigInt,_>(adjustment_id),&mut *conn).await.map_err(PersistenceError::from)?;
if locked!=1{return Err(CatalogV2PersistenceError::InvalidBinding);}
let actual = diesel_async::RunQueryDsl::get_result::<AdjustmentRow>(diesel::sql_query("SELECT id,model_id,name,description,factor_ppm,starts_at,ends_at,stopped_at,created_at FROM pricing_adjustment WHERE id=$1").bind::<BigInt,_>(adjustment_id), &mut *conn).await.optional().map_err(PersistenceError::from)?.ok_or(CatalogV2PersistenceError::InvalidBinding)?;
                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::sql_query(delete_query)
                            .bind::<BigInt, _>(adjustment_id)
                            .bind::<BigInt, _>(now),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if affected != 1 { return Err(CatalogV2PersistenceError::InvalidBinding); }
                        audit.require(OperationKind::PricingAdjustmentDelete, OperationTarget::PricingAdjustment { model_id: actual.model_id, id: adjustment_id }, None)?;
                        audit.require_summary(&(AuditSummary::Pricing { version_id: None, factor_ppm: Some(u32::try_from(actual.factor_ppm).map_err(|_| CatalogV2PersistenceError::Inconsistent)?), currency: None, effective_from: Some(actual.starts_at) }))?;
                        append_mutation_audit!(conn, audit);
                        Ok(())
                        }).await
                    })
                })
            })
            .await
    }
}

async fn insert_model_root_and_version<C>(
    conn: &mut C,
    aggregate: &VersionedCapabilityModel,
    capabilities: &[ModelCapability],
) -> Result<(), CatalogV2PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,deleted_at,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind::<BigInt,_>(aggregate.root.id).bind::<BigInt,_>(aggregate.root.provider_id).bind::<BigInt,_>(aggregate.root.current_version_id)
        .bind::<Text,_>(&aggregate.root.current_public_name).bind::<BigInt,_>(aggregate.root.revision).bind::<Nullable<BigInt>,_>(aggregate.root.deleted_at)
        .bind::<BigInt,_>(aggregate.root.created_at).bind::<BigInt,_>(aggregate.root.updated_at), conn).await.map_err(PersistenceError::from)?;
    insert_model_version(conn, &aggregate.current, capabilities).await
}

async fn insert_model_version<C>(
    conn: &mut C,
    version: &cyder_domain::model::CapabilityModelVersion,
    capabilities: &[ModelCapability],
) -> Result<(), CatalogV2PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    for capability in capabilities {
        diesel_async::RunQueryDsl::execute(
            diesel::sql_query(
                "INSERT INTO model_version_capability(model_version_id,capability) VALUES($1,$2)",
            )
            .bind::<BigInt, _>(version.id)
            .bind::<Text, _>(capability_str(*capability)),
            &mut *conn,
        )
        .await
        .map_err(PersistenceError::from)?;
    }
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,default_image_tool_model_id,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(version.model_id).bind::<BigInt,_>(version.provider_id)
        .bind::<Text,_>(&version.public_name).bind::<Text,_>(&version.upstream_model_name).bind::<Bool,_>(version.is_enabled).bind::<Bool,_>(version.direct_access_enabled)
        .bind::<Nullable<BigInt>,_>(version.default_image_tool_model_id).bind::<BigInt,_>(version.created_at), &mut *conn).await.map_err(PersistenceError::from)?;
    Ok(())
}

async fn insert_logical_version<C>(
    conn: &mut C,
    version: &cyder_domain::logical_model::capability::CapabilityLogicalModelVersion,
    capabilities: &[ModelCapability],
) -> Result<(), CatalogV2PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    let policy = match version.capability_policy {
        LogicalCapabilityPolicy::FollowTarget => "FOLLOW_TARGET",
        LogicalCapabilityPolicy::AllowOnly(_) => "ALLOW_ONLY",
    };
    for capability in capabilities {
        diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO logical_model_version_capability(logical_model_version_id,capability) VALUES($1,$2)").bind::<BigInt,_>(version.id).bind::<Text,_>(capability_str(*capability)), &mut *conn).await.map_err(PersistenceError::from)?;
    }
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO logical_model_version(id,logical_model_id,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES($1,$2,$3,$4,$5,$6,$7)")
        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(version.logical_model_id).bind::<Text,_>(&version.public_name)
        .bind::<BigInt,_>(version.target_model_id).bind::<Bool,_>(version.is_enabled).bind::<Text,_>(policy).bind::<BigInt,_>(version.created_at), &mut *conn).await.map_err(PersistenceError::from)?;
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
async fn insert_billing_version<C>(
    conn: &mut C,
    version: &cyder_domain::model::ModelBillingProfileVersion,
) -> Result<(), CatalogV2PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES($1,$2,$3,$4,$5,$6,$7)")
        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(version.profile_id).bind::<BigInt,_>(version.model_id).bind::<BigInt,_>(version.version_no)
        .bind::<Text,_>(match version.mode { BillingMode::Free => "FREE", BillingMode::Metered => "METERED" }).bind::<Nullable<BigInt>,_>(version.rate_card_id)
        .bind::<BigInt,_>(version.created_at), conn).await.map_err(PersistenceError::from)?;
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
async fn insert_billing_profile_graph<C>(
    conn: &mut C,
    aggregate: &VersionedModelBillingProfile,
) -> Result<(), CatalogV2PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    diesel_async::RunQueryDsl::execute(
        diesel::sql_query("INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7)")
            .bind::<BigInt, _>(aggregate.root.id)
            .bind::<BigInt, _>(aggregate.root.model_id)
            .bind::<Text, _>(scene_str(aggregate.root.scene))
            .bind::<BigInt, _>(aggregate.root.current_version_id)
            .bind::<BigInt, _>(aggregate.root.revision)
            .bind::<BigInt, _>(aggregate.root.created_at)
            .bind::<BigInt, _>(aggregate.root.updated_at),
        &mut *conn,
    )
    .await
    .map_err(PersistenceError::from)?;
    insert_billing_version(conn, &aggregate.current).await
}

fn model_from_rows(
    row: ModelRow,
    capabilities: Vec<CapabilityRow>,
) -> Result<VersionedCapabilityModel, CatalogV2PersistenceError> {
    let value = VersionedCapabilityModel {
        root: cyder_domain::model::CapabilityModelRoot {
            id: row.id,
            provider_id: row.provider_id,
            current_version_id: row.current_version_id,
            current_public_name: row.current_public_name,
            revision: row.revision,
            deleted_at: row.deleted_at,
            created_at: row.created_at,
            updated_at: row.updated_at,
        },
        current: cyder_domain::model::CapabilityModelVersion {
            id: row.version_id,
            model_id: row.id,
            provider_id: row.provider_id,
            public_name: row.public_name,
            upstream_model_name: row.upstream_model_name,
            is_enabled: row.is_enabled,
            direct_access_enabled: row.direct_access_enabled,
            capabilities: ModelCapabilitySet::try_from_vec(
                capabilities
                    .into_iter()
                    .map(|row| parse_capability(&row.capability))
                    .collect::<Result<_, _>>()?,
            )
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?,
            default_image_tool_model_id: row.default_image_tool_model_id,
            created_at: row.version_created_at,
        },
    };
    value
        .validate()
        .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
    Ok(value)
}

fn logical_from_rows(
    row: LogicalRow,
    capabilities: Vec<CapabilityRow>,
) -> Result<VersionedCapabilityLogicalModel, CatalogV2PersistenceError> {
    let declared = ModelCapabilitySet::try_from_vec(
        capabilities
            .into_iter()
            .map(|row| parse_capability(&row.capability))
            .collect::<Result<_, _>>()?,
    )
    .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
    let policy = match row.capability_policy.as_str() {
        "FOLLOW_TARGET" if declared.is_empty() => LogicalCapabilityPolicy::FollowTarget,
        "ALLOW_ONLY" => LogicalCapabilityPolicy::AllowOnly(declared),
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    };
    Ok(VersionedCapabilityLogicalModel {
        root: cyder_domain::logical_model::capability::CapabilityLogicalModelRoot {
            id: row.id,
            current_version_id: row.current_version_id,
            current_public_name: row.current_public_name,
            description: row.description,
            revision: row.revision,
            deleted_at: row.deleted_at,
            created_at: row.created_at,
            updated_at: row.updated_at,
        },
        current: cyder_domain::logical_model::capability::CapabilityLogicalModelVersion {
            id: row.version_id,
            logical_model_id: row.id,
            public_name: row.public_name,
            target_model_id: row.target_model_id,
            is_enabled: row.is_enabled,
            capability_policy: policy,
            created_at: row.version_created_at,
        },
    })
}

#[cfg(any(test, feature = "test-support"))]
fn billing_from_row(
    row: BillingRow,
) -> Result<VersionedModelBillingProfile, CatalogV2PersistenceError> {
    let value = VersionedModelBillingProfile {
        root: cyder_domain::model::ModelBillingProfileRoot {
            id: row.id,
            model_id: row.model_id,
            scene: parse_scene(&row.billing_scene)?,
            current_version_id: row.current_version_id,
            revision: row.revision,
            created_at: row.created_at,
            updated_at: row.updated_at,
        },
        current: cyder_domain::model::ModelBillingProfileVersion {
            id: row.version_id,
            profile_id: row.id,
            model_id: row.model_id,
            version_no: row.version_no,
            mode: match row.billing_mode.as_str() {
                "FREE" => BillingMode::Free,
                "METERED" => BillingMode::Metered,
                _ => return Err(CatalogV2PersistenceError::Inconsistent),
            },
            rate_card_id: row.rate_card_id,
            created_at: row.version_created_at,
        },
    };
    value
        .validate()
        .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
    Ok(value)
}

fn declared_capabilities(policy: &LogicalCapabilityPolicy) -> Vec<ModelCapability> {
    match policy {
        LogicalCapabilityPolicy::FollowTarget => Vec::new(),
        LogicalCapabilityPolicy::AllowOnly(values) => values.iter().collect(),
    }
}
fn capability_str(value: ModelCapability) -> &'static str {
    match value {
        ModelCapability::Conversation => "CONVERSATION",
        ModelCapability::ImageGeneration => "IMAGE_GENERATION",
        ModelCapability::ImageEdit => "IMAGE_EDIT",
        ModelCapability::Embedding => "EMBEDDING",
        ModelCapability::Rerank => "RERANK",
        ModelCapability::CountTokens => "COUNT_TOKENS",
        ModelCapability::ConversationImageOutput => "CONVERSATION_IMAGE_OUTPUT",
        ModelCapability::HostedImageTool => "HOSTED_IMAGE_TOOL",
    }
}
fn parse_capability(value: &str) -> Result<ModelCapability, CatalogV2PersistenceError> {
    Ok(match value {
        "CONVERSATION" => ModelCapability::Conversation,
        "IMAGE_GENERATION" => ModelCapability::ImageGeneration,
        "IMAGE_EDIT" => ModelCapability::ImageEdit,
        "EMBEDDING" => ModelCapability::Embedding,
        "RERANK" => ModelCapability::Rerank,
        "COUNT_TOKENS" => ModelCapability::CountTokens,
        "CONVERSATION_IMAGE_OUTPUT" => ModelCapability::ConversationImageOutput,
        "HOSTED_IMAGE_TOOL" => ModelCapability::HostedImageTool,
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    })
}
fn scene_str(value: BillingScene) -> &'static str {
    match value {
        BillingScene::Conversation => "CONVERSATION",
        BillingScene::ImageGeneration => "IMAGE_GENERATION",
        BillingScene::ImageEdit => "IMAGE_EDIT",
        BillingScene::Embedding => "EMBEDDING",
        BillingScene::Rerank => "RERANK",
        BillingScene::CountTokens => "COUNT_TOKENS",
        BillingScene::HostedImageTool => "HOSTED_IMAGE_TOOL",
    }
}
fn parse_scene(value: &str) -> Result<BillingScene, CatalogV2PersistenceError> {
    Ok(match value {
        "CONVERSATION" => BillingScene::Conversation,
        "IMAGE_GENERATION" => BillingScene::ImageGeneration,
        "IMAGE_EDIT" => BillingScene::ImageEdit,
        "EMBEDDING" => BillingScene::Embedding,
        "RERANK" => BillingScene::Rerank,
        "COUNT_TOKENS" => BillingScene::CountTokens,
        "HOSTED_IMAGE_TOOL" => BillingScene::HostedImageTool,
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    })
}
