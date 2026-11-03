//! Instance-owned generation choices. Utility contracts never participate.

use std::collections::BTreeSet;

use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use thiserror::Error;

use super::{ChannelApiId, ChannelType};
use crate::enums::RequestOperation;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, bincode::Encode, bincode::Decode)]
pub struct GenerationApiPolicy {
    default_api: ChannelApiId,
    disabled_apis: BTreeSet<ChannelApiId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Error, Serialize)]
#[serde(tag = "reason", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GenerationApiPolicyError {
    #[error("generation API {api:?} is not defined for this channel")]
    UnknownApi { api: ChannelApiId },
    #[error("API {api:?} is a utility, not a generation API")]
    UtilityApi { api: ChannelApiId },
    #[error("disabled generation API {api:?} is duplicated")]
    DuplicateApi { api: ChannelApiId },
    #[error("default generation API {api:?} is disabled")]
    DefaultDisabled { api: ChannelApiId },
    #[error("all generation APIs are disabled")]
    AllDisabled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GenerationApiPolicySwitch {
    pub policy: GenerationApiPolicy,
    pub cleared_apis: Vec<ChannelApiId>,
    pub default_reset: bool,
    pub issues: Vec<GenerationApiPolicyError>,
}

impl<'de> Deserialize<'de> for GenerationApiPolicy {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            default_api: ChannelApiId,
            disabled_apis: Vec<ChannelApiId>,
        }
        let wire = Wire::deserialize(deserializer)?;
        Self::from_fields(wire.default_api, wire.disabled_apis).map_err(D::Error::custom)
    }
}

impl GenerationApiPolicy {
    pub(crate) fn historical_initial(default_api: ChannelApiId) -> Self {
        Self {
            default_api,
            disabled_apis: BTreeSet::new(),
        }
    }

    fn from_fields(
        default_api: ChannelApiId,
        disabled: impl IntoIterator<Item = ChannelApiId>,
    ) -> Result<Self, GenerationApiPolicyError> {
        let mut disabled_apis = BTreeSet::new();
        for api in disabled {
            if !disabled_apis.insert(api) {
                return Err(GenerationApiPolicyError::DuplicateApi { api });
            }
        }
        Ok(Self {
            default_api,
            disabled_apis,
        })
    }

    pub fn try_new(
        channel: ChannelType,
        default_api: ChannelApiId,
        disabled: impl IntoIterator<Item = ChannelApiId>,
    ) -> Result<Self, GenerationApiPolicyError> {
        let policy = Self::from_fields(default_api, disabled)?;
        policy.validate_for(channel)?;
        Ok(policy)
    }

    pub fn initial(channel: ChannelType) -> Self {
        // The explicit list is a code-owned contract, independent of API slice
        // order. Definitions validate its completeness and initial default.
        Self {
            default_api: channel.generation_api_priority()[0],
            disabled_apis: BTreeSet::new(),
        }
    }

    pub const fn default_api(&self) -> ChannelApiId {
        self.default_api
    }

    pub fn disabled_apis(&self) -> &BTreeSet<ChannelApiId> {
        &self.disabled_apis
    }

    pub fn is_enabled(&self, channel: ChannelType, api: ChannelApiId) -> bool {
        channel.definition().api(api).is_ok_and(|definition| {
            definition.implements_operation(RequestOperation::Conversation)
                && !self.disabled_apis.contains(&api)
        })
    }

    pub fn issues_for(&self, channel: ChannelType) -> Vec<GenerationApiPolicyError> {
        let definition = channel.definition();
        let mut issues = Vec::new();
        let mut check = |api| match definition.api(api) {
            Err(_) => issues.push(GenerationApiPolicyError::UnknownApi { api }),
            Ok(api_definition)
                if !api_definition.implements_operation(RequestOperation::Conversation) =>
            {
                issues.push(GenerationApiPolicyError::UtilityApi { api })
            }
            _ => {}
        };
        check(self.default_api);
        for &api in &self.disabled_apis {
            // Avoid duplicate diagnostics when a bad default is also disabled.
            if api != self.default_api {
                check(api);
            }
        }
        if self.disabled_apis.contains(&self.default_api) {
            issues.push(GenerationApiPolicyError::DefaultDisabled {
                api: self.default_api,
            });
        }
        if definition
            .apis
            .iter()
            .filter(|api| api.implements_operation(RequestOperation::Conversation))
            .all(|api| self.disabled_apis.contains(&api.id))
        {
            issues.push(GenerationApiPolicyError::AllDisabled);
        }
        issues
    }

    pub fn validate_for(&self, channel: ChannelType) -> Result<(), GenerationApiPolicyError> {
        self.issues_for(channel)
            .into_iter()
            .next()
            .map_or(Ok(()), Err)
    }

