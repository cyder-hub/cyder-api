use super::*;
use crate::service::{
    admin::provider::{
        CreateProviderCredentialInput, ProviderUpsertInput, UpdateProviderCredentialInput,
    },
    app_state::create_test_app_state,
    infra::AppInfra,
};
use axum::{
    Router,
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode, Uri},
    response::Response,
};
use bytes::Bytes;
use cyder_database::TestDatabase;
use cyder_domain::{
    channel::{ChannelConfig, GenerationApiPolicy, KnownApiRootConfig},
    enums::ProviderApiKeyMode,
};
use serde_json::{Value, json};
use std::{
    io::Write,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

#[derive(Clone)]
struct MockPage {
    status: StatusCode,
    body: Vec<u8>,
    gzip: bool,
    delay: Duration,
    location: Option<String>,
}

impl MockPage {
    fn json(value: Value) -> Self {
        Self {
            status: StatusCode::OK,
            body: serde_json::to_vec(&value).unwrap(),
            gzip: false,
            delay: Duration::ZERO,
            location: None,
        }
    }
    fn padded(value: Value, size: usize, gzip: bool) -> Self {
        let mut page = Self::json(value);
        assert!(page.body.len() < size);
        page.body.resize(size, b' ');
        if gzip {
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(&page.body).unwrap();
            page.body = encoder.finish().unwrap();
        }
        page.gzip = gzip;
        page
    }
}

type Requests = Arc<Mutex<Vec<(String, HeaderMap)>>>;
#[derive(Clone)]
struct MockContext {
    pages: Arc<Vec<MockPage>>,
    calls: Arc<AtomicUsize>,
    requests: Requests,
}
struct MockDirectory {
    root: String,
    context: MockContext,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for MockDirectory {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn mock(pages: Vec<MockPage>) -> MockDirectory {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("directory regression must bind; never silently skip");
    let address = listener.local_addr().unwrap();
    let context = MockContext {
        pages: Arc::new(pages),
        calls: Arc::new(AtomicUsize::new(0)),
        requests: Arc::new(Mutex::new(Vec::new())),
    };
    async fn handle(State(state): State<MockContext>, uri: Uri, headers: HeaderMap) -> Response {
        let index = state.calls.fetch_add(1, Ordering::SeqCst);
        state
            .requests
            .lock()
            .unwrap()
            .push((uri.to_string(), headers));
        let page = state
            .pages
            .get(index)
            .expect("no retries or extra directory requests")
            .clone();
        tokio::time::sleep(page.delay).await;
        let mut response = Response::builder().status(page.status);
        if page.gzip {
            response = response.header("content-encoding", "gzip");
        }
        if let Some(location) = page.location {
            response = response.header("location", location);
        }
        // No Content-Length hint: exercise actual streamed raw-byte counting.
        let chunks: Vec<Result<Bytes, std::io::Error>> = page
            .body
            .chunks(64 * 1024)
            .map(|chunk| Ok(Bytes::copy_from_slice(chunk)))
            .collect();
        response
            .body(Body::from_stream(futures::stream::iter(chunks)))
            .unwrap()
    }
    let router = Router::new().fallback(handle).with_state(context.clone());
    let task = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    MockDirectory {
        root: format!("http://{address}/deployment/v1"),
        context,
        task,
    }
}

pub(crate) async fn fixture(
    name: &str,
    channel: ChannelType,
    root: &str,
) -> (TestDatabase, Arc<AppState>, i64, i64) {
    let db = TestDatabase::new_sqlite_default(name).await;
    let state = create_test_app_state(db.clone()).await;
    let known = KnownApiRootConfig {
        base_url_override: Some(root.to_owned()),
        use_proxy: false,
        generation_api_policy: GenerationApiPolicy::initial(channel),
    };
    let channel_config = match channel {
        ChannelType::Openai => ChannelConfig::Openai(known),
        ChannelType::Anthropic => ChannelConfig::Anthropic(known),
        ChannelType::Gemini => ChannelConfig::Gemini(known),
        ChannelType::Clinepass => ChannelConfig::Clinepass(known),
        ChannelType::CommandCode => ChannelConfig::CommandCode(known),
        ChannelType::OllamaCloud => ChannelConfig::OllamaCloud(known),
        ChannelType::OpencodeGo => {
            ChannelConfig::OpencodeGo(cyder_domain::channel::OpencodeGoChannelConfig {
                base_url_override: known.base_url_override,
                use_proxy: known.use_proxy,
                generation_api_policy: known.generation_api_policy,
                options: cyder_domain::channel::OpencodeGoOptions {
                    fixed_session_id: Some("generation-only-session".into()),
                },
            })
        }
        _ => panic!("fixture channel must be explicitly supported"),
    };
    let provider_id = state.database().id_generator().generate_id();
    let provider = cyder_database::provider::ProviderRepository::create(
        state.database(),
        &cyder_database::provider::NewProvider {
            id: provider_id,
            provider_key: "directory".into(),
            name: "Directory".into(),
            is_enabled: true,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: channel,
            channel_config,
        },
    )
    .await
    .unwrap();
    let credential = state
        .admin()
        .provider
        .create_provider_credential(
            provider.id,
            CreateProviderCredentialInput {
                api_key: "synthetic-directory-secret".into(),
                description: None,
            },
        )
        .await
        .unwrap();
    (db, state, provider.id, credential.id)
}

#[tokio::test]
async fn go_command_public_directory_without_credential_and_authenticated_directory_requires_one() {
    for channel in [ChannelType::CommandCode, ChannelType::OpencodeGo] {
        let mock = mock(vec![MockPage::json(
            json!({"data":[{"id":"opaque/public-id","supported_endpoints":["messages"]}]}),
        )])
        .await;
        let (db, state, provider, credential) =
            fixture("go-command-no-directory-key.sqlite", channel, &mock.root).await;
        state
            .admin()
            .provider
            .delete_provider_credential(provider, credential, 1)
            .await
            .unwrap();
        let result = discover(
            &state,
            provider,
            ModelDiscoveryRequest {
                credential_id: None,
            },
        )
        .await;
        if channel == ChannelType::CommandCode {
            let result = result.unwrap();
            assert_eq!(result.credential_id, None);
            assert!(result.public_catalog);
            assert_eq!(result.models[0].id, "opaque/public-id");
            assert!(
                !serde_json::to_string(&result)
                    .unwrap()
                    .contains("supported_endpoints")
            );
            let requests = mock.context.requests.lock().unwrap();
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].0, "/deployment/v1/models");
            assert!(!requests[0].1.contains_key("authorization"));
            assert!(!requests[0].1.contains_key("x-opencode-session"));
        } else {
            assert!(matches!(result, Err(DiscoveryError::InvalidCredential)));
            assert!(mock.context.requests.lock().unwrap().is_empty());
        }
        assert!(
            discover(
                &state,
                provider,
                ModelDiscoveryRequest {
                    credential_id: Some(credential)
                }
            )
            .await
            .is_err()
        );
        state.evidence_writer().close_and_drain().await;
        db.runtime().close_and_drain().await;
    }
}

#[tokio::test]
async fn go_command_saved_directory_uses_exact_auth_without_fixed_session_or_endpoint_metadata() {
    for channel in [ChannelType::OpencodeGo, ChannelType::CommandCode] {
        let mock=mock(vec![MockPage::json(json!({"data":[{"id":"opaque/model-name","supported_endpoints":["messages"],"cost":999,"credits":123}]}))]).await;
        let (db, state, provider, credential) =
            fixture("go-command-directory.db", channel, &mock.root).await;
        let result = discover(
            &state,
            provider,
            ModelDiscoveryRequest {
                credential_id: Some(credential),
            },
        )
        .await
        .unwrap();
        assert_eq!(result.completeness, DirectoryCompleteness::Complete);
        assert_eq!(result.models.len(), 1);
        assert_eq!(result.models[0].id, "opaque/model-name");
        assert_eq!(result.public_catalog, channel == ChannelType::CommandCode);
        assert!(
            !serde_json::to_string(&result)
                .unwrap()
                .contains("supported_endpoints")
        );
        let requests = mock.context.requests.lock().unwrap().clone();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].0,
            if channel == ChannelType::OpencodeGo {
                "/deployment/v1/v1/models"
            } else {
                "/deployment/v1/models"
            }
        );
        assert_eq!(
            requests[0]
                .1
                .get("authorization")
                .map(|v| v.to_str().unwrap()),
            (channel == ChannelType::OpencodeGo).then_some("Bearer synthetic-directory-secret")
        );
        assert!(!requests[0].1.contains_key("x-opencode-session"));
        assert!(!requests[0].1.contains_key("x-api-key"));
        assert!(!requests[0].1.contains_key("x-goog-api-key"));
        db.runtime().close_and_drain().await;
    }
}

