//! R10.2 relational persistence for capability models, Logical policies, and
//! scene-owned billing. This module has no retired kind discriminator or single-card
//! projection.

use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::operation_audit::{AuditSummary, OperationId, OperationKind, OperationTarget};
use std::collections::BTreeMap;

mod accounting;
mod model_directory;
pub use accounting::RetainedModelAccountingProfileVersion;
pub use model_directory::CurrentModelDirectoryName;

use cyder_domain::{
    cost::rate_card::v2::{
        PricingAdjustmentV2, RateCardAggregateV2, RateCardCancellationPlanV2, RateCardRootV2,
        RateCardVersionPlanV2, RateCardVersionV2, ValidatedPricingPayloadV2,
    },
    cost::rate_card::v3::{
        PricingPayloadV3, RateCardAggregateMixed, RateCardCancellationPlanMixed,
        RateCardVersionAny, RateCardVersionPlanV3, RateCardVersionV3, ScheduledPricingV3,
        ValidatedPricingPayloadV3,
    },
    enums::BillingMode,
    logical_model::capability::{
        CapabilityLogicalModelMutationPlan, VersionedCapabilityLogicalModel,
    },
    model::{
        BillingScene, CapabilityModelMutationPlan, LogicalCapabilityPolicy,
        ModelBillingProfileMutationPlan, ModelCapability, ModelCapabilitySet,
        VersionedCapabilityModel, VersionedModelBillingProfile,
    },
};
use diesel::{
    QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::FromSql,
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

/// Bounded dispatch read: only the effective version's price graph is loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardPricingSnapshot {
    pub root: RateCardRootV2,
    pub effective_version: Option<RateCardVersionAny>,
    pub next_effective_from: Option<i64>,
}

#[derive(QueryableByName)]
struct RateBoundaryRow {
    #[diesel(sql_type = Nullable<BigInt>)]
    next_effective_from: Option<i64>,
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
    #[diesel(sql_type = BigInt)]
    version_no: i64,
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
    #[diesel(sql_type = BigInt)]
    version_no: i64,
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
struct RateRootRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    name_key: String,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Text)]
    billing_scene: String,
    #[diesel(sql_type = Text)]
    currency_code: String,
    #[diesel(sql_type = BigInt)]
    current_version_id: i64,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    archived_at: Option<i64>,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct RateVersionRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    rate_card_id: i64,
    #[diesel(sql_type = BigInt)]
    version_no: i64,
    #[diesel(sql_type = BigInt)]
    effective_from: i64,
    #[diesel(sql_type = BigInt)]
    pricing_schema_version: i64,
    #[diesel(sql_type = Binary)]
    canonical_sha256: Vec<u8>,
    #[diesel(sql_type = Nullable<BigInt>)]
    cancelled_at: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    cancellation_reason: Option<String>,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
}

#[derive(QueryableByName)]
struct RateScheduleRefRow {
    #[diesel(sql_type = BigInt)]
    schedule_id: i64,
}

#[derive(QueryableByName)]
struct PriceProfileRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    profile_kind: String,
    #[diesel(sql_type = Nullable<Text>)]
    timezone: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    tier_measure: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    tier_direction: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    tier_modality: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    tier_cache: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    tier_purpose: Option<String>,
}

#[derive(QueryableByName)]
struct ScheduleWindowRow {
    #[diesel(sql_type = BigInt)]
    ordinal: i64,
    #[diesel(sql_type = Text)]
    day_selector: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    weekdays_mask: Option<i64>,
    #[diesel(sql_type = BigInt)]
    start_minute: i64,
    #[diesel(sql_type = BigInt)]
    end_minute: i64,
}

#[derive(QueryableByName)]
struct PriceBandRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    ordinal: i64,
    #[diesel(sql_type = BigInt)]
    min_basis_quantity: i64,
}

#[derive(QueryableByName)]
struct PriceItemRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    ordinal: i64,
    #[diesel(sql_type = Text)]
    selector_kind: String,
    #[diesel(sql_type = Nullable<Text>)]
    measure: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    direction: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    modality: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    cache_kind: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    purpose: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    accounting_scope: Option<String>,
    #[diesel(sql_type = Text)]
    unit_price_kind: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    amount_picos: Option<i64>,
    #[diesel(sql_type = BigInt)]
    pricing_quantity: i64,
    #[diesel(sql_type = Nullable<Text>)]
    charge_trigger: Option<String>,
    #[diesel(sql_type = BigInt)]
    dimension_mask: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    unmatched_spec_default_picos: Option<i64>,
}

