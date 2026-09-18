impl RouterFixture {
    fn generation_contract(fixture: &DirectExecutionFixture) -> ApiRequestContractId {
        fixture_request_contract(fixture)
    }

    fn channel_config(channel_type: ChannelType, base_url: &str, use_proxy: bool) -> ChannelConfig {
        match channel_type {
            ChannelType::Openai => ChannelConfig::Openai(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(cyder_domain::channel::ChannelType::Openai),
                base_url_override: Some(format!("{base_url}/v1")),
                use_proxy,
            }),
            ChannelType::Clinepass => ChannelConfig::Clinepass(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(ChannelType::Clinepass),
                base_url_override: Some(format!("{base_url}/api/v1")),
                use_proxy,
            }),
            ChannelType::Deepseek => ChannelConfig::Deepseek(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(ChannelType::Deepseek),
                base_url_override: Some(base_url.to_owned()),
                use_proxy,
            }),
            ChannelType::Anthropic => ChannelConfig::Anthropic(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(cyder_domain::channel::ChannelType::Anthropic),
                base_url_override: Some(format!("{base_url}/v1")),
                use_proxy,
            }),
            ChannelType::Gemini => ChannelConfig::Gemini(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(cyder_domain::channel::ChannelType::Gemini),
                base_url_override: Some(format!("{base_url}/v1beta")),
                use_proxy,
            }),
            ChannelType::VertexAi => ChannelConfig::VertexAi(VertexChannelConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(cyder_domain::channel::ChannelType::VertexAi),
                project: "project-fixture".to_string(),
                location: "us-central1".to_string(),
                use_proxy,
            }),
            ChannelType::OpenaiCompatible => {
                ChannelConfig::OpenaiCompatible(CompatibleApiRootConfig {
                    generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(cyder_domain::channel::ChannelType::OpenaiCompatible),
                    base_url: format!("{base_url}/v1"),
                    use_proxy,
                })
            }
            ChannelType::ResponsesCompatible => {
                ChannelConfig::ResponsesCompatible(CompatibleApiRootConfig {
                    generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(cyder_domain::channel::ChannelType::ResponsesCompatible),
                    base_url: format!("{base_url}/v1"),
                    use_proxy,
                })
            }
            ChannelType::AnthropicCompatible => {
                ChannelConfig::AnthropicCompatible(CompatibleApiRootConfig {
                    generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(cyder_domain::channel::ChannelType::AnthropicCompatible),
                    base_url: format!("{base_url}/v1"),
                    use_proxy,
                })
            }
            ChannelType::GeminiCompatible => {
                ChannelConfig::GeminiCompatible(CompatibleApiRootConfig {
                    generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(cyder_domain::channel::ChannelType::GeminiCompatible),
                    base_url: format!("{base_url}/v1beta"),
                    use_proxy,
                })
            }
        }
    }

    pub(super) async fn new(
        context: TestDatabase,
        fixture: &DirectExecutionFixture,
        base_url: &str,
    ) -> Self {
        Self::new_with_default_action(context, fixture, base_url, Action::Allow).await
    }

    pub(super) async fn new_with_process_metrics(
        context: TestDatabase,
        fixture: &DirectExecutionFixture,
        base_url: &str,
    ) -> Self {
        Self::new_with_default_action_identity_kind_and_process_metrics(
            context,
            fixture,
            base_url,
            Action::Allow,
            "baseline-provider",
            "Baseline Provider",
            "baseline-model",
            ModelKind::Chat,
            true,
        )
        .await
    }

    pub(super) async fn new_deepseek(
        context: TestDatabase,
        fixture: &DirectExecutionFixture,
        base_url: &str,
    ) -> Self {
        Self::new_with_default_action_and_identity(
            context,
            fixture,
            base_url,
            Action::Allow,
            "deepseek-provider",
            "DeepSeek Provider",
            "deepseek-chat",
        )
        .await
    }

    pub(super) async fn new_zen(
        context: TestDatabase,
        fixture: &DirectExecutionFixture,
        base_url: &str,
    ) -> Self {
        Self::new_with_default_action_and_identity(
            context,
            fixture,
            base_url,
            Action::Allow,
            "zen-provider",
            "Zen Provider",
            "zen-chat",
        )
        .await
    }

    async fn new_with_model_kind(
        context: TestDatabase,
        fixture: &DirectExecutionFixture,
        base_url: &str,
        model_kind: ModelKind,
    ) -> Self {
        Self::new_with_default_action_identity_and_kind(
            context,
            fixture,
            base_url,
            Action::Allow,
            "kind-guard-provider",
            "Kind Guard Provider",
            "kind-guard-model",
            model_kind,
        )
        .await
    }

    async fn new_with_default_action(
        context: TestDatabase,
        fixture: &DirectExecutionFixture,
        base_url: &str,
        default_action: Action,
    ) -> Self {
        Self::new_with_default_action_and_identity(
            context,
            fixture,
            base_url,
            default_action,
            "baseline-provider",
            "Baseline Provider",
            "baseline-model",
        )
        .await
    }

    async fn new_with_default_action_and_identity(
        context: TestDatabase,
        fixture: &DirectExecutionFixture,
        base_url: &str,
        default_action: Action,
        provider_key_prefix: &str,
        provider_name_prefix: &str,
        model_name: &str,
    ) -> Self {
        Self::new_with_default_action_identity_and_kind(
            context,
            fixture,
            base_url,
            default_action,
            provider_key_prefix,
            provider_name_prefix,
            model_name,
            ModelKind::Chat,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn new_with_default_action_identity_and_kind(
        context: TestDatabase,
        fixture: &DirectExecutionFixture,
        base_url: &str,
        default_action: Action,
        provider_key_prefix: &str,
        provider_name_prefix: &str,
        model_name: &str,
        model_kind: ModelKind,
    ) -> Self {
        Self::new_with_default_action_identity_kind_and_process_metrics(
            context,
            fixture,
            base_url,
            default_action,
            provider_key_prefix,
            provider_name_prefix,
            model_name,
            model_kind,
            false,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn new_with_default_action_identity_kind_and_process_metrics(
        context: TestDatabase,
        fixture: &DirectExecutionFixture,
        base_url: &str,
        default_action: Action,
        provider_key_prefix: &str,
        provider_name_prefix: &str,
        model_name: &str,
        model_kind: ModelKind,
        process_metrics_enabled: bool,
    ) -> Self {
        let nonce = crate::service::id_generator::generate_id();
        let provider_key = format!("{provider_key_prefix}-{nonce}");
        let provider_name = format!("{provider_name_prefix} {nonce}");
        let fixture_context = context.clone();
        let app_state = if process_metrics_enabled {
            let app_state = Arc::new(
                crate::service::bootstrap::TestAppStateBuilder::new(context)
                    .prometheus_config(PrometheusConfig {
                        enabled: true,
                        secret: None,
                    })
                    .build()
                    .await,
            );
            app_state.catalog().clear_cache().await;
            app_state.catalog().reload().await;
            app_state
        } else {
            create_test_app_state(context).await
        };
        let model_name = format!("{model_name}-{nonce}");
        let bootstrapped = app_state
            .admin()
            .provider
            .bootstrap_provider_persist(BootstrapProviderCommand {
                provider_id: nonce,
                provider_key: provider_key.clone(),
                name: provider_name.clone(),
                channel_type: fixture.channel_type,
                channel_config: Self::channel_config(fixture.channel_type, base_url, false),
                credential_selection_mode: ProviderApiKeyMode::Queue,
                credential: PROVIDER_SECRET.to_string(),
                credential_description: Some("direct execution regression".to_string()),
                model_name,
                real_model_name: Some(UPSTREAM_MODEL.to_string()),
                model_kind,
                billing_mode: cyder_domain::enums::BillingMode::Free,
            })
            .await
            .expect("provider fixture should bootstrap");
        let downstream_key_name = format!("direct-execution-key-{nonce}");
        let created_key = cyder_database::api_key::ApiKeyRepository::create_test_aggregate(
            &app_state.database(),
            &CreateApiKeyPayload {
                name: downstream_key_name.clone(),
                description: Some("direct execution regression".to_string()),
                default_action: Some(default_action),
                is_enabled: Some(true),
                expires_at: None,
                rate_limit_rpm: None,
                max_concurrent_requests: None,
                quota_daily_requests: None,
                quota_daily_tokens: None,
                quota_monthly_tokens: None,
                acl_rules: None,
                credit_account: cyder_database::api_key::CreateApiKeyCreditAccountPayload::zero_balance_for_test(
                    cyder_domain::credit::AccountCurrency::Cny,
                ),
            },
        )
        .await
        .expect("downstream key fixture should create");
        let downstream_api_key_id = created_key.reveal.id;
        let downstream_key = created_key.reveal.api_key;
        Self {
            context: fixture_context,
            app_state,
            downstream_key,
            downstream_key_name,
            downstream_api_key_id,
            provider_id: bootstrapped.provider.id,
            provider_key,
            provider_name,
            channel_type: fixture.channel_type,
            request_contract: Self::generation_contract(fixture),
            provider_key_id: bootstrapped.created_credential.id,
            model_id: bootstrapped.created_model.id,
            model_name: bootstrapped.created_model.model_name,
            canonical_request_ids: AsyncMutex::new(Vec::new()),
        }
    }

    pub(super) async fn remember_canonical_request_id(
        &self,
        response: Response<Body>,
    ) -> Response<Body> {
        if let Some(request_id) = response
            .headers()
            .get(&X_REQUEST_ID)
            .and_then(|value| value.to_str().ok())
        {
            uuid::Uuid::parse_str(request_id).expect("canonical request id should be a UUID");
            self.canonical_request_ids
                .lock()
                .await
                .push(request_id.to_string());
        }
        response
    }

    pub(super) fn requested_model(&self) -> String {
        format!("{}/{}", self.provider_key, self.model_name)
    }

    async fn replace_proxy_request_config(&mut self, proxy_request: ProxyRequestConfig) {
        let mut app_state = (*self.app_state).clone();
        *app_state.infra_mut_for_test() = Arc::new(
            AppInfra::new_with_config(OutboundHttpConfig::default(), proxy_request, None).await,
        );
        self.app_state = Arc::new(app_state);
    }

    fn replace_proxy_request_config_for_timeout_test(&mut self, proxy_request: ProxyRequestConfig) {
        let mut app_state = (*self.app_state).clone();
        *app_state.infra_mut_for_test() =
            Arc::new(AppInfra::new_with_unvalidated_proxy_request_for_test(
                OutboundHttpConfig::default(),
                proxy_request,
            ));
        self.app_state = Arc::new(app_state);
    }

    async fn replace_channel_type(
        &self,
        base_url: &str,
        channel_type: ChannelType,
    ) -> i64 {
        let provider = cyder_database::provider::ProviderVersionedRepository::get(
            &self.app_state.database(),
            self.provider_id,
        )
        .await
        .expect("Provider aggregate should reload before changing channel type");
        self.app_state
            .admin()
            .provider
            .update_provider(
                self.provider_id,
                ProviderUpdateInput {
                    expected_revision: provider.root.revision,
                    name: provider.current.name,
                    is_enabled: provider.current.is_enabled,
                    credential_selection_mode: provider.current.credential_selection_mode,
                    channel_type,
                    channel_config: Self::channel_config(channel_type, base_url, false),
                    balance_query_config: None,
                },
            )
            .await
            .expect("Provider channel type should update with CAS");
        if channel_type == ChannelType::VertexAi {
            self.app_state.infra().set_provider_url_rewrite_for_test(
                "https://us-central1-aiplatform.googleapis.com",
                base_url,
            );
        }
        self.provider_id
    }

    async fn prepare_cached_vertex_credential(&self, access_token: &str) -> i64 {
        let key_id = self.replace_provider_secret(
            r#"{"client_email":"svc@example.com","token_uri":"https://oauth2.googleapis.com/token","private_key_id":"fixture-key","private_key":"not-used-with-cached-token"}"#,
        ).await;
        cache_vertex_token_for_test(key_id, access_token);
        key_id
    }

    async fn set_provider_enabled(&self, is_enabled: bool) {
        let provider = cyder_database::provider::ProviderVersionedRepository::get(
            &self.app_state.database(),
            self.provider_id,
        )
        .await
        .expect("Provider aggregate should load");
        self.app_state
            .admin()
            .provider
            .update_provider(
                self.provider_id,
                ProviderUpdateInput {
                    expected_revision: provider.root.revision,
                    name: provider.current.name,
                    is_enabled,
                    credential_selection_mode: provider.current.credential_selection_mode,
                    channel_type: provider.current.channel_type,
                    channel_config: provider.current.channel_config,
                    balance_query_config: None,
                },
            )
            .await
            .expect("Provider enabled state should update with CAS");
    }

    async fn update_channel_connection(
        &self,
        base_url: Option<String>,
        use_proxy: Option<bool>,
    ) {
        let provider = cyder_database::provider::ProviderVersionedRepository::get(
            &self.app_state.database(),
            self.provider_id,
        )
        .await
        .expect("Provider aggregate should load");
        let channel_config = match provider.current.channel_config.clone() {
            ChannelConfig::Openai(mut value) => {
                value.base_url_override = base_url.or(value.base_url_override);
                value.use_proxy = use_proxy.unwrap_or(value.use_proxy);
                ChannelConfig::Openai(value)
            }
            ChannelConfig::Clinepass(mut value) => {
                value.base_url_override = base_url.or(value.base_url_override);
                value.use_proxy = use_proxy.unwrap_or(value.use_proxy);
                ChannelConfig::Clinepass(value)
            }
            ChannelConfig::Deepseek(mut value) => {
                value.base_url_override = base_url.or(value.base_url_override);
                value.use_proxy = use_proxy.unwrap_or(value.use_proxy);
                ChannelConfig::Deepseek(value)
            }
            ChannelConfig::Anthropic(mut value) => {
                value.base_url_override = base_url.or(value.base_url_override);
                value.use_proxy = use_proxy.unwrap_or(value.use_proxy);
                ChannelConfig::Anthropic(value)
            }
            ChannelConfig::Gemini(mut value) => {
                value.base_url_override = base_url.or(value.base_url_override);
                value.use_proxy = use_proxy.unwrap_or(value.use_proxy);
                ChannelConfig::Gemini(value)
            }
            ChannelConfig::OpenaiCompatible(mut value) => {
                value.base_url = base_url.unwrap_or(value.base_url);
                value.use_proxy = use_proxy.unwrap_or(value.use_proxy);
                ChannelConfig::OpenaiCompatible(value)
            }
            ChannelConfig::ResponsesCompatible(mut value) => {
                value.base_url = base_url.unwrap_or(value.base_url);
                value.use_proxy = use_proxy.unwrap_or(value.use_proxy);
                ChannelConfig::ResponsesCompatible(value)
            }
            ChannelConfig::AnthropicCompatible(mut value) => {
                value.base_url = base_url.unwrap_or(value.base_url);
                value.use_proxy = use_proxy.unwrap_or(value.use_proxy);
                ChannelConfig::AnthropicCompatible(value)
            }
            ChannelConfig::GeminiCompatible(mut value) => {
                value.base_url = base_url.unwrap_or(value.base_url);
                value.use_proxy = use_proxy.unwrap_or(value.use_proxy);
                ChannelConfig::GeminiCompatible(value)
            }
            ChannelConfig::VertexAi(mut value) => {
                assert!(base_url.is_none(), "Vertex has no configurable API root");
                value.use_proxy = use_proxy.unwrap_or(value.use_proxy);
                ChannelConfig::VertexAi(value)
            }
        };
        self.app_state
            .admin()
            .provider
            .update_provider(
                self.provider_id,
                ProviderUpdateInput {
                    expected_revision: provider.root.revision,
                    name: provider.current.name,
                    is_enabled: provider.current.is_enabled,
                    credential_selection_mode: provider.current.credential_selection_mode,
                    channel_type: provider.current.channel_type,
                    channel_config,
                    balance_query_config: None,
                },
            )
            .await
            .expect("Provider connection settings should update with CAS");
    }

    async fn corrupt_channel_base_url_for_test(&self, base_url: impl AsRef<str>) {
        let provider = cyder_database::provider::ProviderVersionedRepository::get(
            &self.app_state.database(),
            self.provider_id,
        )
        .await
        .expect("Provider aggregate should load for invalid fixture");
        let config = match &provider.current.channel_config {
            ChannelConfig::Openai(_) | ChannelConfig::Anthropic(_) | ChannelConfig::Gemini(_) | ChannelConfig::Deepseek(_) | ChannelConfig::Clinepass(_) => {
                serde_json::json!({
                    "base_url_override": base_url.as_ref(),
                    "use_proxy": false
                })
            }
            ChannelConfig::OpenaiCompatible(_)
            | ChannelConfig::ResponsesCompatible(_)
            | ChannelConfig::AnthropicCompatible(_)
            | ChannelConfig::GeminiCompatible(_) => serde_json::json!({
                "base_url": base_url.as_ref(),
                "use_proxy": false
            }),
            ChannelConfig::VertexAi(value) => serde_json::json!({
                "project": base_url.as_ref(),
                "location": value.location,
                "use_proxy": false
            }),
        };
        let mut config = config;
        config["generation_api_policy"] = serde_json::to_value(provider.current.channel_config.generation_api_policy()).unwrap();
        let config = config.to_string();
        self.context
            .replace_provider_version_config_json_for_test(provider.current.id, &config)
            .await;
        self.app_state.catalog().clear_cache().await;
    }

    async fn update_model_unchecked_for_test(&self, update: UpdateModelData) {
        let database = self.app_state.database();
        self.run_models_catalog_fixture_mutation(
            "model",
            self.model_id,
            cyder_database::model::ModelRepository::update(&database, self.model_id, &update),
        )
        .await;
    }

    async fn run_models_catalog_fixture_mutation<T, E, Fut>(
        &self,
        resource_type: &'static str,
        resource_id: i64,
        mutation: Fut,
    ) -> T
    where
        E: std::fmt::Debug,
        Fut: Future<Output = Result<T, E>>,
    {
        let fence = self
            .app_state
            .catalog()
            .begin_models_catalog_mutation()
            .await;
        let value = mutation
            .await
            .expect("unchecked Models Catalog fixture mutation should commit");
        self.app_state
            .catalog()
            .finish_models_catalog_mutation_committed(
                fence,
                crate::service::catalog::ModelsCatalogCommittedResource::new(
                    resource_type,
                    resource_id,
                    None,
                ),
            )
            .await
            .expect("unchecked Models Catalog fixture mutation should publish through the fence");
        value
    }

    async fn update_model_runtime_fields(
        &self,
        billing_mode: Option<cyder_domain::enums::BillingMode>,
        is_enabled: Option<bool>,
        is_direct_access_enabled: Option<bool>,
    ) -> Result<cyder_domain::model::Model, crate::service::admin::model::ModelAdminError> {
        let model = cyder_database::model::ModelVersionedRepository::get(
            &self.app_state.database(),
            self.model_id,
        )
        .await
        .map_err(|error| crate::service::admin::model::ModelAdminError::Invariant(
            Some(error.to_string()),
        ))?;
        self.app_state
            .admin()
            .model
            .update_model(
                self.model_id,
                UpdateModelInput {
                    expected_revision: model.root.revision,
                    public_name: model.current.public_name,
                    upstream_model_name: model.current.upstream_model_name,
                    billing_mode: billing_mode.unwrap_or(model.root.billing_mode),
                    is_enabled: is_enabled.unwrap_or(model.current.is_enabled),
                    direct_access_enabled: is_direct_access_enabled
                        .unwrap_or(model.current.direct_access_enabled),
                },
            )
            .await
    }

    async fn update_model_upstream_name(
        &self,
        upstream_model_name: String,
    ) -> Result<cyder_domain::model::Model, crate::service::admin::model::ModelAdminError> {
        let model = cyder_database::model::ModelVersionedRepository::get(
            &self.app_state.database(),
            self.model_id,
        )
        .await
        .map_err(|error| crate::service::admin::model::ModelAdminError::Invariant(
            Some(error.to_string()),
        ))?;
        self.app_state
            .admin()
            .model
            .update_model(
                self.model_id,
                UpdateModelInput {
                    expected_revision: model.root.revision,
                    public_name: model.current.public_name,
                    upstream_model_name,
                    billing_mode: model.root.billing_mode,
                    is_enabled: model.current.is_enabled,
                    direct_access_enabled: model.current.direct_access_enabled,
                },
            )
            .await
    }

    fn install_recording_persisted_sink(&self) -> Arc<RecordingPersistedSink> {
        let sink = Arc::new(RecordingPersistedSink::default());
        let persisted_sink: Arc<dyn RequestRecordPersistedSink> = sink.clone();
        self.app_state
            .test_persisted_sink()
            .install_observer(persisted_sink);
        sink
    }

    pub(super) async fn send(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
    ) -> Response<Body> {
        self.send_with_client_identity(
            fixture,
            stream,
            body,
            SocketAddr::from(([127, 0, 0, 1], 3000)),
            None,
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            None,
        )
        .await
    }

    pub(super) async fn send_with_downstream_key(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
        downstream_key: &str,
    ) -> Response<Body> {
        self.send_with_client_identity_for_model_and_observer_and_headers_and_key(
            fixture,
            stream,
            body,
            &self.requested_model(),
            SocketAddr::from(([127, 0, 0, 1], 3027)),
            None,
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            None,
            None,
            None,
            downstream_key,
        )
        .await
    }

    pub(super) async fn send_with_headers(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
        headers: &HeaderMap,
    ) -> Response<Body> {
        self.send_with_client_identity_for_model_and_observer_and_headers(
            fixture,
            stream,
            body,
            &self.requested_model(),
            SocketAddr::from(([127, 0, 0, 1], 3025)),
            None,
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            None,
            None,
            Some(headers),
        )
        .await
    }

    pub(super) async fn send_observed_with_headers(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
        observer: crate::logging::TestEventObserver,
        headers: &HeaderMap,
    ) -> Response<Body> {
        self.send_with_client_identity_for_model_and_observer_and_headers(
            fixture,
            stream,
            body,
            &self.requested_model(),
            SocketAddr::from(([127, 0, 0, 1], 3026)),
            None,
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            None,
            Some(observer),
            Some(headers),
        )
        .await
    }

    pub(super) async fn send_observed(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
        observer: crate::logging::TestEventObserver,
    ) -> Response<Body> {
        self.send_with_client_identity_for_model_and_observer(
            fixture,
            stream,
            body,
            &self.requested_model(),
            SocketAddr::from(([127, 0, 0, 1], 3020)),
            None,
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            None,
            Some(observer),
        )
        .await
    }

    pub(super) async fn send_requested_model(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
        requested_model: &str,
    ) -> Response<Body> {
        self.send_with_client_identity_for_model(
            fixture,
            stream,
            body,
            requested_model,
            SocketAddr::from(([127, 0, 0, 1], 3010)),
            None,
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            None,
        )
        .await
    }

    pub(super) async fn send_requested_model_observed(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
        requested_model: &str,
        observer: crate::logging::TestEventObserver,
    ) -> Response<Body> {
        self.send_with_client_identity_for_model_and_observer(
            fixture,
            stream,
            body,
            requested_model,
            SocketAddr::from(([127, 0, 0, 1], 3021)),
            None,
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            None,
            Some(observer),
        )
        .await
    }

    pub(super) async fn send_observed_with_cancellation(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
        cancellation: ProxyCancellationContext,
        observer: crate::logging::TestEventObserver,
    ) -> Response<Body> {
        self.send_with_client_identity_for_model_and_observer(
            fixture,
            stream,
            body,
            &self.requested_model(),
            SocketAddr::from(([127, 0, 0, 1], 3022)),
            None,
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            Some(cancellation),
            Some(observer),
        )
        .await
    }

    pub(super) async fn send_requested_model_with_cancellation(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
        requested_model: &str,
        cancellation: ProxyCancellationContext,
    ) -> Response<Body> {
        self.send_with_client_identity_for_model(
            fixture,
            stream,
            body,
            requested_model,
            SocketAddr::from(([127, 0, 0, 1], 3011)),
            None,
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            Some(cancellation),
        )
        .await
    }

    async fn send_with_cancellation(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
        cancellation: ProxyCancellationContext,
    ) -> Response<Body> {
        self.send_with_client_identity(
            fixture,
            stream,
            body,
            SocketAddr::from(([127, 0, 0, 1], 3005)),
            None,
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            Some(cancellation),
        )
        .await
    }

    async fn send_with_client_identity(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
        peer_addr: SocketAddr,
        forwarded: Option<&str>,
        resolver: Arc<ClientIdentityResolver>,
        cancellation: Option<ProxyCancellationContext>,
    ) -> Response<Body> {
        self.send_with_client_identity_for_model(
            fixture,
            stream,
            body,
            &self.requested_model(),
            peer_addr,
            forwarded,
            resolver,
            cancellation,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_with_client_identity_for_model(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
        requested_model: &str,
        peer_addr: SocketAddr,
        forwarded: Option<&str>,
        resolver: Arc<ClientIdentityResolver>,
        cancellation: Option<ProxyCancellationContext>,
    ) -> Response<Body> {
        self.send_with_client_identity_for_model_and_observer(
            fixture,
            stream,
            body,
            requested_model,
            peer_addr,
            forwarded,
            resolver,
            cancellation,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_with_client_identity_for_model_and_observer(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
        requested_model: &str,
        peer_addr: SocketAddr,
        forwarded: Option<&str>,
        resolver: Arc<ClientIdentityResolver>,
        cancellation: Option<ProxyCancellationContext>,
        observer: Option<crate::logging::TestEventObserver>,
    ) -> Response<Body> {
        self.send_with_client_identity_for_model_and_observer_and_headers(
            fixture,
            stream,
            body,
            requested_model,
            peer_addr,
            forwarded,
            resolver,
            cancellation,
            observer,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_with_client_identity_for_model_and_observer_and_headers(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
        requested_model: &str,
        peer_addr: SocketAddr,
        forwarded: Option<&str>,
        resolver: Arc<ClientIdentityResolver>,
        cancellation: Option<ProxyCancellationContext>,
        observer: Option<crate::logging::TestEventObserver>,
        extra_headers: Option<&HeaderMap>,
    ) -> Response<Body> {
        self.send_with_client_identity_for_model_and_observer_and_headers_and_key(
            fixture,
            stream,
            body,
            requested_model,
            peer_addr,
            forwarded,
            resolver,
            cancellation,
            observer,
            extra_headers,
            &self.downstream_key,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_with_client_identity_for_model_and_observer_and_headers_and_key(
        &self,
        fixture: &DirectExecutionFixture,
        stream: bool,
        body: &Value,
        requested_model: &str,
        peer_addr: SocketAddr,
        forwarded: Option<&str>,
        resolver: Arc<ClientIdentityResolver>,
        cancellation: Option<ProxyCancellationContext>,
        observer: Option<crate::logging::TestEventObserver>,
        extra_headers: Option<&HeaderMap>,
        downstream_key: &str,
    ) -> Response<Body> {
        let path_template = if stream {
            &fixture.downstream_stream_path
        } else {
            &fixture.downstream_path
        };
        let mut uri = path_template.replace("$REQUESTED_MODEL", requested_model);
        let mut builder = Request::builder()
            .method(Method::POST)
            .header(CONTENT_TYPE, "application/json")
            .header(&X_REQUEST_ID, "downstream-forged-request-id")
            .header(&X_CLIENT_REQUEST_ID, DIRECT_CLIENT_REQUEST_ID);
        match fixture.downstream_auth {
            DownstreamAuth::Bearer => {
                builder = builder.header("authorization", format!("Bearer {downstream_key}"))
            }
            DownstreamAuth::XApiKey => builder = builder.header("x-api-key", downstream_key),
            DownstreamAuth::GeminiQuery => {
                let separator = if uri.contains('?') { '&' } else { '?' };
                uri.push(separator);
                uri.push_str("key=");
                uri.push_str(downstream_key);
            }
        }
        let mut request = builder
            .uri(uri)
            .body(Body::from(
                serde_json::to_vec(&render_value(body, requested_model)).unwrap(),
            ))
            .expect("downstream request should build");
        if let Some(extra_headers) = extra_headers {
            for name in extra_headers.keys() {
                for value in extra_headers.get_all(name) {
                    request.headers_mut().append(name.clone(), value.clone());
                }
            }
        }
        if let Some(forwarded) = forwarded {
            request.headers_mut().insert(
                "forwarded",
                forwarded
                    .parse()
                    .expect("test Forwarded header should construct"),
            );
        }
        request
            .extensions_mut()
            .insert(axum::extract::ConnectInfo(peer_addr));
        if let Some(cancellation) = cancellation {
            request.extensions_mut().insert(cancellation);
        }
        if let Some(observer) = observer {
            request.extensions_mut().insert(observer);
        }
        let response = create_proxy_router_for_app_state(resolver, &self.app_state)
            .with_state(Arc::clone(&self.app_state))
            .oneshot(request)
            .await
            .expect("proxy router should respond");
        self.remember_canonical_request_id(response).await
    }

    async fn send_raw_post(
        &self,
        uri: String,
        body: Value,
        auth: DownstreamAuth,
    ) -> Response<Body> {
        self.send_raw_method(Method::POST, uri, Some(body), Some(auth))
            .await
    }

    async fn send_raw_post_with_headers(
        &self,
        uri: String,
        body: Value,
        auth: DownstreamAuth,
        headers: &HeaderMap,
    ) -> Response<Body> {
        self.send_raw_method_with_headers(
            Method::POST,
            uri,
            Some(body),
            Some(auth),
            Some(headers),
        )
        .await
    }

    async fn send_raw_method(
        &self,
        method: Method,
        uri: String,
        body: Option<Value>,
        auth: Option<DownstreamAuth>,
    ) -> Response<Body> {
        self.send_raw_method_with_headers(method, uri, body, auth, None)
            .await
    }

    async fn send_raw_method_with_headers(
        &self,
        method: Method,
        uri: String,
        body: Option<Value>,
        auth: Option<DownstreamAuth>,
        extra_headers: Option<&HeaderMap>,
    ) -> Response<Body> {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header(CONTENT_TYPE, "application/json");
        match auth {
            Some(DownstreamAuth::Bearer) => {
                builder = builder.header("authorization", format!("Bearer {}", self.downstream_key))
            }
            Some(DownstreamAuth::XApiKey) => {
                builder = builder.header("x-api-key", &self.downstream_key)
            }
            Some(DownstreamAuth::GeminiQuery) => {
                panic!("Gemini query authentication must be included in the supplied URI")
            }
            None => {}
        }
        let mut request = builder
            .body(match body {
                Some(body) => Body::from(serde_json::to_vec(&body).unwrap()),
                None => Body::empty(),
            })
            .expect("downstream utility request should build");
        if let Some(extra_headers) = extra_headers {
            for name in extra_headers.keys() {
                for value in extra_headers.get_all(name) {
                    request.headers_mut().append(name.clone(), value.clone());
                }
            }
        }
        request
            .extensions_mut()
            .insert(axum::extract::ConnectInfo(SocketAddr::from((
                [127, 0, 0, 1],
                3001,
            ))));
        let response = create_proxy_router(Arc::new(ClientIdentityResolver::new(
            &ClientIdentityConfig::default(),
        )))
        .with_state(Arc::clone(&self.app_state))
        .oneshot(request)
        .await
        .expect("proxy router should respond");
        self.remember_canonical_request_id(response).await
    }

    async fn send_raw_post_with_cancellation(
        &self,
        uri: String,
        body: Value,
        auth: DownstreamAuth,
        cancellation: ProxyCancellationContext,
    ) -> Response<Body> {
        let mut builder = Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header(CONTENT_TYPE, "application/json");
        match auth {
            DownstreamAuth::Bearer => {
                builder = builder.header("authorization", format!("Bearer {}", self.downstream_key))
            }
            DownstreamAuth::XApiKey => builder = builder.header("x-api-key", &self.downstream_key),
            DownstreamAuth::GeminiQuery => {
                panic!("Gemini query authentication must be included in the supplied URI")
            }
        }
        let mut request = builder
            .body(Body::from(serde_json::to_vec(&body).unwrap()))
            .expect("cancellable downstream utility request should build");
        request
            .extensions_mut()
            .insert(axum::extract::ConnectInfo(SocketAddr::from((
                [127, 0, 0, 1],
                3004,
            ))));
        request.extensions_mut().insert(cancellation);
        let response = create_proxy_router(Arc::new(ClientIdentityResolver::new(
            &ClientIdentityConfig::default(),
        )))
        .with_state(Arc::clone(&self.app_state))
        .oneshot(request)
        .await
        .expect("proxy router should respond");
        self.remember_canonical_request_id(response).await
    }

    async fn send_models(&self, path: &str, auth: DownstreamAuth) -> Response<Body> {
        let mut uri = path.to_string();
        let mut builder = Request::builder().method(Method::GET);
        match auth {
            DownstreamAuth::Bearer => {
                builder = builder.header("authorization", format!("Bearer {}", self.downstream_key))
            }
            DownstreamAuth::XApiKey => builder = builder.header("x-api-key", &self.downstream_key),
            DownstreamAuth::GeminiQuery => {
                let separator = if uri.contains('?') { '&' } else { '?' };
                uri.push(separator);
                uri.push_str("key=");
                uri.push_str(&self.downstream_key);
            }
        }
        let mut request = builder
            .uri(uri)
            .body(Body::empty())
            .expect("models request should build");
        request
            .extensions_mut()
            .insert(axum::extract::ConnectInfo(SocketAddr::from((
                [127, 0, 0, 1],
                3003,
            ))));
        let response = create_proxy_router(Arc::new(ClientIdentityResolver::new(
            &ClientIdentityConfig::default(),
        )))
        .with_state(Arc::clone(&self.app_state))
        .oneshot(request)
        .await
        .expect("proxy models router should respond");
        self.remember_canonical_request_id(response).await
    }

    async fn send_malformed_generation_body(
        &self,
        fixture: &DirectExecutionFixture,
    ) -> Response<Body> {
        let mut uri = fixture
            .downstream_path
            .replace("$REQUESTED_MODEL", &self.requested_model());
        let mut builder = Request::builder()
            .method(Method::POST)
            .header(CONTENT_TYPE, "application/json")
            .header(&X_CLIENT_REQUEST_ID, DIRECT_CLIENT_REQUEST_ID);
        match fixture.downstream_auth {
            DownstreamAuth::Bearer => {
                builder = builder.header("authorization", format!("Bearer {}", self.downstream_key))
            }
            DownstreamAuth::XApiKey => builder = builder.header("x-api-key", &self.downstream_key),
            DownstreamAuth::GeminiQuery => {
                let separator = if uri.contains('?') { '&' } else { '?' };
                uri.push(separator);
                uri.push_str("key=");
                uri.push_str(&self.downstream_key);
            }
        }
        let mut request = builder
            .uri(uri)
            .body(Body::from("{not-json"))
            .expect("malformed downstream request should build");
        request
            .extensions_mut()
            .insert(axum::extract::ConnectInfo(SocketAddr::from((
                [127, 0, 0, 1],
                3002,
            ))));
        let response = create_proxy_router(Arc::new(ClientIdentityResolver::new(
            &ClientIdentityConfig::default(),
        )))
        .with_state(Arc::clone(&self.app_state))
        .oneshot(request)
        .await
        .expect("proxy router should respond");
        self.remember_canonical_request_id(response).await
    }

    pub(super) async fn send_malformed_generation_body_observed(
        &self,
        fixture: &DirectExecutionFixture,
        observer: crate::logging::TestEventObserver,
    ) -> Response<Body> {
        let mut uri = fixture
            .downstream_path
            .replace("$REQUESTED_MODEL", &self.requested_model());
        let mut builder = Request::builder()
            .method(Method::POST)
            .header(CONTENT_TYPE, "application/json")
            .header(&X_CLIENT_REQUEST_ID, DIRECT_CLIENT_REQUEST_ID);
        match fixture.downstream_auth {
            DownstreamAuth::Bearer => {
                builder = builder.header("authorization", format!("Bearer {}", self.downstream_key))
            }
            DownstreamAuth::XApiKey => builder = builder.header("x-api-key", &self.downstream_key),
            DownstreamAuth::GeminiQuery => {
                let separator = if uri.contains('?') { '&' } else { '?' };
                uri.push(separator);
                uri.push_str("key=");
                uri.push_str(&self.downstream_key);
            }
        }
        let mut request = builder
            .uri(uri)
            .body(Body::from("{not-json"))
            .expect("observed malformed downstream request should build");
        request
            .extensions_mut()
            .insert(axum::extract::ConnectInfo(SocketAddr::from((
                [127, 0, 0, 1],
                3023,
            ))));
        request.extensions_mut().insert(observer);
        let response = create_proxy_router(Arc::new(ClientIdentityResolver::new(
            &ClientIdentityConfig::default(),
        )))
        .with_state(Arc::clone(&self.app_state))
        .oneshot(request)
        .await
        .expect("proxy router should respond");
        self.remember_canonical_request_id(response).await
    }

    pub(super) async fn send_unauthenticated_observed(
        &self,
        fixture: &DirectExecutionFixture,
        observer: crate::logging::TestEventObserver,
    ) -> Response<Body> {
        let uri = fixture
            .downstream_path
            .replace("$REQUESTED_MODEL", &self.requested_model());
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header(CONTENT_TYPE, "application/json")
            .header(&X_CLIENT_REQUEST_ID, DIRECT_CLIENT_REQUEST_ID)
            .body(Body::from(
                serde_json::to_vec(&render_value(
                    &fixture.request.downstream,
                    &self.requested_model(),
                ))
                .expect("unauthenticated observed request should serialize"),
            ))
            .expect("unauthenticated observed request should build");
        request
            .extensions_mut()
            .insert(axum::extract::ConnectInfo(SocketAddr::from((
                [127, 0, 0, 1],
                3024,
            ))));
        request.extensions_mut().insert(observer);
        let response = create_proxy_router(Arc::new(ClientIdentityResolver::new(
            &ClientIdentityConfig::default(),
        )))
        .with_state(Arc::clone(&self.app_state))
        .oneshot(request)
        .await
        .expect("proxy router should respond");
        self.remember_canonical_request_id(response).await
    }

    async fn wait_for_record(&self, expected: RequestRecordStatus) -> RequestRecordRow {
        self.wait_for_record_for_provider(self.provider_id, expected)
            .await
    }

    async fn wait_for_record_without_source(
        &self,
        expected: RequestRecordStatus,
    ) -> RequestRecordRow {
        let request_id = self
            .canonical_request_ids
            .lock()
            .await
            .last()
            .cloned()
            .expect("proxy response should have a canonical request id");
        let deadline = Instant::now() + WAIT_TIMEOUT;
        loop {
            self.app_state.flush_request_records().await;
            if let Ok(record) =
                RequestRecordRepository::get_by_request_id(&self.app_state.database(), &request_id)
                    .await
            {
                assert_eq!(record.status, expected);
                assert!(record.provider_id.is_none());
                assert!(record.channel_type_for_test().is_none());
                assert!(record.channel_api_selection_reason_for_test().is_none());
                return record;
            }
            assert!(
                Instant::now() < deadline,
                "RequestRecord {request_id} should reach {expected:?} before deadline; evidence writer: {:?}",
                self.app_state.evidence_writer().snapshot()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn wait_for_record_for_provider(
        &self,
        provider_id: i64,
        expected: RequestRecordStatus,
    ) -> RequestRecordRow {
        let request_id = self
            .canonical_request_ids
            .lock()
            .await
            .last()
            .cloned()
            .expect("proxy response should have a canonical request id");
        let deadline = Instant::now() + WAIT_TIMEOUT;
        let mut last_read_error = None;
        loop {
            self.app_state.flush_request_records().await;
            match RequestRecordRepository::get_by_request_id(
                &self.app_state.database(),
                &request_id,
            )
            .await
            {
                Ok(record) => {
                    assert_eq!(record.status, expected);
                    assert_eq!(record.provider_id, Some(provider_id));
                    if expected == RequestRecordStatus::Success {
                        assert!(record.channel_type_for_test().is_some());
                        assert!(record.actual_upstream_url_for_test().is_some());
                    }
                    if record.channel_type_for_test().is_some() {
                        let reason = record.channel_api_selection_reason_for_test();
                        if record.operation == RequestOperation::Generation {
                            assert!(matches!(reason, Some(
                                cyder_domain::request_evidence::ChannelApiSelectionReason::ProtocolMatch
                                | cyder_domain::request_evidence::ChannelApiSelectionReason::InstanceDefault
                                | cyder_domain::request_evidence::ChannelApiSelectionReason::RemainingLowestLoss
                                | cyder_domain::request_evidence::ChannelApiSelectionReason::RemainingPriority
                            )));
                        } else {
                            assert_eq!(reason, Some(cyder_domain::request_evidence::ChannelApiSelectionReason::OnlyLegalApi));
                        }
                    } else {
                        assert!(record.channel_api_selection_reason_for_test().is_none());
                    }
                    return record;
                }
                Err(error) => last_read_error = Some(format!("{error:?}")),
            }
            assert!(
                Instant::now() < deadline,
                "RequestRecord {request_id} should reach {expected:?} before deadline; last read error: {last_read_error:?}; evidence writer: {:?}",
                self.app_state.evidence_writer().snapshot()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    pub(super) async fn request_records(&self) -> Vec<RequestRecordRow> {
        self.app_state.flush_request_records().await;
        let request_ids = self.canonical_request_ids.lock().await.clone();
        let mut records = Vec::with_capacity(request_ids.len());
        for request_id in request_ids {
            if let Ok(record) =
                RequestRecordRepository::get_by_request_id(&self.app_state.database(), &request_id)
                    .await
            {
                records.push(record);
            }
        }
        records
    }

    async fn wait_for_api_key_lease_release(&self) {
        let deadline = Instant::now() + WAIT_TIMEOUT;
        loop {
            let snapshot = self
                .app_state
                .api_key_governance()
                .get_api_key_governance_snapshot(self.downstream_api_key_id)
                .await
                .expect("API key governance snapshot should load");
            if snapshot.current_concurrency == 0 {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "API key request lease should release before deadline"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn replace_provider_secret(&self, secret: &str) -> i64 {
        self.app_state
            .admin()
            .provider
            .update_provider_credential(
                self.provider_id,
                self.provider_key_id,
                UpdateProviderCredentialInput {
                    description: Some("retired direct execution fixture credential".to_string()),
                    is_enabled: false,
                },
            )
            .await
            .expect("previous Provider credential should be disabled");
        self.app_state
            .admin()
            .provider
            .create_provider_credential(
                self.provider_id,
                CreateProviderCredentialInput {
                    api_key: secret.to_string(),
                    description: Some("direct execution fixture credential".to_string()),
                },
            )
            .await
            .expect("rotated Provider credential should be created")
            .id
    }

    async fn corrupt_provider_secret_ciphertext(&self) {
        ProviderApiKeyRepository::corrupt_secret_ciphertext_for_test(
            &self.app_state.database(),
            self.provider_id,
            self.provider_key_id,
        )
        .await
        .expect("provider credential ciphertext should be corrupted for the test");
        self.app_state
            .catalog()
            .invalidate_provider(self.provider_id, Some(&self.provider_key))
            .await
            .expect("corrupted provider credential should invalidate catalog");
        self.app_state
            .catalog()
            .invalidate_provider_api_keys(self.provider_id)
            .await
            .expect("corrupted provider credential should refresh the key snapshot");
    }

    async fn assert_no_api_key_usage_charge(&self, case_name: &str) {
        self.assert_api_key_known_token_lower_bound(case_name, 0)
            .await;
    }

    async fn assert_api_key_known_token_lower_bound(&self, case_name: &str, expected: i64) {
        let snapshot = self
            .app_state
            .api_key_governance()
            .get_api_key_governance_snapshot(self.downstream_api_key_id)
            .await
            .expect("API key governance snapshot should load");
        assert_eq!(
            snapshot.daily_known_token_lower_bound, expected,
            "{case_name}"
        );
        assert_eq!(
            snapshot.monthly_known_token_lower_bound, expected,
            "{case_name}"
        );
    }
}

async fn assert_single_persisted_terminal_fact(
    sink: &RecordingPersistedSink,
    expected_stage: ExecutionStage,
    expected_visibility: ResponseVisibility,
) {
    let contexts = sink.contexts.lock().await;
    assert_eq!(
        contexts.len(),
        1,
        "exactly one terminal fact should persist"
    );
    assert_eq!(contexts[0].final_error_stage, Some(expected_stage));
    assert_eq!(contexts[0].response_visibility, expected_visibility);
}

async fn assert_initial_cost_evidence(
    app_state: &AppState,
    record: &RequestRecordRow,
    expected_status: RatingStatus,
    case_name: &str,
) {
    let cost_fact = CostFactRepository::load(&app_state.database(), record.internal_record_id())
        .await
        .expect("CostFact should load")
        .expect("dispatched request should have one CostFact");
    assert_eq!(
        cost_fact.fact.status(),
        expected_status,
        "{case_name}: local rating status"
    );
    let projection = CostAnalysisRepository::load_projection(
        &app_state.database(),
        record.internal_record_id(),
        DatabaseWorkload::Foreground,
    )
    .await
    .expect("Cost Analysis projection lookup should succeed")
    .expect("a dispatched terminal request must project after the evidence commit");
    let expected_rating_status = serde_json::to_value(expected_status)
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        projection.parent.rating_status.as_deref(),
        Some(expected_rating_status.as_str()),
        "{case_name}: projected rating status"
    );
}

async fn assert_pre_dispatch_has_no_cost_evidence(
    app_state: &AppState,
    record: &RequestRecordRow,
    case_name: &str,
) {
    let usage = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
        &app_state.database(),
        record.internal_record_id(),
    )
    .await
    .expect("pre-dispatch UsageFact lookup should succeed");
    assert!(usage.is_none(), "{case_name}: no pre-dispatch UsageFact");
    assert!(
        CostFactRepository::load(&app_state.database(), record.internal_record_id())
            .await
            .expect("pre-dispatch CostFact should load")
            .is_none(),
        "{case_name}: no pre-dispatch CostFact"
    );
    let projection = CostAnalysisRepository::load_projection(
        &app_state.database(),
        record.internal_record_id(),
        DatabaseWorkload::Foreground,
    )
    .await
    .expect("pre-dispatch Cost Analysis lookup should succeed")
    .expect("pre-dispatch terminal request must still have a coverage projection");
    assert!(!projection.parent.upstream_dispatched, "{case_name}");
    assert_eq!(projection.parent.rating_status, None, "{case_name}");
    assert_eq!(projection.parent.usage_billability, None, "{case_name}");
}

async fn wait_for_evidence_writer_gauges(
    writer: &EvidenceWriter,
    in_flight: usize,
    queue_depth: usize,
    admission_waiters: usize,
) {
    timeout(WAIT_TIMEOUT, async {
        loop {
            let snapshot = writer.snapshot();
            if snapshot.in_flight == in_flight
                && snapshot.queue_depth == queue_depth
                && snapshot.admission_waiters == admission_waiters
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("Evidence writer gauges should reach the expected state");
}

async fn wait_for_artifact_success(app_state: &AppState, minimum_success_total: u64) {
    timeout(WAIT_TIMEOUT, async {
        loop {
            if app_state.artifact_writer().runtime_snapshot().success_total >= minimum_success_total
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("Artifact writer should complete the expected capture");
}

#[derive(Clone, Copy)]
enum ExpectedStreamArtifact {
    Complete,
    Partial(ArtifactPartialReasonV4),
}

async fn assert_stream_response_facts_with_registered_response_artifacts(
    app_state: &AppState,
    request_id: &str,
    expected_status: u16,
    expected_upstream: ExpectedStreamArtifact,
    expected_downstream: ExpectedStreamArtifact,
) {
    wait_for_artifact_success(app_state, 2).await;
    let record = RequestRecordRepository::get_by_request_id(&app_state.database(), request_id)
        .await
        .expect("stream response facts should persist");
    assert_eq!(record.actual_response_mode, ActualResponseMode::Streaming);
    assert_eq!(
        record.downstream_http_status,
        Some(i32::from(expected_status))
    );
    let artifacts =
        RequestRecordRepository::get_artifacts_by_request_id(&app_state.database(), request_id)
            .await
            .expect("stream request Artifact metadata should query");
    assert_eq!(artifacts.len(), 4, "actual SSE must register four stages");
    assert_eq!(
        artifacts[0].initial_manifest.artifact_kind(),
        cyder_domain::request_evidence::ArtifactKindV4::DownstreamRequest
    );
    assert_eq!(
        artifacts[1].initial_manifest.artifact_kind(),
        cyder_domain::request_evidence::ArtifactKindV4::UpstreamRequest
    );
    let upstream = &artifacts[2].initial_manifest;
    assert_eq!(upstream.artifact_kind(), ArtifactKindV4::UpstreamResponse);
    match expected_upstream {
        ExpectedStreamArtifact::Complete => {
            assert_eq!(
                upstream.capture_outcome(),
                ArtifactCaptureOutcomeV4::Complete,
                "unexpected upstream manifest: {upstream:?}"
            );
            assert_eq!(upstream.partial_reason(), None);
        }
        ExpectedStreamArtifact::Partial(reason) => {
            assert_eq!(
                upstream.capture_outcome(),
                ArtifactCaptureOutcomeV4::Partial
            );
            assert_eq!(upstream.partial_reason(), Some(reason));
        }
    }
    assert!(upstream.original_size_bytes().is_some());
    assert!(upstream.object_key().is_some());

    let downstream = &artifacts[3].initial_manifest;
    assert_eq!(
        downstream.artifact_kind(),
        ArtifactKindV4::DownstreamResponse
    );
    match expected_downstream {
        ExpectedStreamArtifact::Complete => {
            assert_eq!(
                downstream.capture_outcome(),
                ArtifactCaptureOutcomeV4::Complete,
                "unexpected downstream manifest: {downstream:?}"
            );
            assert_eq!(downstream.partial_reason(), None);
        }
        ExpectedStreamArtifact::Partial(reason) => {
            assert_eq!(
                downstream.capture_outcome(),
                ArtifactCaptureOutcomeV4::Partial,
                "unexpected downstream manifest: {downstream:?}"
            );
            assert_eq!(downstream.partial_reason(), Some(reason));
        }
    }
    assert!(downstream.original_size_bytes().is_some());
    assert!(downstream.object_key().is_some());
    assert_artifact_runtime_released(app_state, request_id).await;
}

async fn read_artifact_identity(
    app_state: &AppState,
    request_id: &str,
    kind: ArtifactKindV4,
) -> Bytes {
    let mut stream = app_state
        .artifact_reader()
        .open(
            RequestRecordId::parse(request_id).expect("test request id must be valid"),
            kind,
            ArtifactReadEncoding::Identity,
        )
        .await
        .expect("readable Artifact should open");
    let mut body = Vec::new();
    while let Some(chunk) = stream.next_chunk().await {
        body.extend_from_slice(&chunk.expect("Artifact chunk should be readable"));
    }
    stream.wait_finished().await;
    Bytes::from(body)
}

async fn assert_complete_stream_response_artifacts(
    app_state: &AppState,
    request_id: &str,
    expected_upstream: &[u8],
    expected_downstream: &[u8],
) {
    assert_stream_response_facts_with_registered_response_artifacts(
        app_state,
        request_id,
        200,
        ExpectedStreamArtifact::Complete,
        ExpectedStreamArtifact::Complete,
    )
    .await;
    assert_eq!(
        read_artifact_identity(app_state, request_id, ArtifactKindV4::UpstreamResponse).await,
        expected_upstream,
        "upstream response Artifact must preserve the exact application SSE bytes"
    );
    assert_eq!(
        read_artifact_identity(app_state, request_id, ArtifactKindV4::DownstreamResponse).await,
        expected_downstream,
        "downstream response Artifact must equal the exact produced SSE bytes"
    );
}

async fn assert_artifact_runtime_released(app_state: &AppState, request_id: &str) {
    let snapshot = app_state.artifact_writer().runtime_snapshot();
    assert_eq!(snapshot.queue_depth, 0);
    assert_eq!(snapshot.buffered_plaintext_bytes, 0);
    assert_eq!(snapshot.in_flight, 0);
    assert_eq!(snapshot.disk_reserved_bytes, 0);
    assert_eq!(snapshot.active_stream_sessions, 0);
    assert_eq!(snapshot.queued_stream_batches, 0);
    assert_eq!(snapshot.buffered_stream_batch_bytes, 0);
    assert_eq!(snapshot.stream_disk_reserved_bytes, 0);
    let request_id = RequestRecordId::parse(request_id).expect("test request id must be valid");
    for kind in [
        cyder_domain::request_evidence::ArtifactKindV4::DownstreamRequest,
        cyder_domain::request_evidence::ArtifactKindV4::UpstreamRequest,
        cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse,
        cyder_domain::request_evidence::ArtifactKindV4::DownstreamResponse,
    ] {
        assert!(
            !app_state.artifact_writer().owns_artifact(&request_id, kind),
            "persisted request must release {kind:?} ownership"
        );
    }
}
