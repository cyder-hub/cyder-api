//! Native Rate Card lifecycle persistence and bounded dispatch selection.

use cyder_domain::cost::rate_card::*;
use diesel::{
    QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::FromSql,
    serialize::ToSql,
    sql_types::{BigInt, Bool, HasSqlType, Nullable, Text},
};

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

use crate::catalog::{CatalogPersistenceError, parse_scene, scene_str};
fn persistence_error(error: diesel::result::Error) -> PersistenceError {
    match error {
        diesel::result::Error::NotFound => PersistenceError::NotFound(None),
        error => PersistenceError::from(error),
    }
}

#[derive(QueryableByName)]
struct RootRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type=Text)]
    name_key: String,
    #[diesel(sql_type=Text)]
    billing_scene: String,
    #[diesel(sql_type=Text)]
    currency_code: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct VersionRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    rate_card_id: i64,
    #[diesel(sql_type = BigInt)]
    effective_from: i64,
    #[diesel(sql_type = Text)]
    pricing_payload: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    schedule_id: Option<i64>,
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
    #[diesel(sql_type=BigInt)]
    count: i64,
}

/// A bounded pricing read: one selected version and its next validity boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardPricingSnapshot {
    pub root: RateCardRoot,
    pub effective_version: Option<RateCardVersion>,
    pub next_effective_from: Option<i64>,
}
#[derive(QueryableByName)]
struct BoundaryRow {
    #[diesel(sql_type = Nullable<BigInt>)]
    next_effective_from: Option<i64>,
}
impl TryFrom<RootRow> for RateCardRoot {
    type Error = CatalogPersistenceError;
    fn try_from(row: RootRow) -> Result<Self, Self::Error> {
        let root = Self {
            id: row.id,
            name_key: row.name_key,
            name: row.name,
            description: row.description,
            scene: parse_scene(&row.billing_scene)?,
            currency_code: CurrencyCode::parse(&row.currency_code)
                .map_err(|_| Self::Error::Inconsistent)?,
            revision: row.revision,
            created_at: row.created_at,
            updated_at: row.updated_at,
        };
        root.validate().map_err(|_| Self::Error::Inconsistent)?;
        Ok(root)
    }
}
impl TryFrom<VersionRow> for RateCardVersion {
    type Error = CatalogPersistenceError;
    fn try_from(row: VersionRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: row.id,
            rate_card_id: row.rate_card_id,
            effective_from: row.effective_from,
            pricing_payload: row.pricing_payload,
            schedule_id: row.schedule_id,
            cancelled_at: row.cancelled_at,
            cancellation_reason: row.cancellation_reason,
            created_at: row.created_at,
        })
    }
}

macro_rules! lock_schedule_binding {
 ($conn:ident,$version:expr,$now:expr)=>{{
  if let Some(schedule_id)=$version.schedule_id {
   let locked=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE pricing_schedule SET revision=revision WHERE id=$1 AND archived_at IS NULL").bind::<BigInt,_>(schedule_id),&mut *$conn).await.map_err(persistence_error)?;
   if locked!=1 {return Err(CatalogPersistenceError::InvalidBinding);}
   let schedule=crate::pricing_schedule::load_schedule($conn,schedule_id,$now).await.map_err(|_|CatalogPersistenceError::InvalidBinding)?;
   if schedule.root.archived_at.is_some()||schedule.effective_version($version.effective_from).is_err() {return Err(CatalogPersistenceError::InvalidBinding);}
  }
 }};
}
#[derive(Clone, Default)]
struct ReadObservation {
    #[cfg(any(test, feature = "test-support"))]
    barrier: Option<PricingReadBarrier>,
}
impl ReadObservation {
    async fn after_root_read(&self) {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(b) = &self.barrier {
            b.entered.notify_one();
            b.release.notified().await;
        }
    }
}
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Default)]
pub struct PricingReadBarrier {
    entered: std::sync::Arc<tokio::sync::Notify>,
    release: std::sync::Arc<tokio::sync::Notify>,
}
#[cfg(any(test, feature = "test-support"))]
impl PricingReadBarrier {
    pub async fn entered(&self) {
        self.entered.notified().await;
    }
    pub fn release(&self) {
        self.release.notify_one();
    }
}
pub struct RateCardPricingRepository;