    pub(crate) fn validate_for_rules(
        &self,
        rules: &super::ChannelRulesDefinition,
    ) -> Result<(), GenerationApiPolicyError> {
        let is_generation = |api: ChannelApiId| {
            rules.api(api).is_ok_and(|definition| {
                definition
                    .operations
                    .contains(&RequestOperation::Conversation)
            })
        };
        if rules.api(self.default_api).is_err() {
            return Err(GenerationApiPolicyError::UnknownApi {
                api: self.default_api,
            });
        }
        if !is_generation(self.default_api) {
            return Err(GenerationApiPolicyError::UtilityApi {
                api: self.default_api,
            });
        }
        for &api in &self.disabled_apis {
            if rules.api(api).is_err() {
                return Err(GenerationApiPolicyError::UnknownApi { api });
            }
            if !is_generation(api) {
                return Err(GenerationApiPolicyError::UtilityApi { api });
            }
        }
        if self.disabled_apis.contains(&self.default_api) {
            return Err(GenerationApiPolicyError::DefaultDisabled {
                api: self.default_api,
            });
        }
        if rules
            .apis()
            .iter()
            .filter(|api| api.operations.contains(&RequestOperation::Conversation))
            .all(|api| self.disabled_apis.contains(&api.api_id))
        {
            return Err(GenerationApiPolicyError::AllDisabled);
        }
        Ok(())
    }

    /// Preserve by request contract, including differently named Chat API IDs.
    /// The preview intentionally retains default/disabled conflicts; saving it
    /// requires explicit administrator correction and normal validation.
    pub fn plan_type_switch(
        &self,
        source: ChannelType,
        target: ChannelType,
    ) -> Result<GenerationApiPolicySwitch, GenerationApiPolicyError> {
        self.validate_for(source)?;
        let old_definition = source.definition();
        let new_definition = target.definition();
        let map = |api| {
            let contract = old_definition.api(api).ok()?.request_contract;
            new_definition
                .apis
                .iter()
                .find(|candidate| {
                    candidate.implements_operation(RequestOperation::Conversation)
                        && candidate.request_contract == contract
                })
                .map(|candidate| candidate.id)
        };
        let mapped_default = map(self.default_api);
        let mut cleared_apis = Vec::new();
        let disabled = self
            .disabled_apis
            .iter()
            .filter_map(|&api| {
                let mapped = map(api);
                if mapped.is_none() {
                    cleared_apis.push(api);
                }
                mapped
            })
            .collect::<Vec<_>>();
        let policy = Self::from_fields(
            mapped_default.unwrap_or_else(|| Self::initial(target).default_api),
            disabled,
        )?;
        let issues = policy.issues_for(target);
        Ok(GenerationApiPolicySwitch {
            policy,
            cleared_apis,
            default_reset: mapped_default.is_none(),
            issues,
        })
    }
}

