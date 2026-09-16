use std::{fmt, sync::Arc, time::Duration};

use axum::http::HeaderMap;
use reqwest::header::{AUTHORIZATION, HeaderName, HeaderValue};
use tokio::time::{Instant, timeout_at};

use {
    crate::config::NonStreamResponseConfig,
    crate::service::{
        app_state::AppState,
        cache::types::{CacheProvider, CacheProviderKey, CacheUpstreamSource},
        runtime::{
            GroupItemSelectionStrategy, ProviderKeySelectionFailure, ProviderKeySelectionOutcome,
        },
        secret_encryption::{
            EncryptedSecret, SecretDomain, SecretEncryptionService, SensitiveSecret,
        },
        upstream_profile::{UpstreamAuthProfile, upstream_runtime_profile},
        vertex::get_vertex_token_with_deadline,
    },
    cyder_database::provider::{ProviderApiKeyRepository, StoredProviderApiKey},
    cyder_domain::enums::{UpstreamProfileType, UpstreamProtocol},
    cyder_domain::provider::{ProviderAggregate, balance::ProviderBalanceAuthType},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderCredentialError {
    RuntimeStateUnavailable,
    NoEnabledCredential,
    CredentialUnavailable,
    VertexTokenUnavailable,
    ProxyRequiredButNotConfigured,
    UnsupportedProtocol,
    InvalidAuthHeader,
    DeadlineExceeded,
}

impl fmt::Display for ProviderCredentialError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::RuntimeStateUnavailable => "provider credential runtime state is unavailable",
            Self::NoEnabledCredential => "provider has no enabled credential",
            Self::CredentialUnavailable => {
                "provider credential is unavailable; create a new credential"
            }
            Self::VertexTokenUnavailable => "Vertex OAuth token is unavailable",
            Self::ProxyRequiredButNotConfigured => {
                "provider requires the global proxy, but no proxy is configured"
            }
            Self::UnsupportedProtocol => "provider does not support the requested protocol",
            Self::InvalidAuthHeader => "provider credential cannot be used as an auth header",
            Self::DeadlineExceeded => "provider credential deadline expired",
        })
    }
}

impl std::error::Error for ProviderCredentialError {}

/// A request-scoped upstream credential. The contained secret is zeroized on
/// drop, cannot be cloned, and never appears in Debug output.
pub struct ProviderCredential {
    key_id: i64,
    request_secret: SensitiveSecret,
}

/// Selected provider-key identity plus the already-resolved auxiliary client.
///
/// The masked identity is available before encrypted material is decoded,
/// decrypted, converted to a Vertex token, or placed into an auth header.
pub(crate) struct SelectedProviderCredential {
    selected_key: Arc<CacheProviderKey>,
    client: Arc<reqwest::Client>,
    selection_strategy: GroupItemSelectionStrategy,
    eligible_count: u32,
}

pub(crate) enum ProviderCredentialSelectionOutcome {
    Selected(SelectedProviderCredential),
    Failed {
        strategy: GroupItemSelectionStrategy,
        eligible_count: u32,
        failure: ProviderKeySelectionFailure,
    },
}

impl SelectedProviderCredential {
    pub(crate) fn key_id(&self) -> i64 {
        self.selected_key.id
    }

    pub(crate) fn key_prefix(&self) -> &str {
        &self.selected_key.key_prefix
    }

    pub(crate) fn key_last4(&self) -> &str {
        &self.selected_key.key_last4
    }

    pub(crate) fn selection_strategy(&self) -> GroupItemSelectionStrategy {
        self.selection_strategy
    }

    pub(crate) fn eligible_count(&self) -> u32 {
        self.eligible_count
    }
}

impl fmt::Debug for SelectedProviderCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "SelectedProviderCredential {{ key_id: {}, selection_strategy: {:?}, eligible_count: {}, secret_material: <redacted> }}",
            self.selected_key.id, self.selection_strategy, self.eligible_count
        )
    }
}

impl ProviderCredential {
    pub fn key_id(&self) -> i64 {
        self.key_id
    }