impl RateCardPricingRepository {
    pub async fn insert_with_initial_version(
        database: &DatabaseRuntime,
        aggregate: RateCardAggregate,
        now: i64,
    ) -> Result<(), CatalogPersistenceError> {
        aggregate
            .validate(now)
            .map_err(|_| CatalogPersistenceError::Inconsistent)?;
        if aggregate.root.name_key != aggregate.root.name.trim().to_lowercase() {
            return Err(CatalogPersistenceError::Inconsistent);
        }
        let [version] = aggregate.versions.as_slice() else {
            return Err(CatalogPersistenceError::Inconsistent);
        };
        let version = version.clone();
        let payload = version
            .validated_pricing(&aggregate.root)
            .map_err(|_| CatalogPersistenceError::Inconsistent)?;
        database.run_write_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(CatalogPersistenceError), async move |conn| {
                    lock_schedule_binding!(conn,&version,now);
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO rate_card(id,name_key,name,description,billing_scene,currency_code,revision,created_at,updated_at,archived_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,NULL)")
                        .bind::<BigInt,_>(aggregate.root.id).bind::<Text,_>(&aggregate.root.name_key)
                        .bind::<Text,_>(&aggregate.root.name).bind::<Nullable<Text>,_>(aggregate.root.description.as_deref()).bind::<Text,_>(scene_str(aggregate.root.scene)).bind::<Text,_>(aggregate.root.currency_code.as_str())
                        .bind::<BigInt,_>(aggregate.root.revision).bind::<BigInt,_>(aggregate.root.created_at)
                        .bind::<BigInt,_>(aggregate.root.updated_at), &mut *conn)
                        .await.map_err(persistence_error)?;
                    insert_version(conn, &version, &payload).await?;
                    load_rate_card(conn, aggregate.root.id, now).await?;




                    Ok(())
                })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_root(
        database: &DatabaseRuntime,
        root: RateCardRoot,
        now: i64,
    ) -> Result<(), CatalogPersistenceError> {
        if (RateCardAggregate {
            root: root.clone(),
            versions: vec![],
        })
        .validate(now)
        .is_err()
        {
            return Err(CatalogPersistenceError::Inconsistent);
        }
        database.run_write_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO rate_card(id,name_key,name,description,billing_scene,currency_code,revision,created_at,updated_at,archived_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,NULL)")
                    .bind::<BigInt,_>(root.id).bind::<Text,_>(&root.name_key).bind::<Text,_>(&root.name)
                    .bind::<Nullable<Text>,_>(root.description.as_deref()).bind::<Text,_>(scene_str(root.scene)).bind::<Text,_>(root.currency_code.as_str()).bind::<BigInt,_>(root.revision)
                    .bind::<BigInt,_>(root.created_at).bind::<BigInt,_>(root.updated_at)
                    , &mut **conn).await.map_err(persistence_error)?;
                Ok(())
            })
        })).await
    }

    pub async fn get(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        now: i64,
    ) -> Result<RateCardAggregate, CatalogPersistenceError> {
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
                                .map_err(persistence_error)?;
                            }
                            load_rate_card(conn, rate_card_id, now).await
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
    ) -> Result<Vec<RateCardAggregate>, CatalogPersistenceError> {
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
                                .map_err(persistence_error)?;
                            }
                            let ids = diesel_async::RunQueryDsl::load::<IdRow>(
                                diesel::sql_query("SELECT id FROM rate_card ORDER BY id"),
                                &mut *conn,
                            )
                            .await
                            .map_err(persistence_error)?;
                            let mut values = Vec::with_capacity(ids.len());
                            for id in ids {
                                values.push(load_rate_card(conn, id.id, now).await?);
                            }
                            Ok(values)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn get_for_pricing(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        pricing_at: i64,
    ) -> Result<RateCardPricingSnapshot, CatalogPersistenceError> {
        Self::get_inner(
            database,
            rate_card_id,
            pricing_at,
            ReadObservation::default(),
        )
        .await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn get_with_barrier_for_test(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        pricing_at: i64,
        barrier: PricingReadBarrier,
    ) -> Result<RateCardPricingSnapshot, CatalogPersistenceError> {
        Self::get_inner(
            database,
            rate_card_id,
            pricing_at,
            ReadObservation {
                barrier: Some(barrier),
            },
        )
        .await
    }
    async fn get_inner(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        pricing_at: i64,
        observation: ReadObservation,
    ) -> Result<RateCardPricingSnapshot, CatalogPersistenceError> {
        if pricing_at < 0 {
            return Err(CatalogPersistenceError::Inconsistent);
        }
        let postgres = database.backend() == crate::runtime::DatabaseBackendKind::Postgres;
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel::OptionalExtension;
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    if postgres {
                        diesel_async::SimpleAsyncConnection::batch_execute(conn,
                            "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
                            .await.map_err(persistence_error)?;
                    }
                    let root = diesel_async::RunQueryDsl::get_result::<RootRow>(diesel::sql_query(
                        "SELECT id,name_key,name,description,billing_scene,currency_code,revision,created_at,updated_at FROM rate_card WHERE id=$1")
                        .bind::<BigInt,_>(rate_card_id), &mut *conn).await.map_err(persistence_error)?;
                    let root: RateCardRoot = root.try_into()?;
                    observation.after_root_read().await;
                    let row = diesel_async::RunQueryDsl::get_result::<VersionRow>(diesel::sql_query(
                        "SELECT id,rate_card_id,effective_from,pricing_payload,schedule_id,cancelled_at,cancellation_reason,created_at FROM rate_card_version WHERE rate_card_id=$1 AND cancelled_at IS NULL AND effective_from<=$2 ORDER BY effective_from DESC,created_at DESC,id DESC LIMIT 1")
                        .bind::<BigInt,_>(rate_card_id).bind::<BigInt,_>(pricing_at), &mut *conn).await.optional().map_err(persistence_error)?;
                    let boundary = diesel_async::RunQueryDsl::get_result::<BoundaryRow>(diesel::sql_query(
                        "SELECT MIN(effective_from) AS next_effective_from FROM rate_card_version WHERE rate_card_id=$1 AND cancelled_at IS NULL AND effective_from>$2")
                        .bind::<BigInt,_>(rate_card_id).bind::<BigInt,_>(pricing_at), &mut *conn).await.map_err(persistence_error)?;
                    let effective_version = row.map(RateCardVersion::try_from).transpose()?;
                    if let Some(version) = &effective_version {
                        version.validated_pricing(&root).map_err(|_| CatalogPersistenceError::Inconsistent)?;
                    }
                    Ok(RateCardPricingSnapshot { root, effective_version, next_effective_from: boundary.next_effective_from })
                }).await
            })
        })).await
    }

    pub async fn get_version(
        database: &DatabaseRuntime,
        version_id: i64,
        now: i64,
    ) -> Result<(RateCardRoot, RateCardVersion), CatalogPersistenceError> {
        if now < 0 {
            return Err(CatalogPersistenceError::Inconsistent);
        }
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
                                .map_err(persistence_error)?;
                            }
                            let row = diesel_async::RunQueryDsl::get_result::<VersionRow>(diesel::sql_query(
                                "SELECT id,rate_card_id,effective_from,pricing_payload,schedule_id,cancelled_at,cancellation_reason,created_at FROM rate_card_version WHERE id=$1")
                                .bind::<BigInt,_>(version_id), &mut *conn).await.map_err(persistence_error)?;
                            let version: RateCardVersion = row.try_into()?;
                            let root = diesel_async::RunQueryDsl::get_result::<RootRow>(diesel::sql_query(
                                "SELECT id,name_key,name,description,billing_scene,currency_code,revision,created_at,updated_at FROM rate_card WHERE id=$1")
                                .bind::<BigInt,_>(version.rate_card_id), &mut *conn).await.map_err(persistence_error)?;
                            let root: RateCardRoot = root.try_into()?;
                            version.validated_pricing(&root).map_err(|_| CatalogPersistenceError::Inconsistent)?;
                            Ok((root, version))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn commit_version(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        plan: RateCardVersionPlan,
        now: i64,
    ) -> Result<i64, CatalogPersistenceError> {
        let RateCardVersionPlan::Create {
            expected_revision,
            new_revision,
            version,
        } = plan;
        if Some(new_revision) != expected_revision.checked_add(1)
            || version.rate_card_id != rate_card_id
            || version.created_at != now
        {
            return Err(CatalogPersistenceError::Inconsistent);
        }
        database.run_write_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(CatalogPersistenceError), async move |conn| {
                    lock_schedule_binding!(conn,&version,now);
                    let affected = diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("UPDATE rate_card SET revision=revision WHERE id=$1 AND revision=$2")
                            .bind::<BigInt,_>(rate_card_id).bind::<BigInt,_>(expected_revision), &mut *conn,
                    ).await.map_err(persistence_error)?;
                    if affected != 1 {return Err(CatalogPersistenceError::RevisionConflict);}
                    let current=load_rate_card(conn,rate_card_id,now).await?;
                    let payload=version.validated_pricing(&current.root).map_err(|_|CatalogPersistenceError::Inconsistent)?;
                    let expected=current.plan_version(expected_revision,version.id,version.effective_from,payload.clone(),now).map_err(|_|CatalogPersistenceError::Inconsistent)?;
                    let RateCardVersionPlan::Create {version:expected_version,..}=expected;
                    if expected_version!=version {return Err(CatalogPersistenceError::Inconsistent);}
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE rate_card SET revision=$1,updated_at=$2 WHERE id=$3")
                        .bind::<BigInt,_>(new_revision).bind::<BigInt,_>(now).bind::<BigInt,_>(rate_card_id),&mut *conn).await.map_err(persistence_error)?;
                    insert_version(conn, &version, &payload).await?;
                    load_rate_card(conn, rate_card_id, now).await?;




                    Ok(version.id)
                })
        })).await
    }

    pub async fn cancel_version(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        plan: RateCardCancellationPlan,
    ) -> Result<(), CatalogPersistenceError> {
        let RateCardCancellationPlan::Cancel {
            expected_revision,
            new_revision,
            version_id,
            cancelled_at,
            reason,
        } = plan;
        if Some(new_revision) != expected_revision.checked_add(1) {
            return Err(CatalogPersistenceError::Inconsistent);
        }
        let reference_query = "SELECT CAST(CASE WHEN EXISTS(SELECT 1 FROM request_record_data WHERE rate_card_version_id=$1) OR EXISTS(SELECT 1 FROM request_record_tool WHERE rate_card_version_id=$1) THEN 1 ELSE 0 END AS BIGINT) AS count";
        database.run_write_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(CatalogPersistenceError), async move |conn| {
                    let root = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE rate_card SET revision=revision WHERE id=$1 AND revision=$2")
                        .bind::<BigInt,_>(rate_card_id).bind::<BigInt,_>(expected_revision), &mut *conn).await.map_err(persistence_error)?;
                    if root != 1 { return Err(CatalogPersistenceError::RevisionConflict); }
                    let current=load_rate_card(conn,rate_card_id,cancelled_at).await?;
                    let expected=current.plan_cancel(expected_revision,version_id,cancelled_at,reason.clone()).map_err(|_|CatalogPersistenceError::Inconsistent)?;
                    let RateCardCancellationPlan::Cancel {reason:canonical_reason,..}=expected;
                    if canonical_reason!=reason {return Err(CatalogPersistenceError::Inconsistent);}
                    let applied=diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query(reference_query).bind::<BigInt,_>(version_id),&mut *conn).await.map_err(persistence_error)?;
                    if applied.count>0 {return Err(CatalogPersistenceError::InvalidBinding);}
                    let changed = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE rate_card_version SET cancelled_at=$1,cancellation_reason=$2 WHERE id=$3 AND rate_card_id=$4 AND cancelled_at IS NULL AND effective_from>$1")
                        .bind::<BigInt,_>(cancelled_at).bind::<Text,_>(&reason).bind::<BigInt,_>(version_id).bind::<BigInt,_>(rate_card_id), &mut *conn).await.map_err(persistence_error)?;
                    if changed != 1 { return Err(CatalogPersistenceError::InvalidBinding); }
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE rate_card SET revision=$1,updated_at=$2 WHERE id=$3")
                        .bind::<BigInt,_>(new_revision).bind::<BigInt,_>(cancelled_at).bind::<BigInt,_>(rate_card_id),&mut *conn).await.map_err(persistence_error)?;
