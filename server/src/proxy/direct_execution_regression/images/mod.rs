use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    body::{Body, Bytes},
    extract::ConnectInfo,
    http::{Method, Request, StatusCode, header::CONTENT_TYPE},
    response::Response,
    routing::any,
};
use cyder_database::{
    TestDatabase,
    api_key::UpdateApiKeyMetadataPayload,
    api_key::{ApiKeyRepository, CreateApiKeyCreditAccountPayload, CreateApiKeyPayload},
    query_v2::QueryV2Repository,
};
use cyder_domain::{
    api_key::ApiKeyAclRuleInput,
    channel::{
        ChannelConfig, ChannelType, CompatibleApiRootConfig, GenerationApiPolicy,
        KnownApiRootConfig, VertexChannelConfig,
    },
    cost::rate_card::v2::{
        PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2, PricingPayloadV2, UnitPriceV2,
    },
    credit::AccountCurrency,
    enums::{
        Action, BillingMode, ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement,
        RuleScope,
    },
    model::{
        BillingScene, LogicalCapabilityPolicy, ModelBillingProfileDraft, ModelCapability,
        ModelCapabilitySet,
    },
    request_evidence::{ArtifactKindV4, RequestRecordId},
    request_patch::{RequestPatchRuleInput, RequestPatchVariantInput},
    usage::v2::IMAGE_OUTPUT_FINAL,
};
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
            model::{CreateBillingProfileInput, CreateModelInput, UpdateBillingProfileInput},
            provider::BootstrapProviderCommand,
            rate_card::CreateRateCardInput,
        },
        app_state::{AppState, create_test_app_state},
        artifact::ArtifactReadEncoding,
        vertex::cache_vertex_token_for_test,
    },
};

mod r102_postgres;
mod r102_resources;

const PROVIDER_SECRET: &str = "r102-image-provider-secret";

#[derive(Clone, Debug)]
struct CapturedRequest {
    method: Method,
    path: String,
    query: Option<String>,
    headers: axum::http::HeaderMap,
    body: Bytes,
}

