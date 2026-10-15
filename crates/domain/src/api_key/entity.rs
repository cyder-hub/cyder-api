use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[cfg(any(test, feature = "test-support"))]
use crate::enums::Action;

/// Current root state and the single live credential used for authentication.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApiKey {
    pub id: i64,
    pub user_id: i64,
    pub credential_id: i64,
    pub revision: i64,
    pub api_key_hash: String,
    pub key_mask: String,
    pub name: String,
    pub description: Option<String>,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub revoked_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Source-schema identity for frozen historical fixtures only.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HistoricalApiKey {
    pub id: i64,
    pub current_version_id: i64,
    pub credential_id: i64,
    pub revision: i64,
    pub api_key_hash: String,
    pub key_prefix: String,
    pub key_last4: String,
    pub name: String,
    pub description: Option<String>,
    pub default_action: Action,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub quota_daily_requests: Option<i64>,
    pub quota_daily_tokens: Option<i64>,
    pub quota_monthly_tokens: Option<i64>,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiKeyAuthenticationState {
    Active,
    Disabled { name: String },
    Expired { name: String, expires_at: i64 },
    InvalidOrDeleted,
}

pub fn classify_api_key_authentication(api_key: &ApiKey, now_ms: i64) -> ApiKeyAuthenticationState {
    classify_api_key_authentication_snapshot(
        &api_key.name,
        api_key.is_enabled,
        api_key.expires_at,
        api_key.revoked_at.is_some(),
        now_ms,
    )
}

/// Classifies an immutable API-key snapshot without requiring persistence-only
/// fields or secret material.
pub fn classify_api_key_authentication_snapshot(
    name: &str,
    is_enabled: bool,
    expires_at: Option<i64>,
    is_deleted: bool,
    now_ms: i64,
) -> ApiKeyAuthenticationState {
    if is_deleted {
        return ApiKeyAuthenticationState::InvalidOrDeleted;
    }
    if !is_enabled {
        return ApiKeyAuthenticationState::Disabled {
            name: name.to_string(),
        };
    }
    if let Some(expires_at) = expires_at.filter(|expires_at| *expires_at <= now_ms) {
        return ApiKeyAuthenticationState::Expired {
            name: name.to_string(),
            expires_at,
        };
    }
    ApiKeyAuthenticationState::Active
}

pub fn hash_api_key(secret: &str) -> String {
    format!("{:x}", Sha256::digest(secret.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authentication_state_preserves_disabled_expired_and_deleted_precedence() {
        let mut api_key = ApiKey {
            name: "operator".to_string(),
            is_enabled: true,
            expires_at: Some(100),
            ..ApiKey::default()
        };
        assert_eq!(
            classify_api_key_authentication(&api_key, 99),
            ApiKeyAuthenticationState::Active
        );
        assert!(matches!(
            classify_api_key_authentication(&api_key, 100),
            ApiKeyAuthenticationState::Expired {
                expires_at: 100,
                ..
            }
        ));
        api_key.is_enabled = false;
        assert!(matches!(
            classify_api_key_authentication(&api_key, 100),
            ApiKeyAuthenticationState::Disabled { .. }
        ));
        api_key.revoked_at = Some(1);
        assert_eq!(
            classify_api_key_authentication(&api_key, 100),
            ApiKeyAuthenticationState::InvalidOrDeleted
        );
    }

    #[test]
    fn authentication_snapshot_classifier_matches_entity_semantics_without_secrets() {
        assert_eq!(
            classify_api_key_authentication_snapshot("operator", true, Some(100), false, 99),
            ApiKeyAuthenticationState::Active
        );
        assert!(matches!(
            classify_api_key_authentication_snapshot("operator", true, Some(100), false, 100),
            ApiKeyAuthenticationState::Expired {
                expires_at: 100,
                ..
            }
        ));
        assert!(matches!(
            classify_api_key_authentication_snapshot("operator", false, Some(100), false, 100),
            ApiKeyAuthenticationState::Disabled { .. }
        ));
        assert_eq!(
            classify_api_key_authentication_snapshot("operator", false, Some(100), true, 100),
            ApiKeyAuthenticationState::InvalidOrDeleted
        );
    }
}