let written = load_rate_card(conn, rate_card_id, cancelled_at).await?;
written.versions.iter().find(|version| version.id == version_id).ok_or(CatalogPersistenceError::Inconsistent)?;



                    Ok(())
                })
        })).await
    }

    // Fixture-only metadata writes preserve the same root identity and CAS.
    // Keep this fixture-only entry point out of the product mutation surface.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_root(
        database: &DatabaseRuntime,
        root: RateCardRoot,
        expected_revision: i64,
        now: i64,
    ) -> Result<(), CatalogPersistenceError> {
        if Some(root.revision) != expected_revision.checked_add(1) || root.updated_at != now {
            return Err(CatalogPersistenceError::Inconsistent);
        }
        database.run_write_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(CatalogPersistenceError), async move |conn| {
                    let current=load_rate_card(conn,root.id,now).await?;
                    if current.root.revision!=expected_revision {return Err(CatalogPersistenceError::RevisionConflict);}
                    if current.root.scene!=root.scene||current.root.currency_code!=root.currency_code {return Err(CatalogPersistenceError::InvalidBinding);}
                    if (current.root.name==root.name && current.root.name_key!=root.name_key) || (current.root.name!=root.name && root.name_key!=root.name.trim().to_lowercase()) {return Err(CatalogPersistenceError::Inconsistent);}
                    if current.root.created_at!=root.created_at {return Err(CatalogPersistenceError::Inconsistent);}
                    let affected = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE rate_card SET name_key=$1,name=$2,description=$3,revision=$4,updated_at=$5 WHERE id=$6 AND revision=$7")
                        .bind::<Text,_>(&root.name_key).bind::<Text,_>(&root.name).bind::<Nullable<Text>,_>(root.description.as_deref())
                        .bind::<BigInt,_>(root.revision).bind::<BigInt,_>(now)
                        .bind::<BigInt,_>(root.id).bind::<BigInt,_>(expected_revision), &mut *conn).await.map_err(persistence_error)?;
                    if affected != 1 { return Err(CatalogPersistenceError::RevisionConflict); }
                    load_rate_card(conn, root.id, now).await?;


                    Ok(())
                })
        })).await
    }
}

