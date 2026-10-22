//! Current canonical-JSON persistence for reusable pricing schedules.

use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::operation_audit::{AuditSummary, OperationId, OperationKind, OperationTarget};

use cyder_domain::{
    canonical::ContentDigest,
    cost::pricing_schedule::{
        PRICING_SCHEDULE_SCHEMA_VERSION, PricingScheduleDeleteReferencesV1,
        ValidatedPricingScheduleV1,
        v2::{
            PricingScheduleAggregateV2, PricingScheduleCancellationPlanV2, PricingScheduleRootV2,
            PricingScheduleVersionPlanV2, PricingScheduleVersionV2,
        },
    },
};
use diesel::{
    QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::FromSql,
    serialize::ToSql,
    sql_types::{BigInt, Binary, Bool, HasSqlType, Integer, Nullable, Text},
};

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

use super::{PricingSchedulePersistenceError, RateCardReferencePhase};
#[derive(QueryableByName)]
pub(crate) struct RootRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    archived_at: Option<i64>,
}

#[derive(QueryableByName)]
pub(crate) struct VersionRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    schedule_id: i64,
    #[diesel(sql_type = BigInt)]
    effective_from: i64,
    #[diesel(sql_type = Integer)]
    schema_version: i32,
    #[diesel(sql_type = Text)]
    schedule_payload: String,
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
struct IdRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ReferencingRateCardVersion {
    pub rate_card_id: i64,
    pub rate_card_name: String,
    pub rate_card_archived_at: Option<i64>,
    pub version_id: i64,
    pub effective_from: i64,
    pub cancelled_at: Option<i64>,
    pub phase: RateCardReferencePhase,
}

#[derive(QueryableByName)]
struct ReferenceRow {
    #[diesel(sql_type = BigInt)]
    rate_card_id: i64,
    #[diesel(sql_type = Text)]
    rate_card_name: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    rate_card_archived_at: Option<i64>,
    #[diesel(sql_type = BigInt)]
    version_id: i64,
    #[diesel(sql_type = BigInt)]
    effective_from: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    cancelled_at: Option<i64>,
    #[diesel(sql_type = Text)]
    phase: String,
}

#[derive(QueryableByName)]
struct OwnerRow {
    #[diesel(sql_type = BigInt)]
    schedule_id: i64,
}

pub struct PricingScheduleRepositoryV2;

