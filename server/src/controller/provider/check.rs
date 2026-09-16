use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftCheckModel {
    model_kind: ModelKind,
    upstream_model_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CheckProviderPayload {
    model_id: Option<i64>,
    draft_model: Option<DraftCheckModel>,
    provider_credential_id: Option<i64>,
    provider_credential: Option<String>,
}

#[derive(Serialize)]
pub(super) struct SourceEvidence {
    source_id: i64,
    profile_type: UpstreamProfileType,
    provider_credential_id: Option<i64>,
}

pub(super) struct ProviderCheckRequest {
    pub(super) url: String,
    pub(super) headers: HeaderMap,
    pub(super) body: Value,
}

const fn provider_check_profile_type_name(profile_type: UpstreamProfileType) -> &'static str {
    match profile_type {
        UpstreamProfileType::Openai => "OPENAI",
        UpstreamProfileType::OpenaiCompatible => "OPENAI_COMPATIBLE",
        UpstreamProfileType::Vertex => "VERTEX",
        UpstreamProfileType::Responses => "RESPONSES",
        UpstreamProfileType::Anthropic => "ANTHROPIC",
        UpstreamProfileType::Gemini => "GEMINI",
        UpstreamProfileType::GeminiOpenai => "GEMINI_OPENAI",
    }
}

pub(super) fn provider_check_patch_error(err: ProxyError) -> ManagerApiError {
    let formatted_error = err.to_string();
    match err.code() {
        ProxyErrorCode::InvalidRequestError | ProxyErrorCode::UpstreamInvalidRequestError => {
            ManagerApiError::ParamInvalid(Some(err.operator_message().to_string()))
        }
        _ => ManagerApiError::InternalServerError(Some(formatted_error)),
    }
}

async fn resolve_provider_check_request_patches(
    app_state: &Arc<AppState>,
    provider: &ProviderAggregate,
    cache_model: Option<&CacheModel>,
    source: &crate::service::cache::types::CacheUpstreamSource,
) -> Result<Vec<RuntimeResolvedRequestPatch>, ManagerApiError> {
    let cache_provider = app_state
        .catalog()
        .get_provider_by_id(provider.id)
        .await
        .map_err(|error| ManagerApiError::InternalServerError(Some(error.to_string())))?
        .ok_or_else(|| {
            ManagerApiError::InternalServerError(Some(format!(
                "Provider {} is missing from the trusted catalog",
                provider.id
            )))
        })?;
    let variants = app_state
        .catalog()
        .get_request_patch_variants()
        .await
        .map_err(|error| ManagerApiError::InternalServerError(Some(error.to_string())))?;
    let plan = resolve_request_patch_plan(
        variants.as_ref(),
        source.id,
        cache_model.map(|model| model.id),
        None,
    );
    let trace = runtime_request_patch_trace_from_plan(
        source,
        cache_model.map(|model| model.id),
        None,
        plan,
    );
    if let Some(error) = trace.execution_error(
        &cache_provider.provider_key,
        cache_model.map_or("<provider-check>", |model| model.model_name.as_str()),
    ) {
        return Err(provider_check_patch_error(error));
    }

    Ok(trace.applied_rules)
}

