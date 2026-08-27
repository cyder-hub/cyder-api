use serde::{Deserialize, Serialize};

use crate::schema::enum_def::{Action, RuleScope};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApiKeyAclRule {
    pub id: i64,
    pub api_key_id: i64,
    pub effect: Action,
    pub scope: RuleScope,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub priority: i32,
    pub is_enabled: bool,
    pub description: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKeyAclRuleInput {
    pub id: Option<i64>,
    pub effect: Action,
    pub scope: RuleScope,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub priority: i32,
    pub is_enabled: Option<bool>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ApiKeyAclValidationError {
    #[error("provider-scoped ACL rule requires provider_id")]
    ProviderIdRequired,
    #[error("provider-scoped ACL rule must not set model_id")]
    ProviderRuleHasModel,
    #[error("model-scoped ACL rule requires model_id")]
    ModelIdRequired,
}

pub fn validate_acl_rule_input(rule: &ApiKeyAclRuleInput) -> Result<(), ApiKeyAclValidationError> {
    match rule.scope {
        RuleScope::Provider if rule.provider_id.is_none() => {
            Err(ApiKeyAclValidationError::ProviderIdRequired)
        }
        RuleScope::Provider if rule.model_id.is_some() => {
            Err(ApiKeyAclValidationError::ProviderRuleHasModel)
        }
        RuleScope::Model if rule.model_id.is_none() => {
            Err(ApiKeyAclValidationError::ModelIdRequired)
        }
        RuleScope::Provider | RuleScope::Model => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acl_shape_is_validated_without_persistence() {
        let provider_rule = ApiKeyAclRuleInput {
            id: None,
            effect: Action::Allow,
            scope: RuleScope::Provider,
            provider_id: None,
            model_id: None,
            priority: 0,
            is_enabled: None,
            description: None,
        };
        assert_eq!(
            validate_acl_rule_input(&provider_rule),
            Err(ApiKeyAclValidationError::ProviderIdRequired)
        );

        let model_rule = ApiKeyAclRuleInput {
            scope: RuleScope::Model,
            provider_id: Some(1),
            model_id: Some(2),
            ..provider_rule
        };
        assert!(validate_acl_rule_input(&model_rule).is_ok());
    }
}