impl PricingScheduleRepositoryV2 {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_with_initial_version(
        database: &DatabaseRuntime,
        aggregate: PricingScheduleAggregateV2,
        now: i64,
    ) -> Result<(), PricingSchedulePersistenceError> {
        Self::insert_with_initial_version_with_audit(
            database,
            aggregate,
            now,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn insert_with_initial_version_audited(
        database: &DatabaseRuntime,
        aggregate: PricingScheduleAggregateV2,
        now: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<(), PricingSchedulePersistenceError> {
        Self::insert_with_initial_version_with_audit(
            database,
            aggregate,
            now,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn insert_with_initial_version_with_audit(
        database: &DatabaseRuntime,
        aggregate: PricingScheduleAggregateV2,
        now: i64,
        audit: MutationAudit,
    ) -> Result<(), PricingSchedulePersistenceError> {
        aggregate
            .validate(now)
            .map_err(|_| PricingSchedulePersistenceError::Inconsistent)?;
        let [version] = aggregate.versions.as_slice() else {
            return Err(PricingSchedulePersistenceError::Inconsistent);
        };
        let version = version.clone();
        let payload = version
            .validated_payload()
            .map_err(|_| PricingSchedulePersistenceError::Inconsistent)?;
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(PricingSchedulePersistenceError), async move |conn| {
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO pricing_schedule(id,name,description,revision,created_at,updated_at,archived_at) VALUES($1,$2,$3,$4,$5,$6,$7)")
                        .bind::<BigInt,_>(aggregate.root.id)
                        .bind::<Text,_>(&aggregate.root.name).bind::<Nullable<Text>,_>(aggregate.root.description.as_deref())
                        .bind::<BigInt,_>(aggregate.root.revision).bind::<BigInt,_>(aggregate.root.created_at)
                        .bind::<BigInt,_>(aggregate.root.updated_at).bind::<Nullable<BigInt>,_>(aggregate.root.archived_at), &mut *conn)
                        .await.map_err(PersistenceError::from)?;
                    insert_version(conn, &version, &payload).await?;
                    load_schedule(conn, aggregate.root.id, now).await?;
audit.require(OperationKind::PricingScheduleCreate, OperationTarget::PricingSchedule { id: aggregate.root.id }, Some(aggregate.root.revision))?;
audit.require_summary(&(AuditSummary::Pricing { version_id: Some(OperationId::new(version.id).map_err(|_| PricingSchedulePersistenceError::Inconsistent)?), factor_ppm: None, currency: None, effective_from: Some(version.effective_from) }))?;
append_mutation_audit!(conn, audit);

                    Ok(())
                })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_root(
        database: &DatabaseRuntime,
        root: PricingScheduleRootV2,
        now: i64,
    ) -> Result<(), PricingSchedulePersistenceError> {
        if (PricingScheduleAggregateV2 {
            root: root.clone(),
            versions: vec![],
        })
        .validate(now)
        .is_err()
        {
            return Err(PricingSchedulePersistenceError::Inconsistent);
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO pricing_schedule(id,name,description,revision,created_at,updated_at,archived_at) VALUES($1,$2,$3,$4,$5,$6,$7)")
                    .bind::<BigInt,_>(root.id).bind::<Text,_>(&root.name)
                    .bind::<Nullable<Text>,_>(root.description.as_deref()).bind::<BigInt,_>(root.revision)
                    .bind::<BigInt,_>(root.created_at).bind::<BigInt,_>(root.updated_at)
                    .bind::<Nullable<BigInt>,_>(root.archived_at), &mut **conn).await.map_err(PersistenceError::from)?;
                Ok(())
            })
        })).await
    }

    pub async fn get(
        database: &DatabaseRuntime,
        schedule_id: i64,
        now: i64,
    ) -> Result<PricingScheduleAggregateV2, PricingSchedulePersistenceError> {
        let postgres = database.backend() == crate::runtime::DatabaseBackendKind::Postgres;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            if postgres {
                                diesel_async::SimpleAsyncConnection::batch_execute(
                                    conn,
                                    "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                            }
                            load_schedule(conn, schedule_id, now).await
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn list(
        database: &DatabaseRuntime,
        now: i64,
    ) -> Result<Vec<PricingScheduleAggregateV2>, PricingSchedulePersistenceError> {
        let postgres = database.backend() == crate::runtime::DatabaseBackendKind::Postgres;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            if postgres {
                                diesel_async::SimpleAsyncConnection::batch_execute(
                                    conn,
                                    "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                            }
                            let ids = diesel_async::RunQueryDsl::load::<IdRow>(
                                diesel::sql_query("SELECT id FROM pricing_schedule ORDER BY id"),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let mut values = Vec::with_capacity(ids.len());
                            for id in ids {
                                values.push(load_schedule(conn, id.id, now).await?);
                            }
                            Ok(values)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn get_version(
        database: &DatabaseRuntime,
        version_id: i64,
        now: i64,
    ) -> Result<(PricingScheduleRootV2, PricingScheduleVersionV2), PricingSchedulePersistenceError>
    {
        let postgres = database.backend() == crate::runtime::DatabaseBackendKind::Postgres;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            if postgres {
                                diesel_async::SimpleAsyncConnection::batch_execute(
                                    conn,
                                    "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                            }
                            let owner = diesel_async::RunQueryDsl::get_result::<OwnerRow>(
                                diesel::sql_query(
                                    "SELECT schedule_id FROM pricing_schedule_version WHERE id=$1",
                                )
                                .bind::<BigInt, _>(version_id),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let aggregate = load_schedule(conn, owner.schedule_id, now).await?;
                            let version = aggregate
                                .versions
                                .into_iter()
                                .find(|value| value.id == version_id)
                                .ok_or(PricingSchedulePersistenceError::Inconsistent)?;
                            Ok((aggregate.root, version))
                        })
                        .await
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn commit_version(
        database: &DatabaseRuntime,
        schedule_id: i64,
        plan: PricingScheduleVersionPlanV2,
        now: i64,
    ) -> Result<i64, PricingSchedulePersistenceError> {
        Self::commit_version_with_audit(
            database,
            schedule_id,
            plan,
            now,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn commit_version_audited(
        database: &DatabaseRuntime,
        schedule_id: i64,
        plan: PricingScheduleVersionPlanV2,
        now: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<i64, PricingSchedulePersistenceError> {
        Self::commit_version_with_audit(
            database,
            schedule_id,
            plan,
            now,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn commit_version_with_audit(
        database: &DatabaseRuntime,
        schedule_id: i64,
        plan: PricingScheduleVersionPlanV2,
        now: i64,
        audit: MutationAudit,
    ) -> Result<i64, PricingSchedulePersistenceError> {
        let PricingScheduleVersionPlanV2::Create {
            expected_revision,
            new_revision,
            version,
        } = plan;
        if Some(new_revision) != expected_revision.checked_add(1)
            || version.schedule_id != schedule_id
            || version.created_at != now
        {
            return Err(PricingSchedulePersistenceError::Inconsistent);
        }
        let payload = version
            .validated_payload()
            .map_err(|_| PricingSchedulePersistenceError::Inconsistent)?;
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(PricingSchedulePersistenceError), async move |conn| {
                    let affected = diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("UPDATE pricing_schedule SET revision=revision WHERE id=$1 AND revision=$2 AND archived_at IS NULL")
                            .bind::<BigInt,_>(schedule_id).bind::<BigInt,_>(expected_revision), &mut *conn,
                    ).await.map_err(PersistenceError::from)?;
                    if affected != 1 {return Err(PricingSchedulePersistenceError::RevisionConflict);}
                    let current=load_schedule(conn,schedule_id,now).await?;
                    let expected=current.plan_version(expected_revision,version.id,version.effective_from,payload.clone(),now).map_err(|_|PricingSchedulePersistenceError::Inconsistent)?;
                    let PricingScheduleVersionPlanV2::Create {version:expected_version,..}=expected;
                    if expected_version!=version {return Err(PricingSchedulePersistenceError::Inconsistent);}
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE pricing_schedule SET revision=$1,updated_at=$2 WHERE id=$3")
                        .bind::<BigInt,_>(new_revision).bind::<BigInt,_>(now).bind::<BigInt,_>(schedule_id),&mut *conn).await.map_err(PersistenceError::from)?;
                    insert_version(conn, &version, &payload).await?;
                    load_schedule(conn, schedule_id, now).await?;
audit.require(OperationKind::PricingScheduleVersionCreate, OperationTarget::PricingSchedule { id: schedule_id }, Some(new_revision))?;
audit.require_summary(&(AuditSummary::Pricing { version_id: Some(OperationId::new(version.id).map_err(|_| PricingSchedulePersistenceError::Inconsistent)?), factor_ppm: None, currency: None, effective_from: Some(version.effective_from) }))?;
append_mutation_audit!(conn, audit);

                    Ok(version.id)
                })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn cancel_version(
        database: &DatabaseRuntime,
        schedule_id: i64,
        plan: PricingScheduleCancellationPlanV2,
    ) -> Result<(), PricingSchedulePersistenceError> {
        Self::cancel_version_with_audit(
            database,
            schedule_id,
            plan,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn cancel_version_audited(
        database: &DatabaseRuntime,
        schedule_id: i64,
        plan: PricingScheduleCancellationPlanV2,
        audit: DatabaseMutationAudit,
    ) -> Result<(), PricingSchedulePersistenceError> {
        Self::cancel_version_with_audit(database, schedule_id, plan, MutationAudit::Required(audit))
            .await
    }

    async fn cancel_version_with_audit(
        database: &DatabaseRuntime,
        schedule_id: i64,
        plan: PricingScheduleCancellationPlanV2,
        audit: MutationAudit,
    ) -> Result<(), PricingSchedulePersistenceError> {
        let PricingScheduleCancellationPlanV2::Cancel {
            expected_revision,
            new_revision,
            version_id,
            cancelled_at,
            reason,
        } = plan;
        if Some(new_revision) != expected_revision.checked_add(1) {
            return Err(PricingSchedulePersistenceError::Inconsistent);
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(PricingSchedulePersistenceError), async move |conn| {
                    let root = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE pricing_schedule SET revision=revision WHERE id=$1 AND revision=$2 AND archived_at IS NULL")
                        .bind::<BigInt,_>(schedule_id).bind::<BigInt,_>(expected_revision), &mut *conn).await.map_err(PersistenceError::from)?;
                    if root != 1 { return Err(PricingSchedulePersistenceError::RevisionConflict); }
                    let current=load_schedule(conn,schedule_id,cancelled_at).await?;
                    let expected=current.plan_cancel(expected_revision,version_id,cancelled_at,reason.clone()).map_err(|_|PricingSchedulePersistenceError::Inconsistent)?;
                    let PricingScheduleCancellationPlanV2::Cancel {reason:canonical_reason,..}=expected;
                    if canonical_reason!=reason {return Err(PricingSchedulePersistenceError::Inconsistent);}
                    let blocked=diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query(
                        "SELECT COUNT(*) AS count FROM rate_card_version v WHERE v.schedule_id=$1 AND v.cancelled_at IS NULL AND (v.effective_from>$2 OR v.id=(SELECT active.id FROM rate_card_version active WHERE active.rate_card_id=v.rate_card_id AND active.cancelled_at IS NULL AND active.effective_from<=$2 ORDER BY active.effective_from DESC,active.id DESC LIMIT 1)) AND NOT EXISTS (SELECT 1 FROM pricing_schedule_version available WHERE available.schedule_id=$1 AND available.id<>$3 AND available.cancelled_at IS NULL AND available.effective_from<=(CASE WHEN v.effective_from>$2 THEN v.effective_from ELSE $2 END))"
                    ).bind::<BigInt,_>(schedule_id).bind::<BigInt,_>(cancelled_at).bind::<BigInt,_>(version_id),&mut *conn).await.map_err(PersistenceError::from)?;
                    if blocked.count>0 {return Err(PricingSchedulePersistenceError::Referenced);}
                    let changed = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE pricing_schedule_version SET cancelled_at=$1,cancellation_reason=$2 WHERE id=$3 AND schedule_id=$4 AND cancelled_at IS NULL AND effective_from>$1")
                        .bind::<BigInt,_>(cancelled_at).bind::<Text,_>(&reason).bind::<BigInt,_>(version_id).bind::<BigInt,_>(schedule_id), &mut *conn).await.map_err(PersistenceError::from)?;
                    if changed != 1 { return Err(PricingSchedulePersistenceError::Referenced); }
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE pricing_schedule SET revision=$1,updated_at=$2 WHERE id=$3")
                        .bind::<BigInt,_>(new_revision).bind::<BigInt,_>(cancelled_at).bind::<BigInt,_>(schedule_id),&mut *conn).await.map_err(PersistenceError::from)?;
let written = load_schedule(conn, schedule_id, cancelled_at).await?;
let version = written.versions.iter().find(|version| version.id == version_id).ok_or(PricingSchedulePersistenceError::Inconsistent)?;
audit.require(OperationKind::PricingScheduleVersionCancel, OperationTarget::PricingSchedule { id: schedule_id }, Some(new_revision))?;
audit.require_summary(&(AuditSummary::Pricing { version_id: Some(OperationId::new(version_id).map_err(|_| PricingSchedulePersistenceError::Inconsistent)?), factor_ppm: None, currency: None, effective_from: Some(version.effective_from) }))?;
append_mutation_audit!(conn, audit);
                    Ok(())
                })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_root(
        database: &DatabaseRuntime,
        root: PricingScheduleRootV2,
        expected_revision: i64,
        now: i64,
    ) -> Result<(), PricingSchedulePersistenceError> {
        Self::update_root_with_audit(
            database,
            root,
            expected_revision,
            now,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn update_root_audited(
        database: &DatabaseRuntime,
        root: PricingScheduleRootV2,
        expected_revision: i64,
        now: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<(), PricingSchedulePersistenceError> {
        Self::update_root_with_audit(
            database,
            root,
            expected_revision,
            now,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn update_root_with_audit(
        database: &DatabaseRuntime,
        root: PricingScheduleRootV2,
        expected_revision: i64,
        now: i64,
        audit: MutationAudit,
    ) -> Result<(), PricingSchedulePersistenceError> {
        if Some(root.revision) != expected_revision.checked_add(1) || root.updated_at != now {
            return Err(PricingSchedulePersistenceError::Inconsistent);
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(PricingSchedulePersistenceError), async move |conn| {
                    let current=load_schedule(conn,root.id,now).await?;
                    if current.root.revision!=expected_revision {return Err(PricingSchedulePersistenceError::RevisionConflict);}
                    if current.root.created_at!=root.created_at || (current.root.archived_at.is_some() && current.root.archived_at!=root.archived_at) || (current.root.archived_at.is_none() && root.archived_at.is_some_and(|at|at!=now)) {return Err(PricingSchedulePersistenceError::Inconsistent);}
                    let affected = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE pricing_schedule SET name=$1,description=$2,revision=$3,updated_at=$4,archived_at=$5 WHERE id=$6 AND revision=$7")
                        .bind::<Text,_>(&root.name).bind::<Nullable<Text>,_>(root.description.as_deref())
                        .bind::<BigInt,_>(root.revision).bind::<BigInt,_>(now).bind::<Nullable<BigInt>,_>(root.archived_at)
                        .bind::<BigInt,_>(root.id).bind::<BigInt,_>(expected_revision), &mut *conn).await.map_err(PersistenceError::from)?;
                    if affected != 1 { return Err(PricingSchedulePersistenceError::RevisionConflict); }
                    load_schedule(conn, root.id, now).await?;
audit.require(OperationKind::PricingScheduleUpdate, OperationTarget::PricingSchedule { id: root.id }, Some(root.revision))?;
audit.require_summary(&(AuditSummary::Pricing { version_id: None, factor_ppm: None, currency: None, effective_from: None }))?;
append_mutation_audit!(conn, audit);

                    Ok(())
                })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn references(
        database: &DatabaseRuntime,
        schedule_id: i64,
    ) -> Result<PricingScheduleDeleteReferencesV1, PricingSchedulePersistenceError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        references(&mut **conn, schedule_id).await
                    })
                })
            })
            .await
    }

    pub async fn list_referencing_rate_cards(
        database: &DatabaseRuntime,
        schedule_id: i64,
        checked_at: i64,
    ) -> Result<Vec<ReferencingRateCardVersion>, PricingSchedulePersistenceError> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<ReferenceRow>(
                    diesel::sql_query("WITH matching AS (SELECT c.id AS rate_card_id,c.name AS rate_card_name,c.archived_at AS rate_card_archived_at,v.id AS version_id,v.effective_from,v.cancelled_at FROM rate_card_version v JOIN rate_card c ON c.id=v.rate_card_id WHERE v.schedule_id=$1) SELECT matching.*,CASE WHEN matching.cancelled_at IS NOT NULL THEN 'HISTORICAL' WHEN matching.effective_from>$2 THEN 'FUTURE' WHEN matching.version_id=(SELECT active.id FROM rate_card_version active WHERE active.rate_card_id=matching.rate_card_id AND active.cancelled_at IS NULL AND active.effective_from<=$2 ORDER BY active.effective_from DESC,active.id DESC LIMIT 1) THEN 'CURRENT' ELSE 'HISTORICAL' END AS phase FROM matching ORDER BY matching.rate_card_id,matching.effective_from,matching.version_id")
                        .bind::<BigInt,_>(schedule_id).bind::<BigInt,_>(checked_at), &mut **conn,
                ).await.map_err(PersistenceError::from)?;
                rows.into_iter().map(|row| Ok(ReferencingRateCardVersion {
                    rate_card_id: row.rate_card_id, rate_card_name: row.rate_card_name,
                    rate_card_archived_at: row.rate_card_archived_at, version_id: row.version_id,
                    effective_from: row.effective_from,
                    cancelled_at: row.cancelled_at,
                    phase: match row.phase.as_str() {
                        "CURRENT" => RateCardReferencePhase::Current,
                        "FUTURE" => RateCardReferencePhase::Future,
                        "HISTORICAL" => RateCardReferencePhase::Historical,
                        _ => return Err(PricingSchedulePersistenceError::Inconsistent),
                    },
                })).collect()
            })
        })).await
    }
}

#[cfg(any(test, feature = "test-support"))]
async fn references<C>(
    conn: &mut C,
    schedule_id: i64,
) -> Result<PricingScheduleDeleteReferencesV1, PricingSchedulePersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    CountRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let card = diesel_async::RunQueryDsl::get_result::<CountRow>(
        diesel::sql_query("SELECT COUNT(*) AS count FROM rate_card_version WHERE schedule_id=$1")
            .bind::<BigInt, _>(schedule_id),
        &mut *conn,
    )
    .await
    .map_err(PersistenceError::from)?;
    let fact = diesel_async::RunQueryDsl::get_result::<CountRow>(
        diesel::sql_query(
            "SELECT COUNT(*) AS count FROM cost_component_schedule_ref WHERE schedule_id=$1",
        )
        .bind::<BigInt, _>(schedule_id),
        &mut *conn,
    )
    .await
    .map_err(PersistenceError::from)?;
    Ok(PricingScheduleDeleteReferencesV1 {
        rate_card_count: usize::try_from(card.count)
            .map_err(|_| PricingSchedulePersistenceError::Inconsistent)?,
        cost_fact_count: usize::try_from(fact.count)
            .map_err(|_| PricingSchedulePersistenceError::Inconsistent)?,
    })
}

async fn insert_version<C>(
    conn: &mut C,
    version: &PricingScheduleVersionV2,
    payload: &ValidatedPricingScheduleV1,
) -> Result<(), PricingSchedulePersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Integer>
        + HasSqlType<Binary>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    i32: ToSql<Integer, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    if version.schema_version != PRICING_SCHEDULE_SCHEMA_VERSION {
        return Err(PricingSchedulePersistenceError::Inconsistent);
    }
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO pricing_schedule_version(id,schedule_id,effective_from,schema_version,schedule_payload,canonical_sha256,cancelled_at,cancellation_reason,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(version.schedule_id).bind::<BigInt,_>(version.effective_from)
        .bind::<Integer,_>(i32::try_from(version.schema_version).map_err(|_|PricingSchedulePersistenceError::Inconsistent)?).bind::<Text,_>(payload.canonical())
        .bind::<Binary,_>(version.payload_digest.as_bytes().to_vec()).bind::<Nullable<BigInt>,_>(version.cancelled_at)
        .bind::<Nullable<Text>,_>(version.cancellation_reason.as_deref()).bind::<BigInt,_>(version.created_at), &mut *conn).await.map_err(PersistenceError::from)?;
    Ok(())
}