async fn build_provider_check_request_pre_auth(
    source: &UpstreamSource,
    model_name: &str,
    request_patches: &[RuntimeResolvedRequestPatch],
) -> Result<ProviderCheckRequest, ManagerApiError> {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let cache_source = crate::service::cache::types::CacheUpstreamSource {
        id: source.id,
        version_id: 0,
        profile_type: source.profile_type,
        reported_cost_profile: source.reported_cost_profile,
        base_url: source.base_url.clone(),
        use_proxy: source.use_proxy,
        chat_completions_enabled: source.chat_completions_enabled,
        chat_completions_path_override: source.chat_completions_path_override.clone(),
        embeddings_enabled: source.embeddings_enabled,
        embeddings_path_override: source.embeddings_path_override.clone(),
        rerank_enabled: source.rerank_enabled,
        rerank_path_override: source.rerank_path_override.clone(),
        is_enabled: source.is_enabled,
        is_default: source.is_default,
    };
    let mut request = match source.profile_type {
        UpstreamProfileType::Gemini | UpstreamProfileType::Vertex => ProviderCheckRequest {
            url: gemini_operation_target_url(
                &source.base_url,
                model_name,
                GeminiModelOperation::GenerateContent,
            )
            .map_err(|error| {
                ManagerApiError::ParamInvalid(Some(format!(
                    "Source does not support Gemini generateContent check: {error}"
                )))
            })?
            .to_string(),
            headers: sanitize_gemini_request_headers(&headers),
            body: gemini_source_check_body(),
        },
        UpstreamProfileType::OpenaiCompatible => ProviderCheckRequest {
            url: resolve_source_operation_url(&cache_source, UpstreamOperation::ChatCompletions)
                .map_err(source_chat_check_error)?,
            headers,
            body: json!({
                "model": model_name,
                "messages": [
                    {
                        "role": "user",
                        "content": "hi"
                    }
                ]
            }),
        },
        UpstreamProfileType::Anthropic => {
            enforce_anthropic_version_header(&mut headers);
            ProviderCheckRequest {
                url: anthropic_messages_url(&source.base_url).map_err(|error| {
                    ManagerApiError::ParamInvalid(Some(format!(
                        "Source does not support Anthropic Messages check: {error}"
                    )))
                })?,
                headers,
                body: json!({
                    "model": model_name,
                    "max_tokens": 1,
                    "messages": [
                        {
                            "role": "user",
                            "content": "hi"
                        }
                    ]
                }),
            }
        }
        UpstreamProfileType::Openai | UpstreamProfileType::GeminiOpenai => ProviderCheckRequest {
            url: resolve_source_operation_url(&cache_source, UpstreamOperation::ChatCompletions)
                .map_err(source_chat_check_error)?,
            headers,
            body: json!({
                "model": model_name,
                "messages": [
                    {
                        "role": "user",
                        "content": "hi"
                    }
                ]
            }),
        },
        UpstreamProfileType::Responses => ProviderCheckRequest {
            url: join_base_url_and_operation_path(&source.base_url, "responses").map_err(
                |error| {
                    ManagerApiError::ParamInvalid(Some(format!(
                        "Source does not support Responses check: {error}"
                    )))
                },
            )?,
            headers,
            body: json!({
                "model": model_name,
                "input": "hi",
                "store": false,
                "stream": false,
                "max_output_tokens": 1
            }),
        },
    };

    let upstream_protocol = upstream_protocol_for_profile(&cache_source.profile_type);
    request.body = finalize_request_data(
        request.body,
        upstream_protocol,
        &cache_source.profile_type,
        "source-check",
    );
    let mut url = Url::parse(&request.url).map_err(|e| {
        ManagerApiError::ParamInvalid(Some(format!("Failed to parse request URL: {}", e)))
    })?;
    apply_request_patches(
        &mut request.body,
        &mut url,
        &mut request.headers,
        request_patches,
    )
    .map_err(provider_check_patch_error)?;
    if upstream_protocol == UpstreamProtocol::Anthropic {
        enforce_anthropic_version_header(&mut request.headers);
    }
    if matches!(
        upstream_protocol,
        UpstreamProtocol::Openai
            | UpstreamProtocol::Responses
            | UpstreamProtocol::Anthropic
            | UpstreamProtocol::Gemini
    ) {
        validate_final_generation_request(
            &request.body,
            upstream_protocol,
            &cache_source.profile_type,
        )
        .map_err(|error| {
            ManagerApiError::ParamInvalid(Some(format!(
                "final target Profile validation failed at {error}"
            )))
        })?;
    }
    if upstream_protocol == UpstreamProtocol::Gemini {
        validate_gemini_pre_auth_target(
            &url,
            &request.headers,
            GeminiModelOperation::GenerateContent,
        )
        .map_err(|error| {
            ManagerApiError::ParamInvalid(Some(format!(
                "final Gemini target validation failed: {error}"
            )))
        })?;
    }
    request.url = url.to_string();

    Ok(request)
}

