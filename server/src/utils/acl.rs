use crate::schema::enum_def::{Action, RuleScope};
use crate::service::cache::types::CacheApiKeyAclRule;

pub struct AclEvaluator;

#[derive(Debug, Clone, PartialEq)]
pub enum AclDecisionOrigin {
    Rule { rule_id: i64, scope: RuleScope },
    Default,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AclDecision {
    pub effect: Action,
    pub origin: AclDecisionOrigin,
}

impl AclDecision {
    pub fn is_allowed(&self) -> bool {
        self.effect == Action::Allow
    }

    pub fn denial_reason(&self, label: &str) -> Option<String> {
        if self.is_allowed() {
            return None;
        }
        Some(match &self.origin {
            AclDecisionOrigin::Rule { rule_id, scope } => format!(
                "request denied by ACL rule (ID: {rule_id}, ApiKey: '{label}', Scope: {scope:?}, Type: {:?})",
                self.effect
            ),
            AclDecisionOrigin::Default => {
                format!("request denied by default api key ACL action from '{label}'")
            }
        })
    }
}

impl AclEvaluator {
    pub fn evaluate(
        &self,
        label: &str,
        default_action: &Action,
        rules: &[CacheApiKeyAclRule],
        provider_id: i64,
        model_id: i64,
    ) -> AclDecision {
        for rule in rules.iter().filter(|rule| rule.is_enabled) {
            let rule_matches = match rule.scope {
                RuleScope::Model => match rule.model_id {
                    Some(rule_model_id) => rule_model_id == model_id,
                    None => {
                        crate::debug_event!(
                            "acl.rule_misconfigured",
                            rule_id = rule.id,
                            scope = "model",
                            missing = "model_id",
                        );
                        false
                    }
                },
                RuleScope::Provider => match rule.provider_id {
                    Some(rule_provider_id) => rule_provider_id == provider_id,
                    None => {
                        crate::debug_event!(
                            "acl.rule_misconfigured",
                            rule_id = rule.id,
                            scope = "provider",
                            missing = "provider_id",
                        );
                        false
                    }
                },
            };

            if !rule_matches {
                continue;
            }

            match rule.effect {
                Action::Allow => {
                    return AclDecision {
                        effect: Action::Allow,
                        origin: AclDecisionOrigin::Rule {
                            rule_id: rule.id,
                            scope: rule.scope.clone(),
                        },
                    };
                }
                Action::Deny => {
                    crate::debug_event!(
                        "acl.request_denied",
                        rule_id = rule.id,
                        scope = format!("{:?}", rule.scope),
                        api_key_label = label,
                        provider_id = provider_id,
                        model_id = model_id,
                    );
                    return AclDecision {
                        effect: Action::Deny,
                        origin: AclDecisionOrigin::Rule {
                            rule_id: rule.id,
                            scope: rule.scope.clone(),
                        },
                    };
                }
            }
        }

        match default_action {
            Action::Allow => AclDecision {
                effect: Action::Allow,
                origin: AclDecisionOrigin::Default,
            },
            Action::Deny => {
                crate::debug_event!(
                    "acl.default_deny",
                    api_key_label = label,
                    provider_id = provider_id,
                    model_id = model_id,
                );
                AclDecision {
                    effect: Action::Deny,
                    origin: AclDecisionOrigin::Default,
                }
            }
        }
    }
}

pub static ACL_EVALUATOR: AclEvaluator = AclEvaluator;

#[cfg(test)]
mod tests {
    use super::{AclDecisionOrigin, AclEvaluator};
    use crate::schema::enum_def::{Action, RuleScope};
    use crate::service::cache::types::CacheApiKeyAclRule;

    fn rule(
        id: i64,
        effect: Action,
        scope: RuleScope,
        provider_id: Option<i64>,
        model_id: Option<i64>,
        priority: i32,
        is_enabled: bool,
    ) -> CacheApiKeyAclRule {
        CacheApiKeyAclRule {
            id,
            effect,
            priority,
            scope,
            provider_id,
            model_id,
            is_enabled,
            description: None,
        }
    }

    #[test]
    fn disabled_rules_do_not_participate_in_authorization() {
        let evaluator = AclEvaluator;
        let rules = vec![
            rule(
                1,
                Action::Deny,
                RuleScope::Model,
                Some(1),
                Some(11),
                1,
                false,
            ),
            rule(
                2,
                Action::Allow,
                RuleScope::Model,
                Some(1),
                Some(11),
                2,
                true,
            ),
        ];

        let result = evaluator.evaluate("test", &Action::Deny, &rules, 1, 11);

        assert!(result.is_allowed());
        assert_eq!(result.effect, Action::Allow);
        assert_eq!(
            result.origin,
            AclDecisionOrigin::Rule {
                rule_id: 2,
                scope: RuleScope::Model,
            }
        );
    }

    #[test]
    fn provider_rule_applies_to_all_models_under_that_provider() {
        let evaluator = AclEvaluator;
        let rules = vec![rule(
            1,
            Action::Deny,
            RuleScope::Provider,
            Some(1),
            None,
            1,
            true,
        )];

        let result = evaluator.evaluate("test", &Action::Allow, &rules, 1, 999);

        assert!(!result.is_allowed());
        assert_eq!(result.effect, Action::Deny);
        assert_eq!(
            result.origin,
            AclDecisionOrigin::Rule {
                rule_id: 1,
                scope: RuleScope::Provider,
            }
        );
        assert!(
            result
                .denial_reason("test")
                .is_some_and(|reason| reason.contains("ID: 1"))
        );
    }

    #[test]
    fn model_rule_overrides_default_for_matching_model_only() {
        let evaluator = AclEvaluator;
        let rules = vec![rule(
            1,
            Action::Allow,
            RuleScope::Model,
            Some(1),
            Some(11),
            1,
            true,
        )];

        let matching = evaluator.evaluate("test", &Action::Deny, &rules, 1, 11);
        assert!(matching.is_allowed());
        assert_eq!(
            matching.origin,
            AclDecisionOrigin::Rule {
                rule_id: 1,
                scope: RuleScope::Model,
            }
        );

        let fallback = evaluator.evaluate("test", &Action::Deny, &rules, 1, 12);
        assert!(!fallback.is_allowed());
        assert_eq!(fallback.origin, AclDecisionOrigin::Default);
    }

    #[test]
    fn invalid_scoped_ids_do_not_match_and_fall_back_to_default() {
        let evaluator = AclEvaluator;
        let rules = vec![
            rule(
                1,
                Action::Allow,
                RuleScope::Provider,
                Some(9),
                Some(11),
                1,
                true,
            ),
            rule(2, Action::Allow, RuleScope::Model, Some(1), None, 2, true),
        ];

        let result = evaluator.evaluate("test", &Action::Deny, &rules, 1, 11);

        assert!(!result.is_allowed());
        assert_eq!(result.origin, AclDecisionOrigin::Default);
        assert_eq!(
            result.denial_reason("test").as_deref(),
            Some("request denied by default api key ACL action from 'test'")
        );
    }

    #[test]
    fn unmatched_rules_preserve_typed_default_allow() {
        let evaluator = AclEvaluator;
        let rules = vec![rule(
            1,
            Action::Deny,
            RuleScope::Provider,
            Some(99),
            None,
            1,
            true,
        )];

        let result = evaluator.evaluate("test", &Action::Allow, &rules, 1, 11);

        assert!(result.is_allowed());
        assert_eq!(result.effect, Action::Allow);
        assert_eq!(result.origin, AclDecisionOrigin::Default);
        assert_eq!(result.denial_reason("test"), None);
    }
}
