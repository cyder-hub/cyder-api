//! Relational persistence for reusable, immutable pricing schedules.

use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::operation_audit::{AuditSummary, OperationId, OperationKind, OperationTarget};

use cyder_domain::{
    canonical::ContentDigest,
    cost::pricing_schedule::{
        BaseDayKindV1, BaseRuleV1, IncludedDateV1, MinuteIntervalV1,
        PRICING_SCHEDULE_SCHEMA_VERSION, PricingScheduleAggregateV1,
        PricingScheduleCancellationPlanV1, PricingScheduleDeleteReferencesV1,
        PricingSchedulePayloadV1, PricingScheduleRootV1, PricingScheduleVersionPlanV1,
        PricingScheduleVersionV1, ValidatedPricingScheduleV1,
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
pub enum PricingSchedulePersistenceError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("stored pricing schedule graph or digest is inconsistent")]
    Inconsistent,
    #[error("pricing schedule revision changed before commit")]
    RevisionConflict,
    #[error(
        "pricing schedule version is referenced or its cancellation would leave no effective version"
    )]
    Referenced,
}

impl From<diesel::result::Error> for PricingSchedulePersistenceError {
    fn from(value: diesel::result::Error) -> Self {
        Self::Persistence(value.into())
    }
}

#[derive(QueryableByName)]
struct RootRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    name_key: String,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    current_version_id: Option<i64>,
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
struct VersionRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    schedule_id: i64,
    #[diesel(sql_type = BigInt)]
    version_no: i64,
    #[diesel(sql_type = BigInt)]
    effective_from: i64,
    #[diesel(sql_type = Text)]
    timezone: String,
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
struct RuleRow {
    #[diesel(sql_type = Text)]
    rule_key: String,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Text)]
    day_kind: String,
}

#[derive(QueryableByName)]
struct IntervalRow {
    #[diesel(sql_type = Text)]
    rule_key: String,
    #[diesel(sql_type = BigInt)]
    start_minute: i64,
    #[diesel(sql_type = BigInt)]
    end_minute: i64,
}

#[derive(QueryableByName)]
struct IncludeRow {
    #[diesel(sql_type = Text)]
    date: String,
    #[diesel(sql_type = Text)]
    rule_key: String,
}

#[derive(QueryableByName)]
struct DateRow {
    #[diesel(sql_type = Text)]
    date: String,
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
    pub version_no: i64,
    pub effective_from: i64,
    pub cancelled_at: Option<i64>,
    pub phase: RateCardReferencePhase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RateCardReferencePhase {
    Current,
    Future,
    Historical,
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
    version_no: i64,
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

pub struct PricingScheduleRepository;

impl PricingScheduleRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_with_initial_version(
        database: &DatabaseRuntime,
        aggregate: PricingScheduleAggregateV1,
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
        aggregate: PricingScheduleAggregateV1,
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
        aggregate: PricingScheduleAggregateV1,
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
        if aggregate.root.current_version_id != Some(version.id) || version.version_no != 1 {
            return Err(PricingSchedulePersistenceError::Inconsistent);
        }
        let payload = version
            .validated_payload()
            .map_err(|_| PricingSchedulePersistenceError::Inconsistent)?;
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO pricing_schedule(id,name_key,name,description,current_version_id,revision,created_at,updated_at,archived_at) VALUES($1,$2,$3,$4,NULL,$5,$6,$7,$8)")
                        .bind::<BigInt,_>(aggregate.root.id).bind::<Text,_>(&aggregate.root.name_key)
                        .bind::<Text,_>(&aggregate.root.name).bind::<Nullable<Text>,_>(aggregate.root.description.as_deref())
                        .bind::<BigInt,_>(aggregate.root.revision).bind::<BigInt,_>(aggregate.root.created_at)
                        .bind::<BigInt,_>(aggregate.root.updated_at).bind::<Nullable<BigInt>,_>(aggregate.root.archived_at), &mut *conn)
                        .await.map_err(PersistenceError::from)?;
                    insert_version(conn, &version, &payload).await?;
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE pricing_schedule SET current_version_id=$1 WHERE id=$2")
                        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(aggregate.root.id), &mut *conn)
                        .await.map_err(PersistenceError::from)?;
                    load_schedule(conn, aggregate.root.id, now).await?;
audit.require(OperationKind::PricingScheduleCreate, OperationTarget::PricingSchedule { id: aggregate.root.id }, Some(aggregate.root.revision))?;
audit.require_summary(&(AuditSummary::Pricing { version_id: Some(OperationId::new(version.id).map_err(|_| PricingSchedulePersistenceError::Inconsistent)?), factor_ppm: None, currency: None, effective_from: Some(version.effective_from) }))?;
append_mutation_audit!(conn, audit);