pub(crate) async fn load_schedule<C>(
    conn: &mut C,
    schedule_id: i64,
    now: i64,
) -> Result<PricingScheduleAggregateV2, PricingSchedulePersistenceError>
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
    RootRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    VersionRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let root = diesel_async::RunQueryDsl::get_result::<RootRow>(diesel::sql_query("SELECT id,name,description,revision,created_at,updated_at,archived_at FROM pricing_schedule WHERE id=$1")
        .bind::<BigInt,_>(schedule_id), &mut *conn).await.map_err(PersistenceError::from)?;
    let rows = diesel_async::RunQueryDsl::load::<VersionRow>(diesel::sql_query("SELECT id,schedule_id,effective_from,schema_version,schedule_payload,canonical_sha256,cancelled_at,cancellation_reason,created_at FROM pricing_schedule_version WHERE schedule_id=$1 ORDER BY effective_from,id")
        .bind::<BigInt,_>(schedule_id), &mut *conn).await.map_err(PersistenceError::from)?;
    let mut versions = Vec::with_capacity(rows.len());
    for row in rows {
        let digest = ContentDigest::try_from_slice(&row.canonical_sha256)
            .map_err(|_| PricingSchedulePersistenceError::Inconsistent)?;
        versions.push(PricingScheduleVersionV2 {
            id: row.id,
            schedule_id: row.schedule_id,
            effective_from: row.effective_from,
            created_at: row.created_at,
            cancelled_at: row.cancelled_at,
            cancellation_reason: row.cancellation_reason,
            schema_version: u32::try_from(row.schema_version)
                .map_err(|_| PricingSchedulePersistenceError::Inconsistent)?,
            canonical_payload: row.schedule_payload,
            payload_digest: digest,
        });
    }
    let aggregate = PricingScheduleAggregateV2 {
        root: PricingScheduleRootV2 {
            id: root.id,
            name: root.name,
            description: root.description,
            revision: root.revision,
            created_at: root.created_at,
            updated_at: root.updated_at,
            archived_at: root.archived_at,
        },
        versions,
    };
    aggregate
        .validate(now)
        .map_err(|_| PricingSchedulePersistenceError::Inconsistent)?;
    Ok(aggregate)
}
