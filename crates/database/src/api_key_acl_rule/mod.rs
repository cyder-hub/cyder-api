use super::DbResult;
use super::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use crate::error::PersistenceError;
use cyder_domain::api_key::{ApiKeyAclRule, ApiKeyAclRuleInput, validate_acl_rule_input};
use cyder_domain::enums::{Action, RuleScope};
use diesel::prelude::*;

#[derive(Debug)]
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

macro_rules! acl_rows {
    ($module:ident, $schema:ident) => {
        pub(crate) mod $module {
            use super::*;
            use crate::$schema::api_key_acl_rule;

            #[derive(Queryable, Selectable, Identifiable)]
            #[diesel(table_name = api_key_acl_rule)]
            pub(crate) struct ApiKeyAclRuleDb {
                id: i64,
                api_key_id: i64,
                #[diesel(deserialize_as = crate::schema::db_enum::DbAction)]
                effect: Action,
                #[diesel(deserialize_as = crate::schema::db_enum::DbRuleScope)]
                scope: RuleScope,
                provider_id: Option<i64>,
                model_id: Option<i64>,
                logical_model_id: Option<i64>,
                priority: i32,
                is_enabled: bool,
                description: Option<String>,
                created_at: i64,
                updated_at: i64,
                deleted_at: Option<i64>,
            }

            #[derive(Insertable)]
            #[diesel(table_name = api_key_acl_rule)]
            pub(crate) struct NewApiKeyAclRuleDb {
                id: i64,
                api_key_id: i64,
                #[diesel(serialize_as = crate::schema::db_enum::DbAction)]
                effect: Action,
                #[diesel(serialize_as = crate::schema::db_enum::DbRuleScope)]
                scope: RuleScope,
                provider_id: Option<i64>,
                model_id: Option<i64>,
                logical_model_id: Option<i64>,
                priority: i32,
                is_enabled: bool,
                description: Option<String>,
                created_at: i64,
                updated_at: i64,
                deleted_at: Option<i64>,
            }

            impl ApiKeyAclRuleDb {
                pub(crate) fn from_db(self) -> ApiKeyAclRule {
                    ApiKeyAclRule {
                        id: self.id,
                        api_key_id: self.api_key_id,
                        effect: self.effect,
                        scope: self.scope,
                        provider_id: self.provider_id,
                        model_id: self.model_id,
                        logical_model_id: self.logical_model_id,
                        priority: self.priority,
                        is_enabled: self.is_enabled,
                        description: self.description,
                        created_at: self.created_at,
                        updated_at: self.updated_at,
                        deleted_at: self.deleted_at,
                    }
                }
            }

            impl NewApiKeyAclRuleDb {
                pub(crate) fn to_db(value: &NewApiKeyAclRule) -> Self {
                    Self {
                        id: value.id,
                        api_key_id: value.api_key_id,
                        effect: value.effect.clone(),
                        scope: value.scope.clone(),
                        provider_id: value.provider_id,
                        model_id: value.model_id,
                        logical_model_id: value.logical_model_id,
                        priority: value.priority,
                        is_enabled: value.is_enabled,
                        description: value.description.clone(),
                        created_at: value.created_at,
                        updated_at: value.updated_at,
                        deleted_at: value.deleted_at,
                    }
                }
            }
        }
    };
}

acl_rows!(_postgres_model, _postgres_schema);
acl_rows!(_sqlite_model, _sqlite_schema);

pub(crate) fn map_rule_inputs(
    id_generator: &cyder_domain::id::IdGenerator,
    api_key_id_value: i64,
    rules: &[ApiKeyAclRuleInput],
    now: i64,
) -> DbResult<Vec<NewApiKeyAclRule>> {
    let mut mapped = Vec::with_capacity(rules.len());

    for rule in rules {
        validate_acl_rule_input(rule)
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        mapped.push(NewApiKeyAclRule {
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
        });
    }

    Ok(mapped)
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
                        let query = api_key_acl_rule::table
                            .filter(
                                api_key_acl_rule::dsl::api_key_id
                                    .eq(api_key_id_value)
                                    .and(api_key_acl_rule::dsl::deleted_at.is_null()),
                            )
                            .order((
                                api_key_acl_rule::dsl::priority.asc(),
                                api_key_acl_rule::dsl::created_at.asc(),
                                api_key_acl_rule::dsl::id.asc(),
                            ))
                            .select(ApiKeyAclRuleDb::as_select());
                        let rows: Vec<ApiKeyAclRuleDb> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to load api key ACL rules for {}: {}",
                                        api_key_id_value, error
                                    )))
                                })?;

                        Ok(rows.into_iter().map(ApiKeyAclRuleDb::from_db).collect())
                    })
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests;