#[derive(QueryableByName)]
struct SpecPriceRow {
    #[diesel(sql_type = BigInt)]
    ordinal: i64,
    #[diesel(sql_type = Text)]
    spec_key: String,
    #[diesel(sql_type = BigInt)]
    amount_picos: i64,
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
                            diesel::sql_query(format!("SELECT m.id,m.provider_id,m.current_version_id,m.current_public_name,m.revision,m.deleted_at,m.created_at,m.updated_at,v.id AS version_id,v.version_no,v.public_name,v.upstream_model_name,v.is_enabled,v.direct_access_enabled,v.default_image_tool_model_id,v.created_at AS version_created_at FROM model m JOIN model_version v ON v.model_id=m.id AND v.id=m.current_version_id{predicate} ORDER BY m.id")),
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
                                "SELECT m.id,m.provider_id,m.current_version_id,m.current_public_name,m.revision,m.deleted_at,m.created_at,m.updated_at,v.id AS version_id,v.version_no,v.public_name,v.upstream_model_name,v.is_enabled,v.direct_access_enabled,v.default_image_tool_model_id,v.created_at AS version_created_at FROM model m JOIN model_version v ON v.model_id=m.id AND v.id=m.current_version_id WHERE m.id=$1",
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
                            diesel::sql_query(format!("SELECT l.id,l.current_version_id,l.current_public_name,l.description,l.revision,l.deleted_at,l.created_at,l.updated_at,v.id AS version_id,v.version_no,v.public_name,v.target_model_id,v.is_enabled,v.capability_policy,v.created_at AS version_created_at FROM logical_model l JOIN logical_model_version v ON v.logical_model_id=l.id AND v.id=l.current_version_id{predicate} ORDER BY l.id")),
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
                let row = diesel_async::RunQueryDsl::get_result::<LogicalRow>(diesel::sql_query("SELECT m.id,m.current_version_id,m.current_public_name,m.description,m.revision,m.deleted_at,m.created_at,m.updated_at,v.id AS version_id,v.version_no,v.public_name,v.target_model_id,v.is_enabled,v.capability_policy,v.created_at AS version_created_at FROM logical_model m JOIN logical_model_version v ON v.logical_model_id=m.id AND v.id=m.current_version_id WHERE m.id=$1").bind::<BigInt,_>(logical_model_id), &mut **conn).await.map_err(PersistenceError::from)?;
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
    pub async fn insert_rate_card(
        database: &DatabaseRuntime,
        aggregate: RateCardAggregateV2,
        now: i64,
    ) -> Result<(), CatalogV2PersistenceError> {
        aggregate
            .validate(now)
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
        let ids = std::sync::Arc::clone(database.id_generator());
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO rate_card(id,name_key,name,description,billing_scene,currency_code,current_version_id,revision,archived_at,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)")
                        .bind::<BigInt,_>(aggregate.root.id).bind::<Text,_>(&aggregate.root.name_key).bind::<Text,_>(&aggregate.root.name)
                        .bind::<Nullable<Text>,_>(aggregate.root.description.as_deref()).bind::<Text,_>(scene_str(aggregate.root.scene)).bind::<Text,_>(aggregate.root.currency_code.as_str())
                        .bind::<BigInt,_>(aggregate.versions.last().ok_or(CatalogV2PersistenceError::Inconsistent)?.id).bind::<BigInt,_>(aggregate.root.revision)
                        .bind::<Nullable<BigInt>,_>(aggregate.root.archived_at).bind::<BigInt,_>(aggregate.root.created_at).bind::<BigInt,_>(aggregate.root.updated_at), &mut *conn).await.map_err(PersistenceError::from)?;
                    for version in &aggregate.versions { insert_rate_version_graph(conn, aggregate.root.scene, version, &ids).await?; }
                    Ok(())
                }).await
            })
        })).await
    }

    pub async fn get_rate_card(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        now: i64,
    ) -> Result<RateCardAggregateV2, CatalogV2PersistenceError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        load_rate_card(&mut **conn, rate_card_id, now).await
                    })
                })
            })
            .await
    }

    pub async fn list_rate_cards(
        database: &DatabaseRuntime,
        now: i64,
    ) -> Result<Vec<RateCardAggregateV2>, CatalogV2PersistenceError> {
        let ids = database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::load::<IdRow>(
                            diesel::sql_query("SELECT id FROM rate_card ORDER BY id"),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await?;
        let mut values = Vec::with_capacity(ids.len());
        for row in ids {
            values.push(Self::get_rate_card(database, row.id, now).await?);
        }
        Ok(values)
    }

    pub async fn get_rate_card_for_pricing(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        pricing_at: i64,
    ) -> Result<RateCardPricingSnapshot, CatalogV2PersistenceError> {
        if pricing_at < 0 {
            return Err(CatalogV2PersistenceError::Inconsistent);
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel::OptionalExtension;
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    let root = diesel_async::RunQueryDsl::get_result::<RateRootRow>(
                        diesel::sql_query("SELECT id,name_key,name,description,billing_scene,currency_code,current_version_id,revision,archived_at,created_at,updated_at FROM rate_card WHERE id=$1")
                            .bind::<BigInt,_>(rate_card_id), &mut *conn,
                    ).await.map_err(PersistenceError::from)?;
                    let root: RateCardRootV2 = root.try_into()?;
                    let row = diesel_async::RunQueryDsl::get_result::<RateVersionRow>(
                        diesel::sql_query("SELECT id,rate_card_id,version_no,effective_from,pricing_schema_version,canonical_sha256,cancelled_at,cancellation_reason,created_at FROM rate_card_version WHERE rate_card_id=$1 AND cancelled_at IS NULL AND effective_from<=$2 ORDER BY effective_from DESC,id DESC LIMIT 1")
                            .bind::<BigInt,_>(rate_card_id).bind::<BigInt,_>(pricing_at), &mut *conn,
                    ).await.optional().map_err(PersistenceError::from)?;
                    let boundary = diesel_async::RunQueryDsl::get_result::<RateBoundaryRow>(
                        diesel::sql_query("SELECT MIN(effective_from) AS next_effective_from FROM rate_card_version WHERE rate_card_id=$1 AND cancelled_at IS NULL AND effective_from>$2")
                            .bind::<BigInt,_>(rate_card_id).bind::<BigInt,_>(pricing_at), &mut *conn,
                    ).await.map_err(PersistenceError::from)?;
                    let effective_version = match row {
                        Some(row) => {
                            let version = load_rate_card_version_mixed(conn, row, root.scene).await?;
                            version.validate(&root).map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
                            Some(version)
                        }
                        None => None,
                    };
                    Ok(RateCardPricingSnapshot {
                        root,
                        effective_version,
                        next_effective_from: boundary.next_effective_from,
                    })
                }).await
            })
        })).await
    }

    pub async fn get_rate_card_mixed(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        now: i64,
    ) -> Result<RateCardAggregateMixed, CatalogV2PersistenceError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            load_rate_card_mixed(conn, rate_card_id, now).await
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn list_rate_cards_mixed(
        database: &DatabaseRuntime,
        now: i64,
    ) -> Result<Vec<RateCardAggregateMixed>, CatalogV2PersistenceError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let ids = diesel_async::RunQueryDsl::load::<IdRow>(
                                diesel::sql_query("SELECT id FROM rate_card ORDER BY id"),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let mut result = Vec::with_capacity(ids.len());
                            for row in ids {
                                result.push(load_rate_card_mixed(conn, row.id, now).await?);
                            }
                            Ok(result)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn get_rate_card_version_mixed(
        database: &DatabaseRuntime,
        version_id: i64,
        now: i64,
    ) -> Result<(RateCardRootV2, RateCardVersionAny), CatalogV2PersistenceError> {
        #[derive(QueryableByName)]
        struct OwnerRow {
            #[diesel(sql_type = BigInt)]
            rate_card_id: i64,
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let owner = diesel_async::RunQueryDsl::get_result::<OwnerRow>(
                                diesel::sql_query(
                                    "SELECT rate_card_id FROM rate_card_version WHERE id=$1",
                                )
                                .bind::<BigInt, _>(version_id),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let aggregate =
                                load_rate_card_mixed(conn, owner.rate_card_id, now).await?;
                            let version = aggregate
                                .versions
                                .into_iter()
                                .find(|value| value.id() == version_id)
                                .ok_or(CatalogV2PersistenceError::Inconsistent)?;
                            Ok((aggregate.root, version))
                        })
                        .await
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_rate_card_v3(
        database: &DatabaseRuntime,
        aggregate: RateCardAggregateMixed,
        now: i64,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::insert_rate_card_v3_with_audit(
            database,
            aggregate,
            now,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn insert_rate_card_v3_audited(
        database: &DatabaseRuntime,
        aggregate: RateCardAggregateMixed,
        now: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::insert_rate_card_v3_with_audit(
            database,
            aggregate,
            now,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn insert_rate_card_v3_with_audit(
        database: &DatabaseRuntime,
        aggregate: RateCardAggregateMixed,
        now: i64,
        audit: MutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        aggregate
            .validate(now)
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
        if aggregate
            .versions
            .iter()
            .any(|version| !matches!(version, RateCardVersionAny::V3(_)))
        {
            return Err(CatalogV2PersistenceError::Inconsistent);
        }
        let ids = std::sync::Arc::clone(database.id_generator());
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO rate_card(id,name_key,name,description,billing_scene,currency_code,current_version_id,revision,archived_at,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)")
                        .bind::<BigInt,_>(aggregate.root.id).bind::<Text,_>(&aggregate.root.name_key).bind::<Text,_>(&aggregate.root.name)
                        .bind::<Nullable<Text>,_>(aggregate.root.description.as_deref()).bind::<Text,_>(scene_str(aggregate.root.scene))
                        .bind::<Text,_>(aggregate.root.currency_code.as_str()).bind::<BigInt,_>(aggregate.current_version_id)
                        .bind::<BigInt,_>(aggregate.root.revision).bind::<Nullable<BigInt>,_>(aggregate.root.archived_at)
                        .bind::<BigInt,_>(aggregate.root.created_at).bind::<BigInt,_>(aggregate.root.updated_at), &mut *conn)
                        .await.map_err(PersistenceError::from)?;
                    for version in &aggregate.versions {
                        let RateCardVersionAny::V3(value) = version else { return Err(CatalogV2PersistenceError::Inconsistent) };
                        insert_rate_version_v3(conn, aggregate.root.scene, value, &ids).await?;
                    }
                    audit.require(OperationKind::RateCardCreate, OperationTarget::RateCard { id: aggregate.root.id }, Some(aggregate.root.revision))?;
                    audit.require_summary(&(AuditSummary::Pricing { version_id: Some(OperationId::new(aggregate.current_version_id).map_err(|_| CatalogV2PersistenceError::Inconsistent)?), factor_ppm: None, currency: Some(aggregate.root.currency_code.clone()), effective_from: Some(aggregate.versions[0].effective_from()) }))?;
                    append_mutation_audit!(conn, audit);
                    Ok(())
                }).await
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn commit_rate_card_version_v3(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        scene: BillingScene,
        plan: RateCardVersionPlanV3,
        now: i64,
    ) -> Result<i64, CatalogV2PersistenceError> {
        Self::commit_rate_card_version_v3_with_audit(
            database,
            rate_card_id,
            scene,
            plan,
            now,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn commit_rate_card_version_v3_audited(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        scene: BillingScene,
        plan: RateCardVersionPlanV3,
        now: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<i64, CatalogV2PersistenceError> {
        Self::commit_rate_card_version_v3_with_audit(
            database,
            rate_card_id,
            scene,
            plan,
            now,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn commit_rate_card_version_v3_with_audit(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        scene: BillingScene,
        plan: RateCardVersionPlanV3,
        now: i64,
        audit: MutationAudit,
    ) -> Result<i64, CatalogV2PersistenceError> {
        let RateCardVersionPlanV3::Create {
            expected_revision,
            new_revision,
            version,
        } = plan;
        if version.rate_card_id != rate_card_id
            || new_revision
                != expected_revision
                    .checked_add(1)
                    .ok_or(CatalogV2PersistenceError::Inconsistent)?
        {
            return Err(CatalogV2PersistenceError::Inconsistent);
        }
        let ids = std::sync::Arc::clone(database.id_generator());
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    let affected = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE rate_card SET current_version_id=$1,revision=$2,updated_at=$3 WHERE id=$4 AND revision=$5 AND archived_at IS NULL")
                        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(new_revision).bind::<BigInt,_>(now)
                        .bind::<BigInt,_>(rate_card_id).bind::<BigInt,_>(expected_revision), &mut *conn)
                        .await.map_err(PersistenceError::from)?;
                    if affected != 1 { return Err(CatalogV2PersistenceError::RevisionConflict); }
                    insert_rate_version_v3(conn, scene, &version, &ids).await?;
                    let written = load_rate_card_mixed(conn, rate_card_id, now).await?;
                    audit.require(OperationKind::RateCardVersionCreate, OperationTarget::RateCard { id: rate_card_id }, Some(new_revision))?;
                    audit.require_summary(&(AuditSummary::Pricing { version_id: Some(OperationId::new(version.id).map_err(|_| CatalogV2PersistenceError::Inconsistent)?), factor_ppm: None, currency: Some(written.root.currency_code), effective_from: Some(version.effective_from) }))?;
                    append_mutation_audit!(conn, audit);

                    Ok(version.id)
                }).await
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn cancel_rate_card_version_mixed(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        plan: RateCardCancellationPlanMixed,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::cancel_rate_card_version_mixed_with_audit(
            database,
            rate_card_id,
            plan,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn cancel_rate_card_version_mixed_audited(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        plan: RateCardCancellationPlanMixed,
        audit: DatabaseMutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        Self::cancel_rate_card_version_mixed_with_audit(
            database,
            rate_card_id,
            plan,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn cancel_rate_card_version_mixed_with_audit(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        plan: RateCardCancellationPlanMixed,
        audit: MutationAudit,
    ) -> Result<(), CatalogV2PersistenceError> {
        let RateCardCancellationPlanMixed::Cancel {
            expected_revision,
            new_revision,
            version_id,
            cancelled_at,
            reason,
        } = plan;
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    let root = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE rate_card SET revision=$1,updated_at=$2 WHERE id=$3 AND revision=$4 AND archived_at IS NULL")
                        .bind::<BigInt,_>(new_revision).bind::<BigInt,_>(cancelled_at).bind::<BigInt,_>(rate_card_id)
                        .bind::<BigInt,_>(expected_revision), &mut *conn).await.map_err(PersistenceError::from)?;
                    if root != 1 { return Err(CatalogV2PersistenceError::RevisionConflict); }
                    let changed = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE rate_card_version SET cancelled_at=$1,cancellation_reason=$2 WHERE id=$3 AND rate_card_id=$4 AND cancelled_at IS NULL AND effective_from>$1")
                        .bind::<BigInt,_>(cancelled_at).bind::<Text,_>(&reason).bind::<BigInt,_>(version_id)
                        .bind::<BigInt,_>(rate_card_id), &mut *conn).await.map_err(PersistenceError::from)?;
                    if changed != 1 { return Err(CatalogV2PersistenceError::InvalidBinding); }
                    let written = load_rate_card_mixed(conn, rate_card_id, cancelled_at).await?;
                    let version = written.versions.iter().find(|value| value.id() == version_id).ok_or(CatalogV2PersistenceError::Inconsistent)?;
                    audit.require(OperationKind::RateCardVersionCancel, OperationTarget::RateCard { id: rate_card_id }, Some(new_revision))?;
                    audit.require_summary(&(AuditSummary::Pricing { version_id: Some(OperationId::new(version_id).map_err(|_| CatalogV2PersistenceError::Inconsistent)?), factor_ppm: None, currency: Some(written.root.currency_code.clone()), effective_from: Some(version.effective_from()) }))?;
                    append_mutation_audit!(conn, audit);

                    Ok(())
                }).await
            })
        })).await
    }

    pub async fn get_rate_card_version(
        database: &DatabaseRuntime,
        version_id: i64,
        now: i64,
    ) -> Result<(RateCardRootV2, RateCardVersionV2), CatalogV2PersistenceError> {
        #[derive(QueryableByName)]
        struct OwnerRow {
            #[diesel(sql_type = BigInt)]
            rate_card_id: i64,
        }
        let owner = database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result::<OwnerRow>(
                            diesel::sql_query(
                                "SELECT rate_card_id FROM rate_card_version WHERE id=$1",
                            )
                            .bind::<BigInt, _>(version_id),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await?;
        let aggregate = Self::get_rate_card(database, owner.rate_card_id, now).await?;
        let version = aggregate
            .versions
            .iter()
            .find(|value| value.id == version_id)
            .cloned()
            .ok_or(CatalogV2PersistenceError::Inconsistent)?;
        Ok((aggregate.root, version))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn commit_rate_card_version(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        scene: BillingScene,
        plan: RateCardVersionPlanV2,
        now: i64,
    ) -> Result<i64, CatalogV2PersistenceError> {
        let RateCardVersionPlanV2::Create {
            expected_revision,
            new_revision,
            version,
        } = plan;
        let ids = std::sync::Arc::clone(database.id_generator());
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    let affected = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE rate_card SET current_version_id=$1,revision=$2,updated_at=$3 WHERE id=$4 AND revision=$5 AND archived_at IS NULL")
                        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(new_revision).bind::<BigInt,_>(now).bind::<BigInt,_>(rate_card_id).bind::<BigInt,_>(expected_revision), &mut *conn).await.map_err(PersistenceError::from)?;
                    if affected != 1 { return Err(CatalogV2PersistenceError::RevisionConflict); }
                    insert_rate_version_graph(conn, scene, &version, &ids).await?;
                    Ok(version.id)
                }).await
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn cancel_rate_card_version(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        plan: RateCardCancellationPlanV2,
        now: i64,
    ) -> Result<(), CatalogV2PersistenceError> {
        let RateCardCancellationPlanV2::Cancel {
            expected_revision,
            new_revision,
            version_id,
            cancelled_at,
            reason,
        } = plan;
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    let root = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE rate_card SET revision=$1,updated_at=$2 WHERE id=$3 AND revision=$4 AND archived_at IS NULL")
                        .bind::<BigInt,_>(new_revision).bind::<BigInt,_>(now).bind::<BigInt,_>(rate_card_id).bind::<BigInt,_>(expected_revision), &mut *conn).await.map_err(PersistenceError::from)?;
                    if root != 1 { return Err(CatalogV2PersistenceError::RevisionConflict); }
                    let version = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE rate_card_version SET cancelled_at=$1,cancellation_reason=$2 WHERE id=$3 AND rate_card_id=$4 AND cancelled_at IS NULL")
                        .bind::<BigInt,_>(cancelled_at).bind::<Text,_>(&reason).bind::<BigInt,_>(version_id).bind::<BigInt,_>(rate_card_id), &mut *conn).await.map_err(PersistenceError::from)?;
                    if version != 1 { return Err(CatalogV2PersistenceError::InvalidBinding); }
                    Ok(())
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
let actual = diesel_async::RunQueryDsl::get_result::<AdjustmentRow>(diesel::sql_query("SELECT id,model_id,name,description,factor_ppm,starts_at,ends_at,stopped_at,created_at FROM pricing_adjustment WHERE id=$1").bind::<BigInt,_>(adjustment_id), &mut *conn).await.map_err(PersistenceError::from)?;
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
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
let actual = diesel_async::RunQueryDsl::get_result::<AdjustmentRow>(diesel::sql_query("SELECT id,model_id,name,description,factor_ppm,starts_at,ends_at,stopped_at,created_at FROM pricing_adjustment WHERE id=$1").bind::<BigInt,_>(adjustment_id), &mut *conn).await.map_err(PersistenceError::from)?;
                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::sql_query(
                                "DELETE FROM pricing_adjustment WHERE id=$1 AND starts_at>$2",
                            )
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
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,default_image_tool_model_id,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)")
        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(version.model_id).bind::<BigInt,_>(version.provider_id).bind::<BigInt,_>(version.version_no)
        .bind::<Text,_>(&version.public_name).bind::<Text,_>(&version.upstream_model_name).bind::<Bool,_>(version.is_enabled).bind::<Bool,_>(version.direct_access_enabled)
        .bind::<Nullable<BigInt>,_>(version.default_image_tool_model_id).bind::<BigInt,_>(version.created_at), &mut *conn).await.map_err(PersistenceError::from)?;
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
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO logical_model_version(id,logical_model_id,version_no,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(version.logical_model_id).bind::<BigInt,_>(version.version_no).bind::<Text,_>(&version.public_name)
        .bind::<BigInt,_>(version.target_model_id).bind::<Bool,_>(version.is_enabled).bind::<Text,_>(policy).bind::<BigInt,_>(version.created_at), &mut *conn).await.map_err(PersistenceError::from)?;
    for capability in capabilities {
        diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO logical_model_version_capability(logical_model_version_id,capability) VALUES($1,$2)").bind::<BigInt,_>(version.id).bind::<Text,_>(capability_str(*capability)), &mut *conn).await.map_err(PersistenceError::from)?;
    }
    Ok(())
}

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
            version_no: row.version_no,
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
            version_no: row.version_no,
            public_name: row.public_name,
            target_model_id: row.target_model_id,
            is_enabled: row.is_enabled,
            capability_policy: policy,
            created_at: row.version_created_at,
        },
    })
}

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