/// Provider Check does not create gateway request evidence, so its transient
/// Source projection deliberately uses Version identity zero. Persisted proxy
/// execution always receives the real Version from the trusted catalog.
fn cache_source_from_check_projection(
    source: &UpstreamSource,
) -> crate::service::cache::types::CacheUpstreamSource {
    crate::service::cache::types::CacheUpstreamSource {
        id: source.id,
        version_id: 0,
        profile_type: source.profile_type,
        reported_cost_profile: source.reported_cost_profile,
        base_url: source.base_url.clone(),
        use_proxy: source.use_proxy,
        chat_completions_enabled: source.chat_completions_enabled,
        chat_completions_path_override: source.chat_completions_path_override.clone(),
        embeddings_enabled: source.embeddings_enabled,
        embeddings_path_override: source.embeddings_path_override.clone(),
        rerank_enabled: source.rerank_enabled,
        rerank_path_override: source.rerank_path_override.clone(),
        is_enabled: source.is_enabled,
        is_default: source.is_default,
    }
}

#[cfg(test)]
pub(super) async fn build_provider_check_request(
    _provider: &ProviderAggregate,
    source: &UpstreamSource,
    credential: &ProviderCredential,
    model_name: &str,
    request_patches: &[RuntimeResolvedRequestPatch],
) -> Result<ProviderCheckRequest, ManagerApiError> {
    let mut request =
        build_provider_check_request_pre_auth(source, model_name, request_patches).await?;
    let cache_source = cache_source_from_check_projection(&source);
    apply_provider_request_auth_header(
        &mut request.headers,
        &cache_source,
        upstream_protocol_for_profile(&source.profile_type),
        credential,
    )
    .map_err(provider_credential_error)?;
    Ok(request)
}

fn source_chat_check_error(error: impl std::fmt::Display) -> ManagerApiError {
    ManagerApiError::ParamInvalid(Some(format!("Source does not support Chat check: {error}")))
}

fn validate_source_for_chat_check(
    source: &crate::service::cache::types::CacheUpstreamSource,
) -> Result<(), ManagerApiError> {
    if matches!(
        source.profile_type,
        UpstreamProfileType::Openai
            | UpstreamProfileType::OpenaiCompatible
            | UpstreamProfileType::GeminiOpenai
    ) {
        resolve_source_operation_url(source, UpstreamOperation::ChatCompletions)
            .map_err(source_chat_check_error)?;
    }
    Ok(())
}

fn provider_credential_error(error: ProviderCredentialError) -> ManagerApiError {
    match error {
        ProviderCredentialError::CredentialUnavailable => {
            ManagerApiError::ProviderApiKeySecretUnavailable
        }
        ProviderCredentialError::RuntimeStateUnavailable => {
            ManagerApiError::ProviderRuntimeRefreshFailed
        }
        ProviderCredentialError::NoEnabledCredential
        | ProviderCredentialError::VertexTokenUnavailable
        | ProviderCredentialError::ProxyRequiredButNotConfigured
        | ProviderCredentialError::UnsupportedProtocol
        | ProviderCredentialError::InvalidAuthHeader
        | ProviderCredentialError::DeadlineExceeded => {
            ManagerApiError::ParamInvalid(Some(error.to_string()))
        }
    }
}

fn normalize_source_for_outbound(
    mut source: UpstreamSource,
) -> Result<UpstreamSource, ManagerApiError> {
    source.base_url = normalize_provider_base_url(&source.base_url).map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "upstream source base URL is invalid and must be repaired before use: {error}"
        )))
    })?;
    Ok(source)
}

