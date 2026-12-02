use super::transaction::{apply_transition, load_locked_plan, load_locked_wallet};
use super::*;
use crate::runtime::{DatabaseBackendKind, DatabaseWorkload, RuntimeConnection, db_execute};
use chrono_tz::Tz;
use diesel::{OptionalExtension, sql_types::BigInt};
use diesel_async::RunQueryDsl;

#[derive(Clone, Debug)]
pub struct PlanSave {
    pub user_id: i64,
    /// None creates, Some performs configuration CAS, including equivalent saves.
    pub expected_revision: Option<i64>,
    /// Required on creation; forbidden when editing an existing plan.
    pub initial_enabled: Option<bool>,
    pub rules: CreditPlanRules,
    pub now: i64,
}
#[derive(Clone, Debug)]
pub struct PlanToggle {
    pub user_id: i64,
    pub expected_revision: i64,
    pub enabled: bool,
    pub server_timezone: Tz,
    pub now: i64,
}

enum Command {
    Save(PlanSave),
    Toggle(PlanToggle),
}
impl Command {
    fn user_id(&self) -> i64 {
        match self {
            Self::Save(i) => i.user_id,
            Self::Toggle(i) => i.user_id,
        }
    }
    fn now(&self) -> i64 {
        match self {
            Self::Save(i) => i.now,
            Self::Toggle(i) => i.now,
        }
    }
}

pub(super) async fn get(
    database: &DatabaseRuntime,
    user_id: i64,
) -> Result<Option<PlanSnapshot>, Error> {
    if user_id <= 0 {
        return Err(CreditError::Invalid("User identity").into());
    }
    database
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                let query = diesel::sql_query(super::rows::PLAN_SELECT).bind::<BigInt, _>(user_id);
                let row = match connection {
                    RuntimeConnection::Postgres(conn) => query.get_result::<PlanRow>(conn).await,
                    RuntimeConnection::Sqlite(conn) => query.get_result::<PlanRow>(conn).await,
                }
                .optional()?;
                row.map(PlanRow::decode).transpose().map_err(Error::from)
            })
        })
        .await
}
impl PlanRepository {
    pub async fn save(database: &DatabaseRuntime, input: PlanSave) -> Result<PlanMutation, Error> {
        // A stale management CAS must not undo necessary timezone synchronization.
        Self::sync_timezone(database, input.user_id, input.rules.timezone(), input.now).await?;
        Self::mutate(database, Command::Save(input)).await
    }

    pub async fn set_enabled(
        database: &DatabaseRuntime,
        input: PlanToggle,
    ) -> Result<PlanMutation, Error> {
        Self::sync_timezone(database, input.user_id, input.server_timezone, input.now).await?;
        Self::mutate(database, Command::Toggle(input)).await
    }

    async fn mutate(database: &DatabaseRuntime, command: Command) -> Result<PlanMutation, Error> {
        let user_id = command.user_id();
        let now = command.now();
        if user_id <= 0 || now < 0 {
            return Err(CreditError::Invalid("plan identity or time").into());
        }
        let backend = database.backend();
        let ids = database.id_generator().clone();
        database.run_write_domain_error(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            db_execute!(connection as conn,no_models,write_transaction(Error),async move|conn|{
                let user_sql=if backend==DatabaseBackendKind::Postgres{"SELECT id,username,nickname,role,is_enabled,revision,created_at,updated_at FROM users WHERE id=$1 FOR UPDATE"}else{"SELECT id,username,nickname,role,is_enabled,revision,created_at,updated_at FROM users WHERE id=$1"};
                let owner=diesel_async::RunQueryDsl::get_result::<crate::user::UserRootRow>(diesel::sql_query(user_sql).bind::<BigInt,_>(user_id),&mut *conn).await.optional()?.ok_or(Error::UserNotFound(user_id))?;
                let user_enabled=owner.is_enabled;
                if now<owner.updated_at {return Err(CreditError::Invalid("plan time precedes User").into());}
                let wallet=load_locked_wallet!(conn,backend,user_id);
                let prior=load_locked_plan!(conn,backend,user_id);
                let (transition,current)=match &command {
                    Command::Save(input)=>{
                        let target=CreditPlanVersion::try_new(ids.generate_id(),user_id,input.rules.clone(),now)?;
                        if let Some(existing)=&prior {
                            let expected=input.expected_revision.ok_or(CreditError::Conflict)?;
                            if input.initial_enabled.is_some(){return Err(CreditError::Invalid("save must preserve the switch").into());}
                            (existing.plan.edit_rules(&existing.version,target,expected,user_enabled,now)?,existing.version.clone())
                        }else{
                            if input.expected_revision.is_some(){return Err(CreditError::Conflict.into());}
                            let enabled=input.initial_enabled.ok_or(CreditError::Invalid("initial switch required"))?;
                            (CreditPlanState::create(target.clone(),enabled,user_enabled,now)?,target)
                        }
                    },
                    Command::Toggle(input)=>{
                        let existing=prior.as_ref().ok_or(Error::PlanNotFound(user_id))?;
                        if existing.version.rules().timezone()!=input.server_timezone {return Err(CreditError::Invalid("synchronize server timezone first").into());}
                        (existing.plan.set_enabled(&existing.version,input.expected_revision,input.enabled,user_enabled,now)?,existing.version.clone())
                    }
                };
                let result=apply_transition!(conn,ids,prior.as_ref().map(|p|&p.plan),current,wallet,transition);

                Ok(result)
            })
        })).await
    }
}