#[tokio::test]
async fn ollama_cloud_discovers_and_imports_all_legal_ids_without_sending_saved_keys() {
    use crate::service::admin::model::{
        CreateModelInput,
        import_models::{ImportModelStatus, ImportModelsRequest},
    };
    use cyder_domain::model::{ModelCapability, ModelCapabilitySet};

    let channel = ChannelType::OllamaCloud;
    let default = ChannelConfig::OllamaCloud(KnownApiRootConfig::for_channel(channel));
    assert_eq!(
        DirectoryTarget::resolve(&default)
            .unwrap()
            .url(None)
            .unwrap()
            .as_str(),
        "https://ollama.com/v1/models"
    );
    let page = MockPage::json(json!({
        "data":[
            {"id":"clef:27b"},
            {"id":"deepseek-v4-pro:0813"},
            {"id":"new-opaque:model"},
            {"id":"deepseek-v4-pro:0813"}
        ],
        "models":[{"slug":"clef:27b","supported_in_api":false},{"slug":"not-a-directory-entry"}]
    }));
    let upstream = mock(vec![page.clone(), page]).await;
    let (db, state, provider, credential) =
        fixture("ollama-cloud-directory.sqlite", channel, &upstream.root).await;
    let saved = state.admin().provider.get_provider(provider).await.unwrap();
    assert_eq!(saved.channel_type, channel);
    assert_eq!(
        saved.channel_config.explicit_base_url(),
        Some(upstream.root.as_str())
    );

    let other = directory_provider(
        &state,
        ProviderUpsertInput {
            name: "Other directory".into(),
            key: "different-provider".into(),
            is_enabled: true,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: channel,
            channel_config: saved.channel_config.clone(),
        },
    )
    .await;
    assert!(matches!(
        discover(
            &state,
            other.id,
            ModelDiscoveryRequest {
                credential_id: Some(credential)
            }
        )
        .await,
        Err(DiscoveryError::NotFound)
    ));
    let explicit = discover(
        &state,
        provider,
        ModelDiscoveryRequest {
            credential_id: Some(credential),
        },
    )
    .await
    .unwrap();
    assert!(explicit.public_catalog);
    assert_eq!(explicit.credential_id, Some(credential));
    state
        .admin()
        .provider
        .delete_provider_credential(provider, credential, 1)
        .await
        .unwrap();

    let anonymous = discover(
        &state,
        provider,
        ModelDiscoveryRequest {
            credential_id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(anonymous.completeness, DirectoryCompleteness::Complete);
    assert!(anonymous.public_catalog);
    assert_eq!(anonymous.credential_id, None);
    assert_eq!(anonymous.duplicates, 1);
    assert!(
        anonymous
            .models
            .iter()
            .all(|m| m.issue.is_none() && m.existing_model_id.is_none())
    );
    let ids = anonymous
        .models
        .into_iter()
        .map(|m| m.id)
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        ["clef:27b", "deepseek-v4-pro:0813", "new-opaque:model"]
    );
    let model = &state.admin().model;
    let import = model
        .import_models(
            provider,
            ImportModelsRequest {
                expected_provider_revision: anonymous.provider_revision,
                upstream_ids: ids.clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(import.results.len(), ids.len());
    for (item, expected) in import.results.into_iter().zip(ids) {
        assert_eq!(item.status, ImportModelStatus::Created);
        let saved = model
            .get_model_detail(item.model_id.unwrap())
            .await
            .unwrap()
            .model;
        assert_eq!(saved.public_name, expected);
        assert_eq!(saved.upstream_model_name, expected);
        assert_eq!(saved.capabilities, [ModelCapability::Conversation]);
    }
    let created = model
        .create_model(CreateModelInput {
            provider_id: provider,
            public_name: "manual-vision".into(),
            upstream_model_name: "gemma4:31b".into(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            billing_profiles: vec![],
        })
        .await
        .unwrap();
    assert_eq!(
        model
            .get_model_detail(created.id)
            .await
            .unwrap()
            .model
            .upstream_model_name,
        "gemma4:31b"
    );
    let requests = upstream.context.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    for (path, headers) in requests {
        assert_eq!(path, "/deployment/v1/models");
        for name in [
            "authorization",
            "x-api-key",
            "x-goog-api-key",
            "anthropic-version",
        ] {
            assert!(!headers.contains_key(name));
        }
    }
    assert!(db.runtime().close_and_drain().await.completed);
}

// Discovery reads saved configuration; full management creation/profile publication is tested separately.
async fn directory_provider(
    state: &Arc<AppState>,
    input: ProviderUpsertInput,
) -> cyder_domain::provider::ProviderAggregate {
    let now = 1_700_000_000_000;
    cyder_database::provider::ProviderRepository::create(
        state.database(),
        &cyder_database::provider::NewProvider {
            id: state.database().id_generator().generate_id(),
            provider_key: input.key,
            name: input.name,
            is_enabled: input.is_enabled,
            created_at: now,
            updated_at: now,
            credential_selection_mode: input.credential_selection_mode,
            channel_type: input.channel_type,
            channel_config: input.channel_config,
        },
    )
    .await
    .unwrap()
}
async fn directory_model(
    state: &Arc<AppState>,
    input: crate::service::admin::model::CreateModelInput,
) -> cyder_domain::model::VersionedCapabilityModel {
    use cyder_domain::model::{
        CapabilityModelRoot, CapabilityModelVersion, VersionedCapabilityModel,
    };
    assert!(
        input.billing_profiles.is_empty(),
        "directory fixture requires model configuration inputs only"
    );
    let now = 1_700_000_000_000;
    let id = state.database().id_generator().generate_id();
    let version = state.database().id_generator().generate_id();
    let model = VersionedCapabilityModel {
        root: CapabilityModelRoot {
            id,
            provider_id: input.provider_id,
            current_version_id: version,
            current_public_name: input.public_name.clone(),
            revision: 0,
            deleted_at: None,
            created_at: now,
            updated_at: now,
        },
        current: CapabilityModelVersion {
            id: version,
            model_id: id,
            provider_id: input.provider_id,
            public_name: input.public_name,
            upstream_model_name: input.upstream_model_name,
            is_enabled: input.is_enabled,
            direct_access_enabled: input.direct_access_enabled,
            capabilities: input.capabilities,
            default_image_tool_model_id: input.default_image_tool_model_id,
            created_at: now,
        },
    };
    CatalogRepository::insert_model(state.database(), model.clone())
        .await
        .unwrap();
    model
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .unwrap()
}

fn network_target(channel: ChannelType, root: &str) -> DirectoryTarget {
    let mut config = super::super::tests::config(channel);
    match &mut config {
        ChannelConfig::Openai(value)
        | ChannelConfig::Anthropic(value)
        | ChannelConfig::Gemini(value) => {
            value.base_url_override = Some(root.into());
            value.use_proxy = false;
        }
        _ => panic!("fixed test channel"),
    }
    DirectoryTarget::resolve(&config).unwrap()
}

async fn read_mock(
    mock: &MockDirectory,
    channel: ChannelType,
    timeout: Duration,
) -> (DirectoryAccumulator, Option<DirectoryFailure>, Option<u16>) {
    let credential = ProviderCredential::for_test(1, "synthetic-directory-secret");
    read_directory(
        &client(),
        network_target(channel, &mock.root),
        Some(&credential),
        Instant::now() + timeout,
    )
    .await
}

#[tokio::test]
async fn saved_read_matches_disabled_models_and_conflicts_without_generation_or_business_writes() {
    use crate::service::admin::model::CreateModelInput;
    use cyder_domain::model::{ModelCapability, ModelCapabilitySet};
    let mock = mock(vec![MockPage::json(json!({"data":[{"id":"org/Upstream-V1"},{"id":"conflict"},{"id":"new"},{"id":"deleted"},{"id":" new "},{"id":"new"},{}]}))]).await;
    let (db, state, provider, credential) = fixture(
        "model-directory-saved.sqlite",
        ChannelType::Openai,
        &mock.root,
    )
    .await;
    let existing = directory_model(
        &state,
        CreateModelInput {
            provider_id: provider,
            public_name: "conflict".into(),
            upstream_model_name: "org/Upstream-V1".into(),
            is_enabled: false,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            billing_profiles: vec![],
        },
    )
    .await;
    let deleted = directory_model(
        &state,
        CreateModelInput {
            provider_id: provider,
            public_name: "deleted".into(),
            upstream_model_name: "deleted".into(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            billing_profiles: vec![],
        },
    )
    .await;
    CatalogRepository::delete_model(
        state.database(),
        deleted.root.id,
        deleted.root.revision,
        1_700_000_000_001,
    )
    .await
    .unwrap();
    let other = directory_provider(
        &state,
        ProviderUpsertInput {
            name: "Other".into(),
            key: "other".into(),
            is_enabled: true,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                base_url_override: Some(mock.root.clone()),
                ..KnownApiRootConfig::default()
            }),
        },
    )
    .await;
    directory_model(
        &state,
        CreateModelInput {
            provider_id: other.id,
            public_name: "new".into(),
            upstream_model_name: "new".into(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            billing_profiles: vec![],
        },
    )
    .await;
    for table in [
        "provider",
        "provider_version",
        "model",
        "model_version",
        "model_version_capability",
        "logical_model_version_capability",
        "model_billing_profile",
        "model_billing_profile_version",
        "request_record",
        "request_record_data",
        "request_record_tool",
        "request_artifact",
        "request_sensitive_content_summary",
        "credit_account",
        "credit_transaction",
        "credit_adjustment_receipt",
        "credit_replenishment_plan",
        "credit_replenishment_plan_version",
        "credit_replenishment_cycle",
        "fx_rate_fact",
        "rate_card",
        "rate_card_version",
        "pricing_adjustment",
    ] {
        for operation in ["INSERT", "UPDATE", "DELETE"] {
            db.execute_batch(format!("CREATE TRIGGER directory_readonly_{table}_{operation} BEFORE {operation} ON {table} BEGIN SELECT RAISE(ABORT,'directory attempted business write'); END;")).await.unwrap();
        }
    }
    #[derive(diesel::QueryableByName)]
    struct Count {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        count: i64,
    }
    assert_eq!(
        cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url())
            .unwrap()
            .get_result::<Count>("SELECT COUNT(*) AS count FROM sqlite_schema WHERE type='table' AND name='request_diagnostic_context'")
            .unwrap()
            .count,
        0
    );
    let generation = state.catalog().accounting_generation();
    let result = discover(
        &state,
        provider,
        ModelDiscoveryRequest {
            credential_id: Some(credential),
        },
    )
    .await
    .unwrap();
    assert_eq!(result.completeness, DirectoryCompleteness::Complete);
    assert_eq!(result.reason, None);
    assert_eq!(result.duplicates, 1);
    assert_eq!(result.missing_ids, 1);
    assert_eq!(result.pages_read, 1);
    let by_id: BTreeMap<_, _> = result
        .models
        .iter()
        .map(|entry| (entry.id.as_str(), entry))
        .collect();
    assert_eq!(
        by_id["org/Upstream-V1"].existing_model_id,
        Some(existing.root.id)
    );
    assert!(by_id["conflict"].public_name_conflict);
    assert_eq!(by_id[" new "].issue, Some(DirectoryEntryIssue::InvalidName));
    assert!(by_id["new"].existing_model_id.is_none());
    assert!(!by_id["new"].public_name_conflict);
    assert!(by_id["deleted"].existing_model_id.is_none());
    assert!(!by_id["deleted"].public_name_conflict);
    assert_eq!(state.catalog().accounting_generation(), generation);
    let requests = mock.context.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, "/deployment/v1/models");
    assert_eq!(
        requests[0].1["authorization"],
        "Bearer synthetic-directory-secret"
    );
    assert_eq!(requests[0].1["accept-encoding"], "gzip, identity");
    drop(requests);
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn anthropic_and_gemini_follow_all_pages_with_one_fixed_auth_contract() {
    for (channel, pages, query, header) in [
        (
            ChannelType::Anthropic,
            vec![
                MockPage::json(json!({"data":[{"id":"one"}],"has_more":true,"last_id":"one"})),
                MockPage::json(json!({"data":[{"id":"two"}],"has_more":false})),
            ],
            "after_id=one",
            "x-api-key",
        ),
        (
            ChannelType::Gemini,
            vec![
                MockPage::json(
                    json!({"models":[{"name":"models/gemini-001"}],"nextPageToken":"opaque +/?"}),
                ),
                MockPage::json(json!({"models":[{"name":"models/gemini-002"}]})),
            ],
            "pageToken=opaque+%2B%2F%3F",
            "x-goog-api-key",
        ),
    ] {
        let mock = mock(pages).await;
        let (result, failure, _) = read_mock(&mock, channel, Duration::from_secs(5)).await;
        assert_eq!(failure, None);
        assert_eq!(result.completeness(), DirectoryCompleteness::Complete);
        assert_eq!(result.pages, 2);
        assert_eq!(result.entries().count(), 2);
        let requests = mock.context.requests.lock().unwrap();
        assert_eq!(requests[1].0, format!("/deployment/v1/models?{query}"));
        for (_, headers) in requests.iter() {
            assert_eq!(headers[header], "synthetic-directory-secret");
            assert!(!headers.contains_key("authorization"));
            assert_eq!(
                headers.contains_key("anthropic-version"),
                channel == ChannelType::Anthropic
            );
        }
    }
}

#[tokio::test]
async fn failures_preserve_prior_pages_and_never_reflect_errors_retry_or_redirect() {
    for (page, expected, status) in [
        (
            MockPage {
                status: StatusCode::UNAUTHORIZED,
                body: b"SECRET upstream error".to_vec(),
                ..MockPage::json(json!({}))
            },
            DirectoryFailure::UpstreamHttp,
            Some(401),
        ),
        (
            MockPage {
                body: b"SECRET not JSON".to_vec(),
                ..MockPage::json(json!({}))
            },
            DirectoryFailure::InvalidJson,
            None,
        ),
        (
            MockPage::json(json!({"data":[{"id":"two"}],"has_more":true,"last_id":"one"})),
            DirectoryFailure::RepeatedCursor,
            None,
        ),
        (
            MockPage::json(json!({"data":[],"has_more":true,"last_id":"two"})),
            DirectoryFailure::NoProgress,
            None,
        ),
        (
            MockPage::json(json!({"data":[{"id":"one"}],"has_more":true,"last_id":"two"})),
            DirectoryFailure::NoProgress,
            None,
        ),
        (
            MockPage::json(json!({"data":{}})),
            DirectoryFailure::InvalidStructure,
            None,
        ),
    ] {
        let mock = mock(vec![
            MockPage::json(json!({"data":[{"id":"one"}],"has_more":true,"last_id":"one"})),
            page,
        ])
        .await;
        let (result, failure, actual_status) =
            read_mock(&mock, ChannelType::Anthropic, Duration::from_secs(5)).await;
        assert_eq!(failure, Some(expected));
        assert_eq!(actual_status, status);
        assert_eq!(result.completeness(), DirectoryCompleteness::Incomplete);
        assert!(
            result
                .entries()
                .any(|entry| entry.id.as_deref() == Some("one"))
        );
        assert_eq!(mock.context.calls.load(Ordering::SeqCst), 2);
    }
    let destination = mock(vec![MockPage::json(json!({"data":[]}))]).await;
    let redirect = mock(vec![MockPage {
        status: StatusCode::TEMPORARY_REDIRECT,
        location: Some(destination.root.clone()),
        ..MockPage::json(json!({}))
    }])
    .await;
    let (_, failure, status) =
        read_mock(&redirect, ChannelType::Openai, Duration::from_secs(5)).await;
    assert_eq!(failure, Some(DirectoryFailure::UpstreamHttp));
    assert_eq!(status, Some(307));
    assert_eq!(destination.context.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn identity_and_gzip_enforce_actual_raw_decoded_and_cumulative_budgets() {
    for gzip in [false, true] {
        let success = mock(vec![MockPage::padded(
            json!({"data":[{"id":"known"}]}),
            DIRECTORY_PAGE_BYTES,
            gzip,
        )])
        .await;
        let (result, failure, _) =
            read_mock(&success, ChannelType::Openai, Duration::from_secs(10)).await;
        assert_eq!(failure, None);
        assert_eq!(result.completeness(), DirectoryCompleteness::Complete);
        let exceeded = mock(vec![MockPage::padded(
            json!({"data":[]}),
            DIRECTORY_PAGE_BYTES + 1,
            gzip,
        )])
        .await;
        let (result, failure, _) =
            read_mock(&exceeded, ChannelType::Openai, Duration::from_secs(10)).await;
        assert_eq!(
            failure,
            Some(if gzip {
                DirectoryFailure::DecodedBodyLimit
            } else {
                DirectoryFailure::RawBodyLimit
            })
        );
        assert_eq!(result.completeness(), DirectoryCompleteness::Incomplete);
        let pages = (0..5).map(|i| MockPage::padded(json!({"models":[{"name":format!("models/item-{i}")}],"nextPageToken":format!("cursor-{i}")}), 7 * 1024 * 1024 / 2, gzip)).collect();
        let cumulative = mock(pages).await;
        let (result, failure, _) =
            read_mock(&cumulative, ChannelType::Gemini, Duration::from_secs(10)).await;
        assert_eq!(
            failure,
            Some(if gzip {
                DirectoryFailure::TotalDecodedBodyLimit
            } else {
                DirectoryFailure::TotalRawBodyLimit
            })
        );
        assert_eq!(result.pages, 4);
        assert_eq!(result.entries().count(), 4);
        assert_eq!(result.completeness(), DirectoryCompleteness::Incomplete);
    }
}

#[tokio::test]
async fn all_pages_share_deadline_including_headers_body_and_parser() {
    let mut first =
        MockPage::json(json!({"models":[{"name":"models/one"}],"nextPageToken":"next"}));
    first.delay = Duration::from_millis(60);
    let mut second = MockPage::json(json!({"models":[{"name":"models/two"}]}));
    second.delay = Duration::from_millis(100);
    let mock = mock(vec![first, second]).await;
    let started = Instant::now();
    let (result, failure, _) =
        read_mock(&mock, ChannelType::Gemini, Duration::from_millis(120)).await;
    assert_eq!(failure, Some(DirectoryFailure::Timeout));
    assert_eq!(result.entries().count(), 1);
    assert_eq!(result.completeness(), DirectoryCompleteness::Incomplete);
    assert!(started.elapsed() < Duration::from_millis(300));
    let parse = crate::service::auxiliary_http::parse_auxiliary_json::<Value>(
        Bytes::from_static(b"{}"),
        Instant::now() - Duration::from_secs(1),
    )
    .await;
    assert!(matches!(parse, Err(AuxiliaryHttpError::Timeout)));
}

#[tokio::test]
async fn cancellation_releases_provider_and_global_permits_and_closes_inflight_io() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("cancellation regression must bind");
    let address = listener.local_addr().unwrap();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let socket_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buffer = [0u8; 8192];
        socket.read(&mut buffer).await.unwrap();
        socket.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n1\r\n{\r\n").await.unwrap();
        started_tx.send(()).unwrap();
        let size = tokio::time::timeout(Duration::from_secs(3), socket.read(&mut buffer))
            .await
            .expect("cancelled directory read must close its socket")
            .unwrap();
        assert_eq!(size, 0);
    });
    let (db, state, provider, credential) = fixture(
        "model-directory-cancel.sqlite",
        ChannelType::Openai,
        &format!("http://{address}/v1"),
    )
    .await;
    let task_state = state.clone();
    let request = tokio::spawn(async move {
        discover(
            &task_state,
            provider,
            ModelDiscoveryRequest {
                credential_id: Some(credential),
            },
        )
        .await
    });
    started_rx.await.unwrap();
    assert!(matches!(
        state
            .infra()
            .model_discovery_admission()
            .try_acquire(provider),
        Err(DiscoveryError::Busy)
    ));
    let second = state
        .infra()
        .model_discovery_admission()
        .try_acquire(provider + 1)
        .unwrap();
    assert!(matches!(
        state
            .infra()
            .model_discovery_admission()
            .try_acquire(provider + 2),
        Err(DiscoveryError::Busy)
    ));
    // HTTP waits must not hold the Catalog writer fence.
    let fence = tokio::time::timeout(
        Duration::from_secs(1),
        state.catalog().begin_models_catalog_mutation(),
    )
    .await
    .expect("directory must not own Catalog writer");
    state
        .catalog()
        .finish_models_catalog_mutation_noop(fence)
        .await;
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    socket_task.await.unwrap();
    let replacement = state
        .infra()
        .model_discovery_admission()
        .try_acquire(provider)
        .unwrap();
    drop(replacement);
    drop(second);
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn public_cline_directory_validates_supplied_saved_selection_without_decrypting_or_sending_secret()
 {
    let mock = mock(vec![MockPage::json(
        json!({"clinePass":[{"id":"cline-pass/org/one"}],"free":[{"id":"wrong"}]}),
    )])
    .await;
    let (db, state, provider, credential) = fixture(
        "model-directory-public.sqlite",
        ChannelType::Clinepass,
        &mock.root,
    )
    .await;
    db.execute_batch(format!("UPDATE provider_credential SET secret_ciphertext=X'00',secret_nonce=X'00' WHERE id={credential};")).await.unwrap();
    let result = discover(
        &state,
        provider,
        ModelDiscoveryRequest {
            credential_id: Some(credential),
        },
    )
    .await
    .unwrap();
    assert_eq!(result.completeness, DirectoryCompleteness::Complete);
    assert!(result.public_catalog);
    assert_eq!(result.models[0].id, "cline-pass/org/one");
    let requests = mock.context.requests.lock().unwrap();
    assert_eq!(requests[0].0, "/deployment/v1/ai/cline/recommended-models");
    for name in [
        "authorization",
        "x-api-key",
        "x-goog-api-key",
        "anthropic-version",
    ] {
        assert!(!requests[0].1.contains_key(name));
    }
    drop(requests);
    let other = directory_provider(
        &state,
        ProviderUpsertInput {
            name: "Other directory".into(),
            key: "other-directory".into(),
            is_enabled: true,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Clinepass,
            channel_config: state
                .admin()
                .provider
                .get_provider(provider)
                .await
                .unwrap()
                .channel_config
                .clone(),
        },
    )
    .await;
    assert!(matches!(
        discover(
            &state,
            other.id,
            ModelDiscoveryRequest {
                credential_id: Some(credential)
            }
        )
        .await,
        Err(DiscoveryError::NotFound)
    ));
    state
        .admin()
        .provider
        .update_provider_credential(
            provider,
            credential,
            UpdateProviderCredentialInput {
                expected_revision: 1,
                description: None,
                is_enabled: false,
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        discover(
            &state,
            provider,
            ModelDiscoveryRequest {
                credential_id: Some(credential)
            }
        )
        .await,
        Err(DiscoveryError::InvalidCredential)
    ));
    assert!(matches!(
        discover(
            &state,
            provider,
            ModelDiscoveryRequest {
                credential_id: Some(credential + 1)
            }
        )
        .await,
        Err(DiscoveryError::NotFound)
    ));
    assert_eq!(mock.context.calls.load(Ordering::SeqCst), 1);
    let metadata = state
        .admin()
        .provider
        .get_provider_credential(provider, credential)
        .await
        .unwrap();
    state
        .admin()
        .provider
        .update_provider_credential(
            provider,
            credential,
            UpdateProviderCredentialInput {
                expected_revision: metadata.revision,
                description: None,
                is_enabled: true,
            },
        )
        .await
        .unwrap();
    cyder_database::provider::ProviderVersionedRepository::update_provider(
        state.database(),
        provider,
        0,
        state.database().id_generator().generate_id(),
        1_700_000_000_001,
        cyder_domain::provider::ProviderVersionDraft {
            name: "Changed credential contract".into(),
            is_enabled: true,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::VertexAi,
            channel_config: ChannelConfig::VertexAi(cyder_domain::channel::VertexChannelConfig {
                project: "saved-project".into(),
                location: "us-central1".into(),
                use_proxy: false,
                generation_api_policy: GenerationApiPolicy::initial(ChannelType::VertexAi),
            }),
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        discover(
            &state,
            provider,
            ModelDiscoveryRequest {
                credential_id: Some(credential)
            }
        )
        .await,
        Err(DiscoveryError::InvalidCredential)
    ));
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn provider_revision_changes_during_http_make_the_result_incomplete() {
    let mut page = MockPage::json(json!({"data":[{"id":"one"}]}));
    page.delay = Duration::from_millis(150);
    let mock = mock(vec![page]).await;
    let (db, state, provider, credential) = fixture(
        "model-directory-context-change.sqlite",
        ChannelType::Openai,
        &mock.root,
    )
    .await;
    let captured = state.clone();
    let read = tokio::spawn(async move {
        discover(
            &captured,
            provider,
            ModelDiscoveryRequest {
                credential_id: Some(credential),
            },
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while mock.context.calls.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let current = state.admin().provider.get_provider(provider).await.unwrap();
    cyder_database::provider::ProviderVersionedRepository::update_provider(
        state.database(),
        provider,
        current.revision,
        state.database().id_generator().generate_id(),
        current.updated_at + 1,
        cyder_domain::provider::ProviderVersionDraft {
            name: "Changed while reading".into(),
            is_enabled: current.is_enabled,
            credential_selection_mode: current.credential_selection_mode.clone(),
            channel_type: current.channel_type,
            channel_config: current.channel_config.clone(),
        },
    )
    .await
    .unwrap();
    let result = read.await.unwrap().unwrap();
    assert_eq!(result.provider_revision, 0);
    assert_eq!(result.completeness, DirectoryCompleteness::Incomplete);
    assert_eq!(result.reason, Some(DirectoryFailure::ContextChanged));
    assert_eq!(result.models[0].id, "one");
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn saved_service_timeout_returns_incomplete_instead_of_losing_read_context() {
    let mut page = MockPage::json(json!({"data":[]}));
    page.delay = Duration::from_secs(11);
    let mock = mock(vec![page]).await;
    let (db, state, provider, credential) = fixture(
        "model-directory-service-timeout.sqlite",
        ChannelType::Openai,
        &mock.root,
    )
    .await;
    let mut local = state.as_ref().clone();
    *local.infra_mut_for_test() = Arc::new(
        AppInfra::new_with_config(
            crate::config::OutboundHttpConfig {
                connect_timeout_seconds: 1,
                auxiliary_total_timeout_seconds: 10,
            },
            crate::config::ProxyRequestConfig::default(),
            None,
        )
        .await,
    );
    let local = Arc::new(local);
    let result = tokio::time::timeout(
        Duration::from_secs(12),
        discover(
            &local,
            provider,
            ModelDiscoveryRequest {
                credential_id: Some(credential),
            },
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(result.completeness, DirectoryCompleteness::Incomplete);
    assert_eq!(result.reason, Some(DirectoryFailure::Timeout));
    assert_eq!(result.credential_id, Some(credential));
    assert_eq!(mock.context.calls.load(Ordering::SeqCst), 1);
    assert!(
        local
            .infra()
            .model_discovery_admission()
            .try_acquire(provider)
            .is_ok()
    );
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn response_projection_has_its_own_budget_and_never_calls_truncated_success_complete() {
    let pages = (0..5).map(|page| {
        let models: Vec<_> = (0..1000).map(|i| json!({"name":format!("models/{:04}{}", page * 1000 + i, "a".repeat(3271))})).collect();
        if page == 4 { MockPage::json(json!({"models":models})) }
        else { MockPage::json(json!({"models":models,"nextPageToken":format!("cursor-{page}")})) }
    }).collect();
    let mock = mock(pages).await;
    let (db, state, provider, credential) = fixture(
        "model-directory-projection.sqlite",
        ChannelType::Gemini,
        &mock.root,
    )
    .await;
    let result = discover(
        &state,
        provider,
        ModelDiscoveryRequest {
            credential_id: Some(credential),
        },
    )
    .await
    .unwrap();
    assert_eq!(result.completeness, DirectoryCompleteness::Incomplete);
    assert_eq!(result.reason, Some(DirectoryFailure::ProjectionLimit));
    assert!(result.models.len() < 5000);
    assert_eq!(result.pages_read, 5);
    assert!(
        serde_json::to_vec(&crate::utils::HttpResult::new(result))
            .unwrap()
            .len()
            <= DIRECTORY_PROJECTION_BYTES
    );
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn shared_auxiliary_client_preserves_disabled_decoding_and_rejects_proxy_without_configuration()
 {
    let infra = AppInfra::new_with_config(
        crate::config::OutboundHttpConfig::default(),
        crate::config::ProxyRequestConfig::default(),
        None,
    )
    .await;
    assert!(infra.auxiliary_client(true).await.is_err());
    assert!(infra.provider_client(true).await.is_err());
    let mock = mock(vec![MockPage::padded(
        json!({"data":[]}),
        DIRECTORY_PAGE_BYTES + 1,
        true,
    )])
    .await;
    let client = infra.auxiliary_client(false).await.unwrap();
    let credential = ProviderCredential::for_test(1, "synthetic-directory-secret");
    let (_, failure, _) = read_directory(
        &client,
        network_target(ChannelType::Openai, &mock.root),
        Some(&credential),
        Instant::now() + Duration::from_secs(10),
    )
    .await;
    assert_eq!(failure, Some(DirectoryFailure::DecodedBodyLimit));
}