    pub(crate) fn expose_for_request(&self) -> &str {
        self.request_secret.expose()
    }

    #[cfg(test)]
    pub(crate) fn for_test(key_id: i64, secret: &str) -> Self {
        Self {
            key_id,
            request_secret: SensitiveSecret::new(secret.to_string()),
        }
    }
}

impl fmt::Debug for ProviderCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "ProviderCredential {{ key_id: {}, request_secret: <redacted> }}",
            self.key_id
        )
    }
}

async fn materialize_provider_credential(
    client: &reqwest::Client,
    profile_type: &UpstreamProfileType,
    key_id: i64,
    secret: SensitiveSecret,
    limits: &NonStreamResponseConfig,
    auxiliary_total_timeout: Duration,
) -> Result<ProviderCredential, ProviderCredentialError> {
    materialize_provider_credential_for_auth(
        client,
        provider_balance_auth_for_upstream(upstream_runtime_profile(profile_type).auth),
        key_id,
        secret,
        limits,
        Instant::now() + auxiliary_total_timeout,
    )
    .await
}

/// Materialize one already-decrypted Provider Credential for an explicit auth
/// contract without constructing or consulting a Source.
pub(crate) async fn materialize_provider_credential_for_auth(
    client: &reqwest::Client,
    auth_type: ProviderBalanceAuthType,
    key_id: i64,
    secret: SensitiveSecret,
    limits: &NonStreamResponseConfig,
    deadline: Instant,
) -> Result<ProviderCredential, ProviderCredentialError> {
    if Instant::now() >= deadline {
        return Err(ProviderCredentialError::DeadlineExceeded);
    }
    let request_secret = match auth_type {
        ProviderBalanceAuthType::VertexOauth => SensitiveSecret::new(
            match timeout_at(
                deadline,
                get_vertex_token_with_deadline(client, key_id, secret.expose(), limits, deadline),
            )
            .await
            {
                Ok(Ok(token)) => token,
                Ok(Err(_)) => return Err(ProviderCredentialError::VertexTokenUnavailable),
                Err(_) => return Err(ProviderCredentialError::DeadlineExceeded),
            },
        ),
        _ => secret,
    };

    Ok(ProviderCredential {
        key_id,
        request_secret,
    })
}

const fn provider_balance_auth_for_upstream(auth: UpstreamAuthProfile) -> ProviderBalanceAuthType {
    match auth {
        UpstreamAuthProfile::BearerApiKey => ProviderBalanceAuthType::BearerApiKey,
        UpstreamAuthProfile::GeminiApiKey => ProviderBalanceAuthType::GeminiApiKey,
        UpstreamAuthProfile::AnthropicApiKey => ProviderBalanceAuthType::AnthropicApiKey,
        UpstreamAuthProfile::VertexOAuth => ProviderBalanceAuthType::VertexOauth,
    }
}

async fn auxiliary_client(
    app_state: &AppState,
    use_proxy: bool,
) -> Result<Arc<reqwest::Client>, ProviderCredentialError> {
    app_state
        .infra()
        .auxiliary_client(use_proxy)
        .await
        .map_err(|_| ProviderCredentialError::ProxyRequiredButNotConfigured)
}

/// Selects one enabled encrypted key without decoding or decrypting it.
pub(crate) async fn select_provider_credential(
    provider: &CacheProvider,
    source: &CacheUpstreamSource,
    app_state: &Arc<AppState>,
) -> Result<ProviderCredentialSelectionOutcome, ProviderCredentialError> {
    let client = auxiliary_client(app_state, source.use_proxy).await?;
    let strategy = GroupItemSelectionStrategy::from(provider.provider_api_key_mode.clone());
    let outcome = app_state
        .provider_key_selector()
        .select_provider_key(provider.id, strategy)
        .await;

    Ok(match outcome {
        ProviderKeySelectionOutcome::Selected {
            strategy,
            eligible_count,
            selected_key,
        } => ProviderCredentialSelectionOutcome::Selected(SelectedProviderCredential {
            selected_key,
            client,
            selection_strategy: strategy,
            eligible_count,
        }),
        ProviderKeySelectionOutcome::Failed {
            strategy,
            eligible_count,
            failure,
        } => ProviderCredentialSelectionOutcome::Failed {
            strategy,
            eligible_count,
            failure,
        },
    })
}