fn profile_type_label(profile_type: &UpstreamProfileType) -> &'static str {
    match profile_type {
        UpstreamProfileType::Openai => "OpenAI",
        UpstreamProfileType::Gemini => "Gemini",
        UpstreamProfileType::Vertex => "Vertex",
        UpstreamProfileType::OpenaiCompatible => "OpenAI Compatible",
        UpstreamProfileType::Anthropic => "Anthropic",
        UpstreamProfileType::Responses => "Responses",
        UpstreamProfileType::GeminiOpenai => "Gemini OpenAI",
    }
}

fn base_url_host(base_url: &str) -> String {
    let trimmed = base_url.trim();
    if let Ok(url) = Url::parse(trimmed) {
        if let Some(host) = url.host_str() {
            return match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_string(),
            };
        }
    }

    trimmed
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/')
        .split('/')
        .next()
        .unwrap_or(trimmed)
        .to_string()
}

pub(super) fn generated_provider_name(
    profile_type: &UpstreamProfileType,
    base_url: &str,
) -> String {
    let host = base_url_host(base_url);
    if host.is_empty() {
        profile_type_label(profile_type).to_string()
    } else {
        format!("{} {}", profile_type_label(profile_type), host)
    }
}

fn normalize_optional_text(value: Option<String>) -> Option<String> {
    value
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
}

pub(super) fn base_error_message(error: &ManagerApiError) -> String {
    match error {
        ManagerApiError::ParamInvalid(msg) => msg
            .clone()
            .unwrap_or_else(|| "request params invalid".to_string()),
        ManagerApiError::DatabaseFatal(msg) => msg
            .clone()
            .unwrap_or_else(|| "database unknown error".to_string()),
        ManagerApiError::DatabaseDup(msg) => msg
            .clone()
            .unwrap_or_else(|| "some unique keys have conflicted".to_string()),
        ManagerApiError::NotFound(msg) => {
            msg.clone().unwrap_or_else(|| "data not found".to_string())
        }
        ManagerApiError::ApiKeySecretUnavailable => "api key secret is unavailable".to_string(),
        ManagerApiError::ProviderApiKeySecretUnavailable => {
            "provider Credential Secret is unavailable; create a new credential".to_string()
        }
        ManagerApiError::ProviderRuntimeRefreshFailed => {
            "provider configuration was committed, but runtime refresh failed".to_string()
        }
        ManagerApiError::ProviderBalanceUnavailable => {
            "Provider balance queries are unavailable while shutting down".to_string()
        }
        ManagerApiError::PortableConfigRestartRequired => {
            "portable config changed the runtime configuration; restart is required".to_string()
        }
        ManagerApiError::LogicalPublicNameConflict { .. } => {
            "Logical public name is already in use".to_string()
        }
        ManagerApiError::LogicalModelRevisionConflict { .. } => {
            "Logical Model revision is stale".to_string()
        }
        ManagerApiError::ProviderRevisionConflict { .. } => {
            "Provider revision is stale".to_string()
        }
        ManagerApiError::LogicalModelTargetInUse { .. } => {
            "resource is referenced by active Logical Models".to_string()
        }
        ManagerApiError::LifecycleStateConflict { .. } => {
            "lifecycle state changed after preview".to_string()
        }
        ManagerApiError::PublicNameStateConflict { .. } => {
            "public-name state changed after preview".to_string()
        }
        ManagerApiError::PublicNamePreviewRequired { .. } => {
            "public-name mutation requires Preview/Apply".to_string()
        }
        ManagerApiError::ModelsCatalogUnavailable => "Models Catalog is unavailable".to_string(),
        ManagerApiError::ModelAvailabilityInvariant => {
            "Model Availability snapshot is internally inconsistent".to_string()
        }
        ManagerApiError::RuntimeSyncFailed(_) => {
            "database mutation committed, but runtime synchronization failed".to_string()
        }
        ManagerApiError::Unauthorized(msg) => {
            msg.clone().unwrap_or_else(|| "Unauthorized".to_string())
        }
        ManagerApiError::Forbidden(msg) => msg.clone().unwrap_or_else(|| "Forbidden".to_string()),
        ManagerApiError::StoreError(msg) => msg
            .clone()
            .unwrap_or_else(|| "Application cache/store operation failed".to_string()),
        ManagerApiError::InternalServerError(msg) => msg
            .clone()
            .unwrap_or_else(|| "internal server error".to_string()),
    }
}

