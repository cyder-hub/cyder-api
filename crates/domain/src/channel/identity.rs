//! Immutable selected-API identity shared by current evidence and rating.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{
    ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiIdentity, ChannelRulesRegistryError,
    ChannelRulesVersion, channel_rules_definition,
};

/// Construction/decoding input, not a validated request snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenChannelApiIdentityInput {
    pub provider_id: i64,
    pub provider_version_id: i64,
    pub model_id: i64,
    pub model_version_id: i64,
    pub api: ChannelApiIdentity,
    pub request_contract: ApiRequestContractId,
    pub rules_version: ChannelRulesVersion,
}

/// No Source ID, live configuration reference, or credential material is admitted.
/// Private fields prevent callers or deserializers from bypassing validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "FrozenChannelApiIdentityInput")]
pub struct FrozenChannelApiIdentity {
    provider_id: i64,
    provider_version_id: i64,
    model_id: i64,
    model_version_id: i64,
    api: ChannelApiIdentity,
    request_contract: ApiRequestContractId,
    rules_version: ChannelRulesVersion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum FrozenChannelApiIdentityError {
    #[error("frozen channel identity requires positive root and version IDs")]
    InvalidId,
    #[error("frozen API does not belong to this channel")]
    UnknownApi,
    #[error("frozen request contract does not match the selected API")]
    IncompatibleRequestContract,
    #[error("frozen channel rules version is not supported")]
    UnsupportedRulesVersion,
}

impl TryFrom<FrozenChannelApiIdentityInput> for FrozenChannelApiIdentity {
    type Error = FrozenChannelApiIdentityError;

    fn try_from(input: FrozenChannelApiIdentityInput) -> Result<Self, Self::Error> {
        if [
            input.provider_id,
            input.provider_version_id,
            input.model_id,
            input.model_version_id,
        ]
        .into_iter()
        .any(|id| id <= 0)
        {
            return Err(Self::Error::InvalidId);
        }
        let rules = channel_rules_definition(input.api.channel_type, input.rules_version).map_err(
            |error| match error {
                ChannelRulesRegistryError::UnsupportedRulesVersion => {
                    Self::Error::UnsupportedRulesVersion
                }
                ChannelRulesRegistryError::UnknownApi => Self::Error::UnknownApi,
            },
        )?;
        let definition = rules
            .api(input.api.api_id)
            .map_err(|_| Self::Error::UnknownApi)?;
        if input.request_contract != definition.request_contract {
            return Err(Self::Error::IncompatibleRequestContract);
        }
        Ok(Self {
            provider_id: input.provider_id,
            provider_version_id: input.provider_version_id,
            model_id: input.model_id,
            model_version_id: input.model_version_id,
            api: input.api,
            request_contract: input.request_contract,
            rules_version: input.rules_version,
        })
    }
}

impl FrozenChannelApiIdentity {
    /// Current execution construction is stricter than historical decoding.
    pub fn try_new_current(
        input: FrozenChannelApiIdentityInput,
    ) -> Result<Self, FrozenChannelApiIdentityError> {
        if input.rules_version != CHANNEL_RULES_VERSION {
            return Err(FrozenChannelApiIdentityError::UnsupportedRulesVersion);
        }
        Self::try_from(input)
    }

    pub fn rules_definition(
        self,
    ) -> Result<super::ChannelRulesDefinition, ChannelRulesRegistryError> {
        channel_rules_definition(self.api.channel_type, self.rules_version)
    }
    pub const fn provider_id(self) -> i64 {
        self.provider_id
    }

    pub const fn provider_version_id(self) -> i64 {
        self.provider_version_id
    }

    pub const fn model_id(self) -> i64 {
        self.model_id
    }

    pub const fn model_version_id(self) -> i64 {
        self.model_version_id
    }

    pub const fn api(self) -> ChannelApiIdentity {
        self.api
    }

    pub const fn request_contract(self) -> ApiRequestContractId {
        self.request_contract
    }

    pub const fn rules_version(self) -> ChannelRulesVersion {
        self.rules_version
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::{ChannelApiId, ChannelType};

    fn input() -> FrozenChannelApiIdentityInput {
        FrozenChannelApiIdentityInput {
            provider_id: 1,
            provider_version_id: 11,
            model_id: 2,
            model_version_id: 22,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Gemini,
                api_id: ChannelApiId::OpenaiChat,
            },
            request_contract: ApiRequestContractId::ChatCompletions,
            rules_version: CHANNEL_RULES_VERSION,
        }
    }

    #[test]
    fn canonical_identity_has_channel_and_api_but_no_source() {
        let frozen = FrozenChannelApiIdentity::try_from(input()).unwrap();
        let json = serde_json::to_string(&frozen).unwrap();
        assert_eq!(
            json,
            r#"{"provider_id":1,"provider_version_id":11,"model_id":2,"model_version_id":22,"api":{"channel_type":"GEMINI","api_id":"openai_chat"},"request_contract":"CHAT_COMPLETIONS","rules_version":5}"#
        );
        assert_eq!(
            serde_json::from_str::<FrozenChannelApiIdentity>(&json).unwrap(),
            frozen
        );
        assert_eq!(frozen.provider_id(), 1);
        assert_eq!(frozen.provider_version_id(), 11);
        assert_eq!(frozen.model_id(), 2);
        assert_eq!(frozen.model_version_id(), 22);
        assert_eq!(frozen.api(), input().api);
        assert_eq!(
            frozen.request_contract(),
            ApiRequestContractId::ChatCompletions
        );
        assert_eq!(frozen.rules_version(), CHANNEL_RULES_VERSION);
    }

