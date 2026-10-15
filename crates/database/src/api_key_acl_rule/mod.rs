use super::DbResult;
use super::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use crate::error::PersistenceError;
use crate::schema::db_enum::{DbAction, DbRuleScope};
use cyder_domain::api_key::{ApiKeyAclRule, ApiKeyAclRuleInput, validate_acl_rule_input};
use cyder_domain::enums::{Action, RuleScope};

mod _postgres_model {}
mod _sqlite_model {}

#[derive(Debug, Clone)]
pub struct NewApiKeyAclRule {
    pub id: i64,
    pub api_key_id: i64,
    pub effect: Action,
    pub scope: RuleScope,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub logical_model_id: Option<i64>,
    pub priority: i32,
    pub is_enabled: bool,
    pub description: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

pub(crate) fn map_rule_inputs(
    id_generator: &cyder_domain::id::IdGenerator,
    api_key_id_value: i64,
    rules: &[ApiKeyAclRuleInput],
    now: i64,
) -> DbResult<Vec<NewApiKeyAclRule>> {
    rules
        .iter()
        .map(|rule| {
            validate_acl_rule_input(rule)
                .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
            Ok(NewApiKeyAclRule {
                id: rule.id.unwrap_or_else(|| id_generator.generate_id()),
                api_key_id: api_key_id_value,
                effect: rule.effect.clone(),
                scope: rule.scope.clone(),
                provider_id: rule.provider_id,
                model_id: rule.model_id,
                logical_model_id: rule.logical_model_id,
                priority: rule.priority,
                is_enabled: rule.is_enabled.unwrap_or(true),
                description: rule.description.clone(),
                created_at: now,
                updated_at: now,
                deleted_at: None,
            })
        })
        .collect()
}

#[derive(diesel::QueryableByName)]
struct HistoricalKeyRuleRow {
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    version_id: i64,
    #[diesel(sql_type=diesel::sql_types::Integer)]
    rule_order: i32,
    #[diesel(sql_type=diesel::sql_types::Bool)]
    is_enabled: bool,
    #[diesel(sql_type=diesel::sql_types::Text)]
    effect: DbAction,
    #[diesel(sql_type=diesel::sql_types::Text)]
    scope: DbRuleScope,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::BigInt>)]
    provider_id: Option<i64>,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::BigInt>)]
    model_id: Option<i64>,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::BigInt>)]
    logical_model_id: Option<i64>,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::Text>)]
    description: Option<String>,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    created_at: i64,
}

pub struct ApiKeyAclRuleRepository;

impl ApiKeyAclRuleRepository {
    pub async fn list_by_api_key_id(
        database: &DatabaseRuntime,
        api_key_id_value: i64,
    ) -> DbResult<Vec<ApiKeyAclRule>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let rows=diesel_async::RunQueryDsl::load::<HistoricalKeyRuleRow>(diesel::sql_query("SELECT v.id AS version_id,r.rule_order,r.is_enabled,r.effect,r.target_kind AS scope,r.provider_id,r.model_id,r.logical_model_id,r.note AS description,v.created_at FROM api_key k JOIN api_key_version v ON v.id=k.current_version_id JOIN api_key_version_acl_rule r ON r.api_key_version_id=v.id WHERE k.id=$1 AND k.deleted_at IS NULL ORDER BY r.rule_order").bind::<diesel::sql_types::BigInt,_>(api_key_id_value),&mut **conn).await.map(|rows|rows.into_iter().map(|r|(r.version_id,r.rule_order,r.is_enabled,r.effect,r.scope,r.provider_id,r.model_id,r.logical_model_id,r.description,r.created_at)).collect::<Vec<_>>())
                        .map_err(PersistenceError::from)?;
                        Ok(rows
                            .into_iter()
                            .map(
                                |(
                                    version_id,
                                    rule_order,
                                    is_enabled,
                                    effect,
                                    scope,
                                    provider_id,
                                    model_id,
                                    logical_model_id,
                                    description,
                                    created_at,
                                )| ApiKeyAclRule {
                                    id: version_id
                                        .checked_mul(1_000)
                                        .and_then(|value| value.checked_add(i64::from(rule_order)))
                                        .unwrap_or(version_id),
                                    api_key_id: api_key_id_value,
                                    effect: effect.into(),
                                    scope: scope.into(),
                                    provider_id,
                                    model_id,
                                    logical_model_id,
                                    priority: rule_order,
                                    is_enabled,
                                    description,
                                    created_at,
                                    updated_at: created_at,
                                    deleted_at: None,
                                },
                            )
                            .collect())
                    })
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests;
