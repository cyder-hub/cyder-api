use bincode::{Decode, Encode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::canonical::{CanonicalJsonCodec, ContentDigest};
use crate::enums::{RequestPatchOperation, RequestPatchPlacement};
use crate::model::{CurrentPublicNameClaim, CurrentPublicNameOwnerKind};
use crate::payload::MAX_REQUEST_PATCH_PAYLOAD_BYTES;

use super::{
    MAX_REQUEST_PATCH_JSON_DEPTH, RequestPatchRuleInput, RequestPatchVariantInput, normalize_rules,
    normalize_suffix,
};

pub const REQUEST_PATCH_RULES_SCHEMA_VERSION: u32 = 1;
pub const REQUEST_PATCH_RULES_DIGEST_DOMAIN: &str = "request_patch.rules";
const REQUEST_PATCH_PAYLOAD_DEPTH: usize = MAX_REQUEST_PATCH_JSON_DEPTH + 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestPatchVariantRoot {
    pub id: i64,
    pub source_id: i64,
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
    pub version_no: i64,
    pub suffix: Option<String>,
    pub is_enabled: bool,
    pub expose_in_models: bool,
    pub rules_schema_version: u32,
    pub rules_payload: String,
    pub payload_hash: ContentDigest,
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
pub enum RequestPatchRulePayloadV1 {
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

impl RequestPatchRulePayloadV1 {
    pub const fn ordinal(&self) -> u16 {
        match self {
            Self::Set { ordinal, .. } | Self::Remove { ordinal, .. } => *ordinal,
        }
    }

    fn to_input(&self) -> RequestPatchRuleInput {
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
    digest: ContentDigest,
    rules: Vec<RequestPatchRulePayloadV1>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestPatchScopeState {
    pub source_provider_id: i64,
    pub model_provider_id: Option<i64>,
    pub model_has_current_source_binding: bool,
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
    #[error("Request Patch Source/Model scope is invalid")]
    InvalidScope,
    #[error("Request Patch rules payload is invalid")]
    InvalidRulesPayload,
    #[error("Request Patch rule identity is invalid")]
    InvalidRuleIdentity,
    #[error("Request Patch revision or version overflow")]
    Overflow,
}

impl RequestPatchRulesPayload {
    pub fn from_inputs(
        inputs: &[RequestPatchRuleInput],
    ) -> Result<Self, VersionedRequestPatchError> {
        let normalized =
            normalize_rules(inputs).map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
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
                        Ok(RequestPatchRulePayloadV1::Set {
                            ordinal,
                            placement: rule.placement,
                            target: rule.target,
                            value_json,
                            description: rule.description,
                        })
                    }
                    RequestPatchOperation::Remove => Ok(RequestPatchRulePayloadV1::Remove {
                        ordinal,
                        placement: rule.placement,
                        target: rule.target,
                        description: rule.description,
                    }),
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        Self::from_rules(rules)
    }

    pub fn decode(
        canonical: &str,
        digest: ContentDigest,
    ) -> Result<Self, VersionedRequestPatchError> {
        let codec = payload_codec()?;
        let canonicalized = codec
            .canonicalize(canonical.as_bytes())
            .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        if canonicalized.as_slice() != canonical.as_bytes()
            || ContentDigest::compute(
                REQUEST_PATCH_RULES_DIGEST_DOMAIN,
                REQUEST_PATCH_RULES_SCHEMA_VERSION,
                &canonicalized,
            )
            .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?
                != digest
        {
            return Err(VersionedRequestPatchError::InvalidRulesPayload);
        }
        let rules: Vec<RequestPatchRulePayloadV1> = codec
            .decode(canonical.as_bytes())
            .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        Self::validate_rules(&rules)?;
        Ok(Self {
            canonical: canonical.to_string(),
            digest,
            rules,
        })
    }

    fn from_rules(
        rules: Vec<RequestPatchRulePayloadV1>,
    ) -> Result<Self, VersionedRequestPatchError> {
        Self::validate_rules(&rules)?;
        let canonical = payload_codec()?
            .encode(&rules)
            .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        let digest = ContentDigest::compute(
            REQUEST_PATCH_RULES_DIGEST_DOMAIN,
            REQUEST_PATCH_RULES_SCHEMA_VERSION,
            &canonical,
        )
        .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        let canonical = String::from_utf8(canonical.into_vec())
            .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        Ok(Self {
            canonical,
            digest,
            rules,
        })
    }

    fn validate_rules(
        rules: &[RequestPatchRulePayloadV1],
    ) -> Result<(), VersionedRequestPatchError> {
        if rules
            .iter()
            .enumerate()
            .any(|(index, rule)| usize::from(rule.ordinal()) != index + 1)
        {
            return Err(VersionedRequestPatchError::InvalidRulesPayload);
        }
        let inputs = rules
            .iter()
            .map(RequestPatchRulePayloadV1::to_input)
            .collect::<Vec<_>>();
        let normalized = normalize_rules(&inputs)
            .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        if normalized.len() != rules.len() {
            return Err(VersionedRequestPatchError::InvalidRulesPayload);
        }
        Ok(())
    }

    pub fn canonical(&self) -> &str {
        &self.canonical
    }

    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }

    pub fn rules(&self) -> &[RequestPatchRulePayloadV1] {
        &self.rules
    }
}

impl VersionedRequestPatchVariant {
    pub fn validate(
        &self,
        scope: RequestPatchScopeState,
    ) -> Result<(), VersionedRequestPatchError> {
        if self.root.id <= 0
            || self.root.source_id <= 0
            || self.root.current_version_id != self.current.id
            || self.current.variant_id != self.root.id
            || self.current.version_no <= 0
            || self.root.current_suffix != self.current.suffix
            || self.root.revision < 0
            || self.root.updated_at < self.root.created_at
            || self.current.created_at < 0
        {
            return Err(VersionedRequestPatchError::InvalidOwnership);
        }
        validate_scope(self.root.model_id, scope)?;
        validate_version(&self.current)?;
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
        if input.source_id != self.root.source_id || input.model_id != self.root.model_id {
            return Err(VersionedRequestPatchError::InvalidScope);
        }
        let suffix = normalize_suffix(input.suffix.as_deref())
            .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)?;
        let payload = RequestPatchRulesPayload::from_inputs(&input.rules)?;
        let version = RequestPatchVariantVersion {
            id: new_version_id,
            variant_id: self.root.id,
            version_no: self
                .current
                .version_no
                .checked_add(1)
                .ok_or(VersionedRequestPatchError::Overflow)?,
            suffix,
            is_enabled: input.enabled,
            expose_in_models: input.expose_in_models,
            rules_schema_version: REQUEST_PATCH_RULES_SCHEMA_VERSION,
            rules_payload: payload.canonical().to_string(),
            payload_hash: payload.digest(),
            created_at: now,
        };
        validate_version(&version)?;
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
        let payload = validate_version(&self.current)?;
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
        validate_version(&self.current)?;
        if self.root.deleted_at.is_some()
            || !self.current.is_enabled
            || !self.current.expose_in_models
        {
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
    if scope.source_provider_id <= 0
        || match model_id {
            Some(_) => {
                scope.model_provider_id != Some(scope.source_provider_id)
                    || !scope.model_has_current_source_binding
            }
            None => scope.model_provider_id.is_some() || scope.model_has_current_source_binding,
        }
    {
        Err(VersionedRequestPatchError::InvalidScope)
    } else {
        Ok(())
    }
}

fn validate_version(
    version: &RequestPatchVariantVersion,
) -> Result<RequestPatchRulesPayload, VersionedRequestPatchError> {
    if version.rules_schema_version != REQUEST_PATCH_RULES_SCHEMA_VERSION
        || (version.expose_in_models && (!version.is_enabled || version.suffix.is_none()))
        || version
            .suffix
            .as_deref()
            .is_some_and(|suffix| normalize_suffix(Some(suffix)).is_err())
    {
        return Err(VersionedRequestPatchError::InvalidRulesPayload);
    }
    RequestPatchRulesPayload::decode(&version.rules_payload, version.payload_hash)
}

fn same_behavior(left: &RequestPatchVariantVersion, right: &RequestPatchVariantVersion) -> bool {
    left.suffix == right.suffix
        && left.is_enabled == right.is_enabled
        && left.expose_in_models == right.expose_in_models
        && left.rules_schema_version == right.rules_schema_version
        && left.rules_payload == right.rules_payload
        && left.payload_hash == right.payload_hash
}

fn payload_codec() -> Result<CanonicalJsonCodec, VersionedRequestPatchError> {
    CanonicalJsonCodec::try_new(MAX_REQUEST_PATCH_PAYLOAD_BYTES, REQUEST_PATCH_PAYLOAD_DEPTH)
        .map_err(|_| VersionedRequestPatchError::InvalidRulesPayload)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let payload = RequestPatchRulesPayload::from_inputs(&rules()).unwrap();
        VersionedRequestPatchVariant {
            root: RequestPatchVariantRoot {
                id: 1,
                source_id: 10,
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
                version_no: 1,
                suffix: Some("tools".into()),
                is_enabled: true,
                expose_in_models: true,
                rules_schema_version: REQUEST_PATCH_RULES_SCHEMA_VERSION,
                rules_payload: payload.canonical().into(),
                payload_hash: payload.digest(),
                created_at: 1,
            },
        }
    }

    fn scope() -> RequestPatchScopeState {
        RequestPatchScopeState {
            source_provider_id: 7,
            model_provider_id: Some(7),
            model_has_current_source_binding: true,
        }
    }

    #[test]
    fn rules_and_digest_are_canonical_and_decode_together() {
        let first = RequestPatchRulesPayload::from_inputs(&rules()).unwrap();
        let second = RequestPatchRulesPayload::from_inputs(&rules()).unwrap();
        assert_eq!(first.canonical(), second.canonical());
        assert_eq!(first.digest(), second.digest());
        assert_eq!(
            RequestPatchRulesPayload::decode(first.canonical(), first.digest())
                .unwrap()
                .rules(),
            first.rules()
        );
    }

    #[test]
    fn tampered_payload_or_hash_is_rejected() {
        let payload = RequestPatchRulesPayload::from_inputs(&rules()).unwrap();
        let mut tampered = payload.canonical().to_string();
        tampered.push(' ');
        assert_eq!(
            RequestPatchRulesPayload::decode(&tampered, payload.digest()),
            Err(VersionedRequestPatchError::InvalidRulesPayload)
        );
        assert_eq!(
            RequestPatchRulesPayload::decode(
                payload.canonical(),
                ContentDigest::try_from_slice(&[0; 32]).unwrap()
            ),
            Err(VersionedRequestPatchError::InvalidRulesPayload)
        );
    }

    #[test]
    fn scope_requires_same_provider_and_current_binding() {
        let aggregate = aggregate();
        assert!(aggregate.validate(scope()).is_ok());
        assert_eq!(
            aggregate.validate(RequestPatchScopeState {
                model_provider_id: Some(8),
                ..scope()
            }),
            Err(VersionedRequestPatchError::InvalidScope)
        );
        assert_eq!(
            aggregate.validate(RequestPatchScopeState {
                model_has_current_source_binding: false,
                ..scope()
            }),
            Err(VersionedRequestPatchError::InvalidScope)
        );
    }

    #[test]
    fn update_is_complete_cas_noop_and_suffix_versioned() {
        let aggregate = aggregate();
        let unchanged = RequestPatchVariantInput {
            source_id: 10,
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