/// Decodes and materializes a previously selected provider credential.
pub(crate) async fn materialize_selected_provider_credential(
    selected: SelectedProviderCredential,
    source: &CacheUpstreamSource,
    app_state: &Arc<AppState>,
) -> Result<ProviderCredential, ProviderCredentialError> {
    let encrypted = selected
        .selected_key
        .encrypted_secret()
        .map_err(|_| ProviderCredentialError::CredentialUnavailable)?;
    let secret = app_state
        .secret_encryption()
        .decrypt_current(
            SecretDomain::ProviderApiKey(selected.selected_key.id),
            &encrypted,
        )
        .map_err(|_| ProviderCredentialError::CredentialUnavailable)?;
    materialize_provider_credential(
        selected.client.as_ref(),
        &source.profile_type,
        selected.selected_key.id,
        secret,
        &app_state.infra().proxy_request_config().non_stream_response,
        app_state.infra().auxiliary_total_timeout(),
    )
    .await
}

/// Resolves a saved key by identity. This is used by explicit manager checks;
/// runtime selection continues to use the split select/materialize path above.
pub async fn resolve_saved_provider_credential(
    provider: &ProviderAggregate,
    source: &CacheUpstreamSource,
    key_id: i64,
    app_state: &Arc<AppState>,
) -> Result<ProviderCredential, ProviderCredentialError> {
    let client = auxiliary_client(app_state, source.use_proxy).await?;
    let stored =
        ProviderApiKeyRepository::get_stored_by_id(&app_state.database(), provider.id, key_id)
            .await
            .map_err(|_| ProviderCredentialError::CredentialUnavailable)?;
    resolve_stored_provider_credential_for_auth(
        &stored,
        provider_balance_auth_for_upstream(upstream_runtime_profile(&source.profile_type).auth),
        client.as_ref(),
        app_state.secret_encryption(),
        &app_state.infra().proxy_request_config().non_stream_response,
        Instant::now() + app_state.infra().auxiliary_total_timeout(),
    )
    .await
}

/// Wraps a request-local draft secret without persisting or cloning it.
pub async fn resolve_draft_provider_credential(
    _provider: &ProviderAggregate,
    source: &CacheUpstreamSource,
    key_id: i64,
    secret: SensitiveSecret,
    app_state: &Arc<AppState>,
) -> Result<ProviderCredential, ProviderCredentialError> {
    let client = auxiliary_client(app_state, source.use_proxy).await?;
    materialize_provider_credential(
        client.as_ref(),
        &source.profile_type,
        key_id,
        secret,
        &app_state.infra().proxy_request_config().non_stream_response,
        app_state.infra().auxiliary_total_timeout(),
    )
    .await
}

/// Resolve a current Stored Provider Credential for an explicit, Source-free
/// auth contract. The caller owns the absolute deadline and may include its DB
/// revalidation phase under the same deadline before invoking this helper.
pub(crate) async fn resolve_stored_provider_credential_for_auth(
    stored: &StoredProviderApiKey,
    auth_type: ProviderBalanceAuthType,
    client: &reqwest::Client,
    secret_encryption: &SecretEncryptionService,
    limits: &NonStreamResponseConfig,
    deadline: Instant,
) -> Result<ProviderCredential, ProviderCredentialError> {
    if Instant::now() >= deadline {
        return Err(ProviderCredentialError::DeadlineExceeded);
    }
    let stored_secret = stored
        .stored_secret()
        .map_err(|_| ProviderCredentialError::CredentialUnavailable)?;
    let encrypted = EncryptedSecret::from_stored_envelope(stored_secret.secret().clone())
        .map_err(|_| ProviderCredentialError::CredentialUnavailable)?;
    let secret = secret_encryption
        .decrypt_current(SecretDomain::ProviderApiKey(stored.id), &encrypted)
        .map_err(|_| ProviderCredentialError::CredentialUnavailable)?;
    if Instant::now() >= deadline {
        return Err(ProviderCredentialError::DeadlineExceeded);
    }
    materialize_provider_credential_for_auth(client, auth_type, stored.id, secret, limits, deadline)
        .await
}