impl ChannelType {
    pub const fn generation_api_priority(self) -> &'static [ChannelApiId] {
        use ChannelApiId as I;
        match self {
            Self::Openai => &[I::Responses, I::ChatCompletions],
            Self::Gemini => &[I::GenerateContent, I::OpenaiChat],
            Self::Anthropic | Self::AnthropicCompatible => &[I::Messages],
            Self::VertexAi | Self::GeminiCompatible => &[I::GenerateContent],
            Self::OpenaiCompatible | Self::Clinepass => &[I::ChatCompletions],
            Self::ResponsesCompatible => &[I::Responses],
            Self::Deepseek | Self::CommandCode => &[I::ChatCompletions, I::Responses, I::Messages],
            Self::Cliproxyapi => &[
                I::ChatCompletions,
                I::Responses,
                I::Messages,
                I::GenerateContent,
            ],
            Self::Siliconflow => &[I::ChatCompletions, I::Messages],
            Self::Openrouter => &[I::ChatCompletions, I::Responses, I::Messages],
            Self::OpencodeZen | Self::OpencodeGo => &[
                I::ChatCompletions,
                I::Responses,
                I::Messages,
                I::GenerateContent,
            ],
            Self::Xai => &[I::Responses, I::ChatCompletions],
            Self::NewApi => &[
                I::ChatCompletions,
                I::Responses,
                I::Messages,
                I::GenerateContent,
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChannelApiId as I;
    use ChannelType as C;

    #[test]
    fn initial_policy_enables_exactly_generation_apis_in_all_channels() {
        for channel in C::ALL {
            let policy = GenerationApiPolicy::initial(channel);
            assert!(policy.validate_for(channel).is_ok());
            assert!(policy.disabled_apis().is_empty());
            assert_eq!(
                policy.default_api(),
                channel.definition().default_generation_api().unwrap().id
            );
            for api in channel.definition().apis {
                assert_eq!(
                    policy.is_enabled(channel, api.id),
                    api.implements_operation(RequestOperation::Conversation)
                );
            }
        }
    }

    #[test]
    fn unknown_utility_duplicate_default_disabled_and_all_disabled_are_rejected() {
        assert!(matches!(
            GenerationApiPolicy::try_new(C::Openai, I::Messages, []),
            Err(GenerationApiPolicyError::UnknownApi { .. })
        ));
        assert!(matches!(
            GenerationApiPolicy::try_new(C::Openai, I::Embeddings, []),
            Err(GenerationApiPolicyError::UtilityApi { .. })
        ));
        assert!(matches!(
            GenerationApiPolicy::try_new(C::Openai, I::Responses, [I::Embeddings]),
            Err(GenerationApiPolicyError::UtilityApi { .. })
        ));
        assert!(matches!(
            GenerationApiPolicy::try_new(
                C::Openai,
                I::Responses,
                [I::ChatCompletions, I::ChatCompletions]
            ),
            Err(GenerationApiPolicyError::DuplicateApi { .. })
        ));
        assert!(matches!(
            GenerationApiPolicy::try_new(C::Openai, I::Responses, [I::Responses]),
            Err(GenerationApiPolicyError::DefaultDisabled { .. })
        ));
        let all: GenerationApiPolicy = serde_json::from_str(
            r#"{"default_api":"responses","disabled_apis":["responses","chat_completions"]}"#,
        )
        .unwrap();
        assert!(
            all.issues_for(C::Openai)
                .contains(&GenerationApiPolicyError::AllDisabled)
        );
        assert!(serde_json::from_str::<GenerationApiPolicy>(r#"{"default_api":"responses","disabled_apis":["chat_completions","chat_completions"]}"#).is_err());
        assert!(
            serde_json::from_str::<GenerationApiPolicy>(
                r#"{"default_api":"future_api","disabled_apis":[]}"#
            )
            .is_err()
        );
    }

    #[test]
    fn switch_maps_chat_contract_across_ids_and_clears_only_inapplicable_disabled_apis() {
        let policy =
            GenerationApiPolicy::try_new(C::Openai, I::ChatCompletions, [I::Responses]).unwrap();
        let preview = policy.plan_type_switch(C::Openai, C::Gemini).unwrap();
        assert_eq!(preview.policy.default_api(), I::OpenaiChat);
        assert_eq!(preview.cleared_apis, [I::Responses]);
        assert!(!preview.default_reset);
        assert!(preview.issues.is_empty());
        let reverse = preview
            .policy
            .plan_type_switch(C::Gemini, C::Openai)
            .unwrap();
        assert_eq!(reverse.policy.default_api(), I::ChatCompletions);
        assert!(reverse.issues.is_empty());
        let disabled_chat =
            GenerationApiPolicy::try_new(C::Openai, I::Responses, [I::ChatCompletions]).unwrap();
        let mapped = disabled_chat
            .plan_type_switch(C::Openai, C::Gemini)
            .unwrap();
        assert_eq!(mapped.policy.default_api(), I::GenerateContent);
        assert_eq!(
            mapped.policy.disabled_apis(),
            &BTreeSet::from([I::OpenaiChat])
        );
        assert!(mapped.default_reset);
    }

    #[test]
    fn default_reset_keeps_disabled_conflicts_visible_without_auto_enabling() {
        let policy =
            GenerationApiPolicy::try_new(C::Openai, I::ChatCompletions, [I::Responses]).unwrap();
        let preview = policy
            .plan_type_switch(C::Openai, C::ResponsesCompatible)
            .unwrap();
        assert!(preview.default_reset);
        assert_eq!(preview.policy.default_api(), I::Responses);
        assert_eq!(
            preview.policy.disabled_apis(),
            &BTreeSet::from([I::Responses])
        );
        assert_eq!(
            preview.issues,
            [
                GenerationApiPolicyError::DefaultDisabled { api: I::Responses },
                GenerationApiPolicyError::AllDisabled
            ]
        );
        assert!(preview.policy.validate_for(C::ResponsesCompatible).is_err());
    }

    #[test]
    fn disabled_set_order_is_canonical_and_same_channel_switch_preserves_policy() {
        let left: GenerationApiPolicy = serde_json::from_str(
            r#"{"default_api":"responses","disabled_apis":["chat_completions","messages"]}"#,
        )
        .unwrap();
        let right: GenerationApiPolicy = serde_json::from_str(
            r#"{"default_api":"responses","disabled_apis":["messages","chat_completions"]}"#,
        )
        .unwrap();
        assert_eq!(left, right);
        assert_eq!(
            serde_json::to_string(&left).unwrap(),
            serde_json::to_string(&right).unwrap()
        );
        let valid =
            GenerationApiPolicy::try_new(C::Gemini, I::GenerateContent, [I::OpenaiChat]).unwrap();
        let same = valid.plan_type_switch(C::Gemini, C::Gemini).unwrap();
        assert_eq!(same.policy, valid);
        assert!(!same.default_reset);
        assert!(same.cleared_apis.is_empty() && same.issues.is_empty());
    }
}