pub(super) fn resolve_bootstrap_identity(
    profile_type: &UpstreamProfileType,
    base_url: &str,
    name: Option<String>,
    key: Option<String>,
) -> Result<(String, String), ManagerApiError> {
    let provider_name = normalize_optional_text(name)
        .unwrap_or_else(|| generated_provider_name(profile_type, base_url));

    let provider_key = normalize_optional_text(key).ok_or_else(|| {
        ManagerApiError::ParamInvalid(Some("provider_key must be provided".to_string()))
    })?;

    Ok((provider_name, provider_key))
}

async fn send_provider_check_request(
    client: &reqwest::Client,
    source: &UpstreamSource,
    credential: &ProviderCredential,
    mut check_request: ProviderCheckRequest,
    proxy_timeouts: &ProxyTimeoutConfig,
    response_limits: &NonStreamResponseConfig,
) -> Result<(), ManagerApiError> {
    let cache_source = cache_source_from_check_projection(&source);
    let upstream_protocol = upstream_protocol_for_profile(&source.profile_type);
    apply_provider_request_auth_header(
        &mut check_request.headers,
        &cache_source,
        upstream_protocol,
        credential,
    )
    .map_err(provider_credential_error)?;

    let mut headers = check_request.headers;
    apply_upstream_accept_encoding(&mut headers, false);
    let cancellation = ProxyCancellationContext::new();
    let response = send_with_deadline(
        &cancellation,
        client
            .post(&check_request.url)
            .headers(headers)
            .json(&check_request.body),
        "Provider check request",
        proxy_timeouts,
    )
    .await
    .map_err(|error| ManagerApiError::ParamInvalid(Some(error.public_message().to_string())))?;

    if !response.status().is_success() {
        let status = response.status();
        return Err(ManagerApiError::ParamInvalid(Some(format!(
            "Provider API returned status {}",
            status
        ))));
    }

    if matches!(
        source.profile_type,
        UpstreamProfileType::Gemini | UpstreamProfileType::Vertex
    ) {
        if normalize_content_type(response.headers())
            .is_none_or(|content_type| content_type.essence != "application/json")
        {
            return Err(ManagerApiError::ParamInvalid(Some(
                "Gemini Provider check returned an invalid content type".to_string(),
            )));
        }
        let complete = read_complete_response_body_with_timeouts(
            response,
            response_limits,
            Some(ResponseBodyReadTimeouts {
                first_byte: proxy_timeouts.first_byte(),
                response_idle: proxy_timeouts.response_idle(),
            }),
            |_, _, _| {},
        )
        .await
        .map_err(|error| {
            ManagerApiError::ParamInvalid(Some(format!(
                "Gemini Provider check response could not be read: {error}"
            )))
        })?;
        let body: Value = serde_json::from_slice(&complete.bytes).map_err(|_| {
            ManagerApiError::ParamInvalid(Some(
                "Gemini Provider check returned invalid JSON".to_string(),
            ))
        })?;
        validate_gemini_source_check_response(&body).map_err(|error| {
            ManagerApiError::ParamInvalid(Some(format!("Gemini Provider check failed: {error}")))
        })?;
    } else {
        drop(response);
    }
    Ok(())
}

#[cfg(test)]
pub(super) async fn perform_provider_check(
    client: &reqwest::Client,
    _provider: &ProviderAggregate,
    source: &UpstreamSource,
    credential: &ProviderCredential,
    model_name: &str,
    request_patches: &[RuntimeResolvedRequestPatch],
    proxy_timeouts: &ProxyTimeoutConfig,
    response_limits: &NonStreamResponseConfig,
) -> Result<(), ManagerApiError> {
    let request =
        build_provider_check_request_pre_auth(source, model_name, request_patches).await?;
    send_provider_check_request(
        client,
        source,
        credential,
        request,
        proxy_timeouts,
        response_limits,
    )
    .await
}