/// Apply exactly one of the closed Provider auth headers without consulting a
/// Source. Existing auth headers are removed before inserting the new value.
pub(crate) fn apply_provider_credential_auth_header(
    headers: &mut HeaderMap,
    auth_type: ProviderBalanceAuthType,
    credential: &ProviderCredential,
) -> Result<(), ProviderCredentialError> {
    let header_name = match auth_type {
        ProviderBalanceAuthType::BearerApiKey | ProviderBalanceAuthType::VertexOauth => {
            AUTHORIZATION
        }
        ProviderBalanceAuthType::GeminiApiKey => HeaderName::from_static("x-goog-api-key"),
        ProviderBalanceAuthType::AnthropicApiKey => HeaderName::from_static("x-api-key"),
    };

    let secret = credential.expose_for_request();
    let header_value = if header_name == AUTHORIZATION {
        HeaderValue::try_from(format!("Bearer {secret}"))
            .map_err(|_| ProviderCredentialError::InvalidAuthHeader)?
    } else {
        HeaderValue::try_from(secret).map_err(|_| ProviderCredentialError::InvalidAuthHeader)?
    };

    headers.remove(AUTHORIZATION);
    headers.remove("x-api-key");
    headers.remove("x-goog-api-key");
    headers.insert(header_name, header_value);
    let auth_header_count = [AUTHORIZATION.as_str(), "x-api-key", "x-goog-api-key"]
        .into_iter()
        .map(|name| headers.get_all(name).iter().count())
        .sum::<usize>();
    if auth_header_count != 1 {
        return Err(ProviderCredentialError::InvalidAuthHeader);
    }
    Ok(())
}

pub fn apply_provider_request_auth_header(
    headers: &mut HeaderMap,
    source: &CacheUpstreamSource,
    upstream_protocol: UpstreamProtocol,
    credential: &ProviderCredential,
) -> Result<(), ProviderCredentialError> {
    let profile = upstream_runtime_profile(&source.profile_type);
    if profile.upstream_protocol != upstream_protocol {
        return Err(ProviderCredentialError::UnsupportedProtocol);
    }

    apply_provider_credential_auth_header(
        headers,
        provider_balance_auth_for_upstream(profile.auth),
        credential,
    )
}