async fn load_rate_card<C>(
    conn: &mut C,
    rate_card_id: i64,
    now: i64,
) -> Result<RateCardAggregateV2, CatalogV2PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
    RateRootRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    RateVersionRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    RateScheduleRefRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    PriceProfileRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    ScheduleWindowRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    PriceBandRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    PriceItemRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    SpecPriceRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let mixed = load_rate_card_mixed(conn, rate_card_id, now).await?;
    let versions = mixed
        .versions
        .into_iter()
        .map(|version| match version {
            RateCardVersionAny::V2(value) => Ok(value),
            RateCardVersionAny::V3(_) => Err(CatalogV2PersistenceError::Inconsistent),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(RateCardAggregateV2 {
        root: mixed.root,
        versions,
    })
}

async fn load_rate_card_mixed<C>(
    conn: &mut C,
    rate_card_id: i64,
    now: i64,
) -> Result<RateCardAggregateMixed, CatalogV2PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
    RateRootRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    RateVersionRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    RateScheduleRefRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    PriceProfileRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    ScheduleWindowRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    PriceBandRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    PriceItemRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    SpecPriceRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let root = diesel_async::RunQueryDsl::get_result::<RateRootRow>(
        diesel::sql_query("SELECT id,name_key,name,description,billing_scene,currency_code,current_version_id,revision,archived_at,created_at,updated_at FROM rate_card WHERE id=$1")
            .bind::<BigInt, _>(rate_card_id),
        &mut *conn,
    )
    .await
    .map_err(PersistenceError::from)?;
    let scene = parse_scene(&root.billing_scene)?;
    let rows = diesel_async::RunQueryDsl::load::<RateVersionRow>(
        diesel::sql_query("SELECT id,rate_card_id,version_no,effective_from,pricing_schema_version,canonical_sha256,cancelled_at,cancellation_reason,created_at FROM rate_card_version WHERE rate_card_id=$1 ORDER BY version_no")
            .bind::<BigInt, _>(rate_card_id),
        &mut *conn,
    )
    .await
    .map_err(PersistenceError::from)?;
    let mut versions = Vec::with_capacity(rows.len());
    for row in rows {
        versions.push(load_rate_card_version_mixed(conn, row, scene).await?);
    }
    let aggregate = RateCardAggregateMixed {
        current_version_id: root.current_version_id,
        root: root.try_into()?,
        versions,
    };
    aggregate
        .validate(now)
        .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
    Ok(aggregate)
}