                    Ok(())
                }).await
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_root(
        database: &DatabaseRuntime,
        root: PricingScheduleRootV1,
        now: i64,
    ) -> Result<(), PricingSchedulePersistenceError> {
        if root.current_version_id.is_some()
            || (PricingScheduleAggregateV1 {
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
                diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO pricing_schedule(id,name_key,name,description,current_version_id,revision,created_at,updated_at,archived_at) VALUES($1,$2,$3,$4,NULL,$5,$6,$7,$8)")
                    .bind::<BigInt,_>(root.id).bind::<Text,_>(&root.name_key).bind::<Text,_>(&root.name)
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
    ) -> Result<PricingScheduleAggregateV1, PricingSchedulePersistenceError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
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
    ) -> Result<Vec<PricingScheduleAggregateV1>, PricingSchedulePersistenceError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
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
    ) -> Result<(PricingScheduleRootV1, PricingScheduleVersionV1), PricingSchedulePersistenceError>
    {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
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
        plan: PricingScheduleVersionPlanV1,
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
        plan: PricingScheduleVersionPlanV1,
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
        plan: PricingScheduleVersionPlanV1,
        now: i64,
        audit: MutationAudit,
    ) -> Result<i64, PricingSchedulePersistenceError> {
        let PricingScheduleVersionPlanV1::Create {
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
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    let root = diesel_async::RunQueryDsl::get_result::<RootRow>(
                        diesel::sql_query("SELECT id,name_key,name,description,current_version_id,revision,created_at,updated_at,archived_at FROM pricing_schedule WHERE id=$1")
                            .bind::<BigInt,_>(schedule_id), &mut *conn,
                    ).await.map_err(PersistenceError::from)?;
                    if root.revision != expected_revision || root.archived_at.is_some() {
                        return Err(PricingSchedulePersistenceError::RevisionConflict);
                    }
                    insert_version(conn, &version, &payload).await?;
                    let affected = diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("UPDATE pricing_schedule SET current_version_id=$1,revision=$2,updated_at=$3 WHERE id=$4 AND revision=$5 AND archived_at IS NULL")
                            .bind::<BigInt,_>(version.id).bind::<BigInt,_>(new_revision).bind::<BigInt,_>(now)
                            .bind::<BigInt,_>(schedule_id).bind::<BigInt,_>(expected_revision), &mut *conn,
                    ).await.map_err(PersistenceError::from)?;
                    if affected != 1 { return Err(PricingSchedulePersistenceError::RevisionConflict); }
                    load_schedule(conn, schedule_id, now).await?;
audit.require(OperationKind::PricingScheduleVersionCreate, OperationTarget::PricingSchedule { id: schedule_id }, Some(new_revision))?;
audit.require_summary(&(AuditSummary::Pricing { version_id: Some(OperationId::new(version.id).map_err(|_| PricingSchedulePersistenceError::Inconsistent)?), factor_ppm: None, currency: None, effective_from: Some(version.effective_from) }))?;
append_mutation_audit!(conn, audit);

                    Ok(version.id)
                }).await
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn cancel_version(
        database: &DatabaseRuntime,
        schedule_id: i64,
        plan: PricingScheduleCancellationPlanV1,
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
        plan: PricingScheduleCancellationPlanV1,
        audit: DatabaseMutationAudit,
    ) -> Result<(), PricingSchedulePersistenceError> {
        Self::cancel_version_with_audit(database, schedule_id, plan, MutationAudit::Required(audit))
            .await
    }

    async fn cancel_version_with_audit(
        database: &DatabaseRuntime,
        schedule_id: i64,
        plan: PricingScheduleCancellationPlanV1,
        audit: MutationAudit,
    ) -> Result<(), PricingSchedulePersistenceError> {
        let PricingScheduleCancellationPlanV1::Cancel {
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
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    let root = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE pricing_schedule SET revision=$1,updated_at=$2 WHERE id=$3 AND revision=$4 AND archived_at IS NULL")
                        .bind::<BigInt,_>(new_revision).bind::<BigInt,_>(cancelled_at).bind::<BigInt,_>(schedule_id).bind::<BigInt,_>(expected_revision), &mut *conn).await.map_err(PersistenceError::from)?;
                    if root != 1 { return Err(PricingSchedulePersistenceError::RevisionConflict); }
                    // Immutable references also retain cancelled and superseded
                    // cards for audit/deletion safety. Only executable current
                    // or future versions can block schedule cancellation.
                    let linked = diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query(
                        "SELECT COUNT(*) AS count FROM rate_card_schedule_ref ref JOIN rate_card_version v ON v.id=ref.rate_card_version_id WHERE ref.schedule_id=$1 AND v.cancelled_at IS NULL AND (v.effective_from>$2 OR v.id=(SELECT active.id FROM rate_card_version active WHERE active.rate_card_id=v.rate_card_id AND active.cancelled_at IS NULL AND active.effective_from<=$2 ORDER BY active.effective_from DESC,active.id DESC LIMIT 1))"
                    ).bind::<BigInt,_>(schedule_id).bind::<BigInt,_>(cancelled_at), &mut *conn).await.map_err(PersistenceError::from)?;
                    if linked.count > 0 {
                        let prior = diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query(
                            "SELECT COUNT(*) AS count FROM pricing_schedule_version candidate JOIN pricing_schedule_version target ON target.id=$1 WHERE candidate.schedule_id=$2 AND candidate.id<>target.id AND candidate.cancelled_at IS NULL AND candidate.effective_from < target.effective_from"
                        ).bind::<BigInt,_>(version_id).bind::<BigInt,_>(schedule_id), &mut *conn).await.map_err(PersistenceError::from)?;
                        if prior.count == 0 { return Err(PricingSchedulePersistenceError::Referenced); }
                    }
                    let changed = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE pricing_schedule_version SET cancelled_at=$1,cancellation_reason=$2 WHERE id=$3 AND schedule_id=$4 AND cancelled_at IS NULL AND effective_from>$1")
                        .bind::<BigInt,_>(cancelled_at).bind::<Text,_>(&reason).bind::<BigInt,_>(version_id).bind::<BigInt,_>(schedule_id), &mut *conn).await.map_err(PersistenceError::from)?;
                    if changed != 1 { return Err(PricingSchedulePersistenceError::Referenced); }
