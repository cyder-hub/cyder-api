use cyder_domain::cost::accounting::AccountingMode;
use cyder_domain::cost::rate_card::v5::{PriceProfileV5, PricingPayloadV5, TierModeV5};
use std::{
    collections::{BTreeMap, VecDeque},
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    body::{Body, Bytes},
    extract::ConnectInfo,
    http::{HeaderMap, HeaderValue, Method, Request, StatusCode, header::CONTENT_TYPE},
    response::Response,
    routing::any,
};
use cyder_database::{TestDatabase, api_key::UpdateApiKeyMetadataPayload, user_group::GroupDraft};
use cyder_domain::{
    channel::{
        ChannelApiId, ChannelConfig, ChannelType, CompatibleApiRootConfig, DeploymentRootConfig,
        GenerationApiPolicy, KnownApiRootConfig, OpenRouterOptions, OpenrouterChannelConfig,
        VertexChannelConfig,
    },
    cost::rate_card::{
        v2::PriceSelectorV2,
        v5::{PriceBandV5, PriceItemV5, UnitPriceV5},
    },
    credit::AccountCurrency,
    enums::{ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement, RuleScope},
    model::{
        BillingScene, LogicalCapabilityPolicy, ModelAccountingProfileDraft, ModelCapability,
        ModelCapabilitySet,
    },
    request_evidence::{ArtifactKindV4, RequestRecordId},
    request_patch::{RequestPatchRuleInput, RequestPatchVariantInput},
    usage::v2::{
        IMAGE_OUTPUT_FINAL, TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD, UsageCache,
        UsageDirection, UsageMeasure, UsageModality, UsageObservationScope, UsagePurpose,
        UsageQuantityKey,
    },
    user_group::{GroupAction, GroupModelRule, GroupRuleTarget},
};
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::{
    net::TcpListener,
    sync::{Mutex, oneshot},
    task::JoinHandle,
};
use tower::ServiceExt;

use crate::{
    config::ClientIdentityConfig,
    ingress::client_identity::ClientIdentityResolver,
    proxy::{create_proxy_router_for_app_state, request_context::X_REQUEST_ID},
    service::{
        admin::{
            logical_model::CreateLogicalModelInput,
            model::{
                CreateBillingProfileInput, CreateModelInput, UpdateBillingProfileInput,
                UpdateModelInput,
            },
            provider::BootstrapProviderCommand,
            rate_card::CreateRateCardV5Input,
        },
        app_state::{AppState, create_test_app_state, create_test_app_state_with_artifact_workers},
        artifact::ArtifactReadEncoding,
        vertex::cache_vertex_token_for_test,
    },
};

mod accounting;
mod go_command;
mod logical_access;
mod model_import;
#[path = "../periodic_pricing.rs"]
mod periodic_pricing;
mod phase3_transform;
mod r102_postgres;
mod r102_resources;
mod r104_r107_billing;
mod r104_r107_openrouter_utility;
mod r105_r109_billing;
mod r105_r109_governance;
mod r105_r109_newapi_conversation;
mod r105_r109_newapi_conversation_images;
mod r105_r109_newapi_images;
mod r105_r109_newapi_utility;
mod r105_r109_xai_conversation;
mod r105_r109_xai_image_tool;
mod r105_r109_xai_images;
mod r106_cliproxyapi_conversation_images;
mod r106_r108_billing;
mod r108_siliconflow_conversation;
mod r108_siliconflow_images;
mod r108_siliconflow_utility;
mod r_periodic_boundary;
#[path = "../user_foundation.rs"]
mod user_foundation;

const PROVIDER_SECRET: &str = "r102-image-provider-secret";

#[derive(Clone, Debug)]
pub(in crate::proxy) struct CapturedRequest {
    pub(in crate::proxy) method: Method,
    pub(in crate::proxy) path: String,
    pub(in crate::proxy) query: Option<String>,
    pub(in crate::proxy) headers: axum::http::HeaderMap,
    pub(in crate::proxy) body: Bytes,
}

