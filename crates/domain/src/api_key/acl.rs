use serde::{Deserialize, Serialize};

use crate::enums::{Action, RuleScope};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApiKeyAclRule {
    #[serde(skip_serializing, default)]
    pub id: i64,
    #[serde(skip_serializing, default)]
    pub api_key_id: i64,
    pub effect: Action,
    #[serde(rename = "target_kind")]
    pub scope: RuleScope,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub logical_model_id: Option<i64>,
    #[serde(rename = "rule_order")]
    pub priority: i32,
    pub is_enabled: bool,
    #[serde(rename = "note")]
    pub description: Option<String>,
    #[serde(skip_serializing, default)]
    pub created_at: i64,
    #[serde(skip_serializing, default)]
    pub updated_at: i64,
    #[serde(skip_serializing, default)]
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKeyAclRuleInput {
    #[serde(default, skip_serializing)]
    pub id: Option<i64>,
    pub effect: Action,
    #[serde(rename = "target_kind")]
    pub scope: RuleScope,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub logical_model_id: Option<i64>,
    #[serde(rename = "rule_order")]
    pub priority: i32,
    pub is_enabled: Option<bool>,
    #[serde(rename = "note")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ApiKeyAclValidationError {
    #[error("provider-scoped ACL rule requires provider_id")]
    ProviderIdRequired,
    #[error("provider-scoped ACL rule must not set model_id")]
    ProviderRuleHasModel,
    #[error("provider-scoped ACL rule must not set logical_model_id")]
    ProviderRuleHasLogicalModel,
    #[error("model-scoped ACL rule requires model_id")]
    ModelIdRequired,
    #[error("model-scoped ACL rule must not set logical_model_id")]
    ModelRuleHasLogicalModel,
    #[error("logical-model-scoped ACL rule requires logical_model_id")]
    LogicalModelIdRequired,
    #[error("logical-model-scoped ACL rule must not set provider_id")]
    LogicalModelRuleHasProvider,
    #[error("logical-model-scoped ACL rule must not set model_id")]
    LogicalModelRuleHasModel,
}

pub fn validate_acl_rule_input(rule: &ApiKeyAclRuleInput) -> Result<(), ApiKeyAclValidationError> {
    match rule.scope {
        RuleScope::Provider if rule.provider_id.is_none() => {
            Err(ApiKeyAclValidationError::ProviderIdRequired)
        }
        RuleScope::Provider if rule.model_id.is_some() => {
            Err(ApiKeyAclValidationError::ProviderRuleHasModel)
        }
        RuleScope::Provider if rule.logical_model_id.is_some() => {
            Err(ApiKeyAclValidationError::ProviderRuleHasLogicalModel)
        }
        RuleScope::Model if rule.model_id.is_none() => {
            Err(ApiKeyAclValidationError::ModelIdRequired)
        }
        RuleScope::Model if rule.logical_model_id.is_some() => {
            Err(ApiKeyAclValidationError::ModelRuleHasLogicalModel)
        }
        RuleScope::LogicalModel if rule.logical_model_id.is_none() => {
            Err(ApiKeyAclValidationError::LogicalModelIdRequired)
        }
        RuleScope::LogicalModel if rule.provider_id.is_some() => {
            Err(ApiKeyAclValidationError::LogicalModelRuleHasProvider)
        }
        RuleScope::LogicalModel if rule.model_id.is_some() => {
            Err(ApiKeyAclValidationError::LogicalModelRuleHasModel)
        }
        RuleScope::Provider | RuleScope::Model | RuleScope::LogicalModel => Ok(()),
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
            logical_model_id: None,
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

        let logical_rule = ApiKeyAclRuleInput {
            scope: RuleScope::LogicalModel,
            provider_id: None,
            model_id: None,
            logical_model_id: Some(3),
            ..model_rule
        };
        assert!(validate_acl_rule_input(&logical_rule).is_ok());
    }

    #[test]
    fn acl_scope_identity_fields_are_mutually_exclusive() {
        let base = ApiKeyAclRuleInput {
            id: None,
            effect: Action::Allow,
            scope: RuleScope::LogicalModel,
            provider_id: None,
            model_id: None,
            logical_model_id: Some(3),
            priority: 0,
            is_enabled: Some(true),
            description: None,
        };
        assert!(validate_acl_rule_input(&base).is_ok());
        assert_eq!(
            validate_acl_rule_input(&ApiKeyAclRuleInput {
                provider_id: Some(1),
                ..base.clone()
            }),
            Err(ApiKeyAclValidationError::LogicalModelRuleHasProvider)
        );
        assert_eq!(
            validate_acl_rule_input(&ApiKeyAclRuleInput {
                model_id: Some(2),
                ..base.clone()
            }),
            Err(ApiKeyAclValidationError::LogicalModelRuleHasModel)
        );
        assert_eq!(
            validate_acl_rule_input(&ApiKeyAclRuleInput {
                scope: RuleScope::Provider,
                provider_id: Some(1),
                logical_model_id: Some(3),
                ..base.clone()
            }),
            Err(ApiKeyAclValidationError::ProviderRuleHasLogicalModel)
        );
        assert_eq!(
            validate_acl_rule_input(&ApiKeyAclRuleInput {
                scope: RuleScope::Model,
                model_id: Some(2),
                logical_model_id: Some(3),
                ..base
            }),
            Err(ApiKeyAclValidationError::ModelRuleHasLogicalModel)
        );
    }
}