pub(super) fn build_bootstrap_response(
    created: BootstrapProviderResult,
    provider_name: String,
    provider_key: String,
    check_result: Option<BootstrapCheckResult>,
) -> BootstrapProviderResponse {
    BootstrapProviderResponse {
        provider: created.provider.into(),
        created_credential: created.created_key,
        created_model: created.created_model,
        provider_name,
        provider_key,
        check_result,
    }
}

pub(super) async fn check_provider(
    State(app_state): State<Arc<AppState>>,
    Path((id, source_id)): Path<(i64, i64)>,
    Json(payload): Json<CheckProviderPayload>,
) -> Result<HttpResult<SourceEvidence>, ManagerApiError> {
    let context = app_state
        .admin()
        .provider
        .prepare_provider_check(
            id,
            source_id,
            PrepareProviderCheckInput {
                model_id: payload.model_id,
                draft_model: payload.draft_model.map(|draft| ProviderCheckDraftModel {
                    model_kind: draft.model_kind,
                    upstream_model_name: draft.upstream_model_name,
                }),
                provider_api_key_id: payload.provider_credential_id,
                provider_api_key: payload.provider_credential,
            },
        )
        .await?;
    let provider = context.provider;
    let source = normalize_source_for_outbound(context.source)?;
    let cache_source = cache_source_from_check_projection(&source);
    validate_source_for_chat_check(&cache_source)?;
    let request_patches = resolve_provider_check_request_patches(
        &app_state,
        &provider,
        context.cache_model.as_ref(),
        &cache_source,
    )
    .await?;
    let check_request = build_provider_check_request_pre_auth(
        &source,
        &context.upstream_model_name,
        &request_patches,
    )
    .await?;
    let provider_api_key_id = context.provider_api_key_id;
    let credential = match (provider_api_key_id, context.provider_api_key) {
        (Some(key_id), _) => {
            resolve_saved_provider_credential(&provider, &cache_source, key_id, &app_state)
                .await
                .map_err(provider_credential_error)?
        }
        (_, Some(api_key)) => resolve_draft_provider_credential(
            &provider,
            &cache_source,
            0,
            SensitiveSecret::new(api_key),
            &app_state,
        )
        .await
        .map_err(provider_credential_error)?,
        (None, None) => {
            return Err(ManagerApiError::ParamInvalid(Some(
                "Either provider_credential_id or provider_credential must be provided."
                    .to_string(),
            )));
        }
    };

    let client = app_state
        .infra()
        .provider_client(source.use_proxy)
        .await
        .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))?;

    let proxy_request_config = app_state.infra().proxy_request_config();
    send_provider_check_request(
        client.as_ref(),
        &source,
        &credential,
        check_request,
        &proxy_request_config.timeouts,
        &proxy_request_config.non_stream_response,
    )
    .await?;
    crate::info_event!(
        "manager.provider_check_succeeded",
        provider_id = provider.id,
        upstream_source_id = source.id,
        source_profile_type = provider_check_profile_type_name(source.profile_type),
        provider_credential_id = provider_api_key_id,
    );
    Ok(HttpResult::new(SourceEvidence {
        source_id: source.id,
        profile_type: source.profile_type,
        provider_credential_id: provider_api_key_id,
    }))
}

