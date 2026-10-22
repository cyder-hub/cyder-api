use super::transaction::{apply_transition, load_locked_plan, load_locked_wallet};
use super::*;
use crate::runtime::{DatabaseBackendKind, DatabaseWorkload, RuntimeConnection, db_execute};
use chrono_tz::Tz;
use diesel::{OptionalExtension, QueryableByName, sql_types::BigInt};
use diesel_async::RunQueryDsl;

#[derive(Clone, Copy, Debug, PartialEq, Eq, QueryableByName)]
pub struct DuePlanV2 {
    #[diesel(sql_type=BigInt)]
    pub user_id: i64,
    #[diesel(sql_type=BigInt)]
    pub next_scheduled_at: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DueCursorV2 {
    pub next_scheduled_at: i64,
    pub user_id: i64,
}
impl From<DuePlanV2> for DueCursorV2 {
    fn from(plan: DuePlanV2) -> Self {
        Self {
            next_scheduled_at: plan.next_scheduled_at,
            user_id: plan.user_id,
        }
    }
}
#[derive(QueryableByName)]
struct UserId {
    #[diesel(sql_type=BigInt)]
    user_id: i64,
}
#[derive(Clone, Debug)]
pub struct PlanMaintenanceV2 {
    pub mutation: PlanMutationV2,
    pub timezone_versioned: bool,
    /// Includes zero grants; excludes explicit timezone skips and already processed keys.
    pub processed_current_cycle: bool,
}

impl PlanRepositoryV2 {
    pub async fn last_user_id(database: &DatabaseRuntime) -> Result<Option<i64>, Error> {
        database.run_domain_error(DatabaseWorkload::Background,move|connection|Box::pin(async move{
            let query=diesel::sql_query("SELECT user_id FROM credit_replenishment_plan ORDER BY user_id DESC LIMIT 1");
            let row=match connection{RuntimeConnection::Postgres(conn)=>query.get_result::<UserId>(conn).await,RuntimeConnection::Sqlite(conn)=>query.get_result::<UserId>(conn).await}.optional()?;Ok(row.map(|r|r.user_id))
        })).await
    }
    /// One bounded statement, ordered by the complete due key. User disabled
    /// filtering belongs in SQL, so disabled rows cannot starve an active plan.
    pub async fn list_due(
        database: &DatabaseRuntime,
        now: i64,
        after: Option<DueCursorV2>,
        limit: usize,
    ) -> Result<Vec<DuePlanV2>, Error> {
        if now < 0
            || !(1..=500).contains(&limit)
            || after.is_some_and(|c| c.next_scheduled_at < 0 || c.user_id <= 0)
        {
            return Err(CreditErrorV2::Invalid("due plan page").into());
        }
        let at = after.map_or(-1, |c| c.next_scheduled_at);
        let user = after.map_or(0, |c| c.user_id);
        database.run_domain_error(DatabaseWorkload::Background,move|connection|Box::pin(async move{
            let query=diesel::sql_query("SELECT p.user_id,p.next_scheduled_at FROM credit_replenishment_plan p JOIN users u ON u.id=p.user_id WHERE p.enabled=TRUE AND u.is_enabled=TRUE AND p.next_scheduled_at<=$1 AND (p.next_scheduled_at>$2 OR (p.next_scheduled_at=$2 AND p.user_id>$3)) ORDER BY p.next_scheduled_at,p.user_id LIMIT $4").bind::<BigInt,_>(now).bind::<BigInt,_>(at).bind::<BigInt,_>(user).bind::<BigInt,_>(limit as i64);
            let rows=match connection{RuntimeConnection::Postgres(conn)=>query.load::<DuePlanV2>(conn).await,RuntimeConnection::Sqlite(conn)=>query.load::<DuePlanV2>(conn).await}?;Ok(rows)
        })).await
    }
    /// All plan roots, including disabled plans and disabled Users. No rule or
    /// money JSON is read by a keyset scan; the transaction rechecks current.
    pub async fn list_users(
        database: &DatabaseRuntime,
        after: Option<i64>,
        limit: usize,
    ) -> Result<Vec<i64>, Error> {
        if !(1..=500).contains(&limit) || after.is_some_and(|id| id < 0) {
            return Err(CreditErrorV2::Invalid("timezone plan page").into());
        }
        database.run_domain_error(DatabaseWorkload::Background,move|connection|Box::pin(async move{
            let query=diesel::sql_query("SELECT user_id FROM credit_replenishment_plan WHERE user_id>$1 ORDER BY user_id LIMIT $2").bind::<BigInt,_>(after.unwrap_or(0)).bind::<BigInt,_>(limit as i64);
            let rows=match connection{RuntimeConnection::Postgres(conn)=>query.load::<UserId>(conn).await,RuntimeConnection::Sqlite(conn)=>query.load::<UserId>(conn).await}?;Ok(rows.into_iter().map(|r|r.user_id).collect())
        })).await
    }
    pub async fn sync_timezone(
        database: &DatabaseRuntime,
        user_id: i64,
        timezone: Tz,
        now: i64,
    ) -> Result<Option<PlanMaintenanceV2>, Error> {
        Self::maintain(database, user_id, timezone, now, false).await
    }
    /// An independent check inside the transaction always precedes dispatch,
    /// even when a paged global timezone sweep has not reached this User yet.
    pub async fn execute_due(
        database: &DatabaseRuntime,
        user_id: i64,
        timezone: Tz,
        now: i64,
    ) -> Result<Option<PlanMaintenanceV2>, Error> {
        Self::maintain(database, user_id, timezone, now, true).await
    }

    async fn maintain(
        database: &DatabaseRuntime,
        user_id: i64,
        timezone: Tz,
        now: i64,
        execute: bool,
    ) -> Result<Option<PlanMaintenanceV2>, Error> {
        if user_id <= 0 || now < 0 {
            return Err(CreditErrorV2::Invalid("plan maintenance context").into());
        }
        let backend = database.backend();
        let ids = database.id_generator().clone();
        database.run_domain_error(DatabaseWorkload::Background,move|connection|Box::pin(async move{
            db_execute!(connection as conn,no_models,write_transaction(Error),async move|conn|{
                let sql=if backend==DatabaseBackendKind::Postgres{"SELECT id,username,nickname,role,is_enabled,revision,created_at,updated_at FROM users WHERE id=$1 FOR UPDATE"}else{"SELECT id,username,nickname,role,is_enabled,revision,created_at,updated_at FROM users WHERE id=$1"};
                let owner=diesel_async::RunQueryDsl::get_result::<crate::user::UserRootRow>(diesel::sql_query(sql).bind::<BigInt,_>(user_id),&mut *conn).await.optional()?.ok_or(Error::UserNotFound(user_id))?;
                let wallet=load_locked_wallet!(conn,backend,user_id);
                let Some(prior)=load_locked_plan!(conn,backend,user_id) else{return Ok(None)};
                let timezone_versioned=prior.version.rules().timezone()!=timezone;
                let transition=if timezone_versioned || !execute {prior.plan.sync_timezone(&prior.version,ids.generate_id(),timezone,owner.is_enabled,now)?}else{prior.plan.run_due(&prior.version,owner.is_enabled,now)?};
                let processed_current_cycle=transition.execution.is_some();
                let mutation=apply_transition!(conn,ids,Some(&prior.plan),prior.version,wallet,transition);
                Ok(Some(PlanMaintenanceV2{mutation,timezone_versioned,processed_current_cycle}))
            })
        })).await
    }
}
