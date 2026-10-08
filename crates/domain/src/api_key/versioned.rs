use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::enums::{Action, RuleScope};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyRoot {
    pub id: i64,
    pub current_version_id: i64,
    pub current_name: String,
    pub description: Option<String>,
    pub revision: i64,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyPolicyVersion {
    pub id: i64,
    pub api_key_id: i64,
    pub version_no: i64,
    pub name: String,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub default_action: Action,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub quota_daily_requests: Option<i64>,
    pub quota_daily_tokens: Option<i64>,
    pub quota_monthly_tokens: Option<i64>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyPolicyAclRule {
    pub api_key_version_id: i64,
    pub rule_order: i32,
    pub is_enabled: bool,
    pub effect: Action,
    pub target_kind: RuleScope,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub logical_model_id: Option<i64>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyCredential {
    pub id: i64,
    pub api_key_id: i64,
    pub api_key_hash: Option<String>,
    pub key_prefix: String,
    pub key_last4: String,
    pub secret_ciphertext: Option<Vec<u8>>,
    pub secret_nonce: Option<Vec<u8>>,
    pub secret_format_version: Option<i32>,
    pub secret_key_fingerprint: Option<String>,
    pub created_at: i64,
    pub revoked_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedApiKeyAggregate {
    pub root: ApiKeyRoot,
    pub current: ApiKeyPolicyVersion,
    pub acl: Vec<ApiKeyPolicyAclRule>,
    pub credentials: Vec<ApiKeyCredential>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiKeyPolicyDraft {
    pub name: String,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub default_action: Action,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub quota_daily_requests: Option<i64>,
    pub quota_daily_tokens: Option<i64>,
    pub quota_monthly_tokens: Option<i64>,
    pub acl: Vec<ApiKeyPolicyAclRuleDraft>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiKeyPolicyAclRuleDraft {
    pub is_enabled: bool,
    pub effect: Action,
    pub target_kind: RuleScope,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub logical_model_id: Option<i64>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiKeyPolicyMutationPlan {
    Noop,
    AppendVersion {
        expected_revision: i64,
        new_revision: i64,
        version: ApiKeyPolicyVersion,
        acl: Vec<ApiKeyPolicyAclRule>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiKeyCredentialRotationPlan {
    Rotate {
        expected_revision: i64,
        new_revision: i64,
        revoke_credential_id: i64,
        revoked_at: i64,
        replacement: ApiKeyCredential,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApiKeyAuthCacheIdentity {
    pub api_key_id: i64,
    pub credential_id: i64,
    pub root_revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum VersionedApiKeyError {
    #[error("API Key revision conflict")]
    RevisionConflict,
    #[error("API Key Root/Version ownership is invalid")]
    InvalidOwnership,
    #[error("API Key Policy value is invalid")]
    InvalidPolicy,
    #[error("API Key ACL order, shape, or target is invalid")]
    InvalidAcl,
    #[error("API Key must have exactly one active Credential")]
    ActiveCredentialCardinality,
    #[error("API Key Credential material shape is invalid")]
    InvalidCredential,
    #[error("API Key Credential cannot be revealed")]
    CredentialNotRevealable,
    #[error("API Key revision or version overflow")]
    Overflow,
}

impl VersionedApiKeyAggregate {
    pub fn validate(&self) -> Result<(), VersionedApiKeyError> {
        if self.root.id <= 0
            || self.root.current_version_id != self.current.id
            || self.current.api_key_id != self.root.id
            || self.current.version_no <= 0
            || self.root.current_name != self.current.name
            || self.root.revision < 0
            || self.root.updated_at < self.root.created_at
        {
            return Err(VersionedApiKeyError::InvalidOwnership);
        }
        validate_policy(&self.current)?;
        validate_acl(self.current.id, &self.acl)?;
        let active = self
            .credentials
            .iter()
            .filter(|credential| credential.revoked_at.is_none())
            .count();
        if (self.root.deleted_at.is_none() && active != 1)
            || (self.root.deleted_at.is_some() && active != 0)
        {
            return Err(VersionedApiKeyError::ActiveCredentialCardinality);
        }
        if self.credentials.iter().any(|credential| {
            credential.api_key_id != self.root.id || credential.validate().is_err()
        }) {
            return Err(VersionedApiKeyError::InvalidCredential);
        }
        Ok(())
    }

    pub fn active_credential(&self) -> Result<&ApiKeyCredential, VersionedApiKeyError> {
        let active = self
            .credentials
            .iter()
            .filter(|credential| credential.revoked_at.is_none())
            .collect::<Vec<_>>();
        if active.len() == 1 {
            Ok(active[0])
        } else {
            Err(VersionedApiKeyError::ActiveCredentialCardinality)
        }
    }

    pub fn plan_policy_update(
        &self,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: ApiKeyPolicyDraft,
    ) -> Result<ApiKeyPolicyMutationPlan, VersionedApiKeyError> {
        self.validate()?;
        if expected_revision != self.root.revision {
            return Err(VersionedApiKeyError::RevisionConflict);
        }
        let version = ApiKeyPolicyVersion {
            id: new_version_id,
            api_key_id: self.root.id,
            version_no: self
                .current
                .version_no
                .checked_add(1)
                .ok_or(VersionedApiKeyError::Overflow)?,
            name: draft.name.trim().to_string(),
            is_enabled: draft.is_enabled,
            expires_at: draft.expires_at,
            default_action: draft.default_action,
            rate_limit_rpm: draft.rate_limit_rpm,
            max_concurrent_requests: draft.max_concurrent_requests,
            quota_daily_requests: draft.quota_daily_requests,
            quota_daily_tokens: draft.quota_daily_tokens,
            quota_monthly_tokens: draft.quota_monthly_tokens,
            created_at: now,
        };
        validate_policy(&version)?;
        let acl = draft
            .acl
            .into_iter()
            .enumerate()
            .map(|(index, rule)| ApiKeyPolicyAclRule {
                api_key_version_id: new_version_id,
                rule_order: i32::try_from(index + 1).unwrap_or(i32::MAX),
                is_enabled: rule.is_enabled,
                effect: rule.effect,
                target_kind: rule.target_kind,
                provider_id: rule.provider_id,
                model_id: rule.model_id,
                logical_model_id: rule.logical_model_id,
                note: rule.note,
            })
            .collect::<Vec<_>>();
        validate_acl(new_version_id, &acl)?;
        if same_policy(&self.current, &version) && same_acl(&self.acl, &acl) {
            return Ok(ApiKeyPolicyMutationPlan::Noop);
        }
        Ok(ApiKeyPolicyMutationPlan::AppendVersion {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(VersionedApiKeyError::Overflow)?,
            version,
            acl,
        })
    }

    pub fn plan_credential_rotation(
        &self,
        expected_revision: i64,
        replacement: ApiKeyCredential,
        now: i64,
    ) -> Result<ApiKeyCredentialRotationPlan, VersionedApiKeyError> {
        self.validate()?;
        if expected_revision != self.root.revision {
            return Err(VersionedApiKeyError::RevisionConflict);
        }
        replacement.validate()?;
        if replacement.api_key_id != self.root.id || replacement.revoked_at.is_some() {
            return Err(VersionedApiKeyError::InvalidCredential);
        }
        Ok(ApiKeyCredentialRotationPlan::Rotate {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(VersionedApiKeyError::Overflow)?,
            revoke_credential_id: self.active_credential()?.id,
            revoked_at: now,
            replacement,
        })
    }

    pub fn current_auth_cache_identity(
        &self,
    ) -> Result<ApiKeyAuthCacheIdentity, VersionedApiKeyError> {
        Ok(ApiKeyAuthCacheIdentity {
            api_key_id: self.root.id,
            credential_id: self.active_credential()?.id,
            root_revision: self.root.revision,
        })
    }
}

impl ApiKeyCredential {
    pub fn validate(&self) -> Result<(), VersionedApiKeyError> {
        if self.id <= 0
            || self.api_key_id <= 0
            || self.key_prefix.is_empty()
            || self.key_prefix.len() > 64
            || self.key_last4.is_empty()
            || self.key_last4.len() > 4
        {
            return Err(VersionedApiKeyError::InvalidCredential);
        }
        let secret_count = [
            self.secret_ciphertext.is_some(),
            self.secret_nonce.is_some(),
            self.secret_format_version.is_some(),
            self.secret_key_fingerprint.is_some(),
        ]
        .into_iter()
        .filter(|present| *present)
        .count();
        if self.revoked_at.is_some() {
            if self.api_key_hash.is_some() || secret_count != 0 {
                return Err(VersionedApiKeyError::InvalidCredential);
            }
        } else if self.api_key_hash.as_ref().is_none_or(String::is_empty)
            || !matches!(secret_count, 0 | 4)
            || self.secret_ciphertext.as_ref().is_some_and(Vec::is_empty)
            || self.secret_nonce.as_ref().is_some_and(Vec::is_empty)
            || self
                .secret_format_version
                .is_some_and(|version| version <= 0)
            || self
                .secret_key_fingerprint
                .as_ref()
                .is_some_and(String::is_empty)
        {
            return Err(VersionedApiKeyError::InvalidCredential);
        }
        Ok(())
    }

    pub fn revealable_secret(&self) -> Result<&[u8], VersionedApiKeyError> {
        self.validate()?;
        if self.revoked_at.is_some() {
            return Err(VersionedApiKeyError::CredentialNotRevealable);
        }
        self.secret_ciphertext
            .as_deref()
            .ok_or(VersionedApiKeyError::CredentialNotRevealable)
    }
}

impl ApiKeyAuthCacheIdentity {
    pub fn accepts(self, current: Self) -> bool {
        self == current
    }
}

fn validate_policy(version: &ApiKeyPolicyVersion) -> Result<(), VersionedApiKeyError> {
    let valid_i32 = |value: Option<i32>| value.is_none_or(|value| value > 0);
    let valid_i64 = |value: Option<i64>| value.is_none_or(|value| value >= 0);
    if version.name.is_empty()
        || version.name.trim() != version.name
        || version.name.chars().count() > 120
        || version.name.chars().any(char::is_control)
        || version.created_at < 0
        || version.expires_at.is_some_and(|value| value < 0)
        || !valid_i32(version.rate_limit_rpm)
        || !valid_i32(version.max_concurrent_requests)
        || !valid_i64(version.quota_daily_requests)
        || !valid_i64(version.quota_daily_tokens)
        || !valid_i64(version.quota_monthly_tokens)
    {
        Err(VersionedApiKeyError::InvalidPolicy)
    } else {
        Ok(())
    }
}

fn validate_acl(
    version_id: i64,
    rules: &[ApiKeyPolicyAclRule],
) -> Result<(), VersionedApiKeyError> {
    let mut scopes = BTreeSet::new();
    for (index, rule) in rules.iter().enumerate() {
        let expected_order =
            i32::try_from(index + 1).map_err(|_| VersionedApiKeyError::InvalidAcl)?;
        let target_shape = match rule.target_kind {
            RuleScope::Provider => {
                rule.provider_id.is_some()
                    && rule.model_id.is_none()
                    && rule.logical_model_id.is_none()
            }
            RuleScope::Model => {
                rule.provider_id.is_some()
                    && rule.model_id.is_some()
                    && rule.logical_model_id.is_none()
            }
            RuleScope::LogicalModel => {
                rule.provider_id.is_none()
                    && rule.model_id.is_none()
                    && rule.logical_model_id.is_some()
            }
        };
        let scope_key = (
            rule.target_kind.clone(),
            rule.provider_id,
            rule.model_id,
            rule.logical_model_id,
        );
        if rule.api_key_version_id != version_id
            || rule.rule_order != expected_order
            || !target_shape
            || !scopes.insert(scope_key)
            || rule.note.as_ref().is_some_and(|note| {
                note.chars().count() > 500 || note.chars().any(char::is_control)
            })
        {
            return Err(VersionedApiKeyError::InvalidAcl);
        }
    }
    Ok(())
}

fn same_policy(left: &ApiKeyPolicyVersion, right: &ApiKeyPolicyVersion) -> bool {
    left.name == right.name
        && left.is_enabled == right.is_enabled
        && left.expires_at == right.expires_at
        && left.default_action == right.default_action
        && left.rate_limit_rpm == right.rate_limit_rpm
        && left.max_concurrent_requests == right.max_concurrent_requests
        && left.quota_daily_requests == right.quota_daily_requests
        && left.quota_daily_tokens == right.quota_daily_tokens
        && left.quota_monthly_tokens == right.quota_monthly_tokens
}

fn same_acl(left: &[ApiKeyPolicyAclRule], right: &[ApiKeyPolicyAclRule]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| {
            left.rule_order == right.rule_order
                && left.is_enabled == right.is_enabled
                && left.effect == right.effect
                && left.target_kind == right.target_kind
                && left.provider_id == right.provider_id
                && left.model_id == right.model_id
                && left.logical_model_id == right.logical_model_id
                && left.note == right.note
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credential(id: i64, revealable: bool) -> ApiKeyCredential {
        ApiKeyCredential {
            id,
            api_key_id: 1,
            api_key_hash: Some(format!("hash-{id}")),
            key_prefix: "ck".into(),
            key_last4: "0001".into(),
            secret_ciphertext: revealable.then(|| vec![1]),
            secret_nonce: revealable.then(|| vec![2]),
            secret_format_version: revealable.then_some(1),
            secret_key_fingerprint: revealable.then(|| "key".into()),
            created_at: 1,
            revoked_at: None,
        }
    }

    fn aggregate() -> VersionedApiKeyAggregate {
        VersionedApiKeyAggregate {
            root: ApiKeyRoot {
                id: 1,
                current_version_id: 10,
                current_name: "operator".into(),
                description: None,
                revision: 4,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
            },
            current: ApiKeyPolicyVersion {
                id: 10,
                api_key_id: 1,
                version_no: 1,
                name: "operator".into(),
                is_enabled: true,
                expires_at: None,
                default_action: Action::Allow,
                rate_limit_rpm: Some(60),
                max_concurrent_requests: Some(2),
                quota_daily_requests: None,
                quota_daily_tokens: None,
                quota_monthly_tokens: None,
                created_at: 1,
            },
            acl: vec![ApiKeyPolicyAclRule {
                api_key_version_id: 10,
                rule_order: 1,
                is_enabled: false,
                effect: Action::Allow,
                target_kind: RuleScope::Provider,
                provider_id: Some(7),
                model_id: None,
                logical_model_id: None,
                note: None,
            }],
            credentials: vec![credential(100, true)],
        }
    }

    #[test]
    fn source_valid_unicode_key_names_are_valid_statistics_labels() {
        for name in ["中".repeat(100), "名".repeat(120), "🦀".repeat(120)] {
            let mut source = aggregate();
            source.root.current_name = name.clone();
            source.current.name = name.clone();
            source.validate().unwrap();
            crate::statistics::operations::OperationsFrozenIdentity {
                id: source.root.id,
                name: Some(name),
            }
            .validate()
            .unwrap();
        }
    }

    #[test]
    fn policy_update_is_complete_versioned_cas_and_noop_aware() {
        let aggregate = aggregate();
        let draft = ApiKeyPolicyDraft {
            name: "operator".into(),
            is_enabled: true,
            expires_at: None,
            default_action: Action::Allow,
            rate_limit_rpm: Some(60),
            max_concurrent_requests: Some(2),
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            acl: vec![ApiKeyPolicyAclRuleDraft {
                is_enabled: false,
                effect: Action::Allow,
                target_kind: RuleScope::Provider,
                provider_id: Some(7),
                model_id: None,
                logical_model_id: None,
                note: None,
            }],
        };
        assert_eq!(
            aggregate
                .plan_policy_update(4, 11, 2, draft.clone())
                .unwrap(),
            ApiKeyPolicyMutationPlan::Noop
        );
        assert_eq!(
            aggregate.plan_policy_update(3, 11, 2, draft),
            Err(VersionedApiKeyError::RevisionConflict)
        );
    }

    #[test]
    fn acl_is_one_based_and_disabled_rules_remain_dependencies() {
        let mut aggregate = aggregate();
        aggregate.acl[0].rule_order = 0;
        assert_eq!(aggregate.validate(), Err(VersionedApiKeyError::InvalidAcl));
        aggregate.acl[0].rule_order = 1;
        assert!(aggregate.validate().is_ok());
    }

    #[test]
    fn verifier_only_credential_authenticates_but_cannot_reveal() {
        let credential = credential(100, false);
        assert!(credential.validate().is_ok());
        assert_eq!(
            credential.revealable_secret(),
            Err(VersionedApiKeyError::CredentialNotRevealable)
        );
    }

    #[test]
    fn unrestricted_policy_preserves_absolute_expiry_and_verifier_only_identity() {
        let mut aggregate = aggregate();
        aggregate.root.revision = 0;
        aggregate.current.version_no = 1;
        aggregate.current.is_enabled = true;
        aggregate.current.expires_at = Some(123456);
        aggregate.current.default_action = Action::Allow;
        aggregate.current.rate_limit_rpm = None;
        aggregate.current.max_concurrent_requests = None;
        aggregate.current.quota_daily_requests = None;
        aggregate.current.quota_daily_tokens = None;
        aggregate.current.quota_monthly_tokens = None;
        aggregate.acl.clear();
        aggregate.credentials = vec![credential(100, false)];
        aggregate.validate().unwrap();
        assert_eq!(aggregate.current.expires_at, Some(123456));
        assert_eq!(aggregate.active_credential().unwrap().id, 100);
        assert_eq!(
            aggregate
                .active_credential()
                .unwrap()
                .api_key_hash
                .as_deref(),
            Some("hash-100")
        );
        assert_eq!(
            aggregate.active_credential().unwrap().revealable_secret(),
            Err(VersionedApiKeyError::CredentialNotRevealable)
        );
    }

    #[test]
    fn rotation_keeps_root_and_rejects_old_cache_identity() {
        let aggregate = aggregate();
        let previous = aggregate.current_auth_cache_identity().unwrap();
        let plan = aggregate
            .plan_credential_rotation(4, credential(101, true), 5)
            .unwrap();
        let ApiKeyCredentialRotationPlan::Rotate { new_revision, .. } = plan;
        let current = ApiKeyAuthCacheIdentity {
            api_key_id: 1,
            credential_id: 101,
            root_revision: new_revision,
        };
        assert!(!previous.accepts(current));
    }

    #[test]
    fn active_credential_cardinality_is_exactly_one() {
        let mut aggregate = aggregate();
        aggregate.credentials.push(credential(101, true));
        assert_eq!(
            aggregate.validate(),
            Err(VersionedApiKeyError::ActiveCredentialCardinality)
        );
    }

    #[test]
    fn deleted_root_requires_all_credentials_revoked() {
        let mut aggregate = aggregate();
        aggregate.root.deleted_at = Some(10);
        assert_eq!(
            aggregate.validate(),
            Err(VersionedApiKeyError::ActiveCredentialCardinality)
        );
        aggregate.credentials[0].api_key_hash = None;
        aggregate.credentials[0].secret_ciphertext = None;
        aggregate.credentials[0].secret_nonce = None;
        aggregate.credentials[0].secret_format_version = None;
        aggregate.credentials[0].secret_key_fingerprint = None;
        aggregate.credentials[0].revoked_at = Some(10);
        assert!(aggregate.validate().is_ok());
    }

    #[test]
    fn zero_quota_is_a_valid_explicit_deny_limit() {
        let mut aggregate = aggregate();
        aggregate.current.quota_daily_requests = Some(0);
        aggregate.current.quota_daily_tokens = Some(0);
        aggregate.current.quota_monthly_tokens = Some(0);
        assert!(aggregate.validate().is_ok());
    }
}