pub fn upstream_protocol_for_profile(profile_type: &UpstreamProfileType) -> UpstreamProtocol {
    upstream_runtime_profile(profile_type).upstream_protocol
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;
    use crate::service::cache::types::CacheUpstreamSource;
    use cyder_domain::enums::ProviderApiKeyMode;

    fn provider(profile_type: UpstreamProfileType) -> CacheProvider {
        CacheProvider {
            id: 1,
            version_id: 10,
            provider_key: "provider".to_string(),
            name: "Provider".to_string(),
            provider_api_key_mode: ProviderApiKeyMode::Queue,
            is_enabled: true,
            upstream_sources: vec![CacheUpstreamSource {
                id: 2,
                version_id: 20,
                profile_type,
                reported_cost_profile: cyder_domain::enums::ReportedCostProfile::None,
                base_url: "https://example.com".to_string(),
                use_proxy: false,
                chat_completions_enabled: None,
                chat_completions_path_override: None,
                embeddings_enabled: None,
                embeddings_path_override: None,
                rerank_enabled: None,
                rerank_path_override: None,
                is_enabled: true,
                is_default: true,
            }],
        }
    }

    fn credential() -> ProviderCredential {
        ProviderCredential {
            key_id: 7,
            request_secret: SensitiveSecret::new("provider-secret".to_string()),
        }
    }

    #[test]
    fn auth_header_replaces_all_legacy_auth_headers() {
        let provider = provider(UpstreamProfileType::Gemini);
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer stale"));
        headers.insert("x-api-key", HeaderValue::from_static("stale"));
        headers.insert("x-goog-api-key", HeaderValue::from_static("stale"));

        apply_provider_request_auth_header(
            &mut headers,
            &provider.upstream_sources[0],
            UpstreamProtocol::Gemini,
            &credential(),
        )
        .expect("gemini auth should apply");

        assert!(headers.get(AUTHORIZATION).is_none());
        assert!(headers.get("x-api-key").is_none());
        assert_eq!(headers.get("x-goog-api-key").unwrap(), "provider-secret");
    }

    #[test]
    fn auth_header_contract_covers_supported_protocols() {
        for (profile_type, api_type, name, expected) in [
            (
                UpstreamProfileType::Openai,
                UpstreamProtocol::Openai,
                "authorization",
                "Bearer provider-secret",
            ),
            (
                UpstreamProfileType::OpenaiCompatible,
                UpstreamProtocol::Openai,
                "authorization",
                "Bearer provider-secret",
            ),
            (
                UpstreamProfileType::GeminiOpenai,
                UpstreamProtocol::Openai,
                "authorization",
                "Bearer provider-secret",
            ),
            (
                UpstreamProfileType::Responses,
                UpstreamProtocol::Responses,
                "authorization",
                "Bearer provider-secret",
            ),
            (
                UpstreamProfileType::Gemini,
                UpstreamProtocol::Gemini,
                "x-goog-api-key",
                "provider-secret",
            ),
            (
                UpstreamProfileType::Vertex,
                UpstreamProtocol::Gemini,
                "authorization",
                "Bearer provider-secret",
            ),
            (
                UpstreamProfileType::Anthropic,
                UpstreamProtocol::Anthropic,
                "x-api-key",
                "provider-secret",
            ),
        ] {
            let provider = provider(profile_type.clone());
            let mut headers = HeaderMap::new();
            apply_provider_request_auth_header(
                &mut headers,
                &provider.upstream_sources[0],
                api_type,
                &credential(),
            )
            .expect("supported auth should apply");
            assert_eq!(headers.get(name).unwrap(), expected);
            assert_eq!(
                [AUTHORIZATION.as_str(), "x-api-key", "x-goog-api-key"]
                    .into_iter()
                    .map(|name| headers.get_all(name).iter().count())
                    .sum::<usize>(),
                1,
                "profile={profile_type:?}"
            );
        }
    }

    #[test]
    fn source_free_auth_header_contract_covers_all_four_explicit_types() {
        for (auth_type, name, expected) in [
            (
                ProviderBalanceAuthType::BearerApiKey,
                "authorization",
                "Bearer provider-secret",
            ),
            (
                ProviderBalanceAuthType::AnthropicApiKey,
                "x-api-key",
                "provider-secret",
            ),
            (
                ProviderBalanceAuthType::GeminiApiKey,
                "x-goog-api-key",
                "provider-secret",
            ),
            (
                ProviderBalanceAuthType::VertexOauth,
                "authorization",
                "Bearer provider-secret",
            ),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer stale"));
            headers.insert("x-api-key", HeaderValue::from_static("stale"));
            headers.insert("x-goog-api-key", HeaderValue::from_static("stale"));
            apply_provider_credential_auth_header(&mut headers, auth_type, &credential()).unwrap();
            assert_eq!(headers.get(name).unwrap(), expected);
            assert_eq!(
                [AUTHORIZATION.as_str(), "x-api-key", "x-goog-api-key"]
                    .into_iter()
                    .map(|header| headers.get_all(header).iter().count())
                    .sum::<usize>(),
                1,
                "auth_type={auth_type:?}"
            );
        }
    }

    #[tokio::test]
    async fn source_free_materialization_obeys_the_caller_absolute_deadline() {
        let expired = materialize_provider_credential_for_auth(
            &reqwest::Client::new(),
            ProviderBalanceAuthType::VertexOauth,
            7,
            SensitiveSecret::new("sensitive-invalid-vertex-material".to_string()),
            &crate::config::ProxyRequestConfig::default().non_stream_response,
            Instant::now(),
        )
        .await;
        assert!(matches!(
            expired,
            Err(ProviderCredentialError::DeadlineExceeded)
        ));

        let bearer = materialize_provider_credential_for_auth(
            &reqwest::Client::new(),
            ProviderBalanceAuthType::BearerApiKey,
            7,
            SensitiveSecret::new("provider-secret".to_string()),
            &crate::config::ProxyRequestConfig::default().non_stream_response,
            Instant::now() + Duration::from_secs(1),
        )
        .await
        .unwrap();
        assert_eq!(bearer.key_id(), 7);
        assert_eq!(bearer.expose_for_request(), "provider-secret");
    }

    #[tokio::test]
    async fn source_free_stored_credential_failure_is_safe_and_does_not_require_a_source() {
        let database = cyder_database::TestDatabase::new_sqlite_default(
            "provider-credential-source-free-invalid.sqlite",
        )
        .await;
        let app_state = crate::service::app_state::create_test_app_state(database).await;
        let stored = StoredProviderApiKey {
            id: 91,
            provider_id: 9,
            description: Some("safe description".to_string()),
            key_prefix: "secret-marker-prefix".to_string(),
            key_last4: "last".to_string(),
            secret_ciphertext: None,
            secret_nonce: None,
            secret_format_version: None,
            secret_key_fingerprint: None,
            secret_hmac: None,
            deleted_at: None,
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
        };

        let error = resolve_stored_provider_credential_for_auth(
            &stored,
            ProviderBalanceAuthType::BearerApiKey,
            &reqwest::Client::new(),
            app_state.secret_encryption(),
            &app_state.infra().proxy_request_config().non_stream_response,
            Instant::now() + Duration::from_secs(1),
        )
        .await
        .expect_err("an incomplete stored envelope must fail closed");
        assert_eq!(error, ProviderCredentialError::CredentialUnavailable);
        let rendered = error.to_string();
        assert!(!rendered.contains("secret-marker-prefix"));
        assert!(!rendered.contains("last"));
    }

    #[test]
    fn source_profile_and_protocol_mismatch_rejects_credential_before_header_mutation() {
        let provider = provider(UpstreamProfileType::Gemini);
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer existing"));

        let error = apply_provider_request_auth_header(
            &mut headers,
            &provider.upstream_sources[0],
            UpstreamProtocol::Openai,
            &credential(),
        )
        .expect_err("mismatched source profile must fail closed");

        assert_eq!(error, ProviderCredentialError::UnsupportedProtocol);
        assert_eq!(headers.get(AUTHORIZATION).unwrap(), "Bearer existing");
        assert!(headers.get("x-goog-api-key").is_none());
    }

    #[test]
    fn credential_debug_redacts_secret() {
        let rendered = format!("{:?}", credential());
        assert!(!rendered.contains("provider-secret"));
        assert!(rendered.contains("<redacted>"));
    }

    #[test]
    fn selected_credential_debug_keeps_masked_identity_in_request_record_only() {
        let selected = SelectedProviderCredential {
            selected_key: Arc::new(CacheProviderKey {
                id: 7,
                provider_id: 1,
                key_prefix: "sensitive-prefix".to_string(),
                key_last4: "last".to_string(),
                secret_ciphertext: vec![1, 2, 3, 4],
                secret_nonce: vec![0; 24],
                secret_format_version: 1,
                secret_key_fingerprint: "fingerprint".to_string(),
            }),
            client: Arc::new(reqwest::Client::new()),
            selection_strategy: GroupItemSelectionStrategy::Queue,
            eligible_count: 1,
        };

        let rendered = format!("{selected:?}");
        assert!(!rendered.contains("sensitive-prefix"));
        assert!(!rendered.contains("last"));
        assert!(!rendered.contains("fingerprint"));
        assert!(rendered.contains("key_id: 7"));
        assert!(rendered.contains("eligible_count: 1"));
        assert!(rendered.contains("<redacted>"));
    }
}
