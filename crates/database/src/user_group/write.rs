use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::operation_audit::{AuditSummary, OperationId, OperationKind, OperationTarget};
use std::collections::BTreeSet;

use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};

use super::*;

macro_rules! policy_in_transaction {
    ($conn:expr) => {{
        lock_policy!($conn);
        diesel_async::RunQueryDsl::get_result::<PolicyRow>(
            diesel::sql_query("SELECT default_group_id,access_revision,updated_at FROM user_model_access_policy WHERE id=1"),
            &mut *$conn,
        ).await?.decode()?
    }};
}

macro_rules! publish_policy {
    ($conn:expr, $policy:expr, $default_id:expr, $now:expr) => {{
        let policy: UserModelAccessPolicy = $policy;
        let next = policy.access_revision.checked_add(1).ok_or(UserGroupRepositoryError::Inconsistent)?;
        let updated_at = $now.max(policy.updated_at);
        let changed = diesel_async::RunQueryDsl::execute(
            diesel::sql_query("UPDATE user_model_access_policy SET default_group_id=$1,access_revision=$2,updated_at=$3 WHERE id=1 AND access_revision=$4")
                .bind::<Nullable<BigInt>,_>($default_id)
                .bind::<BigInt,_>(next)
                .bind::<BigInt,_>(updated_at)
                .bind::<BigInt,_>(policy.access_revision),
            &mut *$conn,
        ).await?;
        if changed != 1 { return Err(UserGroupRepositoryError::AccessRevisionConflict); }
        UserModelAccessPolicy { default_group_id: $default_id, access_revision: next, updated_at }
    }};
}

macro_rules! check_targets {
    ($conn:expr, $rules:expr) => {{
        for rule in $rules {
            let (table, id) = match rule.target {
                GroupRuleTarget::Provider(id) => ("provider", id),
                GroupRuleTarget::Model(id) => ("model", id),
                GroupRuleTarget::LogicalModel(id) => ("logical_model", id),
            };
            let count = diesel_async::RunQueryDsl::get_result::<CountRow>(
                diesel::sql_query(format!(
                    "SELECT COUNT(*) AS value FROM {table} WHERE id=$1 AND deleted_at IS NULL"
                ))
                .bind::<BigInt, _>(id),
                &mut *$conn,
            )
            .await?
            .value;
            if count != 1 {
                return Err(UserGroupRepositoryError::TargetNotFound(rule.target));
            }
        }
    }};
}

macro_rules! insert_rules {
    ($conn:expr, $group_id:expr, $rules:expr, $ids:expr) => {{
        for (rule_id, rule) in $ids.iter().zip($rules.iter()) {
            let (kind, provider_id, model_id, logical_model_id) = match rule.target {
                GroupRuleTarget::Provider(id) => ("PROVIDER", Some(id), None, None),
                GroupRuleTarget::Model(id) => ("MODEL", None, Some(id), None),
                GroupRuleTarget::LogicalModel(id) => ("LOGICAL_MODEL", None, None, Some(id)),
            };
            diesel_async::RunQueryDsl::execute(
                diesel::sql_query("INSERT INTO user_group_model_rule(id,group_id,effect,target_kind,provider_id,model_id,logical_model_id) VALUES($1,$2,$3,$4,$5,$6,$7)")
                    .bind::<BigInt,_>(*rule_id)
                    .bind::<BigInt,_>($group_id)
                    .bind::<Text,_>(rule.effect.as_str())
                    .bind::<Text,_>(kind)
                    .bind::<Nullable<BigInt>,_>(provider_id)
                    .bind::<Nullable<BigInt>,_>(model_id)
                    .bind::<Nullable<BigInt>,_>(logical_model_id),
                &mut *$conn,
            ).await?;
        }
    }};
}