impl TryFrom<RateRootRow> for RateCardRootV2 {
    type Error = CatalogV2PersistenceError;

    fn try_from(root: RateRootRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: root.id,
            name_key: root.name_key,
            name: root.name,
            description: root.description,
            scene: parse_scene(&root.billing_scene)?,
            currency_code: cyder_domain::cost::rate_card::CurrencyCode::parse(&root.currency_code)
                .map_err(|_| CatalogV2PersistenceError::Inconsistent)?,
            archived_at: root.archived_at,
            revision: root.revision,
            created_at: root.created_at,
            updated_at: root.updated_at,
        })
    }
}

async fn load_rate_card_version_mixed<C>(
    conn: &mut C,
    row: RateVersionRow,
    scene: BillingScene,
) -> Result<RateCardVersionAny, CatalogV2PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
    RateScheduleRefRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    PriceProfileRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    ScheduleWindowRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    PriceBandRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    PriceItemRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    SpecPriceRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    use cyder_domain::{canonical::ContentDigest, cost::rate_card::v2::PricingPayloadV2};
    let profiles = diesel_async::RunQueryDsl::load::<PriceProfileRow>(
        diesel::sql_query("SELECT id,profile_kind,timezone,tier_measure,tier_direction,tier_modality,tier_cache,tier_purpose FROM rate_price_profile WHERE rate_card_version_id=$1 ORDER BY profile_kind")
            .bind::<BigInt, _>(row.id),
        &mut *conn,
    )
    .await
    .map_err(PersistenceError::from)?;
    let mut standard = None;
    let mut periodic_default = None;
    let mut periodic_alternate = None;
    let mut default_timezone = None;
    let mut alternate_timezone = None;
    let mut default_profile_id = None;
    for profile in profiles {
        let profile_value = load_price_profile(conn, &profile).await?;
        match profile.profile_kind.as_str() {
            "STANDARD" if standard.is_none() => standard = Some(profile_value),
            "PERIODIC_DEFAULT" if periodic_default.is_none() => {
                periodic_default = Some(profile_value);
                default_timezone = profile.timezone;
                default_profile_id = Some(profile.id);
            }
            "PERIODIC_ALTERNATE" if periodic_alternate.is_none() => {
                periodic_alternate = Some(profile_value);
                alternate_timezone = profile.timezone;
            }
            _ => return Err(CatalogV2PersistenceError::Inconsistent),
        }
    }
    let stored_digest = ContentDigest::try_from_slice(&row.canonical_sha256)
        .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
    let refs = diesel_async::RunQueryDsl::load::<RateScheduleRefRow>(
        diesel::sql_query(
            "SELECT schedule_id FROM rate_card_schedule_ref WHERE rate_card_version_id=$1",
        )
        .bind::<BigInt, _>(row.id),
        &mut *conn,
    )
    .await
    .map_err(PersistenceError::from)?;
    Ok(match row.pricing_schema_version {
        2 if refs.is_empty() => {
            let scheduled = match (
                periodic_default,
                periodic_alternate,
                default_timezone,
                alternate_timezone,
                default_profile_id,
            ) {
                (
                    Some(default_profile),
                    Some(alternate_profile),
                    Some(default_timezone),
                    Some(alternate_timezone),
                    Some(profile_id),
                ) if default_timezone == alternate_timezone => {
                    let window_rows = diesel_async::RunQueryDsl::load::<ScheduleWindowRow>(
                        diesel::sql_query("SELECT ordinal,day_selector,weekdays_mask,start_minute,end_minute FROM rate_schedule_window WHERE price_profile_id=$1 ORDER BY ordinal")
                            .bind::<BigInt,_>(profile_id), &mut *conn,
                    ).await.map_err(PersistenceError::from)?;
                    let windows = window_rows
                        .into_iter()
                        .enumerate()
                        .map(|(index, window)| {
                            if window.ordinal
                                != i64::try_from(index)
                                    .map_err(|_| CatalogV2PersistenceError::Inconsistent)?
                            {
                                return Err(CatalogV2PersistenceError::Inconsistent);
                            }
                            window_from_row(window)
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    Some(cyder_domain::cost::rate_card::v2::ScheduledPricingV2 {
                        default_profile,
                        alternate_profile,
                        timezone: default_timezone,
                        windows,
                    })
                }
                (None, None, None, None, None) => None,
                _ => return Err(CatalogV2PersistenceError::Inconsistent),
            };
            let validated = ValidatedPricingPayloadV2::try_new(
                scene,
                PricingPayloadV2 {
                    standard,
                    scheduled,
                },
            )
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
            if validated.digest() != stored_digest {
                return Err(CatalogV2PersistenceError::Inconsistent);
            }
            RateCardVersionAny::V2(RateCardVersionV2 {
                id: row.id,
                rate_card_id: row.rate_card_id,
                version_no: row.version_no,
                effective_from: row.effective_from,
                pricing_schema_version: 2,
                pricing_payload: validated.canonical().to_owned(),
                payload_hash: stored_digest,
                cancelled_at: row.cancelled_at,
                cancellation_reason: row.cancellation_reason,
                created_at: row.created_at,
            })
        }
        3 if default_timezone.is_none() && alternate_timezone.is_none() => {
            let scheduled = match (
                periodic_default,
                periodic_alternate,
                default_profile_id,
                refs.as_slice(),
            ) {
                (Some(default_profile), Some(alternate_profile), Some(profile_id), [reference]) => {
                    let windows = diesel_async::RunQueryDsl::load::<ScheduleWindowRow>(
                        diesel::sql_query("SELECT ordinal,day_selector,weekdays_mask,start_minute,end_minute FROM rate_schedule_window WHERE price_profile_id=$1")
                            .bind::<BigInt,_>(profile_id), &mut *conn,
                    ).await.map_err(PersistenceError::from)?;
                    if !windows.is_empty() {
                        return Err(CatalogV2PersistenceError::Inconsistent);
                    }
                    Some(ScheduledPricingV3 {
                        default_profile,
                        alternate_profile,
                        schedule_id: reference.schedule_id,
                    })
                }
                (None, None, None, []) => None,
                _ => return Err(CatalogV2PersistenceError::Inconsistent),
            };
            let validated = ValidatedPricingPayloadV3::try_new(
                scene,
                PricingPayloadV3 {
                    standard,
                    scheduled,
                },
            )
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
            if validated.digest() != stored_digest {
                return Err(CatalogV2PersistenceError::Inconsistent);
            }
            RateCardVersionAny::V3(RateCardVersionV3 {
                id: row.id,
                rate_card_id: row.rate_card_id,
                version_no: row.version_no,
                effective_from: row.effective_from,
                pricing_schema_version: 3,
                pricing_payload: validated.canonical().to_owned(),
                payload_hash: stored_digest,
                cancelled_at: row.cancelled_at,
                cancellation_reason: row.cancellation_reason,
                created_at: row.created_at,
            })
        }
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    })
}

async fn load_price_profile<C>(
    conn: &mut C,
    row: &PriceProfileRow,
) -> Result<cyder_domain::cost::rate_card::v2::PriceProfileV2, CatalogV2PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
    PriceBandRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    PriceItemRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    SpecPriceRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let tier_basis = match (
        row.tier_measure.as_deref(),
        row.tier_direction.as_deref(),
        row.tier_modality.as_deref(),
        row.tier_cache.as_deref(),
        row.tier_purpose.as_deref(),
    ) {
        (None, None, None, None, None) => None,
        (Some(measure), Some(direction), Some(modality), Some(cache), Some(purpose)) => {
            Some(cyder_domain::usage::v2::UsageQuantityKey {
                measure: parse_usage_measure(measure)?,
                direction: parse_usage_direction(direction)?,
                modality: parse_usage_modality(modality)?,
                cache: parse_usage_cache(cache)?,
                purpose: parse_usage_purpose(purpose)?,
                scope: cyder_domain::usage::v2::UsageObservationScope::Component,
            })
        }
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    };
    let rows = diesel_async::RunQueryDsl::load::<PriceBandRow>(
        diesel::sql_query("SELECT id,ordinal,min_basis_quantity FROM rate_price_band WHERE price_profile_id=$1 ORDER BY ordinal")
            .bind::<BigInt, _>(row.id),
        &mut *conn,
    )
    .await
    .map_err(PersistenceError::from)?;
    let mut bands = Vec::with_capacity(rows.len());
    for band in rows {
        bands.push((band.ordinal, load_price_band(conn, band).await?));
    }
    let Some((0, base)) = bands.first().cloned() else {
        return Err(CatalogV2PersistenceError::Inconsistent);
    };
    if bands
        .iter()
        .enumerate()
        .any(|(index, (ordinal, _))| *ordinal != i64::try_from(index).unwrap_or(i64::MAX))
    {
        return Err(CatalogV2PersistenceError::Inconsistent);
    }
    Ok(cyder_domain::cost::rate_card::v2::PriceProfileV2 {
        tier_basis,
        base,
        tiers: bands.into_iter().skip(1).map(|(_, band)| band).collect(),
    })
}