struct MockUpstream {
    base_url: String,
    captured: Arc<Mutex<Vec<CapturedRequest>>>,
    shutdown: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl MockUpstream {
    async fn spawn(body: Value) -> Self {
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
                        .status(StatusCode::OK)
                        .header(CONTENT_TYPE, "application/json")
                        .body(Body::from(serde_json::to_vec(&body).unwrap()))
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

    async fn requests(&self) -> Vec<CapturedRequest> {
        self.captured.lock().await.clone()
    }

    async fn stop(mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        self.task.await.unwrap();
    }
}

struct ImageRouterFixture {
    database: TestDatabase,
    app_state: Arc<AppState>,
    downstream_key: String,
    downstream_key_id: i64,
    provider_id: i64,
    physical_model_id: i64,
    requested_model: String,
}

impl ImageRouterFixture {
    async fn new(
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
        let app_state = create_test_app_state(database.clone()).await;
        let provider_id = app_state.database().id_generator().generate_id();
        let provider_key = format!("r102-images-{provider_id}");
        let provider = app_state
            .admin()
            .provider
            .bootstrap_provider_persist(BootstrapProviderCommand {
                provider_id,
                provider_key: provider_key.clone(),
                name: format!("R10.2 images {provider_id}"),
                channel_type: channel,
                channel_config: channel_config(channel, "https://r102-images.example"),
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
                billing_profiles: vec![
                    CreateBillingProfileInput {
                        scene: BillingScene::ImageGeneration,
                        mode: BillingMode::Free,
                        rate_card_id: None,
                    },
                    CreateBillingProfileInput {
                        scene: BillingScene::ImageEdit,
                        mode: BillingMode::Free,
                        rate_card_id: None,
                    },
                ],
            })
            .await
            .expect("image model create");

        let mut credit_account =
            CreateApiKeyCreditAccountPayload::zero_balance_for_test(AccountCurrency::Usd);
        credit_account.opening_balance_micros = 1_000_000;
        let key = ApiKeyRepository::create_test_aggregate(
            &database,
            &CreateApiKeyPayload {
                name: format!("r102-image-key-{provider_id}"),
                description: Some("R10.2 image regression".to_owned()),
                default_action: Some(Action::Allow),
                is_enabled: Some(true),
                expires_at: None,
                rate_limit_rpm: None,
                max_concurrent_requests: None,
                quota_daily_requests: None,
                quota_daily_tokens: None,
                quota_monthly_tokens: None,
                acl_rules: None,
                credit_account,
            },
        )
        .await
        .expect("downstream key create");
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
            downstream_key: key.reveal.api_key,
            downstream_key_id: key.detail.id,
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

    async fn allow_only_logical(&self, logical_model_id: i64) {
        let key = ApiKeyRepository::get_by_id(self.app_state.database(), self.downstream_key_id)
            .await
            .expect("image key reload");
        self.app_state
            .admin()
            .api_key
            .update_api_key(
                self.downstream_key_id,
                UpdateApiKeyMetadataPayload {
                    expected_revision: key.revision,
                    default_action: Some(Action::Deny),
                    acl_rules: Some(vec![ApiKeyAclRuleInput {
                        id: None,
                        effect: Action::Allow,
                        scope: RuleScope::LogicalModel,
                        provider_id: None,
                        model_id: None,
                        logical_model_id: Some(logical_model_id),
                        priority: 1,
                        is_enabled: Some(true),
                        description: Some("R10.2 logical-only image ACL".to_owned()),
                    }]),
                    ..Default::default()
                },
            )
            .await
            .expect("logical-only image ACL update");
        self.app_state.catalog().clear_cache().await;
        self.app_state.catalog().reload().await;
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

    async fn make_image_generation_metered(&self, amount_picos: i64) {
        let effective_from = chrono::Utc::now().timestamp_millis().max(0) + 100;
        let card = self
            .app_state
            .admin()
            .rate_card
            .create(CreateRateCardInput {
                name: format!("R10.2 image USD {}", self.physical_model_id),
                description: Some("R10.2 PostgreSQL billed image acceptance".to_owned()),
                scene: BillingScene::ImageGeneration,
                currency_code: "USD".to_owned(),
                effective_from,
                pricing: PricingPayloadV2 {
                    standard: Some(PriceProfileV2 {
                        tier_basis: None,
                        base: PriceBandV2 {
                            min_basis_quantity: 0,
                            items: vec![PriceItemV2 {
                                selector: PriceSelectorV2::Usage {
                                    key: IMAGE_OUTPUT_FINAL,
                                },
                                unit_price: UnitPriceV2::Flat {
                                    amount_picos,
                                    pricing_quantity: 1,
                                },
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
                    draft: ModelBillingProfileDraft {
                        mode: BillingMode::Metered,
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

    async fn post_json(&self, path: &str, body: Value) -> (Response<Body>, String) {
        self.post(path, "application/json", serde_json::to_vec(&body).unwrap())
            .await
    }

    async fn post(
        &self,
        path: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> (Response<Body>, String) {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(CONTENT_TYPE, content_type)
            .header("authorization", format!("Bearer {}", self.downstream_key))
            .body(Body::from(body))
            .unwrap();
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

    async fn assert_v17(&self, request_id: &str, operation: &str, status: &str, dispatched: bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        let request = loop {
            self.app_state.flush_request_records().await;
            match QueryV2Repository::get_request(self.app_state.database(), request_id.to_owned())
                .await
            {
                Ok(request) => break request,
                Err(error) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    let _ = error;
                }
                Err(error) => panic!(
                    "V17 request {request_id} was not persisted after flush: {error:?}; writer={:?}",
                    self.app_state.evidence_writer().snapshot(),
                ),
            }
        };
        assert_eq!(request.operation, operation);
        assert_eq!(request.status, status);
        assert_eq!(request.request_count, 1);
        let quantities =
            QueryV2Repository::load_usage_quantities(self.app_state.database(), request.record_id)
                .await
                .unwrap();
        let images =
            QueryV2Repository::load_image_results(self.app_state.database(), request.record_id)
                .await
                .unwrap();
        let costs =
            QueryV2Repository::load_cost_components(self.app_state.database(), request.record_id)
                .await
                .unwrap();
        if dispatched {
            assert!(
                !quantities.is_empty(),
                "dispatched image request must persist typed usage"
            );
            assert!(
                !costs.is_empty(),
                "dispatched image request must persist component cost"
            );
            if status == "SUCCESS" {
                assert!(
                    !images.is_empty(),
                    "successful image request must persist image results"
                );
            }
        } else {
            assert!(quantities.is_empty());
            assert!(costs.is_empty());
        }
    }

    async fn close(self) {
        drop(self.app_state);
        self.database.runtime().close_and_drain().await;
    }
}

fn channel_config(channel: ChannelType, base_url: &str) -> ChannelConfig {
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
    }
}

fn image_capabilities() -> ModelCapabilitySet {
    ModelCapabilitySet::from_array([ModelCapability::ImageGeneration, ModelCapability::ImageEdit])
}

async fn consume(response: Response<Body>) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes)}));
    (status, value)
}

async fn read_artifact_identity(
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
        .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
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
        .assert_v17(&request_id, "IMAGE_EDIT", "SUCCESS", true)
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
        .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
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
    edit.assert_v17(&request_id, "IMAGE_EDIT", "SUCCESS", true)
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
        .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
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
        .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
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
        .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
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
        .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;

    let (response, denied_request_id) = fixture
        .post_json(
            "/openai/images/generations",
            json!({"model":physical_name,"prompt":"physical must be denied"}),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::FORBIDDEN);
    assert_eq!(
        upstream.requests().await.len(),
        1,
        "physical ACL denial must make zero additional business calls"
    );
    fixture
        .assert_v17(&denied_request_id, "IMAGE_GENERATION", "ERROR", false)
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
        .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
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
            .assert_v17(&request_id, "IMAGE_GENERATION", "ERROR", false)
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
            .assert_v17(&request_id, "IMAGE_GENERATION", "ERROR", false)
            .await;
        fixture.close().await;
    }
    upstream.stop().await;
}