async fn insert_version<C>(
    conn: &mut C,
    version: &RateCardVersion,
    payload: &ValidatedPricingPayload,
) -> Result<(), CatalogPersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    str: ToSql<Text, C::Backend>,
{
    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_payload,schedule_id,cancelled_at,cancellation_reason,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind::<BigInt,_>(version.id).bind::<BigInt,_>(version.rate_card_id).bind::<BigInt,_>(version.effective_from)
        .bind::<Text,_>(payload.canonical()).bind::<Nullable<BigInt>,_>(version.schedule_id)
        .bind::<Nullable<BigInt>,_>(version.cancelled_at)
        .bind::<Nullable<Text>,_>(version.cancellation_reason.as_deref()).bind::<BigInt,_>(version.created_at), &mut *conn).await.map_err(persistence_error)?;
    Ok(())
}

async fn load_rate_card<C>(
    conn: &mut C,
    rate_card_id: i64,
    now: i64,
) -> Result<RateCardAggregate, CatalogPersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    RootRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    VersionRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let root = diesel_async::RunQueryDsl::get_result::<RootRow>(diesel::sql_query("SELECT id,name_key,name,description,billing_scene,currency_code,revision,created_at,updated_at FROM rate_card WHERE id=$1")
        .bind::<BigInt,_>(rate_card_id), &mut *conn).await.map_err(persistence_error)?;
    let rows = diesel_async::RunQueryDsl::load::<VersionRow>(diesel::sql_query("SELECT id,rate_card_id,effective_from,pricing_payload,schedule_id,cancelled_at,cancellation_reason,created_at FROM rate_card_version WHERE rate_card_id=$1 ORDER BY effective_from,created_at,id")
        .bind::<BigInt,_>(rate_card_id), &mut *conn).await.map_err(persistence_error)?;
    let aggregate = RateCardAggregate {
        root: root.try_into()?,
        versions: rows
            .into_iter()
            .map(RateCardVersion::try_from)
            .collect::<Result<_, _>>()?,
    };
    aggregate
        .validate(now)
        .map_err(|_| CatalogPersistenceError::Inconsistent)?;
    Ok(aggregate)
}