async fn load_price_band<C>(
    conn: &mut C,
    row: PriceBandRow,
) -> Result<cyder_domain::cost::rate_card::v2::PriceBandV2, CatalogV2PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
    PriceItemRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    SpecPriceRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let rows = diesel_async::RunQueryDsl::load::<PriceItemRow>(
        diesel::sql_query("SELECT id,ordinal,selector_kind,measure,direction,modality,cache_kind,purpose,accounting_scope,unit_price_kind,amount_picos,pricing_quantity,charge_trigger,dimension_mask,unmatched_spec_default_picos FROM rate_price_item WHERE price_band_id=$1 ORDER BY ordinal")
            .bind::<BigInt, _>(row.id),
        &mut *conn,
    )
    .await
    .map_err(PersistenceError::from)?;
    let mut items = Vec::with_capacity(rows.len());
    for (index, item) in rows.into_iter().enumerate() {
        if item.ordinal
            != i64::try_from(index).map_err(|_| CatalogV2PersistenceError::Inconsistent)?
        {
            return Err(CatalogV2PersistenceError::Inconsistent);
        }
        items.push(load_price_item(conn, item).await?);
    }
    Ok(cyder_domain::cost::rate_card::v2::PriceBandV2 {
        min_basis_quantity: row.min_basis_quantity,
        items,
    })
}

