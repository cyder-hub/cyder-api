use super::transaction::{apply_transition, load_locked_plan, load_locked_wallet};
use super::*;
use crate::{
    operation_audit::{
        DatabaseMutationAudit,
        mutation::{MutationAudit, append_mutation_audit},
    },
    runtime::{DatabaseBackendKind, DatabaseWorkload, RuntimeConnection, db_execute},
};
use chrono_tz::Tz;
use cyder_domain::operation_audit::{
    AuditSummary, AuditedOperation, OperationKind, OperationTarget,
};
use diesel::{OptionalExtension, sql_types::BigInt};
use diesel_async::RunQueryDsl;

#[derive(Clone, Debug)]
pub struct PlanSaveV2 {
    pub user_id: i64,
    /// None creates, Some performs configuration CAS, including equivalent saves.
    pub expected_revision: Option<i64>,
    /// Required on creation; forbidden when editing an existing plan.
    pub initial_enabled: Option<bool>,
    pub rules: CreditPlanRulesV2,
    pub now: i64,
}
#[derive(Clone, Debug)]
pub struct PlanToggleV2 {
    pub user_id: i64,
    pub expected_revision: i64,
    pub enabled: bool,
    pub server_timezone: Tz,
    pub now: i64,
}

enum Command {
    Save(PlanSaveV2),
    Toggle(PlanToggleV2),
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
    fn kind(&self) -> OperationKind {
        match self {
            Self::Save(_) => OperationKind::UserPlanReplace,
            Self::Toggle(i) if i.enabled => OperationKind::UserPlanEnable,
            Self::Toggle(_) => OperationKind::UserPlanDisable,
        }
    }
}

pub(super) async fn get(
    database: &DatabaseRuntime,
    user_id: i64,
) -> Result<Option<PlanSnapshotV2>, Error> {
    if user_id <= 0 {
        return Err(CreditErrorV2::Invalid("User identity").into());
    }
    database
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                let query = diesel::sql_query(super::rows::PLAN_SELECT).bind::<BigInt, _>(user_id);
                let row = match connection {
                    RuntimeConnection::Postgres(conn) => query.get_result::<PlanRowV2>(conn).await,
                    RuntimeConnection::Sqlite(conn) => query.get_result::<PlanRowV2>(conn).await,
                }
                .optional()?;
                row.map(PlanRowV2::decode).transpose().map_err(Error::from)
            })
        })
        .await
}
impl PlanRepositoryV2 {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn save(
        database: &DatabaseRuntime,
        input: PlanSaveV2,
    ) -> Result<PlanMutationV2, Error> {
        Self::mutate(database, Command::Save(input), None).await
    }
    pub async fn save_audited(
        database: &DatabaseRuntime,
        input: PlanSaveV2,
        audit: DatabaseMutationAudit,
    ) -> Result<PlanMutationV2, Error> {
        Self::mutate(database, Command::Save(input), Some(audit)).await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_enabled(
        database: &DatabaseRuntime,
        input: PlanToggleV2,
    ) -> Result<PlanMutationV2, Error> {
        Self::mutate(database, Command::Toggle(input), None).await
    }
    pub async fn set_enabled_audited(
        database: &DatabaseRuntime,
        input: PlanToggleV2,
        audit: DatabaseMutationAudit,
    ) -> Result<PlanMutationV2, Error> {
        Self::mutate(database, Command::Toggle(input), Some(audit)).await
    }

    async fn mutate(
        database: &DatabaseRuntime,
        command: Command,
        audit: Option<DatabaseMutationAudit>,
    ) -> Result<PlanMutationV2, Error> {
        let user_id = command.user_id();
        let now = command.now();
        let kind = command.kind();
        if user_id <= 0 || now < 0 {
            return Err(CreditErrorV2::Invalid("plan identity or time").into());
        }
        // Validate the actor/intent even when the command will be a no-op.
        if let Some(a) = &audit {
            if a.operation().kind() != kind
                || a.operation().target() != &(OperationTarget::UserPlan { user_id, id: None })
                || a.operation().revision().is_some()
                || a.operation().occurred_at() != now
            {
                return Err(PersistenceError::ParamInvalid(Some(
                    "plan audit intent mismatch".into(),
                ))
                .into());
            }
        }
        let backend = database.backend();
        let ids = database.id_generator().clone();
        database.run_domain_error(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            db_execute!(connection as conn,no_models,write_transaction(Error),async move|conn|{
                let user_sql=if backend==DatabaseBackendKind::Postgres{"SELECT id,username,nickname,role,is_enabled,revision,created_at,updated_at FROM users WHERE id=$1 FOR UPDATE"}else{"SELECT id,username,nickname,role,is_enabled,revision,created_at,updated_at FROM users WHERE id=$1"};
                let owner=diesel_async::RunQueryDsl::get_result::<crate::user::UserRootRow>(diesel::sql_query(user_sql).bind::<BigInt,_>(user_id),&mut *conn).await.optional()?.ok_or(Error::UserNotFound(user_id))?;
                let user_enabled=owner.is_enabled;
                if now<owner.updated_at {return Err(CreditErrorV2::Invalid("plan time precedes User").into());}
                let wallet=load_locked_wallet!(conn,backend,user_id);
                let prior=load_locked_plan!(conn,backend,user_id);
                let (transition,current)=match &command {
                    Command::Save(input)=>{
                        let target=CreditPlanVersionV2::try_new(ids.generate_id(),user_id,input.rules.clone(),now)?;
                        if let Some(existing)=&prior {
                            let expected=input.expected_revision.ok_or(CreditErrorV2::Conflict)?;
                            if input.initial_enabled.is_some(){return Err(CreditErrorV2::Invalid("save must preserve the switch").into());}
                            (existing.plan.edit_rules(&existing.version,target,expected,user_enabled,now)?,existing.version.clone())
                        }else{
                            if input.expected_revision.is_some(){return Err(CreditErrorV2::Conflict.into());}
                            let enabled=input.initial_enabled.ok_or(CreditErrorV2::Invalid("initial switch required"))?;
                            (CreditPlanStateV2::create(target.clone(),enabled,user_enabled,now)?,target)
                        }
                    },
                    Command::Toggle(input)=>{
                        let existing=prior.as_ref().ok_or(Error::PlanNotFound(user_id))?;
                        if existing.version.rules().timezone()!=input.server_timezone {return Err(CreditErrorV2::Invalid("synchronize server timezone first").into());}
                        (existing.plan.set_enabled(&existing.version,input.expected_revision,input.enabled,user_enabled,now)?,existing.version.clone())
                    }
                };
                let mut result=apply_transition!(conn,ids,prior.as_ref().map(|p|&p.plan),current,wallet,transition);
                if let Some(intent)=audit {
                    let operation=intent.operation();
                    let bound=DatabaseMutationAudit::new(AuditedOperation::new(operation.id(),operation.actor().clone(),kind,operation.target().clone(),AuditSummary::Plan{is_enabled:result.snapshot.plan.enabled()},now,Some(result.snapshot.plan.revision()),operation.links().clone()).map_err(|_|PersistenceError::ParamInvalid(Some("actual plan audit mismatch".into())))?).map_err(|_|PersistenceError::ParamInvalid(Some("actual plan audit mismatch".into())))?;
                    if result.changed {append_mutation_audit!(conn,MutationAudit::Required(bound.clone()));result.committed_audit=Some(bound);}
                }
                Ok(result)
            })
        })).await
    }
}
