#[cfg(test)]
use cyder_domain::provider::balance::ProviderBalanceAuthType;
use std::{fmt, sync::Arc};

use axum::http::HeaderMap;
use reqwest::header::{AUTHORIZATION, HeaderName, HeaderValue};
use tokio::time::{Instant, timeout_at};

use {
    crate::config::NonStreamResponseConfig,
    crate::service::{
        app_state::AppState,
        cache::types::CacheProviderKey,
        runtime::{
            GroupItemSelectionStrategy, ProviderKeySelectionFailure, ProviderKeySelectionOutcome,
        },
        secret_encryption::{
            EncryptedSecret, SecretDomain, SecretEncryptionService, SensitiveSecret,
        },
        vertex::get_vertex_token_with_deadline,
    },
    cyder_database::provider::{ProviderApiKeyRepository, StoredProviderApiKey},
    cyder_domain::channel::{ChannelApiAuth, ChannelCredentialForm},
    cyder_domain::enums::ProviderApiKeyMode,
    cyder_domain::request_evidence::{DiagnosticApiSelectionProof, DiagnosticSelectionException},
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
    source: SelectedProviderCredentialSource,
    selection_strategy: GroupItemSelectionStrategy,
    eligible_count: u32,
}

enum SelectedProviderCredentialSource {
    Runtime {
        selected_key: Arc<CacheProviderKey>,
        client: Arc<reqwest::Client>,
    },
    Diagnostic {
        proof: DiagnosticApiSelectionProof,
        summary: cyder_domain::provider::ProviderCredentialSummary,
        use_proxy: bool,
    },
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
    #[cfg(test)]
    pub(crate) fn for_test(provider_id: i64, credential_form: ChannelCredentialForm) -> Self {
        Self {
            source: SelectedProviderCredentialSource::Runtime {
                selected_key: Arc::new(CacheProviderKey {
                    id: 30,
                    provider_id,
                    credential_form,
                    key_mask: "test****test".to_string(),
                    revision: 1,
                    description: None,
                    is_enabled: true,
                    created_at: 1,
                    updated_at: 1,
                    secret_ciphertext: vec![1],
                    secret_nonce: vec![2],
                    secret_format_version: 1,
                    secret_key_fingerprint: "f".repeat(64),
                }),
                client: Arc::new(reqwest::Client::new()),
            },
            selection_strategy: GroupItemSelectionStrategy::Queue,
            eligible_count: 1,
        }
    }

    pub(crate) fn for_diagnostic(
        proof: DiagnosticApiSelectionProof,
        summary: cyder_domain::provider::ProviderCredentialSummary,
        use_proxy: bool,
    ) -> Result<Self, ProviderCredentialError> {
        if summary.id != proof.credential_id()
            || summary.provider_id != proof.identity().provider_id()
            || summary.credential_form
                != proof
                    .identity()
                    .api()
                    .channel_type
                    .definition()
                    .credential_form
            || summary.is_enabled != proof.credential_enabled()
        {
            return Err(ProviderCredentialError::CredentialUnavailable);
        }
        Ok(Self {
            source: SelectedProviderCredentialSource::Diagnostic {
                proof,
                summary,
                use_proxy,
            },
            selection_strategy: GroupItemSelectionStrategy::Queue,
            eligible_count: 1,
        })
    }

    pub(crate) fn key_id(&self) -> i64 {
        match &self.source {
            SelectedProviderCredentialSource::Runtime { selected_key, .. } => selected_key.id,
            SelectedProviderCredentialSource::Diagnostic { summary, .. } => summary.id,
        }
    }

    pub(crate) fn key_mask(&self) -> &str {
        match &self.source {
            SelectedProviderCredentialSource::Runtime { selected_key, .. } => {
                &selected_key.key_mask
            }
            SelectedProviderCredentialSource::Diagnostic { summary, .. } => &summary.key_mask,
        }
    }

    pub(crate) fn selection_strategy(&self) -> GroupItemSelectionStrategy {
        self.selection_strategy
    }