async fn load_price_item<C>(
    conn: &mut C,
    row: PriceItemRow,
) -> Result<cyder_domain::cost::rate_card::v2::PriceItemV2, CatalogV2PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
    SpecPriceRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    use cyder_domain::cost::rate_card::v2::{PriceSelectorV2, UnitPriceV2};
    let key = match (
        row.measure.as_deref(),
        row.direction.as_deref(),
        row.modality.as_deref(),
        row.cache_kind.as_deref(),
        row.purpose.as_deref(),
        row.accounting_scope.as_deref(),
    ) {
        (
            Some(measure),
            Some(direction),
            Some(modality),
            Some(cache),
            Some(purpose),
            Some(scope),
        ) => Some(cyder_domain::usage::v2::UsageQuantityKey {
            measure: parse_usage_measure(measure)?,
            direction: parse_usage_direction(direction)?,
            modality: parse_usage_modality(modality)?,
            cache: parse_usage_cache(cache)?,
            purpose: parse_usage_purpose(purpose)?,
            scope: parse_usage_scope(scope)?,
        }),
        (None, None, None, None, None, None) => None,
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    };
    let selector = match (row.selector_kind.as_str(), key) {
        ("REQUEST_COUNT", None) => PriceSelectorV2::RequestCount,
        ("USAGE", Some(key)) => PriceSelectorV2::Usage { key },
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    };
    let unit_price = match row.unit_price_kind.as_str() {
        "FLAT" if row.dimension_mask == 0 && row.unmatched_spec_default_picos.is_none() => {
            UnitPriceV2::Flat {
                amount_picos: row
                    .amount_picos
                    .ok_or(CatalogV2PersistenceError::Inconsistent)?,
                pricing_quantity: row.pricing_quantity,
            }
        }
        "SPEC_TABLE" if row.amount_picos.is_none() && (1..=7).contains(&row.dimension_mask) => {
            let rows = diesel_async::RunQueryDsl::load::<SpecPriceRow>(
                diesel::sql_query("SELECT ordinal,spec_key,amount_picos FROM rate_image_spec_price WHERE price_item_id=$1 ORDER BY ordinal")
                    .bind::<BigInt, _>(row.id), &mut *conn,
            ).await.map_err(PersistenceError::from)?;
            let mut specs = Vec::with_capacity(rows.len());
            for (index, value) in rows.into_iter().enumerate() {
                if value.ordinal
                    != i64::try_from(index).map_err(|_| CatalogV2PersistenceError::Inconsistent)?
                {
                    return Err(CatalogV2PersistenceError::Inconsistent);
                }
                specs.push(cyder_domain::cost::rate_card::v2::ImageSpecPriceRowV2 {
                    spec: serde_json::from_str(&value.spec_key)
                        .map_err(|_| CatalogV2PersistenceError::Inconsistent)?,
                    amount_picos: value.amount_picos,
                });
            }
            UnitPriceV2::SpecTable {
                pricing_quantity: row.pricing_quantity,
                dimensions: cyder_domain::cost::rate_card::v2::ImageSpecDimensionsV2 {
                    pixel_size: row.dimension_mask & 1 != 0,
                    resolution_tier: row.dimension_mask & 2 != 0,
                    quality: row.dimension_mask & 4 != 0,
                },
                rows: specs,
                unmatched_spec_default_price: row.unmatched_spec_default_picos,
            }
        }
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    };
    let charge_trigger = match row.charge_trigger.as_deref() {
        None => None,
        Some("UPSTREAM_SUCCESS") => {
            Some(cyder_domain::cost::rate_card::ChargeTrigger::UpstreamSuccess)
        }
        Some("UPSTREAM_DISPATCHED") => {
            Some(cyder_domain::cost::rate_card::ChargeTrigger::UpstreamDispatched)
        }
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    };
    Ok(cyder_domain::cost::rate_card::v2::PriceItemV2 {
        selector,
        unit_price,
        charge_trigger,
    })
}

fn window_from_row(
    row: ScheduleWindowRow,
) -> Result<cyder_domain::cost::rate_card::v2::ScheduleWindowV2, CatalogV2PersistenceError> {
    use cyder_domain::cost::rate_card::v2::DaySelectorV2;
    let _ = row.ordinal;
    let day_selector = match (row.day_selector.as_str(), row.weekdays_mask) {
        ("EVERY_DAY", None) => DaySelectorV2::EveryDay,
        ("WEEKDAYS", None) => DaySelectorV2::Weekdays,
        ("WEEKENDS", None) => DaySelectorV2::Weekends,
        ("EXPLICIT_DAYS", Some(mask)) if (1..=127).contains(&mask) => DaySelectorV2::ExplicitDays {
            weekdays: (1_i16..=7)
                .filter(|day| mask & (1_i64 << (day - 1)) != 0)
                .collect(),
        },
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    };
    Ok(cyder_domain::cost::rate_card::v2::ScheduleWindowV2 {
        day_selector,
        start_minute: i16::try_from(row.start_minute)
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?,
        end_minute: i16::try_from(row.end_minute)
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?,
    })
}

fn parse_usage_measure(
    value: &str,
) -> Result<cyder_domain::usage::v2::UsageMeasure, CatalogV2PersistenceError> {
    Ok(match value {
        "TOKEN" => cyder_domain::usage::v2::UsageMeasure::Token,
        "IMAGE" => cyder_domain::usage::v2::UsageMeasure::Image,
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    })
}
fn parse_usage_direction(
    value: &str,
) -> Result<cyder_domain::usage::v2::UsageDirection, CatalogV2PersistenceError> {
    Ok(match value {
        "INPUT" => cyder_domain::usage::v2::UsageDirection::Input,
        "OUTPUT" => cyder_domain::usage::v2::UsageDirection::Output,
        "TOTAL" => cyder_domain::usage::v2::UsageDirection::Total,
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    })
}
fn parse_usage_modality(
    value: &str,
) -> Result<cyder_domain::usage::v2::UsageModality, CatalogV2PersistenceError> {
    Ok(match value {
        "TEXT" => cyder_domain::usage::v2::UsageModality::Text,
        "IMAGE" => cyder_domain::usage::v2::UsageModality::Image,
        "ALL" => cyder_domain::usage::v2::UsageModality::All,
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    })
}
fn parse_usage_cache(
    value: &str,
) -> Result<cyder_domain::usage::v2::UsageCache, CatalogV2PersistenceError> {
    Ok(match value {
        "NOT_APPLICABLE" => cyder_domain::usage::v2::UsageCache::NotApplicable,
        "UNCACHED" => cyder_domain::usage::v2::UsageCache::Uncached,
        "READ" => cyder_domain::usage::v2::UsageCache::Read,
        "WRITE" => cyder_domain::usage::v2::UsageCache::Write,
        "AGGREGATE" => cyder_domain::usage::v2::UsageCache::Aggregate,
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    })
}
fn parse_usage_purpose(
    value: &str,
) -> Result<cyder_domain::usage::v2::UsagePurpose, CatalogV2PersistenceError> {
    Ok(match value {
        "STANDARD" => cyder_domain::usage::v2::UsagePurpose::Standard,
        "REASONING" => cyder_domain::usage::v2::UsagePurpose::Reasoning,
        "REFERENCE_IMAGE" => cyder_domain::usage::v2::UsagePurpose::ReferenceImage,
        "MASK_IMAGE" => cyder_domain::usage::v2::UsagePurpose::MaskImage,
        "FINAL_IMAGE" => cyder_domain::usage::v2::UsagePurpose::FinalImage,
        "PROVIDER_TOTAL" => cyder_domain::usage::v2::UsagePurpose::ProviderTotal,
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    })
}
fn parse_usage_scope(
    value: &str,
) -> Result<cyder_domain::usage::v2::UsageObservationScope, CatalogV2PersistenceError> {
    Ok(match value {
        "COMPONENT" => cyder_domain::usage::v2::UsageObservationScope::Component,
        "INVOCATION" => cyder_domain::usage::v2::UsageObservationScope::Invocation,
        _ => return Err(CatalogV2PersistenceError::Inconsistent),
    })
}