    #[test]
    fn every_declared_api_can_be_frozen_without_synthetic_identity() {
        for channel_type in ChannelType::ALL {
            let definition = channel_type.definition();
            for api in definition.apis {
                let mut input = input();
                input.api = ChannelApiIdentity {
                    channel_type,
                    api_id: api.id,
                };
                input.request_contract = api.request_contract;
                let frozen = FrozenChannelApiIdentity::try_from(input).unwrap();
                assert_eq!(frozen.api().definition().unwrap(), api);
            }
        }
    }

    #[test]
    fn root_and_version_identity_cannot_be_zero_or_negative() {
        for index in 0..4 {
            for invalid in [0, -1, i64::MIN] {
                let mut input = input();
                match index {
                    0 => input.provider_id = invalid,
                    1 => input.provider_version_id = invalid,
                    2 => input.model_id = invalid,
                    _ => input.model_version_id = invalid,
                }
                assert_eq!(
                    FrozenChannelApiIdentity::try_from(input),
                    Err(FrozenChannelApiIdentityError::InvalidId)
                );
            }
        }
    }

    #[test]
    fn foreign_api_and_contract_and_unrecognized_rules_are_rejected() {
        let mut invalid = input();
        invalid.api.channel_type = ChannelType::Anthropic;
        assert_eq!(
            FrozenChannelApiIdentity::try_from(invalid),
            Err(FrozenChannelApiIdentityError::UnknownApi)
        );
        let mut invalid = input();
        invalid.request_contract = ApiRequestContractId::Responses;
        assert_eq!(
            FrozenChannelApiIdentity::try_from(invalid),
            Err(FrozenChannelApiIdentityError::IncompatibleRequestContract)
        );
        for version in [0, 6, u32::MAX] {
            let mut invalid = input();
            invalid.rules_version = ChannelRulesVersion(version);
            assert_eq!(
                FrozenChannelApiIdentity::try_from(invalid),
                Err(FrozenChannelApiIdentityError::UnsupportedRulesVersion)
            );
        }
        // R10.4/R10.7 keep the twelve-channel V4 registry readable, so a V4
        // Gemini identity still decodes even though execution now requires V5.
        for version in [1, 2, 3, 4] {
            let mut historical = input();
            historical.rules_version = ChannelRulesVersion(version);
            let frozen = FrozenChannelApiIdentity::try_from(historical).unwrap();
            assert_eq!(frozen.rules_version(), ChannelRulesVersion(version));
            assert_eq!(
                FrozenChannelApiIdentity::try_new_current(historical),
                Err(FrozenChannelApiIdentityError::UnsupportedRulesVersion)
            );
        }
    }

    #[test]
    fn deserialization_cannot_bypass_validation_or_admit_old_source_fields() {
        let frozen = FrozenChannelApiIdentity::try_from(input()).unwrap();
        let baseline = serde_json::to_value(frozen).unwrap();
        for field in [
            "provider_id",
            "provider_version_id",
            "model_id",
            "model_version_id",
        ] {
            let mut invalid = baseline.clone();
            invalid[field] = serde_json::json!(0);
            assert!(serde_json::from_value::<FrozenChannelApiIdentity>(invalid).is_err());
        }
        for field in [
            "source_id",
            "upstream_source_id",
            "source_version_id",
            "secret",
        ] {
            let mut invalid = baseline.clone();
            invalid[field] = serde_json::json!(3);
            assert!(serde_json::from_value::<FrozenChannelApiIdentity>(invalid).is_err());
        }
        let mut invalid = baseline.clone();
        invalid["request_contract"] = serde_json::json!("RESPONSES");
        assert!(serde_json::from_value::<FrozenChannelApiIdentity>(invalid).is_err());
        let mut invalid = baseline;
        invalid["api"]["api_id"] = serde_json::json!("messages");
        assert!(serde_json::from_value::<FrozenChannelApiIdentity>(invalid).is_err());
    }

    #[test]
    fn frozen_identity_does_not_follow_later_input_mutation() {
        let mut input = input();
        let frozen = FrozenChannelApiIdentity::try_from(input).unwrap();
        input.provider_version_id = 12;
        input.model_version_id = 23;
        input.api.channel_type = ChannelType::Openai;
        input.api.api_id = ChannelApiId::ChatCompletions;
        let changed = FrozenChannelApiIdentity::try_from(input).unwrap();
        assert_ne!(changed, frozen);
        assert_eq!(frozen.provider_version_id(), 11);
        assert_eq!(frozen.model_version_id(), 22);
        assert_eq!(frozen.api().channel_type, ChannelType::Gemini);
    }

    #[test]
    fn new_channels_can_only_construct_current_v4_identities() {
        for (channel_type, api_id, request_contract) in [
            (
                ChannelType::Cliproxyapi,
                ChannelApiId::GenerateContent,
                ApiRequestContractId::GeminiGenerateContent,
            ),
            (
                ChannelType::Siliconflow,
                ChannelApiId::ImagesGenerations,
                ApiRequestContractId::SiliconflowImages,
            ),
        ] {
            let mut value = input();
            value.api = ChannelApiIdentity {
                channel_type,
                api_id,
            };
            value.request_contract = request_contract;
            value.rules_version = ChannelRulesVersion(3);
            assert_eq!(
                FrozenChannelApiIdentity::try_from(value),
                Err(FrozenChannelApiIdentityError::UnsupportedRulesVersion)
            );
            value.rules_version = CHANNEL_RULES_VERSION;
            assert!(FrozenChannelApiIdentity::try_new_current(value).is_ok());
        }
    }
}