pub(in crate::proxy) struct MockUpstream {
    pub(in crate::proxy) base_url: String,
    captured: Arc<Mutex<Vec<CapturedRequest>>>,
    shutdown: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl MockUpstream {
    pub(in crate::proxy) async fn spawn(body: Value) -> Self {
        Self::spawn_raw(
            "application/json",
            Bytes::from(serde_json::to_vec(&body).unwrap()),
        )
        .await
    }

    pub(in crate::proxy) async fn spawn_raw(content_type: &'static str, body: Bytes) -> Self {
        Self::spawn_raw_status(StatusCode::OK, content_type, body).await
    }

    pub(in crate::proxy) async fn spawn_raw_status(
        status: StatusCode,
        content_type: &'static str,
        body: Bytes,
    ) -> Self {
        let captured = Arc::new(Mutex::new(Vec::new()));
        let app = axum::Router::new().fallback(any({
            let captured = Arc::clone(&captured);
            move |request: Request<Body>| {
                let captured = Arc::clone(&captured);
                let body = body.clone();
                async move {
                    let (parts, request_body) = request.into_parts();
                    let request_body = axum::body::to_bytes(request_body, usize::MAX)
                        .await
                        .expect("mock request body");
                    captured.lock().await.push(CapturedRequest {
                        method: parts.method,
                        path: parts.uri.path().to_owned(),
                        query: parts.uri.query().map(ToOwned::to_owned),
                        headers: parts.headers,
                        body: request_body,
                    });
                    Response::builder()
                        .status(status)
                        .header(CONTENT_TYPE, content_type)
                        .body(Body::from(body))
                        .unwrap()
                }
            }
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        Self {
            base_url: format!("http://{address}"),
            captured,
            shutdown: Some(shutdown_tx),
            task,
        }
    }

    pub(in crate::proxy) async fn spawn_pending_stream(
        content_type: &'static str,
        first_chunk: Bytes,
        started: Arc<tokio::sync::Notify>,
    ) -> Self {
        let captured = Arc::new(Mutex::new(Vec::new()));
        let app = axum::Router::new().fallback(any({
            let captured = Arc::clone(&captured);
            move |request: Request<Body>| {
                let captured = Arc::clone(&captured);
                let first_chunk = first_chunk.clone();
                let started = Arc::clone(&started);
                async move {
                    let (parts, request_body) = request.into_parts();
                    let request_body = axum::body::to_bytes(request_body, usize::MAX)
                        .await
                        .expect("mock request body");
                    captured.lock().await.push(CapturedRequest {
                        method: parts.method,
                        path: parts.uri.path().to_owned(),
                        query: parts.uri.query().map(ToOwned::to_owned),
                        headers: parts.headers,
                        body: request_body,
                    });
                    let body = futures::stream::once(async move {
                        started.notify_one();
                        Ok::<Bytes, std::convert::Infallible>(first_chunk)
                    })
                    .chain(futures::stream::pending());
                    Response::builder()
                        .status(StatusCode::OK)
                        .header(CONTENT_TYPE, content_type)
                        .body(Body::from_stream(body))
                        .unwrap()
                }
            }
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        Self {
            base_url: format!("http://{address}"),
            captured,
            shutdown: Some(shutdown_tx),
            task,
        }
    }

    pub(in crate::proxy) async fn spawn_sequence(responses: Vec<(&'static str, Bytes)>) -> Self {
        let captured = Arc::new(Mutex::new(Vec::new()));
        let responses = Arc::new(Mutex::new(VecDeque::from(responses)));
        let app = axum::Router::new().fallback(any({
            let captured = Arc::clone(&captured);
            let responses = Arc::clone(&responses);
            move |request: Request<Body>| {
                let captured = Arc::clone(&captured);
                let responses = Arc::clone(&responses);
                async move {
                    let (parts, request_body) = request.into_parts();
                    let request_body = axum::body::to_bytes(request_body, usize::MAX)
                        .await
                        .expect("mock request body");
                    captured.lock().await.push(CapturedRequest {
                        method: parts.method,
                        path: parts.uri.path().to_owned(),
                        query: parts.uri.query().map(ToOwned::to_owned),
                        headers: parts.headers,
                        body: request_body,
                    });
                    let Some((content_type, body)) = responses.lock().await.pop_front() else {
                        return Response::builder()
                            .status(StatusCode::INTERNAL_SERVER_ERROR)
                            .body(Body::from("unexpected extra request"))
                            .unwrap();
                    };
                    Response::builder()
                        .status(StatusCode::OK)
                        .header(CONTENT_TYPE, content_type)
                        .body(Body::from(body))
                        .unwrap()
                }
            }
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        Self {
            base_url: format!("http://{address}"),
            captured,
            shutdown: Some(shutdown_tx),
            task,
        }
    }

    async fn spawn_json_routes(routes: Vec<(&'static str, Value)>) -> Self {
        let routes = Arc::new(
            routes
                .into_iter()
                .map(|(path, body)| {
                    (
                        path.to_owned(),
                        Bytes::from(serde_json::to_vec(&body).unwrap()),
                    )
                })
                .collect::<BTreeMap<_, _>>(),
        );
        let captured = Arc::new(Mutex::new(Vec::new()));
        let app = axum::Router::new().fallback(any({
            let captured = Arc::clone(&captured);
            let routes = Arc::clone(&routes);
            move |request: Request<Body>| {
                let captured = Arc::clone(&captured);
                let routes = Arc::clone(&routes);
                async move {
                    let (parts, request_body) = request.into_parts();
                    let request_body = axum::body::to_bytes(request_body, usize::MAX)
                        .await
                        .expect("mock request body");
                    let path = parts.uri.path().to_owned();
                    captured.lock().await.push(CapturedRequest {
                        method: parts.method,
                        path: path.clone(),
                        query: parts.uri.query().map(ToOwned::to_owned),
                        headers: parts.headers,
                        body: request_body,
                    });
                    let (status, body) = routes
                        .get(&path)
                        .cloned()
                        .map(|body| (StatusCode::OK, body))
                        .unwrap_or_else(|| {
                            (
                                StatusCode::NOT_FOUND,
                                Bytes::from_static(br#"{"error":"unexpected mock path"}"#),
                            )
                        });
                    Response::builder()
                        .status(status)
                        .header(CONTENT_TYPE, "application/json")
                        .body(Body::from(body))
                        .unwrap()
                }
            }
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        Self {
            base_url: format!("http://{address}"),
            captured,
            shutdown: Some(shutdown_tx),
            task,
        }
    }

    pub(in crate::proxy) async fn requests(&self) -> Vec<CapturedRequest> {
        self.captured.lock().await.clone()
    }

    pub(in crate::proxy) async fn stop(mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        self.task.await.unwrap();
    }
}

pub(in crate::proxy) struct ImageRouterFixture {
    database: TestDatabase,
    app_state: Arc<AppState>,
    downstream_key: String,
    downstream_key_id: i64,
    downstream_user_id: i64,
    provider_id: i64,
    physical_model_id: i64,
    requested_model: String,
}

#[path = "../../../../../crates/database/tests/fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod user_transition;

/// Reads the actual native User wallet behind the subordinate Key.
async fn user_wallet_for_key(
    database: &cyder_database::runtime::DatabaseRuntime,
    key_id: i64,
) -> Result<
    Option<cyder_domain::credit::v2::CreditWalletV2>,
    cyder_database::user::UserRepositoryError,
> {
    let key = cyder_database::user::UserKeyRepository::get_by_id(database, key_id).await?;
    Ok(Some(
        cyder_database::credit_account::v2::WalletRepositoryV2::get(database, key.user_id).await?,
    ))
}

impl ImageRouterFixture {
    pub(in crate::proxy) fn test_database(&self) -> &TestDatabase {
        &self.database
    }
    /// Enters through the real proxy router without adding any implicit headers.
    /// A caller can use HeaderMap::append to exercise repeated credentials.
    pub(in crate::proxy) async fn request(
        &self,
        method: Method,
        path: &str,
        headers: HeaderMap,
        body: Body,
    ) -> (Response<Body>, String) {
        self.request_with_observer(method, path, headers, body, None)
            .await
    }

    pub(in crate::proxy) async fn request_with_observer(
        &self,
        method: Method,
        path: &str,
        headers: HeaderMap,
        body: Body,
        observer: Option<crate::logging::TestEventObserver>,
    ) -> (Response<Body>, String) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .body(body)
            .unwrap();
        *request.headers_mut() = headers;
        if let Some(observer) = observer {
            request.extensions_mut().insert(observer);
        }
        request.extensions_mut().insert(ConnectInfo(
            "127.0.0.1:31002".parse::<SocketAddr>().unwrap(),
        ));
        let response = create_proxy_router_for_app_state(
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            &self.app_state,
        )
        .with_state(Arc::clone(&self.app_state))
        .oneshot(request)
        .await
        .unwrap();
        let request_id = response
            .headers()
            .get(&X_REQUEST_ID)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        (response, request_id)
    }

    pub(in crate::proxy) async fn update_channel_config(
        &self,
        mutate: impl FnOnce(&mut ChannelConfig),
    ) -> i64 {
        use crate::service::admin::provider::ProviderUpdateInput;
        let provider = self
            .app_state()
            .admin()
            .provider
            .get_provider(self.provider_id())
            .await
            .unwrap();
        let mut config = provider.channel_config.clone();
        mutate(&mut config);
        let updated = self
            .app_state()
            .admin()
            .provider
            .update_provider(
                provider.id,
                ProviderUpdateInput {
                    expected_revision: provider.revision,
                    name: provider.name.clone(),
                    is_enabled: provider.is_enabled,
                    credential_selection_mode: provider.credential_selection_mode.clone(),
                    channel_type: provider.channel_type,
                    channel_config: config,
                },
            )
            .await
            .unwrap();
        self.app_state().catalog().clear_cache().await;
        self.app_state().catalog().reload().await;
        updated.current_version_id
    }

    pub(in crate::proxy) fn app_state(&self) -> &Arc<AppState> {
        &self.app_state
    }

    pub(in crate::proxy) fn database(
        &self,
    ) -> &std::sync::Arc<cyder_database::runtime::DatabaseRuntime> {
        self.app_state.database()
    }

    pub(in crate::proxy) fn requested_model(&self) -> &str {
        &self.requested_model
    }

    pub(in crate::proxy) fn physical_model_id(&self) -> i64 {
        self.physical_model_id
    }

    pub(in crate::proxy) fn provider_id(&self) -> i64 {
        self.provider_id
    }

    pub(in crate::proxy) fn downstream_key_id(&self) -> i64 {
        self.downstream_key_id
    }

    pub(in crate::proxy) fn downstream_user_id(&self) -> i64 {
        self.downstream_user_id
    }

    pub(in crate::proxy) fn downstream_key(&self) -> &str {
        &self.downstream_key
    }

    pub(in crate::proxy) async fn revoke_group_access(&self) {
        let revision = self
            .app_state
            .user_model_access()
            .trusted_lease()
            .await
            .expect("fixture group snapshot should be trusted")
            .access_state_id();
        self.app_state
            .user_group_admin()
            .patch_members(
                self.downstream_user_id,
                cyder_domain::user_group::MembershipDelta {
                    add_group_ids: vec![],
                    remove_group_ids: self
                        .app_state
                        .user_group_admin()
                        .membership(self.downstream_user_id)
                        .await
                        .unwrap()
                        .group_ids,
                },
                chrono::Utc::now().timestamp_millis(),
            )
            .await
            .expect("fixture should revoke group membership");
    }

    pub(in crate::proxy) async fn issue_user_key(
        &self,
        name: &str,
    ) -> crate::service::admin::user::UserKeyIssued {
        use crate::service::admin::user::CreateUserKeyRequest;

        self.app_state
            .admin()
            .user
            .issue_key(
                self.downstream_user_id,
                CreateUserKeyRequest {
                    name: name.to_owned(),
                    description: None,
                    is_enabled: true,
                    expires_at: None,
                },
            )
            .await
            .expect("fixture should issue another Key under the User")
    }

    pub(in crate::proxy) async fn update_user_key_metadata(
        &self,
        payload: UpdateApiKeyMetadataPayload,
    ) -> Result<(), String> {
        use crate::service::admin::user::{UpdateUserKeyRequest, UpdateUserRequest};
        use cyder_database::user::UserKeyRepository;

        if payload.quota_daily_requests.is_some()
            || payload.quota_daily_tokens.is_some()
            || payload.quota_monthly_tokens.is_some()
            || payload.default_action.is_some()
            || payload.acl_rules.is_some()
        {
            return Err("retired Key quota or ACL fields cannot be updated".into());
        }
        let key = UserKeyRepository::get_by_id(self.database(), self.downstream_key_id)
            .await
            .map_err(|error| error.to_string())?;
        let admin = &self.app_state.admin().user;
        if payload.rate_limit_rpm.is_some() || payload.max_concurrent_requests.is_some() {
            let user = admin
                .get_user(key.user_id)
                .await
                .map_err(|error| error.to_string())?;
            admin
                .update_user(
                    key.user_id,
                    UpdateUserRequest {
                        expected_policy_revision: user.policy_revision,
                        expected_revision: user.revision,
                        nickname: user.nickname,
                        is_enabled: user.is_enabled,
                        rate_limit_rpm: payload.rate_limit_rpm.unwrap_or(user.rate_limit_rpm),
                        max_concurrent_requests: payload
                            .max_concurrent_requests
                            .unwrap_or(user.max_concurrent_requests),
                    },
                )
                .await
                .map_err(|error| error.to_string())?;
        }
        admin
            .update_key(
                key.user_id,
                key.id,
                UpdateUserKeyRequest {
                    expected_revision: key.revision,
                    name: payload.name.unwrap_or(key.name),
                    description: payload.description.unwrap_or(key.description),
                    is_enabled: payload.is_enabled.unwrap_or(key.is_enabled),
                    expires_at: payload.expires_at.unwrap_or(key.expires_at),
                },
            )
            .await
            .map_err(|error| error.to_string())?;
        self.app_state.catalog().clear_cache().await;
        self.app_state.catalog().reload().await;
        Ok(())
    }

    pub(in crate::proxy) async fn new(
        name: &str,
        channel: ChannelType,
        base_url: &str,
        capabilities: ModelCapabilitySet,
    ) -> Self {
        let database = TestDatabase::new_sqlite_default(name).await;
        Self::new_with_database(database, channel, base_url, capabilities).await
    }

    async fn new_with_database(
        database: TestDatabase,
        channel: ChannelType,
        base_url: &str,
        capabilities: ModelCapabilitySet,
    ) -> Self {
        Self::new_with_database_and_default_api(
            database,
            channel,
            base_url,
            capabilities,
            None,
            None,
        )
        .await
    }

    pub(in crate::proxy) async fn new_for_conversation_api(
        name: &str,
        channel: ChannelType,
        api_id: ChannelApiId,
        base_url: &str,
    ) -> Self {
        let database = TestDatabase::new_sqlite_default(name).await;
        Self::new_with_database_and_default_api(
            database,
            channel,
            base_url,
            ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            Some(api_id),
            None,
        )
        .await
    }

    pub(in crate::proxy) async fn new_for_default_conversation(
        name: &str,
        channel: ChannelType,
        base_url: &str,
    ) -> Self {
        Self::new(
            name,
            channel,
            base_url,
            ModelCapabilitySet::from_array([ModelCapability::Conversation]),
        )
        .await
    }

    pub(in crate::proxy) async fn new_with_database_for_conversation_api(
        database: TestDatabase,
        channel: ChannelType,
        api_id: ChannelApiId,
        base_url: &str,
    ) -> Self {
        Self::new_with_database_and_default_api(
            database,
            channel,
            base_url,
            ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            Some(api_id),
            None,
        )
        .await
    }

    pub(in crate::proxy) async fn new_with_database_for_conversation_api_with_artifact_workers(
        database: TestDatabase,
        channel: ChannelType,
        api_id: ChannelApiId,
        base_url: &str,
        worker_concurrency: usize,
    ) -> Self {
        Self::new_with_database_and_default_api(
            database,
            channel,
            base_url,
            ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            Some(api_id),
            Some(worker_concurrency),
        )
        .await
    }

    pub(in crate::proxy) async fn new_for_conversation_api_with_capabilities(
        name: &str,
        channel: ChannelType,
        api_id: ChannelApiId,
        base_url: &str,
        capabilities: ModelCapabilitySet,
    ) -> Self {
        let database = TestDatabase::new_sqlite_default(name).await;
        Self::new_with_database_and_default_api(
            database,
            channel,
            base_url,
            capabilities,
            Some(api_id),
            None,
        )
        .await
    }

    async fn new_with_database_and_default_api(
        database: TestDatabase,
        channel: ChannelType,
        base_url: &str,
        capabilities: ModelCapabilitySet,
        default_api: Option<ChannelApiId>,
        artifact_workers: Option<usize>,
    ) -> Self {
        database
            .upgrade_to_current_boundary_for_test()
            .expect("execution fixture should use the complete Current schema");
        // A committed native fact initializes ordinary execution fixtures.
        // Dedicated no-FX tests construct their own explicitly empty state.
        let fx = cyder_database::fx_rate::v2::FxRateRepositoryV2::control(&database)
            .await
            .unwrap();
        if fx.current().is_none() {
            cyder_database::fx_rate::v2::FxRateRepositoryV2::manual(
                &database,
                fx.pair(),
                cyder_domain::fx::v2::FxFactCandidateV2::manual(
                    cyder_domain::fx::FxRatio::try_new(7, 1).unwrap(),
                    None,
                )
                .unwrap(),
                chrono::Utc::now().timestamp_millis(),
            )
            .await
            .unwrap();
        }
        let app_state = if let Some(worker_concurrency) = artifact_workers {
            create_test_app_state_with_artifact_workers(database.clone(), worker_concurrency).await
        } else {
            create_test_app_state(database.clone()).await
        };
        let provider_id = app_state.database().id_generator().generate_id();
        let provider_key = format!("r102-images-{provider_id}");
        let mut provider_channel_config = channel_config(channel, "https://r102-images.example");
        if let Some(default_api) = default_api {
            let disabled_apis = channel
                .definition()
                .apis
                .iter()
                .filter(|api| {
                    api.id != default_api
                        && api.implements_operation(
                            cyder_domain::enums::RequestOperation::Conversation,
                        )
                })
                .map(|api| api.id);
            let policy = GenerationApiPolicy::try_new(channel, default_api, disabled_apis).unwrap();
            match &mut provider_channel_config {
                ChannelConfig::Cliproxyapi(config) => config.generation_api_policy = policy,
                ChannelConfig::Siliconflow(config) => config.generation_api_policy = policy,
                ChannelConfig::Openrouter(config) => config.generation_api_policy = policy,
                ChannelConfig::OpencodeZen(config) => config.generation_api_policy = policy,
                ChannelConfig::OpencodeGo(config) => config.generation_api_policy = policy,
                ChannelConfig::CommandCode(config) => config.generation_api_policy = policy,
                ChannelConfig::Xai(config) => config.generation_api_policy = policy,
                ChannelConfig::NewApi(config) => config.generation_api_policy = policy,
                ChannelConfig::OpenaiCompatible(config)
                | ChannelConfig::ResponsesCompatible(config)
                | ChannelConfig::AnthropicCompatible(config)
                | ChannelConfig::GeminiCompatible(config) => config.generation_api_policy = policy,
                _ => unreachable!("the extension matrix only configures declared channels"),
            }
        }
        let provider = app_state
            .admin()
            .provider
            .bootstrap_provider_persist(BootstrapProviderCommand {
                provider_id,
                provider_key: provider_key.clone(),
                name: format!("R10.2 images {provider_id}"),
                channel_type: channel,
                channel_config: provider_channel_config,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                credential: if channel == ChannelType::VertexAi {
                    r#"{"client_email":"svc@example.com","token_uri":"https://oauth2.googleapis.com/token","private_key_id":"r102-fixture","private_key":"unused-with-cached-token"}"#.to_owned()
                } else {
                    PROVIDER_SECRET.to_owned()
                },
                credential_description: Some("R10.2 image regression".to_owned()),
            })
            .await
            .expect("provider bootstrap");
        if channel == ChannelType::VertexAi {
            cache_vertex_token_for_test(provider.created_credential.id, "r102-vertex-token");
        }

        let public_model = format!("image-model-{provider_id}");
        let expected_billing_scenes = capabilities.billing_scenes().collect::<Vec<_>>();
        let model = app_state
            .admin()
            .model
            .create_model(CreateModelInput {
                provider_id,
                public_name: public_model.clone(),
                upstream_model_name: "upstream-image-model".to_owned(),
                is_enabled: true,
                direct_access_enabled: true,
                capabilities,
                default_image_tool_model_id: None,
                billing_profiles: Vec::new(),
            })
            .await
            .expect("image model create");
        assert_eq!(
            model
                .billing_profiles
                .iter()
                .map(|profile| profile.scene)
                .collect::<Vec<_>>(),
            expected_billing_scenes,
            "model creation must materialize a COST_ONLY profile for every executable scene",
        );
        assert!(model.billing_profiles.iter().all(|profile| {
            profile.accounting_mode == AccountingMode::CostOnly && profile.rate_card_id.is_none()
        }));

        let owner = app_state
            .auth()
            .create_user(crate::service::auth::CreateLoginUser {
                username: format!("image_owner_{provider_id}"),
                nickname: format!("Image owner {provider_id}"),
                currency: Some(AccountCurrency::Usd),
                opening_balance_micros: 1_000_000,
            })
            .await
            .expect("current User and wallet create");
        let downstream_user_id = owner.user_id;
        let key = app_state
            .admin()
            .user
            .issue_key(
                downstream_user_id,
                crate::service::admin::user::CreateUserKeyRequest {
                    name: format!("r102-image-key-{provider_id}"),
                    description: Some("R10.2 image regression".into()),
                    is_enabled: true,
                    expires_at: None,
                },
            )
            .await
            .expect("current subordinate Key create");
        let access_group = app_state
            .user_group_admin()
            .create(
                GroupDraft {
                    name: format!("r102-access-{provider_id}"),
                    description: None,
                    default_action: GroupAction::Allow,
                    is_enabled: true,
                    rules: Vec::new(),
                },
                1,
            )
            .await
            .expect("fixture should create explicit User group access");
        let access_revision = app_state
            .user_model_access()
            .trusted_lease()
            .await
            .expect("fixture access should be trusted")
            .access_state_id();
        app_state
            .user_group_admin()
            .patch_members(
                downstream_user_id,
                cyder_domain::user_group::MembershipDelta {
                    add_group_ids: vec![access_group.state.id],
                    remove_group_ids: vec![],
                },
                2,
            )
            .await
            .expect("fixture should grant the Key owner access");
        app_state.catalog().clear_cache().await;
        app_state.catalog().reload().await;
        app_state
            .infra()
            .set_provider_url_rewrite_for_test("https://r102-images.example", base_url);
        if channel == ChannelType::VertexAi {
            app_state.infra().set_provider_url_rewrite_for_test(
                "https://us-central1-aiplatform.googleapis.com",
                base_url,
            );
        }
        let requested_model = format!("{provider_key}/{public_model}");
        Self {
            database,
            app_state,
            downstream_key: key.api_key,
            downstream_key_id: key.key.id,
            downstream_user_id,
            provider_id,
            physical_model_id: model.id,
            requested_model,
        }
    }

    async fn create_follow_target_logical(&mut self, public_name: &str) -> i64 {
        let logical = self
            .app_state
            .admin()
            .logical_model
            .create(CreateLogicalModelInput {
                public_name: public_name.to_owned(),
                description: Some("R10.2 image Router regression".to_owned()),
                target_model_id: self.physical_model_id,
                is_enabled: true,
                capability_policy: LogicalCapabilityPolicy::FollowTarget,
            })
            .await
            .expect("logical image model create");
        self.app_state.catalog().clear_cache().await;
        self.app_state.catalog().reload().await;
        self.requested_model = public_name.to_owned();
        logical.id
    }

    pub(in crate::proxy) async fn create_and_select_hosted_image_tool(
        &self,
        public_name: &str,
    ) -> i64 {
        use cyder_domain::model::CapabilityModelDraft;

        let tool = self
            .app_state
            .admin()
            .model
            .create_model(CreateModelInput {
                provider_id: self.provider_id,
                public_name: public_name.to_owned(),
                upstream_model_name: format!("upstream-{public_name}"),
                is_enabled: true,
                direct_access_enabled: false,
                capabilities: ModelCapabilitySet::from_array([ModelCapability::HostedImageTool]),
                default_image_tool_model_id: None,
                billing_profiles: vec![CreateBillingProfileInput {
                    scene: BillingScene::HostedImageTool,
                    accounting_mode: AccountingMode::CostOnly,
                    rate_card_id: None,
                }],
            })
            .await
            .expect("hosted image tool create");
        let public_name = self
            .requested_model
            .split_once('/')
            .expect("direct model namespace")
            .1;
        self.app_state
            .admin()
            .model
            .update_model(
                self.physical_model_id,
                UpdateModelInput {
                    expected_revision: 0,
                    draft: CapabilityModelDraft {
                        public_name: public_name.to_owned(),
                        upstream_model_name: "upstream-image-model".to_owned(),
                        is_enabled: true,
                        direct_access_enabled: true,
                        capabilities: ModelCapabilitySet::from_array([
                            ModelCapability::Conversation,
                            ModelCapability::ConversationImageOutput,
                        ]),
                        default_image_tool_model_id: Some(tool.id),
                    },
                },
            )
            .await
            .expect("select hosted image tool");
        self.app_state.catalog().clear_cache().await;
        self.app_state.catalog().reload().await;
        tool.id
    }

    async fn create_foreign_hosted_image_tool(&self, public_name: &str) -> i64 {
        let provider_id = self.app_state.database().id_generator().generate_id();
        self.app_state
            .admin()
            .provider
            .bootstrap_provider_persist(BootstrapProviderCommand {
                provider_id,
                provider_key: format!("foreign-image-tool-{provider_id}"),
                name: format!("Foreign image tool {provider_id}"),
                channel_type: ChannelType::Cliproxyapi,
                channel_config: channel_config(
                    ChannelType::Cliproxyapi,
                    "https://foreign-image-tool.example",
                ),
                credential_selection_mode: ProviderApiKeyMode::Queue,
                credential: PROVIDER_SECRET.to_owned(),
                credential_description: Some("foreign hosted image tool".to_owned()),
            })
            .await
            .expect("foreign provider create");
        let tool = self
            .app_state
            .admin()
            .model
            .create_model(CreateModelInput {
                provider_id,
                public_name: public_name.to_owned(),
                upstream_model_name: format!("foreign-upstream-{public_name}"),
                is_enabled: true,
                direct_access_enabled: false,
                capabilities: ModelCapabilitySet::from_array([ModelCapability::HostedImageTool]),
                default_image_tool_model_id: None,
                billing_profiles: vec![CreateBillingProfileInput {
                    scene: BillingScene::HostedImageTool,
                    accounting_mode: AccountingMode::CostOnly,
                    rate_card_id: None,
                }],
            })
            .await
            .expect("foreign hosted image tool create");
        self.app_state.catalog().clear_cache().await;
        self.app_state.catalog().reload().await;
        tool.id
    }

    async fn allow_primary_but_deny_hosted_tool(&self) {
        self.replace_access_group(
            GroupAction::Deny,
            vec![GroupModelRule {
                effect: GroupAction::Allow,
                target: GroupRuleTarget::Model(self.physical_model_id),
            }],
        )
        .await;
    }

    async fn allow_only_logical(&self, logical_model_id: i64) {
        use cyder_domain::model::CapabilityModelDraft;
        self.replace_access_group(
            GroupAction::Deny,
            vec![GroupModelRule {
                effect: GroupAction::Allow,
                target: GroupRuleTarget::LogicalModel(logical_model_id),
            }],
        )
        .await;
        let model = self
            .app_state
            .admin()
            .model
            .get_model_detail(self.physical_model_id)
            .await
            .expect("fixture physical model should exist")
            .model;
        self.app_state
            .admin()
            .model
            .update_model(
                self.physical_model_id,
                UpdateModelInput {
                    expected_revision: model.revision,
                    draft: CapabilityModelDraft {
                        public_name: model.public_name,
                        upstream_model_name: model.upstream_model_name,
                        is_enabled: model.is_enabled,
                        direct_access_enabled: false,
                        capabilities: ModelCapabilitySet::try_from_vec(model.capabilities).unwrap(),
                        default_image_tool_model_id: model.default_image_tool_model_id,
                    },
                },
            )
            .await
            .expect("fixture should close only the direct physical entry");
        self.app_state.catalog().clear_cache().await;
        self.app_state.catalog().reload().await;
    }

    pub(in crate::proxy) async fn replace_access_group(
        &self,
        default_action: GroupAction,
        rules: Vec<GroupModelRule>,
    ) {
        let membership = self
            .app_state
            .user_group_admin()
            .membership(self.downstream_user_id)
            .await
            .expect("fixture User membership should exist");
        let group = self
            .app_state
            .user_group_admin()
            .get(membership.group_ids[0])
            .await
            .expect("fixture access group should exist");
        self.app_state
            .user_group_admin()
            .update(
                group.state.id,
                group.state.revision,
                GroupDraft {
                    name: group.state.name,
                    description: group.state.description,
                    default_action,
                    is_enabled: true,
                    rules,
                },
                chrono::Utc::now().timestamp_millis(),
            )
            .await
            .expect("fixture should publish explicit group rules");
    }

    async fn select_generation_suffix(&mut self, suffix: &str) {
        self.app_state
            .admin()
            .request_patch
            .create_variant(
                self.provider_id,
                None,
                RequestPatchVariantInput {
                    provider_id: self.provider_id,
                    request_contract:
                        cyder_domain::channel::ApiRequestContractId::ImagesGenerations,
                    model_id: None,
                    suffix: Some(suffix.to_owned()),
                    enabled: true,
                    expose_in_models: true,
                    rules: vec![RequestPatchRuleInput {
                        placement: RequestPatchPlacement::Header,
                        target: "x-r102-image-suffix".to_owned(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(json!("applied"))),
                        description: Some("R10.2 image suffix regression".to_owned()),
                    }],
                },
            )
            .await
            .expect("image generation suffix create");
        self.app_state.catalog().clear_cache().await;
        self.app_state.catalog().reload().await;
        self.requested_model.push('-');
        self.requested_model.push_str(suffix);
    }

    pub(in crate::proxy) async fn add_provider_header_patch(
        &self,
        request_contract: cyder_domain::channel::ApiRequestContractId,
        header: &str,
        value: &str,
    ) {
        self.app_state
            .admin()
            .request_patch
            .create_variant(
                self.provider_id,
                None,
                RequestPatchVariantInput {
                    provider_id: self.provider_id,
                    request_contract,
                    model_id: None,
                    suffix: None,
                    enabled: true,
                    expose_in_models: false,
                    rules: vec![RequestPatchRuleInput {
                        placement: RequestPatchPlacement::Header,
                        target: header.to_owned(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(json!(value))),
                        description: Some("R10.6/R10.8 no-reselection regression".to_owned()),
                    }],
                },
            )
            .await
            .expect("conversation provider Patch create");
        self.app_state.catalog().clear_cache().await;
        self.app_state.catalog().reload().await;
    }

    pub(in crate::proxy) async fn make_image_generation_metered(&self, amount_picos: i64) {
        let effective_from = chrono::Utc::now().timestamp_millis().max(0) + 100;
        let card = self
            .app_state
            .admin()
            .rate_card
            .create_v5(CreateRateCardV5Input {
                name: format!("R10.2 image USD {}", self.physical_model_id),
                description: Some("R10.2 PostgreSQL billed image acceptance".to_owned()),
                scene: BillingScene::ImageGeneration,
                currency_code: "USD".to_owned(),
                effective_from,
                schedule_id: None,
                pricing: PricingPayloadV5 {
                    standard: Some(PriceProfileV5 {
                        tier_mode: TierModeV5::None,
                        base: PriceBandV5 {
                            min_basis_quantity: 0,
                            items: vec![PriceItemV5 {
                                selector: PriceSelectorV2::Usage {
                                    key: IMAGE_OUTPUT_FINAL,
                                },
                                unit_price: UnitPriceV5::Flat { amount_picos },
                                charge_trigger: None,
                            }],
                        },
                        tiers: Vec::new(),
                    }),
                    scheduled: None,
                },
            })
            .await
            .expect("image Rate Card create");
        self.app_state
            .admin()
            .model
            .update_billing_profile(
                self.physical_model_id,
                BillingScene::ImageGeneration,
                UpdateBillingProfileInput {
                    expected_revision: 0,
                    draft: ModelAccountingProfileDraft {
                        accounting_mode: AccountingMode::WalletAndCost,
                        rate_card_id: Some(card.id),
                    },
                },
            )
            .await
            .expect("image billing profile update");
        let wait_ms = effective_from
            .saturating_sub(chrono::Utc::now().timestamp_millis())
            .saturating_add(5);
        tokio::time::sleep(Duration::from_millis(
            u64::try_from(wait_ms).unwrap_or_default(),
        ))
        .await;
        self.app_state.catalog().clear_cache().await;
        self.app_state.catalog().reload().await;
    }

    pub(in crate::proxy) async fn make_scenes_metered(
        &self,
        prices: &[(BillingScene, UsageQuantityKey, i64)],
    ) {
        self.make_model_scenes_metered(self.physical_model_id, prices)
            .await;
    }

    async fn make_model_scenes_metered(
        &self,
        model_id: i64,
        prices: &[(BillingScene, UsageQuantityKey, i64)],
    ) {
        let effective_from = chrono::Utc::now().timestamp_millis().max(0) + 2_000;
        for (scene, key, amount_picos) in prices {
            let quantity_key = |measure, direction, modality, cache, purpose| UsageQuantityKey {
                measure,
                direction,
                modality,
                cache,
                purpose,
                scope: UsageObservationScope::Component,
            };
            let cache_read = quantity_key(
                UsageMeasure::Token,
                UsageDirection::Input,
                UsageModality::Text,
                UsageCache::Read,
                UsagePurpose::Standard,
            );
            let cache_write = quantity_key(
                UsageMeasure::Token,
                UsageDirection::Input,
                UsageModality::Text,
                UsageCache::Write,
                UsagePurpose::Standard,
            );
            let reference_image = quantity_key(
                UsageMeasure::Image,
                UsageDirection::Input,
                UsageModality::Image,
                UsageCache::NotApplicable,
                UsagePurpose::ReferenceImage,
            );
            let image_output_tokens = quantity_key(
                UsageMeasure::Token,
                UsageDirection::Output,
                UsageModality::Image,
                UsageCache::NotApplicable,
                UsagePurpose::Standard,
            );
            let keys = match scene {
                BillingScene::Conversation => vec![
                    TOKEN_INPUT_STANDARD,
                    cache_read,
                    cache_write,
                    TOKEN_OUTPUT_STANDARD,
                    reference_image,
                ],
                BillingScene::ImageGeneration | BillingScene::ImageEdit => {
                    vec![reference_image, IMAGE_OUTPUT_FINAL]
                }
                BillingScene::Embedding | BillingScene::Rerank => vec![TOKEN_INPUT_STANDARD],
                BillingScene::HostedImageTool => vec![*key, image_output_tokens],
                BillingScene::CountTokens => vec![*key],
            };
            let card = self.app_state.admin().rate_card.create_v5(CreateRateCardV5Input {
                    name: format!("R10.6/R10.8 {scene:?} {model_id}"),
                    description: Some("R10.6/R10.8 metered evidence regression".to_owned()),
                    scene: *scene,
                    currency_code: "USD".to_owned(),
                    effective_from,
                    schedule_id: None,
                    pricing: PricingPayloadV5 {
                        standard: Some(PriceProfileV5 {
                            tier_mode: TierModeV5::None,
                            base: PriceBandV5 {
                                min_basis_quantity: 0,
                                items: keys
                                    .into_iter()
                                    .map(|priced_key| PriceItemV5 {
                                        selector: PriceSelectorV2::Usage { key: priced_key },
                                        unit_price: UnitPriceV5::Flat {
                                            amount_picos: if priced_key == *key {
                                                amount_picos.checked_mul(cyder_domain::cost::rate_card::v5::fixed_pricing_quantity(PriceSelectorV2::Usage {key:priced_key})).expect("fixed-unit synthetic price")
                                            } else {
                                                0
                                            },

                                        },
                                        charge_trigger: None,
                                    })
                                    .collect(),
                            },
                            tiers: Vec::new(),
                        }),
                        scheduled: None,
                    },
                })
                .await
                .expect("metered Rate Card create");
            self.app_state
                .admin()
                .model
                .update_billing_profile(
                    model_id,
                    *scene,
                    UpdateBillingProfileInput {
                        expected_revision: 0,
                        draft: ModelAccountingProfileDraft {
                            accounting_mode: AccountingMode::WalletAndCost,
                            rate_card_id: Some(card.id),
                        },
                    },
                )
                .await
                .expect("metered billing profile update");
        }
        let wait_ms = effective_from
            .saturating_sub(chrono::Utc::now().timestamp_millis())
            .saturating_add(5);
        tokio::time::sleep(Duration::from_millis(
            u64::try_from(wait_ms).unwrap_or_default(),
        ))
        .await;
        self.app_state.catalog().clear_cache().await;
        self.app_state.catalog().reload().await;
    }

    pub(in crate::proxy) async fn post_json(
        &self,
        path: &str,
        body: Value,
    ) -> (Response<Body>, String) {
        self.post(path, "application/json", serde_json::to_vec(&body).unwrap())
            .await
    }

    /// Raw body with an explicit content type, for multipart Images edits.
    pub(in crate::proxy) async fn post_raw(
        &self,
        path: &str,
        content_type: &str,
        body: Bytes,
    ) -> (Response<Body>, String) {
        self.post(path, content_type, body.to_vec()).await
    }

    pub(in crate::proxy) async fn post_gemini_json(
        &self,
        path: &str,
        body: Value,
    ) -> (Response<Body>, String) {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(
            "x-goog-api-key",
            HeaderValue::from_str(&self.downstream_key).unwrap(),
        );
        self.request(
            Method::POST,
            path,
            headers,
            Body::from(serde_json::to_vec(&body).unwrap()),
        )
        .await
    }

    async fn post(
        &self,
        path: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> (Response<Body>, String) {
        self.post_with_key(&self.downstream_key, path, content_type, body)
            .await
    }

    /// Same public surface with an explicit downstream credential, so migration
    /// acceptance can authenticate with a key that existed before the upgrade.
    pub(in crate::proxy) async fn post_json_with_key(
        &self,
        api_key: &str,
        path: &str,
        body: Value,
    ) -> (Response<Body>, String) {
        self.post_with_key(
            api_key,
            path,
            "application/json",
            serde_json::to_vec(&body).unwrap(),
        )
        .await
    }

    async fn post_with_key(
        &self,
        api_key: &str,
        path: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> (Response<Body>, String) {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_str(content_type).unwrap());
        headers.insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {api_key}")).unwrap(),
        );
        self.request(Method::POST, path, headers, Body::from(body))
            .await
    }

    pub(in crate::proxy) async fn committed_terminal(
        &self,
        request_id: &str,
    ) -> cyder_domain::request_evidence::v24::TerminalRecordV24 {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            self.app_state.flush_request_records().await;
            match cyder_database::test_support::v24_terminal_read::load_terminal(
                self.app_state.database(),
                request_id,
            )
            .await
            {
                Ok(terminal) => return terminal,
                Err(cyder_database::terminal_v24::TerminalStoreV24Error::Database(
                    diesel::result::Error::NotFound,
                )) if Instant::now() < deadline
                    && self.app_state.evidence_writer().snapshot().gap_total == 0 =>
                {
                    // A stream can close its response channel before its owned
                    // finalizer starts. The committed row is the proof; this
                    // bounded backoff only waits for that asynchronous handoff.
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(error) => panic!(
                    "native terminal {request_id} was not committed after flush: {error:?}; writer={:?}",
                    self.app_state.evidence_writer().snapshot()
                ),
            }
        }
    }

    pub(in crate::proxy) async fn assert_v24(
        &self,
        request_id: &str,
        operation: &str,
        status: &str,
        dispatched: bool,
    ) {
        let terminal = self.committed_terminal(request_id).await;
        let input = terminal.input();
        assert_eq!(input.record.request_id.as_str(), request_id);
        assert_eq!(input.record.record_id, input.data.request_record_id);
        assert_eq!(input.data.record_format_version, 24);
        assert_eq!(
            serde_json::to_value(input.record.operation).unwrap(),
            operation
        );
        assert_eq!(serde_json::to_value(input.record.status).unwrap(), status);
        assert_eq!(
            input.record.upstream_request_sent_after_ms.is_some(),
            dispatched
        );
        if dispatched {
            assert!(input.data.primary_usage_flags.status().is_some());
            assert!(input.data.billing_json.billing_profile_version_id.is_some());
            assert!(input.data.billing_json.pricing_at.is_some());
            assert!(input.data.detail_json.producer_profile.is_some());
            assert!(input.data.detail_json.actual_upstream_url.is_some());
            if status == "SUCCESS" && matches!(operation, "IMAGE_GENERATION" | "IMAGE_EDIT") {
                assert!(
                    !input.data.billing_json.images.is_empty(),
                    "successful image requests must retain observed image identities"
                );
            }
        } else {
            assert!(input.data.primary_usage_flags.status().is_none());
            assert!(input.data.billing_json.usage.is_empty());
            assert!(input.data.billing_json.images.is_empty());
            assert!(input.tools.is_empty());
            assert_eq!(input.data.primary_amount_picos.get(), 0);
            assert_eq!(input.data.primary_wallet_amount_picos.get(), 0);
        }
    }

    pub(in crate::proxy) async fn request_diagnostics(
        &self,
        request_id: &str,
    ) -> Vec<serde_json::Value> {
        let terminal = self.committed_terminal(request_id).await;
        vec![
            serde_json::to_value(&terminal.input().data.detail_json).unwrap(),
            serde_json::to_value(&terminal.input().data.billing_json).unwrap(),
        ]
    }

    pub(in crate::proxy) async fn request_summary(
        &self,
        request_id: &str,
    ) -> cyder_database::query_v2::v24::RequestSummaryV24 {
        self.committed_terminal(request_id).await;
        let mut page = cyder_database::query_v2::v24::RequestQueryRepositoryV24::list_numbered(
            self.app_state.database(),
            cyder_database::query_v2::v24::RequestFiltersV24 {
                request_id: Some(request_id.to_owned()),
                ..Default::default()
            },
            i64::MAX,
            1,
            1,
        )
        .await
        .unwrap();
        assert_eq!(page.total, 1, "one committed root per request UUID");
        assert_eq!(page.items.len(), 1);
        page.items.pop().unwrap()
    }

    pub(in crate::proxy) async fn close(self) {
        drop(self.app_state);
        self.database.runtime().close_and_drain().await;
    }
}

pub(in crate::proxy) fn channel_config(channel: ChannelType, base_url: &str) -> ChannelConfig {
    match channel {
        ChannelType::Openai => ChannelConfig::Openai(KnownApiRootConfig {
            generation_api_policy: GenerationApiPolicy::initial(channel),
            base_url_override: Some(format!("{base_url}/v1")),
            use_proxy: false,
        }),
        ChannelType::OpenaiCompatible => ChannelConfig::OpenaiCompatible(CompatibleApiRootConfig {
            generation_api_policy: GenerationApiPolicy::initial(channel),
            base_url: format!("{base_url}/v1"),
            use_proxy: false,
        }),
        ChannelType::Gemini => ChannelConfig::Gemini(KnownApiRootConfig {
            generation_api_policy: GenerationApiPolicy::initial(channel),
            base_url_override: Some(format!("{base_url}/v1beta")),
            use_proxy: false,
        }),
        ChannelType::GeminiCompatible => ChannelConfig::GeminiCompatible(CompatibleApiRootConfig {
            generation_api_policy: GenerationApiPolicy::initial(channel),
            base_url: format!("{base_url}/v1beta"),
            use_proxy: false,
        }),
        ChannelType::VertexAi => ChannelConfig::VertexAi(VertexChannelConfig {
            project: "project-fixture".to_owned(),
            location: "us-central1".to_owned(),
            use_proxy: false,
            generation_api_policy: GenerationApiPolicy::initial(channel),
        }),
        ChannelType::ResponsesCompatible => {
            ChannelConfig::ResponsesCompatible(CompatibleApiRootConfig {
                generation_api_policy: GenerationApiPolicy::initial(channel),
                base_url: format!("{base_url}/v1"),
                use_proxy: false,
            })
        }
        ChannelType::AnthropicCompatible => {
            ChannelConfig::AnthropicCompatible(CompatibleApiRootConfig {
                generation_api_policy: GenerationApiPolicy::initial(channel),
                base_url: format!("{base_url}/v1"),
                use_proxy: false,
            })
        }
        ChannelType::Anthropic => ChannelConfig::Anthropic(KnownApiRootConfig {
            generation_api_policy: GenerationApiPolicy::initial(channel),
            base_url_override: Some(format!("{base_url}/v1")),
            use_proxy: false,
        }),
        ChannelType::Deepseek => ChannelConfig::Deepseek(KnownApiRootConfig {
            generation_api_policy: GenerationApiPolicy::initial(channel),
            base_url_override: Some(base_url.to_owned()),
            use_proxy: false,
        }),
        ChannelType::Clinepass => ChannelConfig::Clinepass(KnownApiRootConfig {
            generation_api_policy: GenerationApiPolicy::initial(channel),
            base_url_override: Some(format!("{base_url}/api/v1")),
            use_proxy: false,
        }),
        ChannelType::Cliproxyapi => ChannelConfig::Cliproxyapi(DeploymentRootConfig {
            generation_api_policy: GenerationApiPolicy::initial(channel),
            base_url: base_url.to_owned(),
            use_proxy: false,
        }),
        ChannelType::Siliconflow => ChannelConfig::Siliconflow(KnownApiRootConfig {
            generation_api_policy: GenerationApiPolicy::initial(channel),
            base_url_override: Some(format!("{base_url}/v1")),
            use_proxy: false,
        }),
        // The R10.4/R10.7 fixtures. Each channel dispatches only the entries it
        // publishes; images reach OpenRouter through its own single JSON route
        // and are absent from OpenCode Zen entirely.
        ChannelType::Openrouter => ChannelConfig::Openrouter(OpenrouterChannelConfig {
            generation_api_policy: GenerationApiPolicy::initial(channel),
            base_url_override: Some(format!("{base_url}/api/v1")),
            use_proxy: false,
            options: OpenRouterOptions::default(),
        }),
        ChannelType::OpencodeZen => ChannelConfig::OpencodeZen(KnownApiRootConfig {
            generation_api_policy: GenerationApiPolicy::initial(channel),
            base_url_override: Some(format!("{base_url}/v1")),
            use_proxy: false,
        }),
        ChannelType::Xai => ChannelConfig::Xai(KnownApiRootConfig {
            generation_api_policy: GenerationApiPolicy::initial(channel),
            base_url_override: Some(format!("{base_url}/v1")),
            use_proxy: false,
        }),
        ChannelType::NewApi => ChannelConfig::NewApi(DeploymentRootConfig {
            generation_api_policy: GenerationApiPolicy::initial(channel),
            base_url: base_url.to_owned(),
            use_proxy: false,
        }),
        ChannelType::OpencodeGo => {
            ChannelConfig::OpencodeGo(cyder_domain::channel::OpencodeGoChannelConfig {
                base_url_override: Some(base_url.to_owned()),
                ..cyder_domain::channel::OpencodeGoChannelConfig::for_channel()
            })
        }
        ChannelType::CommandCode => ChannelConfig::CommandCode(KnownApiRootConfig {
            generation_api_policy: GenerationApiPolicy::initial(channel),
            base_url_override: Some(format!("{base_url}/provider/v1")),
            use_proxy: false,
        }),
    }
}

pub(in crate::proxy) fn image_capabilities() -> ModelCapabilitySet {
    ModelCapabilitySet::from_array([ModelCapability::ImageGeneration, ModelCapability::ImageEdit])
}

pub(in crate::proxy) async fn consume(response: Response<Body>) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes)}));
    (status, value)
}

pub(in crate::proxy) async fn read_artifact_identity(
    app_state: &AppState,
    request_id: &str,
    kind: ArtifactKindV4,
) -> Bytes {
    let mut stream = app_state
        .artifact_reader()
        .open(
            RequestRecordId::parse(request_id).unwrap(),
            kind,
            ArtifactReadEncoding::Identity,
        )
        .await
        .unwrap_or_else(|error| panic!("current image {kind:?} Artifact should open: {error:?}"));
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next_chunk().await {
        match chunk {
            Ok(chunk) => bytes.extend_from_slice(&chunk),
            Err(error) => panic!(
                "current image {kind:?} Artifact chunk after {} bytes: {error:?}",
                bytes.len()
            ),
        }
    }
    stream.wait_finished().await;
    Bytes::from(bytes)
}

#[tokio::test]
async fn native_openai_generation_dispatches_once_and_persists_v17() {
    let upstream =
        MockUpstream::spawn(json!({"created":1,"data":[{"b64_json":"UE5H"}],"usage":{"images":1}}))
            .await;
    let fixture = ImageRouterFixture::new(
        "r102-native-image.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture.post_json("/openai/v1/images/generations", json!({"model":fixture.requested_model,"prompt":"draw a gateway","size":"1024x1024","output_format":"png"})).await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, Method::POST);
    assert_eq!(requests[0].path, "/v1/images/generations");
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer r102-image-provider-secret"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(wire["prompt"], "draw a gateway");
    fixture
        .assert_v24(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let terminal = fixture.committed_terminal(&request_id).await;
    assert_eq!(
        (
            terminal.input().data.request_transform_status,
            terminal.input().data.response_transform_status
        ),
        (
            cyder_domain::request_evidence::v23::TransformStatusV23::Converted,
            cyder_domain::request_evidence::v23::TransformStatusV23::Passthrough
        ),
    );
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn cliproxyapi_generation_preserves_owned_extensions_and_truthful_output_carriers() {
    let upstream = MockUpstream::spawn(
        serde_json::from_slice(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r106_r108/cliproxyapi-images-response.json"
        )))
        .unwrap(),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "r106-cliproxyapi-image.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({
                "model":fixture.requested_model,
                "prompt":"draw one",
                "n":3,
                "size":"1024x1024",
                "seed":7,
                "negative_prompt":"blur",
                "num_inference_steps":25,
                "guidance_scale":7.5,
                "cfg":3,
                "response_format":"url",
                "opaque_text_extension":"keep-native"
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"].as_array().unwrap().len(), 3);
    assert_eq!(
        body.pointer("/data/0/url").and_then(Value::as_str),
        Some("https://images.invalid/synthetic-one.png")
    );
    assert!(
        body.pointer("/data/1/url")
            .and_then(Value::as_str)
            .unwrap()
            .starts_with("data:")
    );
    assert_eq!(
        body.pointer("/data/2/b64_json").and_then(Value::as_str),
        Some("c3ludGhldGljLXRocmVl")
    );

    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/images/generations");
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer r102-image-provider-secret"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(wire["seed"], 7);
    assert_eq!(wire["negative_prompt"], "blur");
    assert_eq!(wire["opaque_text_extension"], "keep-native");
    assert_eq!(wire["response_format"], "url");
    fixture
        .assert_v24(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn cliproxyapi_json_edit_forwards_external_and_data_urls_without_fetching() {
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"url":"https://images.invalid/result.png"}]}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "r106-cliproxyapi-json-edit.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/edits",
            json!({
                "model":fixture.requested_model,
                "prompt":"edit remote reference",
                "images":[{"image_url":"https://images.invalid/input.png"}],
                "mask":{"image_url":"data:image/png;base64,TUFTSw=="}
            }),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    let requests = upstream.requests().await;
    assert_eq!(
        requests.len(),
        1,
        "references must not trigger gateway fetches"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(
        wire.pointer("/images/0/image_url").and_then(Value::as_str),
        Some("https://images.invalid/input.png")
    );
    assert_eq!(
        wire.pointer("/mask/image_url").and_then(Value::as_str),
        Some("data:image/png;base64,TUFTSw==")
    );
    fixture
        .assert_v24(&request_id, "IMAGE_EDIT", "SUCCESS", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn cliproxyapi_multipart_edit_binds_images_mask_and_text_extension_once() {
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"b64_json":"RURJVA=="}],"usage":{"images":1}}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "r106-cliproxyapi-edit.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let boundary = "r106-cli-boundary";
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\nedit it\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"image[]\"; filename=\"one.png\"\r\nContent-Type: image/png\r\n\r\nIMAGE-ONE\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"image[]\"; filename=\"two.png\"\r\nContent-Type: image/png\r\n\r\nIMAGE-TWO\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"mask\"; filename=\"mask.png\"\r\nContent-Type: image/png\r\n\r\nMASK-BYTES\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"seed\"\r\n\r\n7\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\nb64_json\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"opaque_text_extension\"\r\n\r\nkeep-native\r\n--{boundary}--\r\n",
        fixture.requested_model
    )
    .into_bytes();
    let (response, request_id) = fixture
        .post(
            "/openai/images/edits",
            &format!("multipart/form-data; boundary={boundary}"),
            body,
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/images/edits");
    let wire = String::from_utf8_lossy(&requests[0].body);
    for expected in [
        "upstream-image-model",
        "IMAGE-ONE",
        "IMAGE-TWO",
        "MASK-BYTES",
        "name=\"seed\"",
        "name=\"response_format\"",
        "b64_json",
        "opaque_text_extension",
        "keep-native",
    ] {
        assert!(wire.contains(expected), "missing {expected} in {wire}");
    }
    fixture
        .assert_v24(&request_id, "IMAGE_EDIT", "SUCCESS", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn cliproxyapi_image_stream_forwards_preview_and_completed_but_counts_one_final() {
    let upstream = MockUpstream::spawn_raw(
        "text/event-stream",
        Bytes::from_static(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r106_r108/cliproxyapi-images-stream.sse"
        ))),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "r106-cliproxyapi-image-stream.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/images/generations",
            json!({"model":fixture.requested_model,"prompt":"stream it","stream":true}),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[CONTENT_TYPE], "text/event-stream");
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body = String::from_utf8(body.to_vec()).unwrap();
    assert!(body.contains("image_generation.partial_image"));
    assert!(body.contains("image_generation.completed"));
    assert!(
        !body.contains("[DONE]"),
        "CLI terminal must not be synthesized"
    );
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_v24(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let terminal = fixture.committed_terminal(&request_id).await;
    assert_eq!(
        (
            terminal.input().data.request_transform_status,
            terminal.input().data.response_transform_status
        ),
        (
            cyder_domain::request_evidence::v23::TransformStatusV23::Converted,
            cyder_domain::request_evidence::v23::TransformStatusV23::Passthrough
        ),
    );
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn non_cli_image_channels_reject_candidate_extensions_before_dispatch() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    for (index, channel) in [
        ChannelType::Openai,
        ChannelType::OpenaiCompatible,
        ChannelType::Gemini,
    ]
    .into_iter()
    .enumerate()
    {
        let fixture = ImageRouterFixture::new(
            &format!("r106-image-extension-isolation-{index}.sqlite"),
            channel,
            &upstream.base_url,
            image_capabilities(),
        )
        .await;
        let (response, request_id) = fixture
            .post_json(
                "/openai/images/generations",
                json!({"model":fixture.requested_model,"prompt":"reject","seed":7}),
            )
            .await;
        assert!(consume(response).await.0.is_client_error(), "{channel:?}");
        assert!(
            upstream.requests().await.is_empty(),
            "{channel:?} must reject before dispatch"
        );
        fixture
            .assert_v24(&request_id, "IMAGE_GENERATION", "ERROR", false)
            .await;
        fixture.close().await;
    }
    upstream.stop().await;
}

#[tokio::test]
async fn native_multipart_edit_preserves_attachment_and_dispatches_once() {
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"b64_json":"RURJVA=="}],"usage":{"images":1}}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "r102-native-edit.sqlite",
        ChannelType::OpenaiCompatible,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let boundary = "r102-boundary";
    let body = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\nremove background\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"input.png\"\r\nContent-Type: image/png\r\n\r\nPNG-BYTES\r\n--{boundary}--\r\n", fixture.requested_model).into_bytes();
    let original_body = body.clone();
    let (response, request_id) = fixture
        .post(
            "/openai/images/edits",
            &format!("multipart/form-data; boundary={boundary}"),
            body,
        )
        .await;
    let (status, response_body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{response_body}");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/images/edits");
    let wire = String::from_utf8_lossy(&requests[0].body);
    assert!(wire.contains("upstream-image-model"));
    assert!(wire.contains("PNG-BYTES"));
    assert!(
        requests[0]
            .headers
            .get(CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("multipart/form-data; boundary=")
    );
    fixture
        .assert_v24(&request_id, "IMAGE_EDIT", "SUCCESS", true)
        .await;
    assert_eq!(
        read_artifact_identity(
            &fixture.app_state,
            &request_id,
            ArtifactKindV4::DownstreamRequest,
        )
        .await,
        Bytes::from(original_body)
    );
    let upstream_request = read_artifact_identity(
        &fixture.app_state,
        &request_id,
        ArtifactKindV4::UpstreamRequest,
    )
    .await;
    assert!(
        upstream_request
            .windows(b"PNG-BYTES".len())
            .any(|window| window == b"PNG-BYTES")
    );
    for kind in [
        ArtifactKindV4::UpstreamResponse,
        ArtifactKindV4::DownstreamResponse,
    ] {
        assert!(
            !read_artifact_identity(&fixture.app_state, &request_id, kind)
                .await
                .is_empty()
        );
    }
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn native_unversioned_generation_and_versioned_json_edit_aliases_dispatch_once() {
    let generation_upstream =
        MockUpstream::spawn(json!({"created":1,"data":[{"b64_json":"QUxJQVM="}]})).await;
    let generation = ImageRouterFixture::new(
        "r102-native-generation-alias.sqlite",
        ChannelType::OpenaiCompatible,
        &generation_upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = generation
        .post_json(
            "/openai/images/generations",
            json!({"model":generation.requested_model,"prompt":"unversioned alias"}),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    let requests = generation_upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/images/generations");
    generation
        .assert_v24(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    generation_upstream.stop().await;
    generation.close().await;

    let edit_upstream =
        MockUpstream::spawn(json!({"created":1,"data":[{"b64_json":"SlNPTg=="}]})).await;
    let edit = ImageRouterFixture::new(
        "r102-native-json-edit-alias.sqlite",
        ChannelType::Openai,
        &edit_upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = edit
        .post_json(
            "/openai/v1/images/edits",
            json!({
                "model":edit.requested_model,
                "prompt":"json edit alias",
                "images":[{"image_url":"data:image/png;base64,UE5H"}]
            }),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    let requests = edit_upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/images/edits");
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(
        wire.pointer("/image/0").and_then(Value::as_str),
        Some("data:image/png;base64,UE5H")
    );
    edit.assert_v24(&request_id, "IMAGE_EDIT", "SUCCESS", true)
        .await;
    edit_upstream.stop().await;
    edit.close().await;
}

#[tokio::test]
async fn gemini_bridge_generation_maps_once_and_persists_v17() {
    let upstream = MockUpstream::spawn(json!({"candidates":[{"finishReason":"STOP","content":{"parts":[{"inlineData":{"mimeType":"image/png","data":"R0VNSU5J"}}]}}]})).await;
    let fixture = ImageRouterFixture::new(
        "r102-gemini-bridge.sqlite",
        ChannelType::Gemini,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/images/generations",
            json!({"model":fixture.requested_model,"prompt":"bridge this","n":1}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"][0]["b64_json"], "R0VNSU5J");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].path,
        "/v1beta/models/upstream-image-model:generateContent"
    );
    assert!(requests[0].query.is_none());
    assert_eq!(
        requests[0].headers.get("x-goog-api-key").unwrap(),
        PROVIDER_SECRET
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(
        wire.pointer("/contents/0/parts/0/text")
            .and_then(Value::as_str),
        Some("bridge this")
    );
    fixture
        .assert_v24(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let terminal = fixture.committed_terminal(&request_id).await;
    assert_eq!(
        (
            terminal.input().data.request_transform_status,
            terminal.input().data.response_transform_status
        ),
        (
            cyder_domain::request_evidence::v23::TransformStatusV23::Converted,
            cyder_domain::request_evidence::v23::TransformStatusV23::Converted
        ),
    );
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn gemini_compatible_bridge_uses_the_same_single_dispatch_contract() {
    let upstream = MockUpstream::spawn(json!({"candidates":[{"finishReason":"STOP","content":{"parts":[{"inlineData":{"mimeType":"image/png","data":"Q09NUEFU"}}]}}]})).await;
    let fixture = ImageRouterFixture::new(
        "r102-gemini-compatible-bridge.sqlite",
        ChannelType::GeminiCompatible,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"compatible bridge"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"][0]["b64_json"], "Q09NUEFU");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].path,
        "/v1beta/models/upstream-image-model:generateContent"
    );
    assert_eq!(
        requests[0].headers.get("x-goog-api-key").unwrap(),
        PROVIDER_SECRET
    );
    fixture
        .assert_v24(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn vertex_bridge_uses_cached_oauth_and_single_generate_content_dispatch() {
    let upstream = MockUpstream::spawn(json!({"candidates":[{"finishReason":"STOP","content":{"parts":[{"inlineData":{"mimeType":"image/png","data":"VkVSVEVY"}}]}}]})).await;
    let fixture = ImageRouterFixture::new(
        "r102-vertex-bridge.sqlite",
        ChannelType::VertexAi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"vertex bridge"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"][0]["b64_json"], "VkVSVEVY");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].path,
        "/v1/projects/project-fixture/locations/us-central1/publishers/google/models/upstream-image-model:generateContent"
    );
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer r102-vertex-token"
    );
    fixture
        .assert_v24(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn logical_image_execution_uses_its_independent_acl_and_single_physical_target() {
    let upstream =
        MockUpstream::spawn(json!({"created":1,"data":[{"b64_json":"TE9HSUNBTA=="}]})).await;
    let mut fixture = ImageRouterFixture::new(
        "r102-logical-image.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let physical_name = fixture.requested_model.clone();
    let logical_id = fixture
        .create_follow_target_logical("logical-image-public")
        .await;
    fixture.allow_only_logical(logical_id).await;

    let (response, request_id) = fixture
        .post_json(
            "/openai/images/generations",
            json!({"model":fixture.requested_model,"prompt":"logical image"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_v24(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;

    let (response, denied_request_id) = fixture
        .post_json(
            "/openai/images/generations",
            json!({"model":physical_name,"prompt":"physical must be denied"}),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        upstream.requests().await.len(),
        1,
        "closed direct entry must make zero additional business calls"
    );
    fixture
        .assert_v24(&denied_request_id, "IMAGE_GENERATION", "ERROR", false)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn image_generation_suffix_applies_the_images_contract_before_one_dispatch() {
    let upstream = MockUpstream::spawn(json!({"created":1,"data":[{"b64_json":"U1VGRklY"}]})).await;
    let mut fixture = ImageRouterFixture::new(
        "r102-image-suffix.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture.select_generation_suffix("high-detail").await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"suffix image"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].headers["x-r102-image-suffix"], "applied");
    fixture
        .assert_v24(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn gemini_bridge_stream_rejects_before_dispatch_and_persists_v17() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    for (index, channel) in [
        ChannelType::Gemini,
        ChannelType::VertexAi,
        ChannelType::GeminiCompatible,
    ]
    .into_iter()
    .enumerate()
    {
        let fixture = ImageRouterFixture::new(
            &format!("r102-image-stream-reject-{index}.sqlite"),
            channel,
            &upstream.base_url,
            image_capabilities(),
        )
        .await;
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"bridge cannot stream","stream":true}),
            )
            .await;
        let (status, _) = consume(response).await;
        assert!(status.is_client_error(), "{channel:?}");
        assert!(
            upstream.requests().await.is_empty(),
            "{channel:?} pre-dispatch rejection must make zero business calls"
        );
        fixture
            .assert_v24(&request_id, "IMAGE_GENERATION", "ERROR", false)
            .await;
        fixture.close().await;
    }
    upstream.stop().await;
}

#[tokio::test]
async fn channels_without_independent_images_reject_without_fallback_or_dispatch() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    for (index, channel) in [
        ChannelType::ResponsesCompatible,
        ChannelType::Anthropic,
        ChannelType::AnthropicCompatible,
        ChannelType::Deepseek,
        ChannelType::Clinepass,
    ]
    .into_iter()
    .enumerate()
    {
        let fixture = ImageRouterFixture::new(
            &format!("r102-image-unsupported-{index}.sqlite"),
            channel,
            &upstream.base_url,
            image_capabilities(),
        )
        .await;
        let (response, request_id) = fixture
            .post_json(
                "/openai/images/generations",
                json!({"model":fixture.requested_model,"prompt":"must reject"}),
            )
            .await;
        let (status, _) = consume(response).await;
        assert!(status.is_client_error(), "{channel:?}");
        assert!(
            upstream.requests().await.is_empty(),
            "{channel:?} must not fall back to another API"
        );
        fixture
            .assert_v24(&request_id, "IMAGE_GENERATION", "ERROR", false)
            .await;
        fixture.close().await;
    }
    upstream.stop().await;
}