    pub(crate) fn eligible_count(&self) -> u32 {
        self.eligible_count
    }

    pub(crate) fn credential_form(&self) -> ChannelCredentialForm {
        match &self.source {
            SelectedProviderCredentialSource::Runtime { selected_key, .. } => {
                selected_key.credential_form
            }
            SelectedProviderCredentialSource::Diagnostic { summary, .. } => summary.credential_form,
        }
    }

    pub(crate) fn evidence_summary(&self) -> cyder_domain::provider::ProviderCredentialSummary {
        match &self.source {
            SelectedProviderCredentialSource::Runtime { selected_key, .. } => {
                cyder_domain::provider::ProviderCredentialSummary {
                    id: selected_key.id,
                    provider_id: selected_key.provider_id,
                    credential_form: selected_key.credential_form,
                    description: selected_key.description.clone(),
                    key_mask: selected_key.key_mask.clone(),
                    revision: selected_key.revision,
                    is_enabled: selected_key.is_enabled,
                    created_at: selected_key.created_at,
                    updated_at: selected_key.updated_at,
                }
            }
            SelectedProviderCredentialSource::Diagnostic { summary, .. } => summary.clone(),
        }
    }
}

impl fmt::Debug for SelectedProviderCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "SelectedProviderCredential {{ key_id: {}, selection_strategy: {:?}, eligible_count: {}, secret_material: <redacted> }}",
            self.key_id(),
            self.selection_strategy,
            self.eligible_count
        )
    }
}