let written = load_schedule(conn, schedule_id, cancelled_at).await?;
let version = written.versions.iter().find(|version| version.id == version_id).ok_or(PricingSchedulePersistenceError::Inconsistent)?;
audit.require(OperationKind::PricingScheduleVersionCancel, OperationTarget::PricingSchedule { id: schedule_id }, Some(new_revision))?;
audit.require_summary(&(AuditSummary::Pricing { version_id: Some(OperationId::new(version_id).map_err(|_| PricingSchedulePersistenceError::Inconsistent)?), factor_ppm: None, currency: None, effective_from: Some(version.effective_from) }))?;
append_mutation_audit!(conn, audit);
                    Ok(())
                }).await
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_root(
        database: &DatabaseRuntime,
        root: PricingScheduleRootV1,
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
        root: PricingScheduleRootV1,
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
        root: PricingScheduleRootV1,
        expected_revision: i64,
        now: i64,
        audit: MutationAudit,
    ) -> Result<(), PricingSchedulePersistenceError> {
        if Some(root.revision) != expected_revision.checked_add(1) || root.updated_at != now {
            return Err(PricingSchedulePersistenceError::Inconsistent);
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    let affected = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE pricing_schedule SET name_key=$1,name=$2,description=$3,revision=$4,updated_at=$5,archived_at=$6 WHERE id=$7 AND revision=$8 AND current_version_id IS NOT DISTINCT FROM $9")
                        .bind::<Text,_>(&root.name_key).bind::<Text,_>(&root.name).bind::<Nullable<Text>,_>(root.description.as_deref())
                        .bind::<BigInt,_>(root.revision).bind::<BigInt,_>(now).bind::<Nullable<BigInt>,_>(root.archived_at)
                        .bind::<BigInt,_>(root.id).bind::<BigInt,_>(expected_revision).bind::<Nullable<BigInt>,_>(root.current_version_id), &mut *conn).await.map_err(PersistenceError::from)?;
                    if affected != 1 { return Err(PricingSchedulePersistenceError::RevisionConflict); }
                    load_schedule(conn, root.id, now).await?;
audit.require(OperationKind::PricingScheduleUpdate, OperationTarget::PricingSchedule { id: root.id }, Some(root.revision))?;
audit.require_summary(&(AuditSummary::Pricing { version_id: None, factor_ppm: None, currency: None, effective_from: None }))?;
append_mutation_audit!(conn, audit);

                    Ok(())
                }).await
            })
        })).await
    }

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
                    diesel::sql_query("WITH matching AS (SELECT c.id AS rate_card_id,c.name AS rate_card_name,c.archived_at AS rate_card_archived_at,v.id AS version_id,v.version_no,v.effective_from,v.cancelled_at FROM rate_card_schedule_ref ref JOIN rate_card_version v ON v.id=ref.rate_card_version_id JOIN rate_card c ON c.id=ref.rate_card_id WHERE ref.schedule_id=$1) SELECT matching.*,CASE WHEN matching.cancelled_at IS NOT NULL THEN 'HISTORICAL' WHEN matching.effective_from>$2 THEN 'FUTURE' WHEN matching.version_id=(SELECT active.id FROM rate_card_version active WHERE active.rate_card_id=matching.rate_card_id AND active.cancelled_at IS NULL AND active.effective_from<=$2 ORDER BY active.effective_from DESC,active.version_no DESC LIMIT 1) THEN 'CURRENT' ELSE 'HISTORICAL' END AS phase FROM matching ORDER BY matching.rate_card_id,matching.version_no")
                        .bind::<BigInt,_>(schedule_id).bind::<BigInt,_>(checked_at), &mut **conn,
                ).await.map_err(PersistenceError::from)?;
                rows.into_iter().map(|row| Ok(ReferencingRateCardVersion {
                    rate_card_id: row.rate_card_id, rate_card_name: row.rate_card_name,
                    rate_card_archived_at: row.rate_card_archived_at, version_id: row.version_id,
                    version_no: row.version_no, effective_from: row.effective_from,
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
        diesel::sql_query(
            "SELECT COUNT(*) AS count FROM rate_card_schedule_ref WHERE schedule_id=$1",
        )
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
    version: &PricingScheduleVersionV1,
    payload: &ValidatedPricingScheduleV1,
) -> Result<(), PricingSchedulePersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend:
        DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Binary> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    if version.schema_version != PRICING_SCHEDULE_SCHEMA_VERSION {
        return Err(PricingSchedulePersistenceError::Inconsistent);
    }
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO pricing_schedule_version(id,schedule_id,version_no,effective_from,timezone,canonical_sha256,cancelled_at,cancellation_reason,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(version.schedule_id).bind::<BigInt,_>(version.version_no)
        .bind::<BigInt,_>(version.effective_from).bind::<Text,_>(&payload.payload().timezone)
        .bind::<Binary,_>(version.payload_digest.as_bytes().to_vec()).bind::<Nullable<BigInt>,_>(version.cancelled_at)
        .bind::<Nullable<Text>,_>(version.cancellation_reason.as_deref()).bind::<BigInt,_>(version.created_at), &mut *conn).await.map_err(PersistenceError::from)?;
    for rule in &payload.payload().rules {
        diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO pricing_schedule_rule(schedule_version_id,rule_key,name,day_kind) VALUES($1,$2,$3,$4)")
            .bind::<BigInt,_>(version.id).bind::<Text,_>(&rule.rule_key).bind::<Text,_>(&rule.name)
            .bind::<Text,_>(day_kind_name(rule.day_kind)), &mut *conn).await.map_err(PersistenceError::from)?;
        for interval in &rule.intervals {
            diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO pricing_schedule_interval(schedule_version_id,rule_key,start_minute,end_minute) VALUES($1,$2,$3,$4)")
                .bind::<BigInt,_>(version.id).bind::<Text,_>(&rule.rule_key).bind::<BigInt,_>(i64::from(interval.start_minute))
                .bind::<BigInt,_>(i64::from(interval.end_minute)), &mut *conn).await.map_err(PersistenceError::from)?;
        }
    }
    for item in &payload.payload().include_dates {
        diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO pricing_schedule_include_date(schedule_version_id,date,rule_key) VALUES($1,$2,$3)")
            .bind::<BigInt,_>(version.id).bind::<Text,_>(&item.date).bind::<Text,_>(&item.rule_key), &mut *conn).await.map_err(PersistenceError::from)?;
    }
    for date in &payload.payload().exclude_dates {
        diesel_async::RunQueryDsl::execute(
            diesel::sql_query(
                "INSERT INTO pricing_schedule_exclude_date(schedule_version_id,date) VALUES($1,$2)",
            )
            .bind::<BigInt, _>(version.id)
            .bind::<Text, _>(date),
            &mut *conn,
        )
        .await
        .map_err(PersistenceError::from)?;
    }
    Ok(())
}