async fn insert_rate_version_v3<C>(
    conn: &mut C,
    scene: BillingScene,
    version: &RateCardVersionV3,
    ids: &cyder_domain::id::IdGenerator,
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
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
    CountRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let pricing =
        ValidatedPricingPayloadV3::decode(scene, &version.pricing_payload, version.payload_hash)
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
    if version.pricing_schema_version != 3 {
        return Err(CatalogV2PersistenceError::Inconsistent);
    }
    if let Some(schedule_id) = pricing.schedule_id() {
        let existing = diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query(
            "SELECT COUNT(*) AS count FROM pricing_schedule s JOIN pricing_schedule_version v ON v.schedule_id=s.id WHERE s.id=$1 AND s.archived_at IS NULL AND v.cancelled_at IS NULL AND v.effective_from<=$2"
        ).bind::<BigInt,_>(schedule_id).bind::<BigInt,_>(version.effective_from), &mut *conn)
            .await.map_err(PersistenceError::from)?;
        if existing.count == 0 {
            return Err(CatalogV2PersistenceError::InvalidBinding);
        }
    }
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO rate_card_version(id,rate_card_id,version_no,effective_from,pricing_schema_version,canonical_sha256,cancelled_at,cancellation_reason,created_at) VALUES($1,$2,$3,$4,3,$5,$6,$7,$8)")
        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(version.rate_card_id).bind::<BigInt,_>(version.version_no)
        .bind::<BigInt,_>(version.effective_from).bind::<Binary,_>(version.payload_hash.as_bytes().to_vec())
        .bind::<Nullable<BigInt>,_>(version.cancelled_at).bind::<Nullable<Text>,_>(version.cancellation_reason.as_deref())
        .bind::<BigInt,_>(version.created_at), &mut *conn).await.map_err(PersistenceError::from)?;
    if let Some(profile) = &pricing.payload().standard {
        insert_price_profile(conn, version.id, "STANDARD", None, profile, ids).await?;
    }
    if let Some(scheduled) = &pricing.payload().scheduled {
        insert_price_profile(
            conn,
            version.id,
            "PERIODIC_DEFAULT",
            None,
            &scheduled.default_profile,
            ids,
        )
        .await?;
        insert_price_profile(
            conn,
            version.id,
            "PERIODIC_ALTERNATE",
            None,
            &scheduled.alternate_profile,
            ids,
        )
        .await?;
        diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO rate_card_schedule_ref(rate_card_version_id,rate_card_id,schedule_id) VALUES($1,$2,$3)")
            .bind::<BigInt,_>(version.id).bind::<BigInt,_>(version.rate_card_id).bind::<BigInt,_>(scheduled.schedule_id), &mut *conn)
            .await.map_err(PersistenceError::from)?;
    }
    Ok(())
}

async fn insert_rate_version_graph<C>(
    conn: &mut C,
    scene: BillingScene,
    version: &cyder_domain::cost::rate_card::v2::RateCardVersionV2,
    ids: &cyder_domain::id::IdGenerator,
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
    let pricing =
        ValidatedPricingPayloadV2::decode(scene, &version.pricing_payload, version.payload_hash)
            .map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO rate_card_version(id,rate_card_id,version_no,effective_from,pricing_schema_version,canonical_sha256,cancelled_at,cancellation_reason,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(version.rate_card_id).bind::<BigInt,_>(version.version_no).bind::<BigInt,_>(version.effective_from)
        .bind::<BigInt,_>(i64::from(version.pricing_schema_version)).bind::<Binary,_>(version.payload_hash.as_bytes().to_vec()).bind::<Nullable<BigInt>,_>(version.cancelled_at)
        .bind::<Nullable<Text>,_>(version.cancellation_reason.as_deref()).bind::<BigInt,_>(version.created_at), &mut *conn).await.map_err(PersistenceError::from)?;
    let payload = pricing.payload();
    if let Some(profile) = &payload.standard {
        insert_price_profile(conn, version.id, "STANDARD", None, profile, ids).await?;
    }
    if let Some(scheduled) = &payload.scheduled {
        let default_id = insert_price_profile(
            conn,
            version.id,
            "PERIODIC_DEFAULT",
            Some(&scheduled.timezone),
            &scheduled.default_profile,
            ids,
        )
        .await?;
        insert_price_profile(
            conn,
            version.id,
            "PERIODIC_ALTERNATE",
            Some(&scheduled.timezone),
            &scheduled.alternate_profile,
            ids,
        )
        .await?;
        for (ordinal, window) in scheduled.windows.iter().enumerate() {
            let (selector, mask) = match &window.day_selector {
                cyder_domain::cost::rate_card::v2::DaySelectorV2::EveryDay => ("EVERY_DAY", None),
                cyder_domain::cost::rate_card::v2::DaySelectorV2::Weekdays => ("WEEKDAYS", None),
                cyder_domain::cost::rate_card::v2::DaySelectorV2::Weekends => ("WEEKENDS", None),
                cyder_domain::cost::rate_card::v2::DaySelectorV2::ExplicitDays { weekdays } => (
                    "EXPLICIT_DAYS",
                    Some(
                        weekdays
                            .iter()
                            .fold(0_i64, |mask, day| mask | (1_i64 << (*day - 1))),
                    ),
                ),
            };
            diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO rate_schedule_window(price_profile_id,ordinal,day_selector,weekdays_mask,start_minute,end_minute) VALUES($1,$2,$3,$4,$5,$6)").bind::<BigInt,_>(default_id).bind::<BigInt,_>(i64::try_from(ordinal).map_err(|_| CatalogV2PersistenceError::Inconsistent)?).bind::<Text,_>(selector).bind::<Nullable<BigInt>,_>(mask).bind::<BigInt,_>(i64::from(window.start_minute)).bind::<BigInt,_>(i64::from(window.end_minute)), &mut *conn).await.map_err(PersistenceError::from)?;
        }
    }
    Ok(())
}

async fn insert_price_profile<C>(
    conn: &mut C,
    version_id: i64,
    kind: &str,
    timezone: Option<&str>,
    profile: &cyder_domain::cost::rate_card::v2::PriceProfileV2,
    ids: &cyder_domain::id::IdGenerator,
) -> Result<i64, CatalogV2PersistenceError>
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
    let id = ids.generate_id();
    let tier = profile.tier_basis;
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO rate_price_profile(id,rate_card_version_id,profile_kind,timezone,tier_measure,tier_direction,tier_modality,tier_cache,tier_purpose) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind::<BigInt,_>(id).bind::<BigInt,_>(version_id).bind::<Text,_>(kind).bind::<Nullable<Text>,_>(timezone)
        .bind::<Nullable<Text>,_>(tier.map(|v| usage_measure_str(v.measure))).bind::<Nullable<Text>,_>(tier.map(|v| usage_direction_str(v.direction))).bind::<Nullable<Text>,_>(tier.map(|v| usage_modality_str(v.modality))).bind::<Nullable<Text>,_>(tier.map(|v| usage_cache_str(v.cache))).bind::<Nullable<Text>,_>(tier.map(|v| usage_purpose_str(v.purpose))), &mut *conn).await.map_err(PersistenceError::from)?;
    insert_price_band(conn, id, 0, &profile.base, ids).await?;
    for (ordinal, band) in profile.tiers.iter().enumerate() {
        insert_price_band(
            conn,
            id,
            i64::try_from(ordinal + 1).map_err(|_| CatalogV2PersistenceError::Inconsistent)?,
            band,
            ids,
        )
        .await?;
    }
    Ok(id)
}