impl UserGroupRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn create(
        database: &DatabaseRuntime,
        draft: GroupDraft,
        now_ms: i64,
    ) -> Result<UserGroup, UserGroupRepositoryError> {
        Self::create_with_audit(
            database,
            database.id_generator().generate_id(),
            draft,
            now_ms,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn create_audited(
        database: &DatabaseRuntime,
        group_id: i64,
        draft: GroupDraft,
        now_ms: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<UserGroup, UserGroupRepositoryError> {
        Self::create_with_audit(
            database,
            group_id,
            draft,
            now_ms,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn create_with_audit(
        database: &DatabaseRuntime,
        group_id: i64,
        draft: GroupDraft,
        now_ms: i64,
        audit: MutationAudit,
    ) -> Result<UserGroup, UserGroupRepositoryError> {
        let group = validate_draft(group_id, draft, 0, now_ms, now_ms)?;
        let rule_ids = group
            .rules
            .iter()
            .map(|_| database.id_generator().generate_id())
            .collect::<Vec<_>>();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserGroupRepositoryError), async move |conn| {
                let policy = policy_in_transaction!(conn);
                check_targets!(conn, &group.rules);
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("INSERT INTO user_group(id,name,description,default_action,is_enabled,revision,created_at,updated_at,deleted_at) VALUES($1,$2,$3,$4,$5,0,$6,$6,NULL)")
                        .bind::<BigInt,_>(group.state.id)
                        .bind::<Text,_>(&group.state.name)
                        .bind::<Nullable<Text>,_>(&group.state.description)
                        .bind::<Text,_>(group.state.default_action.as_str())
                        .bind::<Bool,_>(group.state.is_enabled)
                        .bind::<BigInt,_>(now_ms),
                    &mut *conn,
                ).await.map_err(map_group_insert_error)?;
                insert_rules!(conn, group_id, &group.rules, rule_ids);
                publish_policy!(conn, policy, policy.default_group_id, now_ms);

                audit.require(OperationKind::UserGroupCreate, OperationTarget::UserGroup { id: group_id }, Some(group.state.revision))?;
                audit.require_summary(&AuditSummary::Group { member_count: 0, rule_count: u32::try_from(group.rules.len()).map_err(|_| UserGroupRepositoryError::Inconsistent)? })?;
                append_mutation_audit!(conn, audit);
                Ok(group)
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update(
        database: &DatabaseRuntime,
        group_id: i64,
        expected_revision: i64,
        draft: GroupDraft,
        now_ms: i64,
    ) -> Result<UserGroup, UserGroupRepositoryError> {
        Self::update_with_audit(
            database,
            group_id,
            expected_revision,
            draft,
            now_ms,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn update_audited(
        database: &DatabaseRuntime,
        group_id: i64,
        expected_revision: i64,
        draft: GroupDraft,
        now_ms: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<UserGroup, UserGroupRepositoryError> {
        Self::update_with_audit(
            database,
            group_id,
            expected_revision,
            draft,
            now_ms,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn update_with_audit(
        database: &DatabaseRuntime,
        group_id: i64,
        expected_revision: i64,
        draft: GroupDraft,
        now_ms: i64,
        audit: MutationAudit,
    ) -> Result<UserGroup, UserGroupRepositoryError> {
        if group_id <= 0 || expected_revision < 0 || now_ms < 0 {
            return Err(UserGroupError::InvalidState.into());
        }
        let rule_ids = draft
            .rules
            .iter()
            .map(|_| database.id_generator().generate_id())
            .collect::<Vec<_>>();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserGroupRepositoryError), async move |conn| {
                let policy = policy_in_transaction!(conn);
                let old = diesel_async::RunQueryDsl::get_result::<GroupRow>(
                    diesel::sql_query(format!("{GROUP_SELECT} WHERE id=$1 AND deleted_at IS NULL"))
                        .bind::<BigInt,_>(group_id),
                    &mut *conn,
                ).await.optional()?.ok_or(UserGroupRepositoryError::GroupNotFound(group_id))?.decode()?;
                if old.revision != expected_revision { return Err(UserGroupRepositoryError::GroupRevisionConflict); }
                let next_revision = old.revision.checked_add(1).ok_or(UserGroupRepositoryError::Inconsistent)?;
                let group = validate_draft(group_id, draft, next_revision, old.created_at, now_ms.max(old.updated_at))?;
                check_targets!(conn, &group.rules);
                let changed = diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE user_group SET name=$1,description=$2,default_action=$3,is_enabled=$4,revision=$5,updated_at=$6 WHERE id=$7 AND revision=$8 AND deleted_at IS NULL")
                        .bind::<Text,_>(&group.state.name)
                        .bind::<Nullable<Text>,_>(&group.state.description)
                        .bind::<Text,_>(group.state.default_action.as_str())
                        .bind::<Bool,_>(group.state.is_enabled)
                        .bind::<BigInt,_>(next_revision)
                        .bind::<BigInt,_>(group.state.updated_at)
                        .bind::<BigInt,_>(group_id)
                        .bind::<BigInt,_>(expected_revision),
                    &mut *conn,
                ).await.map_err(map_group_insert_error)?;
                if changed != 1 { return Err(UserGroupRepositoryError::GroupRevisionConflict); }
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("DELETE FROM user_group_model_rule WHERE group_id=$1")
                        .bind::<BigInt,_>(group_id),
                    &mut *conn,
                ).await?;
                insert_rules!(conn, group_id, &group.rules, rule_ids);
                let default_group_id = if group.state.is_active() { policy.default_group_id } else { policy.default_group_id.filter(|id| *id != group_id) };
                publish_policy!(conn, policy, default_group_id, now_ms);

                audit.require(OperationKind::UserGroupUpdate, OperationTarget::UserGroup { id: group_id }, Some(group.state.revision))?;
                audit.require_summary(&AuditSummary::Group { member_count: 0, rule_count: u32::try_from(group.rules.len()).map_err(|_| UserGroupRepositoryError::Inconsistent)? })?;
                append_mutation_audit!(conn, audit);
                Ok(group)
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn delete(
        database: &DatabaseRuntime,
        group_id: i64,
        expected_revision: i64,
        now_ms: i64,
    ) -> Result<UserGroupState, UserGroupRepositoryError> {
        Self::delete_with_audit(
            database,
            group_id,
            expected_revision,
            now_ms,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn delete_audited(
        database: &DatabaseRuntime,
        group_id: i64,
        expected_revision: i64,
        now_ms: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<UserGroupState, UserGroupRepositoryError> {
        Self::delete_with_audit(
            database,
            group_id,
            expected_revision,
            now_ms,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn delete_with_audit(
        database: &DatabaseRuntime,
        group_id: i64,
        expected_revision: i64,
        now_ms: i64,
        audit: MutationAudit,
    ) -> Result<UserGroupState, UserGroupRepositoryError> {
        if group_id <= 0 || expected_revision < 0 || now_ms < 0 {
            return Err(UserGroupError::InvalidState.into());
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserGroupRepositoryError), async move |conn| {
                let policy = policy_in_transaction!(conn);
                let row = diesel_async::RunQueryDsl::get_result::<GroupRow>(
                    diesel::sql_query(format!("{GROUP_SELECT} WHERE id=$1 AND deleted_at IS NULL"))
                        .bind::<BigInt,_>(group_id),
                    &mut *conn,
                ).await.optional()?.ok_or(UserGroupRepositoryError::GroupNotFound(group_id))?;
                let mut state = row.decode()?;
                if state.revision != expected_revision { return Err(UserGroupRepositoryError::GroupRevisionConflict); }
                state.revision = state.revision.checked_add(1).ok_or(UserGroupRepositoryError::Inconsistent)?;
                state.updated_at = now_ms.max(state.updated_at);
                state.deleted_at = Some(state.updated_at);
                let changed = diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE user_group SET revision=$1,updated_at=$2,deleted_at=$2 WHERE id=$3 AND revision=$4 AND deleted_at IS NULL")
                        .bind::<BigInt,_>(state.revision)
                        .bind::<BigInt,_>(state.updated_at)
                        .bind::<BigInt,_>(group_id)
                        .bind::<BigInt,_>(expected_revision),
                    &mut *conn,
                ).await?;
                if changed != 1 { return Err(UserGroupRepositoryError::GroupRevisionConflict); }
                let default_group_id = policy.default_group_id.filter(|id| *id != group_id);
                publish_policy!(conn, policy, default_group_id, now_ms);

                audit.require(OperationKind::UserGroupDelete, OperationTarget::UserGroup { id: group_id }, Some(state.revision))?;
                audit.require_summary(&AuditSummary::Group { member_count: 0, rule_count: 0 })?;
                append_mutation_audit!(conn, audit);
                Ok(state)
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_default(
        database: &DatabaseRuntime,
        expected_access_revision: i64,
        group_id: Option<i64>,
        now_ms: i64,
    ) -> Result<UserModelAccessPolicy, UserGroupRepositoryError> {
        Self::set_default_with_audit(
            database,
            expected_access_revision,
            group_id,
            now_ms,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn set_default_audited(
        database: &DatabaseRuntime,
        expected_access_revision: i64,
        group_id: Option<i64>,
        now_ms: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<UserModelAccessPolicy, UserGroupRepositoryError> {
        Self::set_default_with_audit(
            database,
            expected_access_revision,
            group_id,
            now_ms,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn set_default_with_audit(
        database: &DatabaseRuntime,
        expected_access_revision: i64,
        group_id: Option<i64>,
        now_ms: i64,
        audit: MutationAudit,
    ) -> Result<UserModelAccessPolicy, UserGroupRepositoryError> {
        if expected_access_revision < 0 || now_ms < 0 || group_id.is_some_and(|id| id <= 0) {
            return Err(UserGroupError::InvalidState.into());
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserGroupRepositoryError), async move |conn| {
                let policy = policy_in_transaction!(conn);
                if policy.access_revision != expected_access_revision { return Err(UserGroupRepositoryError::AccessRevisionConflict); }
                if let Some(group_id) = group_id {
                    let valid = diesel_async::RunQueryDsl::get_result::<CountRow>(
                        diesel::sql_query("SELECT COUNT(*) AS value FROM user_group WHERE id=$1 AND is_enabled=TRUE AND deleted_at IS NULL")
                            .bind::<BigInt,_>(group_id),
                        &mut *conn,
                    ).await?.value;
                    if valid != 1 { return Err(UserGroupRepositoryError::InvalidDefaultGroup); }
                }
                let policy = publish_policy!(conn, policy, group_id, now_ms);

                audit.require(OperationKind::DefaultGroupSet, OperationTarget::GroupPolicy {}, Some(policy.access_revision))?;
                audit.require_summary(&AuditSummary::GroupPolicy { default_group_id: group_id.map(OperationId::new).transpose().map_err(|_| UserGroupRepositoryError::Inconsistent)? })?;
                append_mutation_audit!(conn, audit);
                Ok(policy)
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn replace_members(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_access_revision: i64,
        group_ids: Vec<i64>,
        now_ms: i64,
    ) -> Result<UserMembership, UserGroupRepositoryError> {
        Self::replace_members_with_audit(
            database,
            user_id,
            expected_access_revision,
            group_ids,
            now_ms,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn replace_members_audited(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_access_revision: i64,
        group_ids: Vec<i64>,
        now_ms: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<UserMembership, UserGroupRepositoryError> {
        Self::replace_members_with_audit(
            database,
            user_id,
            expected_access_revision,
            group_ids,
            now_ms,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn replace_members_with_audit(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_access_revision: i64,
        group_ids: Vec<i64>,
        now_ms: i64,
        audit: MutationAudit,
    ) -> Result<UserMembership, UserGroupRepositoryError> {
        if user_id <= 0
            || expected_access_revision < 0
            || now_ms < 0
            || group_ids.iter().any(|id| *id <= 0)
        {
            return Err(UserGroupError::InvalidState.into());
        }
        let group_ids = group_ids
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserGroupRepositoryError), async move |conn| {
                let policy = policy_in_transaction!(conn);
                if policy.access_revision != expected_access_revision { return Err(UserGroupRepositoryError::AccessRevisionConflict); }
                let user_count = diesel_async::RunQueryDsl::get_result::<CountRow>(
                    diesel::sql_query("SELECT COUNT(*) AS value FROM users WHERE id=$1")
                        .bind::<BigInt,_>(user_id),
                    &mut *conn,
                ).await?.value;
                if user_count != 1 { return Err(UserGroupRepositoryError::UserNotFound(user_id)); }
                for group_id in &group_ids {
                    let count = diesel_async::RunQueryDsl::get_result::<CountRow>(
                        diesel::sql_query("SELECT COUNT(*) AS value FROM user_group WHERE id=$1 AND deleted_at IS NULL")
                            .bind::<BigInt,_>(*group_id),
                        &mut *conn,
                    ).await?.value;
                    if count != 1 { return Err(UserGroupRepositoryError::GroupNotFound(*group_id)); }
                }
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("DELETE FROM user_group_member WHERE user_id=$1")
                        .bind::<BigInt,_>(user_id),
                    &mut *conn,
                ).await?;
                for group_id in &group_ids {
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("INSERT INTO user_group_member(user_id,group_id,created_at) VALUES($1,$2,$3)")
                            .bind::<BigInt,_>(user_id)
                            .bind::<BigInt,_>(*group_id)
                            .bind::<BigInt,_>(now_ms),
                        &mut *conn,
                    ).await?;
                }
                let policy = publish_policy!(conn, policy, policy.default_group_id, now_ms);

                audit.require(OperationKind::UserGroupMembersReplace, OperationTarget::User { id: user_id }, Some(policy.access_revision))?;
                audit.require_summary(&AuditSummary::Group { member_count: u32::try_from(group_ids.len()).map_err(|_| UserGroupRepositoryError::Inconsistent)?, rule_count: 0 })?;
                append_mutation_audit!(conn, audit);
                Ok(UserMembership { user_id, group_ids, access_revision: policy.access_revision })
            })
        })).await
    }
}