fn day_kind_name(kind: BaseDayKindV1) -> &'static str {
    match kind {
        BaseDayKindV1::EveryDay => "EVERY_DAY",
        BaseDayKindV1::MondayToFriday => "MONDAY_TO_FRIDAY",
        BaseDayKindV1::SaturdayAndSunday => "SATURDAY_AND_SUNDAY",
    }
}

async fn load_schedule<C>(
    conn: &mut C,
    schedule_id: i64,
    now: i64,
) -> Result<PricingScheduleAggregateV1, PricingSchedulePersistenceError>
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
    RuleRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    IntervalRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    IncludeRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    DateRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let root = diesel_async::RunQueryDsl::get_result::<RootRow>(diesel::sql_query("SELECT id,name_key,name,description,current_version_id,revision,created_at,updated_at,archived_at FROM pricing_schedule WHERE id=$1")
        .bind::<BigInt,_>(schedule_id), &mut *conn).await.map_err(PersistenceError::from)?;
    let rows = diesel_async::RunQueryDsl::load::<VersionRow>(diesel::sql_query("SELECT id,schedule_id,version_no,effective_from,timezone,canonical_sha256,cancelled_at,cancellation_reason,created_at FROM pricing_schedule_version WHERE schedule_id=$1 ORDER BY version_no")
        .bind::<BigInt,_>(schedule_id), &mut *conn).await.map_err(PersistenceError::from)?;
    let mut versions = Vec::with_capacity(rows.len());
    for row in rows {
        let rules = diesel_async::RunQueryDsl::load::<RuleRow>(diesel::sql_query("SELECT rule_key,name,day_kind FROM pricing_schedule_rule WHERE schedule_version_id=$1 ORDER BY rule_key")
            .bind::<BigInt,_>(row.id), &mut *conn).await.map_err(PersistenceError::from)?;
        let intervals = diesel_async::RunQueryDsl::load::<IntervalRow>(diesel::sql_query("SELECT rule_key,start_minute,end_minute FROM pricing_schedule_interval WHERE schedule_version_id=$1 ORDER BY rule_key,start_minute,end_minute")
            .bind::<BigInt,_>(row.id), &mut *conn).await.map_err(PersistenceError::from)?;
        let include_dates = diesel_async::RunQueryDsl::load::<IncludeRow>(diesel::sql_query("SELECT date,rule_key FROM pricing_schedule_include_date WHERE schedule_version_id=$1 ORDER BY date")
            .bind::<BigInt,_>(row.id), &mut *conn).await.map_err(PersistenceError::from)?;
        let exclude_dates = diesel_async::RunQueryDsl::load::<DateRow>(diesel::sql_query("SELECT date FROM pricing_schedule_exclude_date WHERE schedule_version_id=$1 ORDER BY date")
            .bind::<BigInt,_>(row.id), &mut *conn).await.map_err(PersistenceError::from)?;
        let mut rule_values = Vec::with_capacity(rules.len());
        for rule in rules {
            let day_kind = match rule.day_kind.as_str() {
                "EVERY_DAY" => BaseDayKindV1::EveryDay,
                "MONDAY_TO_FRIDAY" => BaseDayKindV1::MondayToFriday,
                "SATURDAY_AND_SUNDAY" => BaseDayKindV1::SaturdayAndSunday,
                _ => return Err(PricingSchedulePersistenceError::Inconsistent),
            };
            let matching = intervals
                .iter()
                .filter(|interval| interval.rule_key == rule.rule_key)
                .map(|interval| {
                    Ok(MinuteIntervalV1 {
                        start_minute: u16::try_from(interval.start_minute)
                            .map_err(|_| PricingSchedulePersistenceError::Inconsistent)?,
                        end_minute: u16::try_from(interval.end_minute)
                            .map_err(|_| PricingSchedulePersistenceError::Inconsistent)?,
                    })
                })
                .collect::<Result<Vec<_>, PricingSchedulePersistenceError>>()?;
            rule_values.push(BaseRuleV1 {
                rule_key: rule.rule_key,
                name: rule.name,
                day_kind,
                intervals: matching,
            });
        }
        if intervals.len()
            != rule_values
                .iter()
                .map(|rule| rule.intervals.len())
                .sum::<usize>()
        {
            return Err(PricingSchedulePersistenceError::Inconsistent);
        }
        let payload = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
            timezone: row.timezone,
            rules: rule_values,
            include_dates: include_dates
                .into_iter()
                .map(|item| IncludedDateV1 {
                    date: item.date,
                    rule_key: item.rule_key,
                })
                .collect(),
            exclude_dates: exclude_dates.into_iter().map(|item| item.date).collect(),
        })
        .map_err(|_| PricingSchedulePersistenceError::Inconsistent)?;
        let digest = ContentDigest::try_from_slice(&row.canonical_sha256)
            .map_err(|_| PricingSchedulePersistenceError::Inconsistent)?;
        if payload.digest() != digest {
            return Err(PricingSchedulePersistenceError::Inconsistent);
        }
        versions.push(PricingScheduleVersionV1 {
            id: row.id,
            schedule_id: row.schedule_id,
            version_no: row.version_no,
            effective_from: row.effective_from,
            created_at: row.created_at,
            cancelled_at: row.cancelled_at,
            cancellation_reason: row.cancellation_reason,
            schema_version: PRICING_SCHEDULE_SCHEMA_VERSION,
            canonical_payload: payload.canonical().to_owned(),
            payload_digest: digest,
        });
    }
    let aggregate = PricingScheduleAggregateV1 {
        root: PricingScheduleRootV1 {
            id: root.id,
            name_key: root.name_key,
            name: root.name,
            description: root.description,
            current_version_id: root.current_version_id,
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
