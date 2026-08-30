use super::*;

#[test]
fn provider_rule_without_provider_id_is_invalid() {
    let err = map_rule_inputs(
        crate::test_support::test_id_generator(),
        1,
        &[ApiKeyAclRuleInput {
            id: None,
            effect: Action::Allow,
            scope: RuleScope::Provider,
            provider_id: None,
            model_id: None,
            logical_model_id: None,
            priority: 0,
            is_enabled: None,
            description: None,
        }],
        1,
    )
    .expect_err("provider rule should require provider_id");

    assert!(matches!(err, PersistenceError::ParamInvalid(_)));
}

#[test]
fn model_rule_without_model_id_is_invalid() {
    let err = map_rule_inputs(
        crate::test_support::test_id_generator(),
        1,
        &[ApiKeyAclRuleInput {
            id: None,
            effect: Action::Deny,
            scope: RuleScope::Model,
            provider_id: Some(1),
            model_id: None,
            logical_model_id: None,
            priority: 10,
            is_enabled: Some(false),
            description: None,
        }],
        1,
    )
    .expect_err("model rule should require model_id");

    assert!(matches!(err, PersistenceError::ParamInvalid(_)));
}

#[test]
fn provider_rule_with_model_id_is_invalid() {
    let err = map_rule_inputs(
        crate::test_support::test_id_generator(),
        1,
        &[ApiKeyAclRuleInput {
            id: None,
            effect: Action::Allow,
            scope: RuleScope::Provider,
            provider_id: Some(1),
            model_id: Some(99),
            logical_model_id: None,
            priority: 1,
            is_enabled: Some(true),
            description: None,
        }],
        1,
    )
    .expect_err("provider rule must not carry model_id");

    assert!(matches!(err, PersistenceError::ParamInvalid(_)));
}