pub(super) async fn bootstrap_provider(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<BootstrapProviderPayload>, JsonRejection>,
) -> Result<HttpResult<BootstrapProviderResponse>, ManagerApiError> {
    let payload = provider_json_payload(payload)?;
    let initial_source = payload.initial_source.into_input();
    let effective_base_url = normalize_source_base_url(
        &initial_source.profile_type,
        initial_source.base_url.as_deref(),
    )
    .map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("upstream source base URL {error}")))
    })?;
    let (provider_name, provider_key) = resolve_bootstrap_identity(
        &initial_source.profile_type,
        &effective_base_url,
        payload.name.clone(),
        payload.key.clone(),
    )?;

    let provider_input = BootstrapProviderCommand {
        provider_id: crate::service::id_generator::generate_id(),
        provider_key: provider_key.clone(),
        name: provider_name.clone(),
        source: initial_source,
        provider_api_key_mode: ProviderApiKeyMode::Queue,
        api_key: payload.credential_secret.clone(),
        api_key_description: normalize_optional_text(payload.credential_description.clone()),
        model_name: payload.public_name.clone(),
        real_model_name: normalize_optional_text(payload.upstream_model_name.clone()),
        model_kind: payload.model_kind,
        billing_mode: payload.billing_mode,
    };

    let created = app_state
        .admin()
        .provider
        .bootstrap_provider_persist(provider_input)
        .await?;

    let check_result = if payload.save_and_test && payload.model_kind != ModelKind::Chat {
        Some(BootstrapCheckResult::skipped(
            "Source Check only supports CHAT models; the Provider, Source, credential, and model were saved without a check",
        ))
    } else if payload.save_and_test {
        let source = created
            .provider
            .upstream_sources
            .first()
            .cloned()
            .ok_or_else(|| {
                ManagerApiError::DatabaseFatal(Some("bootstrap source missing".to_string()))
            })?;
        let cache_source = cache_source_from_check_projection(&source);
        let client = app_state.infra().provider_client(source.use_proxy).await;
        let chat_operation = validate_source_for_chat_check(&cache_source);
        let model_name_to_check = created
            .created_model
            .real_model_name
            .clone()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| created.created_model.model_name.clone());

        let cache_model = app_state
            .admin()
            .provider
            .load_provider_check_cache_model(created.created_model.clone())
            .await;
        let request_patches = match cache_model {
            Ok(cache_model) => {
                resolve_provider_check_request_patches(
                    &app_state,
                    &created.provider,
                    Some(&cache_model),
                    &cache_source,
                )
                .await
            }
            Err(error) => Err(error.into()),
        };

        let prepared_check = match (chat_operation, client, request_patches) {
            (Ok(()), Ok(client), Ok(request_patches)) => build_provider_check_request_pre_auth(
                &source,
                &model_name_to_check,
                &request_patches,
            )
            .await
            .map(|request| (client, request)),
            (Err(error), _, _) => Err(error),
            (_, Err(error), _) => Err(ManagerApiError::ParamInvalid(Some(error.to_string()))),
            (_, _, Err(error)) => Err(error),
        };
        let credential_and_request = match prepared_check {
            Ok((client, request)) => resolve_draft_provider_credential(
                &created.provider,
                &cache_source,
                created.created_key.id,
                SensitiveSecret::new(payload.credential_secret),
                &app_state,
            )
            .await
            .map(|credential| (client, credential, request))
            .map_err(provider_credential_error),
            Err(error) => Err(error),
        };
        match credential_and_request {
            Err(error) => Some(BootstrapCheckResult::failed(base_error_message(&error))),
            Ok((client, credential, request)) => {
                let proxy_request_config = app_state.infra().proxy_request_config();
                match send_provider_check_request(
                    client.as_ref(),
                    &source,
                    &credential,
                    request,
                    &proxy_request_config.timeouts,
                    &proxy_request_config.non_stream_response,
                )
                .await
                {
                    Ok(()) => Some(BootstrapCheckResult::success("Provider check succeeded")),
                    Err(e) => Some(BootstrapCheckResult::failed(base_error_message(&e))),
                }
            }
        }
    } else {
        None
    };

    app_state
        .admin()
        .provider
        .record_bootstrap_event(
            &created,
            check_result
                .as_ref()
                .and_then(BootstrapCheckResult::event_success),
        )
        .await;

    Ok(HttpResult::new(build_bootstrap_response(
        created,
        provider_name,
        provider_key,
        check_result,
    )))
}