async fn insert_price_band<C>(
    conn: &mut C,
    profile_id: i64,
    ordinal: i64,
    band: &cyder_domain::cost::rate_card::v2::PriceBandV2,
    ids: &cyder_domain::id::IdGenerator,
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
    let band_id = ids.generate_id();
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO rate_price_band(id,price_profile_id,ordinal,min_basis_quantity) VALUES($1,$2,$3,$4)").bind::<BigInt,_>(band_id).bind::<BigInt,_>(profile_id).bind::<BigInt,_>(ordinal).bind::<BigInt,_>(band.min_basis_quantity), &mut *conn).await.map_err(PersistenceError::from)?;
    for (ordinal, item) in band.items.iter().enumerate() {
        insert_price_item(
            conn,
            band_id,
            i64::try_from(ordinal).map_err(|_| CatalogV2PersistenceError::Inconsistent)?,
            item,
            ids,
        )
        .await?;
    }
    Ok(())
}

async fn insert_price_item<C>(
    conn: &mut C,
    band_id: i64,
    ordinal: i64,
    item: &cyder_domain::cost::rate_card::v2::PriceItemV2,
    ids: &cyder_domain::id::IdGenerator,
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
    use cyder_domain::cost::rate_card::v2::{PriceSelectorV2, UnitPriceV2};
    let id = ids.generate_id();
    let (sk, key) = match item.selector {
        PriceSelectorV2::RequestCount => ("REQUEST_COUNT", None),
        PriceSelectorV2::Usage { key } => ("USAGE", Some(key)),
    };
    let (uk, amount, quantity, mask, default, rows) = match &item.unit_price {
        UnitPriceV2::Flat {
            amount_picos,
            pricing_quantity,
        } => (
            "FLAT",
            Some(*amount_picos),
            *pricing_quantity,
            0,
            None,
            None,
        ),
        UnitPriceV2::SpecTable {
            pricing_quantity,
            dimensions,
            rows,
            unmatched_spec_default_price,
        } => (
            "SPEC_TABLE",
            None,
            *pricing_quantity,
            i64::from(dimensions.pixel_size)
                | i64::from(dimensions.resolution_tier) << 1
                | i64::from(dimensions.quality) << 2,
            *unmatched_spec_default_price,
            Some(rows),
        ),
    };
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO rate_price_item(id,price_band_id,ordinal,selector_kind,measure,direction,modality,cache_kind,purpose,accounting_scope,unit_price_kind,amount_picos,pricing_quantity,charge_trigger,dimension_mask,unmatched_spec_default_picos) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16)")
        .bind::<BigInt,_>(id).bind::<BigInt,_>(band_id).bind::<BigInt,_>(ordinal).bind::<Text,_>(sk)
        .bind::<Nullable<Text>,_>(key.map(|v|usage_measure_str(v.measure))).bind::<Nullable<Text>,_>(key.map(|v|usage_direction_str(v.direction))).bind::<Nullable<Text>,_>(key.map(|v|usage_modality_str(v.modality))).bind::<Nullable<Text>,_>(key.map(|v|usage_cache_str(v.cache))).bind::<Nullable<Text>,_>(key.map(|v|usage_purpose_str(v.purpose))).bind::<Nullable<Text>,_>(key.map(|v|usage_scope_str(v.scope)))
        .bind::<Text,_>(uk).bind::<Nullable<BigInt>,_>(amount).bind::<BigInt,_>(quantity).bind::<Nullable<Text>,_>(item.charge_trigger.map(|v|match v { cyder_domain::cost::rate_card::ChargeTrigger::UpstreamSuccess=>"UPSTREAM_SUCCESS",cyder_domain::cost::rate_card::ChargeTrigger::UpstreamDispatched=>"UPSTREAM_DISPATCHED"})).bind::<BigInt,_>(mask).bind::<Nullable<BigInt>,_>(default), &mut *conn).await.map_err(PersistenceError::from)?;
    if let Some(rows) = rows {
        for (ordinal, row) in rows.iter().enumerate() {
            let spec = &row.spec;
            let key =
                serde_json::to_string(spec).map_err(|_| CatalogV2PersistenceError::Inconsistent)?;
            diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO rate_image_spec_price(price_item_id,ordinal,spec_key,width,height,resolution_namespace,resolution_value,quality_namespace,quality_value,amount_picos) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)").bind::<BigInt,_>(id).bind::<BigInt,_>(i64::try_from(ordinal).map_err(|_|CatalogV2PersistenceError::Inconsistent)?).bind::<Text,_>(key).bind::<Nullable<BigInt>,_>(spec.width.map(i64::from)).bind::<Nullable<BigInt>,_>(spec.height.map(i64::from)).bind::<Nullable<Text>,_>(spec.resolution_tier.as_ref().map(|v|v.namespace.as_str())).bind::<Nullable<Text>,_>(spec.resolution_tier.as_ref().map(|v|v.value.as_str())).bind::<Nullable<Text>,_>(spec.quality.as_ref().map(|v|v.namespace.as_str())).bind::<Nullable<Text>,_>(spec.quality.as_ref().map(|v|v.value.as_str())).bind::<BigInt,_>(row.amount_picos), &mut *conn).await.map_err(PersistenceError::from)?;
        }
    }
    Ok(())
}

fn usage_measure_str(v: cyder_domain::usage::v2::UsageMeasure) -> &'static str {
    match v {
        cyder_domain::usage::v2::UsageMeasure::Token => "TOKEN",
        cyder_domain::usage::v2::UsageMeasure::Image => "IMAGE",
    }
}
fn usage_direction_str(v: cyder_domain::usage::v2::UsageDirection) -> &'static str {
    match v {
        cyder_domain::usage::v2::UsageDirection::Input => "INPUT",
        cyder_domain::usage::v2::UsageDirection::Output => "OUTPUT",
        cyder_domain::usage::v2::UsageDirection::Total => "TOTAL",
    }
}
fn usage_modality_str(v: cyder_domain::usage::v2::UsageModality) -> &'static str {
    match v {
        cyder_domain::usage::v2::UsageModality::Text => "TEXT",
        cyder_domain::usage::v2::UsageModality::Image => "IMAGE",
        cyder_domain::usage::v2::UsageModality::All => "ALL",
    }
}
fn usage_cache_str(v: cyder_domain::usage::v2::UsageCache) -> &'static str {
    match v {
        cyder_domain::usage::v2::UsageCache::NotApplicable => "NOT_APPLICABLE",
        cyder_domain::usage::v2::UsageCache::Uncached => "UNCACHED",
        cyder_domain::usage::v2::UsageCache::Read => "READ",
        cyder_domain::usage::v2::UsageCache::Write => "WRITE",
        cyder_domain::usage::v2::UsageCache::Aggregate => "AGGREGATE",
    }
}
fn usage_purpose_str(v: cyder_domain::usage::v2::UsagePurpose) -> &'static str {
    match v {
        cyder_domain::usage::v2::UsagePurpose::Standard => "STANDARD",
        cyder_domain::usage::v2::UsagePurpose::Reasoning => "REASONING",
        cyder_domain::usage::v2::UsagePurpose::ReferenceImage => "REFERENCE_IMAGE",
        cyder_domain::usage::v2::UsagePurpose::MaskImage => "MASK_IMAGE",
        cyder_domain::usage::v2::UsagePurpose::FinalImage => "FINAL_IMAGE",
        cyder_domain::usage::v2::UsagePurpose::ProviderTotal => "PROVIDER_TOTAL",
    }
}
fn usage_scope_str(v: cyder_domain::usage::v2::UsageObservationScope) -> &'static str {
    match v {
        cyder_domain::usage::v2::UsageObservationScope::Component => "COMPONENT",
        cyder_domain::usage::v2::UsageObservationScope::Invocation => "INVOCATION",
    }
}