impl ProviderCredential {
    /// A saved, explicitly selected API-key credential. Selection and enabled
    /// membership must have been checked before its secret is decrypted.
    pub(crate) fn from_saved_api_key(key_id: i64, request_secret: SensitiveSecret) -> Self {
        Self {
            key_id,
            request_secret,
        }
    }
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

async fn materialize_provider_credential_for_channel_auth(
    client: &reqwest::Client,
    auth: ChannelApiAuth,
    key_id: i64,
    secret: SensitiveSecret,
    limits: &NonStreamResponseConfig,
    deadline: Instant,
) -> Result<ProviderCredential, ProviderCredentialError> {
    if Instant::now() >= deadline {
        return Err(ProviderCredentialError::DeadlineExceeded);
    }
    let request_secret = match auth {
        ChannelApiAuth::VertexOauthBearer => SensitiveSecret::new(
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
        ChannelApiAuth::BearerApiKey
        | ChannelApiAuth::GeminiApiKey
        | ChannelApiAuth::AnthropicApiKey => secret,
    };
    Ok(ProviderCredential {
        key_id,
        request_secret,
    })
}

const fn credential_form_for_channel_auth(auth: ChannelApiAuth) -> ChannelCredentialForm {
    match auth {
        ChannelApiAuth::VertexOauthBearer => ChannelCredentialForm::VertexServiceAccount,
        ChannelApiAuth::BearerApiKey
        | ChannelApiAuth::GeminiApiKey
        | ChannelApiAuth::AnthropicApiKey => ChannelCredentialForm::ApiKey,
    }
}

/// Materialize one already-decrypted Provider Credential for an explicit auth
/// contract without constructing or consulting a Source.
#[cfg(test)]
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
    provider_id: i64,
    required_credential_form: ChannelCredentialForm,
    credential_selection_mode: ProviderApiKeyMode,
    use_proxy: bool,
    app_state: &Arc<AppState>,
) -> Result<ProviderCredentialSelectionOutcome, ProviderCredentialError> {
    let client = auxiliary_client(app_state, use_proxy).await?;
    let strategy = GroupItemSelectionStrategy::from(credential_selection_mode);
    let outcome = app_state
        .provider_key_selector()
        .select_provider_key(provider_id, required_credential_form, strategy)
        .await;

    Ok(match outcome {
        ProviderKeySelectionOutcome::Selected {
            strategy,
            eligible_count,
            selected_key,
        } => ProviderCredentialSelectionOutcome::Selected(SelectedProviderCredential {
            source: SelectedProviderCredentialSource::Runtime {
                selected_key,
                client,
            },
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
    auth: ChannelApiAuth,
    app_state: &Arc<AppState>,
) -> Result<ProviderCredential, ProviderCredentialError> {
    match selected.source {
        SelectedProviderCredentialSource::Runtime {
            selected_key,
            client,
        } => {
            if selected_key.credential_form != credential_form_for_channel_auth(auth) {
                return Err(ProviderCredentialError::CredentialUnavailable);
            }
            let encrypted = selected_key
                .encrypted_secret()
                .map_err(|_| ProviderCredentialError::CredentialUnavailable)?;
            let secret = app_state
                .secret_encryption()
                .decrypt_current(SecretDomain::ProviderApiKey(selected_key.id), &encrypted)
                .map_err(|_| ProviderCredentialError::CredentialUnavailable)?;
            materialize_provider_credential_for_channel_auth(
                client.as_ref(),
                auth,
                selected_key.id,
                secret,
                &app_state.infra().proxy_request_config().non_stream_response,
                Instant::now() + app_state.infra().auxiliary_total_timeout(),
            )
            .await
        }
        SelectedProviderCredentialSource::Diagnostic {
            proof, use_proxy, ..
        } => resolve_diagnostic_provider_credential(&proof, use_proxy, auth, app_state).await,
    }
}

/// Resolves a saved key by identity. This is used by explicit manager checks;
/// runtime selection continues to use the split select/materialize path above.
pub async fn resolve_saved_provider_credential(
    provider_id: i64,
    key_id: i64,
    use_proxy: bool,
    auth: ChannelApiAuth,
    app_state: &Arc<AppState>,
) -> Result<ProviderCredential, ProviderCredentialError> {
    let client = auxiliary_client(app_state, use_proxy).await?;
    let stored =
        ProviderApiKeyRepository::get_stored_by_id(&app_state.database(), provider_id, key_id)
            .await
            .map_err(|_| ProviderCredentialError::CredentialUnavailable)?;
    resolve_stored_provider_credential_for_channel_auth(
        &stored,
        auth,
        client.as_ref(),
        app_state.secret_encryption(),
        &app_state.infra().proxy_request_config().non_stream_response,
        Instant::now() + app_state.infra().auxiliary_total_timeout(),
    )
    .await
}

/// Resolves the exact saved credential frozen by a trusted diagnostic proof.
/// A disabled credential is admitted only for an individual credential quick
/// check; ordinary runtime selection remains enabled-only.
pub(crate) async fn resolve_diagnostic_provider_credential(
    proof: &DiagnosticApiSelectionProof,
    use_proxy: bool,
    auth: ChannelApiAuth,
    app_state: &Arc<AppState>,
) -> Result<ProviderCredential, ProviderCredentialError> {
    let client = auxiliary_client(app_state, use_proxy).await?;
    let stored = ProviderApiKeyRepository::get_stored_by_id(
        &app_state.database(),
        proof.identity().provider_id(),
        proof.credential_id(),
    )
    .await
    .map_err(|_| ProviderCredentialError::CredentialUnavailable)?;
    validate_diagnostic_stored_credential(&stored, proof, auth)?;
    resolve_stored_provider_credential_for_channel_auth(
        &stored,
        auth,
        client.as_ref(),
        app_state.secret_encryption(),
        &app_state.infra().proxy_request_config().non_stream_response,
        Instant::now() + app_state.infra().auxiliary_total_timeout(),
    )
    .await
}

fn validate_diagnostic_stored_credential(
    stored: &StoredProviderApiKey,
    proof: &DiagnosticApiSelectionProof,
    auth: ChannelApiAuth,
) -> Result<(), ProviderCredentialError> {
    if stored.id != proof.credential_id()
        || stored.provider_id != proof.identity().provider_id()
        || stored.credential_form != credential_form_for_channel_auth(auth)
        || stored.deleted_at.is_some()
        || stored.is_enabled != proof.credential_enabled()
        || (!stored.is_enabled && !proof.allows(DiagnosticSelectionException::DisabledCredential))
    {
        return Err(ProviderCredentialError::CredentialUnavailable);
    }
    Ok(())
}

/// Wraps a request-local draft secret without persisting or cloning it.
pub async fn resolve_draft_provider_credential(
    key_id: i64,
    secret: SensitiveSecret,
    use_proxy: bool,
    auth: ChannelApiAuth,
    app_state: &Arc<AppState>,
) -> Result<ProviderCredential, ProviderCredentialError> {
    let client = auxiliary_client(app_state, use_proxy).await?;
    materialize_provider_credential_for_channel_auth(
        client.as_ref(),
        auth,
        key_id,
        secret,
        &app_state.infra().proxy_request_config().non_stream_response,
        Instant::now() + app_state.infra().auxiliary_total_timeout(),
    )
    .await
}

pub(crate) async fn resolve_stored_provider_credential_for_channel_auth(
    stored: &StoredProviderApiKey,
    auth: ChannelApiAuth,
    client: &reqwest::Client,
    secret_encryption: &SecretEncryptionService,
    limits: &NonStreamResponseConfig,
    deadline: Instant,
) -> Result<ProviderCredential, ProviderCredentialError> {
    if Instant::now() >= deadline {
        return Err(ProviderCredentialError::DeadlineExceeded);
    }
    if stored.credential_form != credential_form_for_channel_auth(auth) {
        return Err(ProviderCredentialError::CredentialUnavailable);
    }
    let stored_secret = stored
        .stored_secret()
        .map_err(|_| ProviderCredentialError::CredentialUnavailable)?;
    let encrypted = EncryptedSecret::from_stored_envelope(stored_secret.secret().clone())
        .map_err(|_| ProviderCredentialError::CredentialUnavailable)?;
    let secret = secret_encryption
        .decrypt_current(SecretDomain::ProviderApiKey(stored.id), &encrypted)
        .map_err(|_| ProviderCredentialError::CredentialUnavailable)?;
    materialize_provider_credential_for_channel_auth(
        client, auth, stored.id, secret, limits, deadline,
    )
    .await
}

/// Resolve a current Stored Provider Credential for an explicit, Source-free
/// auth contract. The caller owns the absolute deadline and may include its DB
/// revalidation phase under the same deadline before invoking this helper.
#[cfg(test)]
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
#[cfg(test)]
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

/// Apply exactly the auth form declared by a code-owned Channel API.
pub(crate) fn apply_channel_api_auth_header(
    headers: &mut HeaderMap,
    auth: ChannelApiAuth,
    credential: &ProviderCredential,
) -> Result<(), ProviderCredentialError> {
    let header_name = match auth {
        ChannelApiAuth::BearerApiKey | ChannelApiAuth::VertexOauthBearer => AUTHORIZATION,
        ChannelApiAuth::GeminiApiKey => HeaderName::from_static("x-goog-api-key"),
        ChannelApiAuth::AnthropicApiKey => HeaderName::from_static("x-api-key"),
    };
    let secret = credential.expose_for_request();
    let value = if header_name == AUTHORIZATION {
        HeaderValue::try_from(format!("Bearer {secret}"))
    } else {
        HeaderValue::try_from(secret)
    }
    .map_err(|_| ProviderCredentialError::InvalidAuthHeader)?;
    headers.remove(AUTHORIZATION);
    headers.remove("x-api-key");
    headers.remove("x-goog-api-key");
    headers.insert(header_name, value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::http::HeaderValue;

    use super::*;
    use cyder_domain::{
        channel::{
            ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity,
            ChannelType, FrozenChannelApiIdentity, FrozenChannelApiIdentityInput,
            GenerationApiPolicy,
        },
        enums::RequestOperation,
        model_diagnostics::{DiagnosticCaseId, DiagnosticEntryKind},
        request_evidence::{DiagnosticApiSelectionProof, FrozenGenerationApiPolicy},
    };

    fn credential() -> ProviderCredential {
        ProviderCredential::for_test(7, "provider-secret")
    }

    #[test]
    fn channel_auth_header_contract_covers_all_four_code_owned_forms() {
        for (auth, name, expected) in [
            (
                ChannelApiAuth::BearerApiKey,
                "authorization",
                "Bearer provider-secret",
            ),
            (
                ChannelApiAuth::AnthropicApiKey,
                "x-api-key",
                "provider-secret",
            ),
            (
                ChannelApiAuth::GeminiApiKey,
                "x-goog-api-key",
                "provider-secret",
            ),
            (
                ChannelApiAuth::VertexOauthBearer,
                "authorization",
                "Bearer provider-secret",
            ),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer stale"));
            headers.insert("x-api-key", HeaderValue::from_static("stale"));
            headers.insert("x-goog-api-key", HeaderValue::from_static("stale"));
            apply_channel_api_auth_header(&mut headers, auth, &credential()).unwrap();
            assert_eq!(headers.get(name).unwrap(), expected);
            assert_eq!(
                [AUTHORIZATION.as_str(), "x-api-key", "x-goog-api-key"]
                    .into_iter()
                    .map(|header| headers.get_all(header).iter().count())
                    .sum::<usize>(),
                1,
                "auth={auth:?}"
            );
        }
    }

    #[test]
    fn channel_auth_rejects_invalid_secret_without_mutating_existing_headers() {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer existing"));
        let invalid = ProviderCredential::for_test(8, "secret\nheader");
        let before = headers.clone();
        assert_eq!(
            apply_channel_api_auth_header(&mut headers, ChannelApiAuth::BearerApiKey, &invalid,),
            Err(ProviderCredentialError::InvalidAuthHeader)
        );
        assert_eq!(headers, before);
    }

    #[test]
    fn provider_balance_auth_remains_independent_of_channel_api_auth() {
        for auth in ProviderBalanceAuthType::ALL {
            let mut headers = HeaderMap::new();
            apply_provider_credential_auth_header(&mut headers, auth, &credential()).unwrap();
            assert_eq!(
                [AUTHORIZATION.as_str(), "x-api-key", "x-goog-api-key"]
                    .into_iter()
                    .map(|header| headers.get_all(header).iter().count())
                    .sum::<usize>(),
                1,
            );
        }
    }

    #[tokio::test]
    async fn source_free_channel_materialization_obeys_the_caller_deadline() {
        let expired = materialize_provider_credential_for_channel_auth(
            &reqwest::Client::new(),
            ChannelApiAuth::VertexOauthBearer,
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

        for auth in [
            ChannelApiAuth::BearerApiKey,
            ChannelApiAuth::GeminiApiKey,
            ChannelApiAuth::AnthropicApiKey,
        ] {
            let credential = materialize_provider_credential_for_channel_auth(
                &reqwest::Client::new(),
                auth,
                7,
                SensitiveSecret::new("provider-secret".to_string()),
                &crate::config::ProxyRequestConfig::default().non_stream_response,
                Instant::now() + Duration::from_secs(1),
            )
            .await
            .unwrap();
            assert_eq!(credential.key_id(), 7);
            assert_eq!(credential.expose_for_request(), "provider-secret");
        }
    }

    #[tokio::test]
    async fn source_free_stored_credential_failure_is_safe() {
        let config: crate::config::SecretEncryptionConfig = serde_yaml::from_str(
            "encryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
        )
        .unwrap();
        let encryption = SecretEncryptionService::from_config(&config);
        let mut stored = StoredProviderApiKey {
            id: 91,
            provider_id: 9,
            credential_form: ChannelCredentialForm::ApiKey,
            description: Some("safe description".to_string()),
            key_mask: "secret-marker-prefix****last".to_string(),
            revision: 1,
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

        let error = resolve_stored_provider_credential_for_channel_auth(
            &stored,
            ChannelApiAuth::BearerApiKey,
            &reqwest::Client::new(),
            &encryption,
            &crate::config::ProxyRequestConfig::default().non_stream_response,
            Instant::now() + Duration::from_secs(1),
        )
        .await
        .expect_err("an incomplete stored envelope must fail closed");
        assert_eq!(error, ProviderCredentialError::CredentialUnavailable);
        let rendered = error.to_string();
        assert!(!rendered.contains("secret-marker-prefix"));
        assert!(!rendered.contains("last"));

        stored.credential_form = ChannelCredentialForm::VertexServiceAccount;
        let mismatch = resolve_stored_provider_credential_for_channel_auth(
            &stored,
            ChannelApiAuth::BearerApiKey,
            &reqwest::Client::new(),
            &encryption,
            &crate::config::ProxyRequestConfig::default().non_stream_response,
            Instant::now() + Duration::from_secs(1),
        )
        .await;
        assert!(matches!(
            mismatch,
            Err(ProviderCredentialError::CredentialUnavailable)
        ));
    }

    #[test]
    fn credential_debug_redacts_secret() {
        let rendered = format!("{:?}", credential());
        assert!(!rendered.contains("provider-secret"));
        assert!(rendered.contains("<redacted>"));
    }

    #[test]
    fn selected_credential_debug_keeps_only_non_secret_selection_facts() {
        let selected = SelectedProviderCredential {
            source: SelectedProviderCredentialSource::Runtime {
                selected_key: Arc::new(CacheProviderKey {
                    id: 7,
                    provider_id: 1,
                    credential_form: ChannelCredentialForm::ApiKey,
                    key_mask: "sensitive-prefix****last".to_string(),
                    revision: 1,
                    description: None,
                    is_enabled: true,
                    created_at: 1,
                    updated_at: 1,
                    secret_ciphertext: vec![1, 2, 3, 4],
                    secret_nonce: vec![0; 24],
                    secret_format_version: 1,
                    secret_key_fingerprint: "fingerprint".to_string(),
                }),
                client: Arc::new(reqwest::Client::new()),
            },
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

    #[test]
    fn model_diagnostics_disabled_credential_requires_exact_quick_check_proof() {
        let identity = FrozenChannelApiIdentity::try_new_current(FrozenChannelApiIdentityInput {
            provider_id: 9,
            provider_version_id: 10,
            model_id: 11,
            model_version_id: 12,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses,
            },
            request_contract: ApiRequestContractId::Responses,
            rules_version: CHANNEL_RULES_VERSION,
        })
        .unwrap();
        let proof = DiagnosticApiSelectionProof::capture(
            DiagnosticEntryKind::CredentialQuick,
            DiagnosticCaseId::ConversationTextNonStreaming,
            identity,
            RequestOperation::Conversation,
            false,
            91,
            true,
            true,
            false,
            true,
            FrozenGenerationApiPolicy::capture(
                9,
                10,
                ChannelType::Openai,
                GenerationApiPolicy::initial(ChannelType::Openai),
            )
            .unwrap(),
        )
        .unwrap();
        let mut stored = StoredProviderApiKey {
            id: 91,
            provider_id: 9,
            credential_form: ChannelCredentialForm::ApiKey,
            description: None,
            key_mask: "sk-test****test".to_string(),
            revision: 1,
            secret_ciphertext: Some(vec![1]),
            secret_nonce: Some(vec![2]),
            secret_format_version: Some(1),
            secret_key_fingerprint: Some("f".repeat(64)),
            secret_hmac: Some("h".repeat(64)),
            deleted_at: None,
            is_enabled: false,
            created_at: 1,
            updated_at: 1,
        };
        assert!(
            validate_diagnostic_stored_credential(&stored, &proof, ChannelApiAuth::BearerApiKey)
                .is_ok()
        );
        stored.is_enabled = true;
        assert_eq!(
            validate_diagnostic_stored_credential(&stored, &proof, ChannelApiAuth::BearerApiKey),
            Err(ProviderCredentialError::CredentialUnavailable)
        );
        stored.is_enabled = false;
        stored.provider_id = 99;
        assert_eq!(
            validate_diagnostic_stored_credential(&stored, &proof, ChannelApiAuth::BearerApiKey),
            Err(ProviderCredentialError::CredentialUnavailable)
        );
    }
}
