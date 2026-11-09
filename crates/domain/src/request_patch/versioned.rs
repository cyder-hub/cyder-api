use bincode::{Decode, Encode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::canonical::CanonicalJsonCodec;
use crate::channel::ApiRequestContractId;
use crate::enums::{RequestPatchOperation, RequestPatchPlacement};
use crate::model::{CurrentPublicNameClaim, CurrentPublicNameOwnerKind};
use crate::payload::MAX_REQUEST_PATCH_PAYLOAD_BYTES;

use super::{
    MAX_REQUEST_PATCH_JSON_DEPTH, RequestPatchRuleInput, RequestPatchVariantInput, normalize_suffix,
};

const REQUEST_PATCH_PAYLOAD_DEPTH: usize = MAX_REQUEST_PATCH_JSON_DEPTH + 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestPatchVariantRoot {
    pub id: i64,
    pub provider_id: i64,
    pub request_contract: ApiRequestContractId,
    pub model_id: Option<i64>,
    pub current_version_id: i64,
    pub current_suffix: Option<String>,
    pub revision: i64,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestPatchVariantVersion {
    pub id: i64,
    pub variant_id: i64,
    pub suffix: Option<String>,
    pub is_enabled: bool,
    pub expose_in_models: bool,
    pub rules_payload: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedRequestPatchVariant {
    pub root: RequestPatchVariantRoot,
    pub current: RequestPatchVariantVersion,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "operation",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum RequestPatchRulePayload {
    Set {
        ordinal: u16,
        placement: RequestPatchPlacement,
        target: String,
        value_json: Value,
        description: Option<String>,
    },
    Remove {
        ordinal: u16,
        placement: RequestPatchPlacement,
        target: String,
        description: Option<String>,
    },
}

impl RequestPatchRulePayload {
    pub const fn ordinal(&self) -> u16 {
        match self {
            Self::Set { ordinal, .. } | Self::Remove { ordinal, .. } => *ordinal,
        }
    }

    pub fn to_input(&self) -> RequestPatchRuleInput {
        match self {
            Self::Set {
                placement,
                target,
                value_json,
                description,
                ..
            } => RequestPatchRuleInput {
                placement: *placement,
                target: target.clone(),
                operation: RequestPatchOperation::Set,
                value_json: Some(Some(value_json.clone())),
                description: description.clone(),
            },
            Self::Remove {
                placement,
                target,
                description,
                ..
            } => RequestPatchRuleInput {
                placement: *placement,
                target: target.clone(),
                operation: RequestPatchOperation::Remove,
                value_json: None,
                description: description.clone(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestPatchRulesPayload {
    canonical: String,
    rules: Vec<RequestPatchRulePayload>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestPatchScopeState {
    pub provider_id: i64,
    pub model_provider_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestPatchAffectedModel {
    pub model_id: i64,
    pub public_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestPatchVersionMutationPlan {
    Noop,
    AppendVersion {
        expected_revision: i64,
        new_revision: i64,
        version: RequestPatchVariantVersion,
    },
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Encode, Decode,
)]
pub struct RequestPatchRuleIdentity {
    pub variant_id: i64,
    pub version_id: i64,
    pub rule_ordinal: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum VersionedRequestPatchError {
    #[error("Request Patch revision conflict")]
    RevisionConflict,
    #[error("Request Patch Root/Version ownership is invalid")]
    InvalidOwnership,
    #[error("Request Patch Provider/request-contract/Model scope is invalid")]
    InvalidScope,
    #[error("Request Patch rules payload is invalid")]
    InvalidRulesPayload,
    #[error("Request Patch rule identity is invalid")]
    InvalidRuleIdentity,
    #[error("Request Patch revision overflow")]
    Overflow,
}

impl RequestPatchRulesPayload {
    pub fn from_inputs(
        request_contract: ApiRequestContractId,
        inputs: &[RequestPatchRuleInput],
    ) -> Result<Self, VersionedRequestPatchError> {
        let normalized = super::normalize_rules_for_context(
            inputs,
            super::RequestPatchProtectionContext {
                request_contract,

                multipart: false,
            },
        )
        .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        let rules = normalized
            .into_iter()
            .enumerate()
            .map(|(index, rule)| {
                let ordinal = u16::try_from(index + 1)
                    .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
                match rule.operation {
                    RequestPatchOperation::Set => {
                        let value_json = serde_json::from_str(
                            rule.value_json
                                .as_deref()
                                .ok_or(VersionedRequestPatchError::InvalidRulesPayload)?,
                        )
                        .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
                        Ok(RequestPatchRulePayload::Set {
                            ordinal,
                            placement: rule.placement,
                            target: rule.target,
                            value_json,
                            description: rule.description,
                        })
                    }
                    RequestPatchOperation::Remove => Ok(RequestPatchRulePayload::Remove {
                        ordinal,
                        placement: rule.placement,
                        target: rule.target,
                        description: rule.description,
                    }),
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        Self::from_rules(request_contract, rules)
    }

    pub fn decode(
        request_contract: ApiRequestContractId,
        canonical: &str,
    ) -> Result<Self, VersionedRequestPatchError> {
        let codec = payload_codec()?;
        let canonicalized = codec
            .canonicalize(canonical.as_bytes())
            .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        if canonicalized.as_slice() != canonical.as_bytes() {
            return Err(VersionedRequestPatchError::InvalidRulesPayload);
        }
        let value: Value = codec
            .decode(canonical.as_bytes())
            .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        if value
            .as_array()
            .is_none_or(|rules| rules.iter().any(|rule| !rule.is_object()))
        {
            return Err(VersionedRequestPatchError::InvalidRulesPayload);
        }
        let rules: Vec<RequestPatchRulePayload> = serde_json::from_value(value)
            .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        Self::validate_rules(request_contract, &rules)?;
        Ok(Self {
            canonical: canonical.to_owned(),
            rules,
        })
    }

    fn from_rules(
        request_contract: ApiRequestContractId,
        rules: Vec<RequestPatchRulePayload>,
    ) -> Result<Self, VersionedRequestPatchError> {
        Self::validate_rules(request_contract, &rules)?;
        let canonical = payload_codec()?
            .encode(&rules)
            .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        let canonical = String::from_utf8(canonical.into_vec())
            .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        Ok(Self { canonical, rules })
    }

    fn validate_rules(
        request_contract: ApiRequestContractId,
        rules: &[RequestPatchRulePayload],
    ) -> Result<(), VersionedRequestPatchError> {
        if !request_contract.accepts_patch()
            || rules
                .iter()
                .enumerate()
                .any(|(index, rule)| usize::from(rule.ordinal()) != index + 1)
        {
            return Err(VersionedRequestPatchError::InvalidRulesPayload);
        }
        let inputs = rules
            .iter()
            .map(RequestPatchRulePayload::to_input)
            .collect::<Vec<_>>();
        let normalized = super::normalize_rules_for_context(
            &inputs,
            super::RequestPatchProtectionContext {
                request_contract,

                multipart: false,
            },
        )
        .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        if normalized.len() != rules.len()
            || normalized.iter().zip(rules).any(|(normalized, rule)| {
                let target = match rule {
                    RequestPatchRulePayload::Set { target, .. }
                    | RequestPatchRulePayload::Remove { target, .. } => target,
                };
                normalized.target != *target
            })
        {
            return Err(VersionedRequestPatchError::InvalidRulesPayload);
        }
        Ok(())
    }

    pub fn canonical(&self) -> &str {
        &self.canonical
    }

    pub fn rules(&self) -> &[RequestPatchRulePayload] {
        &self.rules
    }
}

impl VersionedRequestPatchVariant {
    pub fn validate_mutation_plan(
        &self,
        plan: &RequestPatchVersionMutationPlan,
        now: i64,
        scope: RequestPatchScopeState,
    ) -> Result<(), VersionedRequestPatchError> {
        self.validate(scope)?;
        let RequestPatchVersionMutationPlan::AppendVersion {
            expected_revision,
            version,
            ..
        } = plan
        else {
            return Ok(());
        };
        if version.variant_id != self.root.id || version.id == self.current.id {
            return Err(VersionedRequestPatchError::InvalidOwnership);
        }
        let payload = validate_version(self.root.request_contract, version)?;
        let expected = self.plan_update(
            *expected_revision,
            version.id,
            now,
            RequestPatchVariantInput {
                provider_id: self.root.provider_id,
                request_contract: self.root.request_contract,
                model_id: self.root.model_id,
                suffix: version.suffix.clone(),
                enabled: version.is_enabled,
                expose_in_models: version.expose_in_models,
                rules: payload
                    .rules()
                    .iter()
                    .map(RequestPatchRulePayload::to_input)
                    .collect(),
            },
            scope,
        )?;
        if &expected != plan {
            return Err(VersionedRequestPatchError::InvalidRulesPayload);
        }
        Ok(())
    }

    pub fn validate(
        &self,
        scope: RequestPatchScopeState,
    ) -> Result<(), VersionedRequestPatchError> {
        if self.root.id <= 0
            || self.root.provider_id <= 0
            || self.root.current_version_id != self.current.id
            || self.current.variant_id != self.root.id
            || self.current.id <= 0
            || self.root.current_suffix != self.current.suffix
            || self.root.revision < 0
            || self.root.updated_at < self.root.created_at
            || self.current.created_at < 0
        {
            return Err(VersionedRequestPatchError::InvalidOwnership);
        }
        if self.root.provider_id != scope.provider_id || !self.root.request_contract.accepts_patch()
        {
            return Err(VersionedRequestPatchError::InvalidScope);
        }
        validate_scope(self.root.model_id, scope)?;
        let payload = validate_version(self.root.request_contract, &self.current)?;
        if payload.rules().is_empty()
            && (self.root.current_suffix.is_none() || self.root.model_id.is_none())
        {
            return Err(VersionedRequestPatchError::InvalidRulesPayload);
        }
        Ok(())
    }

    pub fn plan_update(
        &self,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        input: RequestPatchVariantInput,
        scope: RequestPatchScopeState,
    ) -> Result<RequestPatchVersionMutationPlan, VersionedRequestPatchError> {
        self.validate(scope)?;
        if expected_revision != self.root.revision {
            return Err(VersionedRequestPatchError::RevisionConflict);
        }
        if new_version_id <= 0 || now < self.current.created_at {
            return Err(VersionedRequestPatchError::InvalidOwnership);
        }
        if input.provider_id != self.root.provider_id
            || input.request_contract != self.root.request_contract
            || input.model_id != self.root.model_id
        {
            return Err(VersionedRequestPatchError::InvalidScope);
        }
        super::normalize_variant_input(&input)
            .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        let suffix = normalize_suffix(input.suffix.as_deref())
            .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        let payload =
            RequestPatchRulesPayload::from_inputs(self.root.request_contract, &input.rules)?;
        let version = RequestPatchVariantVersion {
            id: new_version_id,
            variant_id: self.root.id,
            suffix,
            is_enabled: input.enabled,
            expose_in_models: input.expose_in_models,
            rules_payload: payload.canonical().to_string(),
            created_at: now,
        };
        validate_version(self.root.request_contract, &version)?;
        if same_behavior(&self.current, &version) {
            return Ok(RequestPatchVersionMutationPlan::Noop);
        }
        Ok(RequestPatchVersionMutationPlan::AppendVersion {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(VersionedRequestPatchError::Overflow)?,
            version,
        })
    }

    pub fn rule_identity(
        &self,
        ordinal: u16,
    ) -> Result<RequestPatchRuleIdentity, VersionedRequestPatchError> {
        let payload = validate_version(self.root.request_contract, &self.current)?;
        if ordinal == 0 || usize::from(ordinal) > payload.rules().len() {
            return Err(VersionedRequestPatchError::InvalidRuleIdentity);
        }
        Ok(RequestPatchRuleIdentity {
            variant_id: self.root.id,
            version_id: self.current.id,
            rule_ordinal: ordinal,
        })
    }

    pub fn current_public_name_claims(
        &self,
        affected_models: &[RequestPatchAffectedModel],
    ) -> Result<Vec<CurrentPublicNameClaim>, VersionedRequestPatchError> {
        validate_version(self.root.request_contract, &self.current)?;
        if self.root.deleted_at.is_some() || self.current.suffix.is_none() {
            return Ok(Vec::new());
        }
        let suffix = self
            .current
            .suffix
            .as_deref()
            .ok_or(VersionedRequestPatchError::InvalidRulesPayload)?;
        if self.root.model_id.is_some()
            && (affected_models.len() != 1
                || Some(affected_models[0].model_id) != self.root.model_id)
        {
            return Err(VersionedRequestPatchError::InvalidScope);
        }
        affected_models
            .iter()
            .map(|model| {
                if model.model_id <= 0 || model.public_name.is_empty() {
                    return Err(VersionedRequestPatchError::InvalidScope);
                }
                Ok(CurrentPublicNameClaim {
                    public_name: format!("{}-{suffix}", model.public_name),
                    owner_kind: CurrentPublicNameOwnerKind::PatchVariant,
                    owner_id: self.root.id,
                })
            })
            .collect()
    }
}

fn validate_scope(
    model_id: Option<i64>,
    scope: RequestPatchScopeState,
) -> Result<(), VersionedRequestPatchError> {
    if scope.provider_id <= 0
        || match model_id {
            Some(id) => id <= 0 || scope.model_provider_id != Some(scope.provider_id),
            None => scope.model_provider_id.is_some(),
        }
    {
        Err(VersionedRequestPatchError::InvalidScope)
    } else {
        Ok(())
    }
}

fn validate_version(
    request_contract: ApiRequestContractId,
    version: &RequestPatchVariantVersion,
) -> Result<RequestPatchRulesPayload, VersionedRequestPatchError> {
    if version.id <= 0
        || version.variant_id <= 0
        || version.created_at < 0
        || (version.expose_in_models && (!version.is_enabled || version.suffix.is_none()))
        || version.suffix.as_deref().is_some_and(|suffix| {
            normalize_suffix(Some(suffix)).ok().flatten().as_deref() != Some(suffix)
        })
    {
        return Err(VersionedRequestPatchError::InvalidRulesPayload);
    }
    RequestPatchRulesPayload::decode(request_contract, &version.rules_payload)
}

fn same_behavior(left: &RequestPatchVariantVersion, right: &RequestPatchVariantVersion) -> bool {
    left.suffix == right.suffix
        && left.is_enabled == right.is_enabled
        && left.expose_in_models == right.expose_in_models
        && left.rules_payload == right.rules_payload
}

fn payload_codec() -> Result<CanonicalJsonCodec, VersionedRequestPatchError> {
    CanonicalJsonCodec::try_new(MAX_REQUEST_PATCH_PAYLOAD_BYTES, REQUEST_PATCH_PAYLOAD_DEPTH)
        .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_variant_rejects_empty_base_and_provider_suffix_in_both_states() {
        for enabled in [false, true] {
            for (model_id, suffix, valid) in [
                (None, None, false),
                (Some(20), None, false),
                (None, Some("fast"), false),
                (Some(20), Some("fast"), true),
            ] {
                let mut variant = aggregate();
                variant.root.model_id = model_id;
                variant.root.current_suffix = suffix.map(str::to_owned);
                variant.current.suffix = suffix.map(str::to_owned);
                variant.current.is_enabled = enabled;
                variant.current.expose_in_models = false;
                variant.current.rules_payload = "[]".into();
                let scope = RequestPatchScopeState {
                    provider_id: 10,
                    model_provider_id: model_id.map(|_| 10),
                };
                assert_eq!(variant.validate(scope).is_ok(), valid);
            }
        }
    }

    #[test]
    fn disabled_or_unexposed_suffix_reserves_name_until_explicit_delete() {
        let mut variant = aggregate();
        variant.current.is_enabled = false;
        variant.current.expose_in_models = false;
        let model = RequestPatchAffectedModel {
            model_id: 20,
            public_name: "chat".into(),
        };
        let claims = variant
            .current_public_name_claims(&[model.clone()])
            .unwrap();
        assert_eq!(claims[0].public_name, "chat-tools");
        variant.root.deleted_at = Some(2);
        assert!(
            variant
                .current_public_name_claims(&[model])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn update_cannot_rebind_instance_or_request_contract() {
        let variant = aggregate();
        let input = RequestPatchVariantInput {
            provider_id: 10,
            request_contract: ApiRequestContractId::ChatCompletions,
            model_id: Some(20),
            suffix: Some("tools".into()),
            enabled: true,
            expose_in_models: true,
            rules: rules(),
        };
        let mut foreign = input.clone();
        foreign.provider_id = 11;
        assert_eq!(
            variant.plan_update(3, 101, 2, foreign, scope()),
            Err(VersionedRequestPatchError::InvalidScope)
        );
        let mut foreign = input;
        foreign.request_contract = ApiRequestContractId::Responses;
        assert_eq!(
            variant.plan_update(3, 101, 2, foreign, scope()),
            Err(VersionedRequestPatchError::InvalidScope)
        );
    }

    #[test]
    fn mutation_plan_recomputes_version_revision_identity_timestamp_and_canonical_rules() {
        let current = aggregate();
        let valid = current
            .plan_update(
                3,
                101,
                2,
                RequestPatchVariantInput {
                    provider_id: 10,
                    request_contract: ApiRequestContractId::ChatCompletions,
                    model_id: Some(20),
                    suffix: Some("next".into()),
                    enabled: true,
                    expose_in_models: true,
                    rules: rules(),
                },
                scope(),
            )
            .unwrap();
        current.validate_mutation_plan(&valid, 2, scope()).unwrap();
        for mutation in 0..9 {
            let mut forged = valid.clone();
            let RequestPatchVersionMutationPlan::AppendVersion {
                expected_revision,
                new_revision,
                version,
            } = &mut forged
            else {
                panic!("fixture must append");
            };
            match mutation {
                0 => *expected_revision = 2,
                1 => *new_revision = 3,
                2 => *new_revision = 5,
                3 => version.id = 0,
                4 => version.suffix = Some("INVALID SUFFIX".into()),
                5 => version.variant_id = 9,
                6 => version.id = current.current.id,
                7 => version.created_at = 1,
                8 => version.rules_payload.push(' '),
                _ => unreachable!(),
            }
            assert!(
                current.validate_mutation_plan(&forged, 2, scope()).is_err(),
                "mutation {mutation}"
            );
        }
        assert!(current.validate_mutation_plan(&valid, 3, scope()).is_err());
    }

    #[test]
    fn patch_version_identity_and_time_are_positive_and_do_not_rewind() {
        for mutation in 0..3 {
            let mut current = aggregate();
            match mutation {
                0 => {
                    current.root.current_version_id = 0;
                    current.current.id = 0;
                }
                1 => current.current.variant_id = 0,
                2 => current.current.created_at = -1,
                _ => unreachable!(),
            }
            assert!(current.validate(scope()).is_err());
        }
        let current = aggregate();
        for (id, now) in [(0, 2), (-1, 2), (101, 0)] {
            assert!(
                current
                    .plan_update(
                        3,
                        id,
                        now,
                        RequestPatchVariantInput {
                            provider_id: 10,
                            request_contract: ApiRequestContractId::ChatCompletions,
                            model_id: Some(20),
                            suffix: Some("next".into()),
                            enabled: true,
                            expose_in_models: true,
                            rules: rules(),
                        },
                        scope()
                    )
                    .is_err()
            );
        }
    }

    #[test]
    fn stored_suffix_must_already_be_canonical_not_merely_normalizable() {
        for suffix in [" quiet ", "", "   ", "Quiet"] {
            let mut current = aggregate();
            current.root.current_suffix = Some(suffix.into());
            current.current.suffix = Some(suffix.into());
            assert!(current.validate(scope()).is_err());
        }
        let mut current = aggregate();
        let maximum = "s".repeat(super::super::MAX_REQUEST_PATCH_SUFFIX_BYTES);
        current.root.current_suffix = Some(maximum.clone());
        current.current.suffix = Some(maximum);
        current.validate(scope()).unwrap();
    }

    fn rules() -> Vec<RequestPatchRuleInput> {
        vec![
            RequestPatchRuleInput {
                placement: RequestPatchPlacement::Header,
                target: "X-Feature".into(),
                operation: RequestPatchOperation::Set,
                value_json: Some(Some(Value::String("enabled".into()))),
                description: None,
            },
            RequestPatchRuleInput {
                placement: RequestPatchPlacement::Body,
                target: "/temperature".into(),
                operation: RequestPatchOperation::Remove,
                value_json: None,
                description: Some("remove caller override".into()),
            },
        ]
    }

    fn aggregate() -> VersionedRequestPatchVariant {
        let payload =
            RequestPatchRulesPayload::from_inputs(ApiRequestContractId::ChatCompletions, &rules())
                .unwrap();
        VersionedRequestPatchVariant {
            root: RequestPatchVariantRoot {
                id: 1,
                provider_id: 10,
                request_contract: ApiRequestContractId::ChatCompletions,
                model_id: Some(20),
                current_version_id: 100,
                current_suffix: Some("tools".into()),
                revision: 3,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
            },
            current: RequestPatchVariantVersion {
                id: 100,
                variant_id: 1,
                suffix: Some("tools".into()),
                is_enabled: true,
                expose_in_models: true,
                rules_payload: payload.canonical().into(),
                created_at: 1,
            },
        }
    }

    fn scope() -> RequestPatchScopeState {
        RequestPatchScopeState {
            provider_id: 10,
            model_provider_id: Some(10),
        }
    }

    #[test]
    fn rules_remain_canonical_and_decode_with_their_actual_contract() {
        let first =
            RequestPatchRulesPayload::from_inputs(ApiRequestContractId::ChatCompletions, &rules())
                .unwrap();
        let second =
            RequestPatchRulesPayload::from_inputs(ApiRequestContractId::ChatCompletions, &rules())
                .unwrap();
        assert_eq!(first.canonical(), second.canonical());
        assert_eq!(
            RequestPatchRulesPayload::decode(
                ApiRequestContractId::ChatCompletions,
                first.canonical()
            )
            .unwrap()
            .rules(),
            first.rules()
        );
    }

    #[test]
    fn noncanonical_rules_duplicates_and_unknown_keys_are_rejected() {
        let payload =
            RequestPatchRulesPayload::from_inputs(ApiRequestContractId::ChatCompletions, &rules())
                .unwrap();
        assert!(
            RequestPatchRulesPayload::decode(
                ApiRequestContractId::ChatCompletions,
                &(payload.canonical().to_owned() + " ")
            )
            .is_err()
        );
        for raw in [
            r#"[{"description":null,"operation":"REMOVE","ordinal":1,"placement":"BODY","target":"/custom","value_json":null}]"#,
            r#"[{"description":null,"operation":"REMOVE","ordinal":1,"ordinal":1,"placement":"BODY","target":"/custom"}]"#,
        ] {
            assert!(
                RequestPatchRulesPayload::decode(ApiRequestContractId::ChatCompletions, raw)
                    .is_err()
            );
        }
        assert!(
            RequestPatchRulesPayload::decode(
                ApiRequestContractId::OpenaiEmbeddings,
                payload.canonical()
            )
            .is_err()
        );
    }

    #[test]
    fn scope_requires_instance_ownership_and_generation_contract() {
        let aggregate = aggregate();
        assert!(aggregate.validate(scope()).is_ok());
        assert_eq!(
            aggregate.validate(RequestPatchScopeState {
                model_provider_id: Some(8),
                ..scope()
            }),
            Err(VersionedRequestPatchError::InvalidScope)
        );
        let mut utility = aggregate.clone();
        utility.root.request_contract = ApiRequestContractId::OpenaiEmbeddings;
        assert_eq!(
            utility.validate(scope()),
            Err(VersionedRequestPatchError::InvalidScope)
        );
    }

    #[test]
    fn update_is_complete_cas_noop_and_suffix_versioned() {
        let aggregate = aggregate();
        let unchanged = RequestPatchVariantInput {
            provider_id: 10,
            request_contract: ApiRequestContractId::ChatCompletions,
            model_id: Some(20),
            suffix: Some("tools".into()),
            enabled: true,
            expose_in_models: true,
            rules: rules(),
        };
        assert_eq!(
            aggregate
                .plan_update(3, 101, 2, unchanged.clone(), scope())
                .unwrap(),
            RequestPatchVersionMutationPlan::Noop
        );
        let mut changed = unchanged;
        changed.suffix = Some("vision".into());
        let RequestPatchVersionMutationPlan::AppendVersion { version, .. } =
            aggregate.plan_update(3, 101, 2, changed, scope()).unwrap()
        else {
            panic!("suffix change must append")
        };
        assert_eq!(version.suffix.as_deref(), Some("vision"));
    }

    #[test]
    fn expose_requires_enabled_suffix_and_diagnostic_identity_is_versioned() {
        let aggregate = aggregate();
        assert_eq!(
            aggregate.rule_identity(1).unwrap(),
            RequestPatchRuleIdentity {
                variant_id: 1,
                version_id: 100,
                rule_ordinal: 1,
            }
        );
        assert_eq!(
            aggregate.rule_identity(0),
            Err(VersionedRequestPatchError::InvalidRuleIdentity)
        );
        let mut invalid = aggregate;
        invalid.current.suffix = None;
        invalid.root.current_suffix = None;
        assert_eq!(
            invalid.validate(scope()),
            Err(VersionedRequestPatchError::InvalidRulesPayload)
        );
    }

    #[test]
    fn exposed_variant_claims_current_generated_public_name() {
        let claims = aggregate()
            .current_public_name_claims(&[RequestPatchAffectedModel {
                model_id: 20,
                public_name: "chat".into(),
            }])
            .unwrap();
        assert_eq!(claims[0].public_name, "chat-tools");
        assert_eq!(
            claims[0].owner_kind,
            CurrentPublicNameOwnerKind::PatchVariant
        );
        assert_eq!(claims[0].owner_id, 1);
    }
}
