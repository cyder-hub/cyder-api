use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::schema::enum_def::Action;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApiKey {
    pub id: i64,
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
    if api_key.deleted_at.is_some() {
        return ApiKeyAuthenticationState::InvalidOrDeleted;
    }
    if !api_key.is_enabled {
        return ApiKeyAuthenticationState::Disabled {
            name: api_key.name.clone(),
        };
    }
    if let Some(expires_at) = api_key
        .expires_at
        .filter(|expires_at| *expires_at <= now_ms)
    {
        return ApiKeyAuthenticationState::Expired {
            name: api_key.name.clone(),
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
        api_key.deleted_at = Some(1);
        assert_eq!(
            classify_api_key_authentication(&api_key, 100),
            ApiKeyAuthenticationState::InvalidOrDeleted
        );
    }
}
