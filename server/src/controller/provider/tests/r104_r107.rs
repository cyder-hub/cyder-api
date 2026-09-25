//! R10.4/R10.7 Manager lifecycle and detection regression.
//!
//! These cases drive the real administration services and the real Provider
//! check handler against a loopback mock upstream. They assert the persisted
//! Provider version/revision, the surviving Models, credentials and request
//! patches, and how many upstream calls a save and a check actually make.

use cyder_domain::cost::accounting::AccountingMode;
use std::sync::Arc;

use axum::{
    Json,
    body::Body,
    extract::{Path, Request as AxumRequest, State},
    http::StatusCode as AxumStatus,
    response::{IntoResponse, Response as AxumResponse},
    routing::any,
};
use cyder_database::{
    TestDatabase,
    query_v2::{QueryV2Repository, RequestCursorV2, RequestReadBoundaryV2},
};
use cyder_domain::{
    channel::{
        ApiRequestContractId, ChannelApiId, ChannelConfig, ChannelType, GenerationApiPolicy,
        KnownApiRootConfig, OpenRouterOptions, OpenrouterChannelConfig,
    },
    enums::{ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement},
    model::{BillingScene, ModelAccountingProfileDraft, ModelCapability, ModelCapabilitySet},
    request_patch::{RequestPatchRuleInput, RequestPatchVariantInput},
};
use serde_json::{Value, json};
use tokio::{
    net::TcpListener,
    sync::{Mutex, oneshot},
    task::JoinHandle,
};

use crate::service::{
    admin::{
        model::{CreateBillingProfileInput, CreateModelInput},
        provider::{
            BootstrapProviderCommand, PrepareProviderCheckInput, ProviderAdminError,
            ProviderUpdateInput,
        },
    },
    app_state::create_test_app_state,
};

use super::*;

const CHAT_RESPONSE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../crates/transform/src/transform/testdata/r104_r107/openrouter-chat-response.json"
));

/// A loopback upstream that records every request path it receives.
struct CheckUpstream {
    base_url: String,
    paths: Arc<Mutex<Vec<String>>>,
    shutdown: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl CheckUpstream {
    async fn spawn(status: AxumStatus, body: Value) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let paths = Arc::new(Mutex::new(Vec::new()));
        let (shutdown, receiver) = oneshot::channel();
        let app = axum::Router::new().fallback(any({
            let paths = Arc::clone(&paths);
            move |request: AxumRequest| {
                let paths = Arc::clone(&paths);
                let body = body.clone();
                async move {
                    paths.lock().await.push(request.uri().path().to_owned());
                    (status, Json(body)).into_response()
                }
            }
        }));
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = receiver.await;
                })
                .await;
        });
        Self {
            base_url,
            paths,
            shutdown: Some(shutdown),
            task,
        }
    }

    async fn paths(&self) -> Vec<String> {
        self.paths.lock().await.clone()
    }

    async fn requests(&self) -> usize {
        self.paths.lock().await.len()
    }

    async fn stop(mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        let _ = self.task.await;
    }
}

fn openrouter_config(base_url_override: Option<String>) -> ChannelConfig {
    ChannelConfig::Openrouter(OpenrouterChannelConfig {
        generation_api_policy: GenerationApiPolicy::initial(ChannelType::Openrouter),
        base_url_override,
        use_proxy: false,
        options: OpenRouterOptions::default(),
    })
}

fn zen_config(base_url_override: Option<String>) -> ChannelConfig {
    ChannelConfig::OpencodeZen(KnownApiRootConfig {
        generation_api_policy: GenerationApiPolicy::initial(ChannelType::OpencodeZen),
        base_url_override,
        use_proxy: false,
    })
}

async fn openrouter_state(name: &str) -> Arc<crate::service::app_state::AppState> {
    let database = TestDatabase::new_sqlite_default(name).await;
    create_test_app_state(database).await
}

async fn persisted_request_count(app_state: &crate::service::app_state::AppState) -> usize {
    app_state.flush_request_records().await;
    QueryV2Repository::list_requests(
        app_state.database(),
        RequestReadBoundaryV2 {
            cutoff: RequestCursorV2 {
                received_at: i64::MAX,
                record_id: i64::MAX,
            },
            after: None,
        },
        100,
    )
    .await
    .expect("request evidence list")
    .items
    .len()
}

#[tokio::test]
async fn r104_r107_openrouter_provider_defaults_typed_options_and_wrong_channel_rejection() {
    let app_state = openrouter_state("r104-provider-defaults.sqlite").await;
    let provider_id = app_state.database().id_generator().generate_id();
    let provider = app_state
        .admin()
        .provider
        .bootstrap_provider_persist(BootstrapProviderCommand {
            provider_id,
            provider_key: format!("r104-openrouter-{provider_id}"),
            name: "R10.4 OpenRouter".to_owned(),
            channel_type: ChannelType::Openrouter,
            channel_config: openrouter_config(None),
            credential_selection_mode: ProviderApiKeyMode::Queue,
            credential: "r104-provider-secret".to_owned(),
            credential_description: Some("R10.4 Manager regression".to_owned()),
        })
        .await
        .expect("OpenRouter provider bootstrap");
    // The typed option defaults to enforcing the platform's parameter support.
    match &provider.provider.channel_config {
        ChannelConfig::Openrouter(config) => {
            assert!(config.options.enforce_parameter_support);
            assert_eq!(config.base_url_override, None);
        }
        other => panic!("unexpected channel config {other:?}"),
    }
    assert_eq!(provider.provider.channel_type, ChannelType::Openrouter);
    assert_eq!(provider.provider.revision, 0);

    // A config of another channel type is refused instead of being coerced.
    let error = app_state
        .admin()
        .provider
        .create_provider(ProviderUpsertInput {
            name: "R10.4 mismatched".to_owned(),
            key: format!("r104-mismatch-{provider_id}"),
            is_enabled: true,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openrouter,
            channel_config: zen_config(None),
        })
        .await
        .expect_err("a Zen config must not be accepted as OpenRouter");
    assert!(matches!(error, ProviderAdminError::InvalidInput(_)));

    // An unknown option field and an OpenRouter-only option set on another
    // channel are refused while the payload is parsed.
    for (label, payload) in [
        (
            "unknown option field",
            json!({
                "name": "R10.4 bad option",
                "provider_key": format!("r104-option-{provider_id}"),
                "channel_type": "OPENROUTER",
                "channel_config": {
                    "channel_type": "OPENROUTER",
                    "config": {
                        "generation_api_policy": {
                            "default_api": "chat_completions",
                            "disabled_apis": []
                        },
                        "base_url_override": null,
                        "use_proxy": false,
                        "options": {"enforce_parameter_support": true, "provider_routing": {}}
                    }
                }
            }),
        ),
        (
            "OpenRouter options on Zen",
            json!({
                "name": "R10.7 bad shape",
                "provider_key": format!("r104-zen-option-{provider_id}"),
                "channel_type": "OPENCODE_ZEN",
                "channel_config": {
                    "channel_type": "OPENCODE_ZEN",
                    "config": {
                        "generation_api_policy": {
                            "default_api": "chat_completions",
                            "disabled_apis": []
                        },
                        "base_url_override": null,
                        "use_proxy": false,
                        "options": {"enforce_parameter_support": true}
                    }
                }
            }),
        ),
    ] {
        assert!(
            serde_json::from_value::<InsertProviderPayload>(payload).is_err(),
            "{label} must be refused"
        );
    }

    // A Utility default API is refused by the service, so no Provider version
    // can ever persist a policy the channel cannot execute.
    let parsed: InsertProviderPayload = serde_json::from_value(json!({
        "name": "R10.4 bad policy",
        "provider_key": format!("r104-policy-{provider_id}"),
        "channel_type": "OPENROUTER",
        "channel_config": {
            "channel_type": "OPENROUTER",
            "config": {
                "generation_api_policy": {
                    "default_api": "embeddings",
                    "disabled_apis": []
                },
                "base_url_override": null,
                "use_proxy": false,
                "options": {"enforce_parameter_support": true}
            }
        }
    }))
    .expect("the payload shape itself is well formed");
    let policy_error = app_state
        .admin()
        .provider
        .create_provider(ProviderUpsertInput {
            name: parsed.name,
            key: parsed.provider_key,
            is_enabled: true,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: parsed.channel_type,
            channel_config: parsed.channel_config,
        })
        .await
        .expect_err("a Utility default API must be refused before persisting");
    match policy_error {
        ProviderAdminError::InvalidInput(Some(message)) => {
            assert!(
                message.contains("generation_api_policy.default_api"),
                "{message}"
            );
        }
        other => panic!("unexpected provider error {other:?}"),
    }
}

#[tokio::test]
async fn r104_r107_provider_save_never_probes_the_platform_and_switch_keeps_models_patches() {
    let upstream = CheckUpstream::spawn(AxumStatus::OK, json!({"unused": true})).await;
    let app_state = openrouter_state("r104-provider-switch.sqlite").await;
    let provider_id = app_state.database().id_generator().generate_id();
    let provider = app_state
        .admin()
        .provider
        .bootstrap_provider_persist(BootstrapProviderCommand {
            provider_id,
            provider_key: format!("r104-switch-{provider_id}"),
            name: "R10.4 switch".to_owned(),
            channel_type: ChannelType::Openrouter,
            channel_config: ChannelConfig::Openrouter(OpenrouterChannelConfig {
                generation_api_policy: GenerationApiPolicy::try_new(
                    ChannelType::Openrouter,
                    ChannelApiId::ChatCompletions,
                    [ChannelApiId::Responses],
                )
                .expect("OpenRouter can disable Responses"),
                base_url_override: Some(format!("{}/api/v1", upstream.base_url)),
                use_proxy: false,
                options: OpenRouterOptions::default(),
            }),
            credential_selection_mode: ProviderApiKeyMode::Queue,
            credential: "r104-provider-secret".to_owned(),
            credential_description: None,
        })
        .await
        .expect("provider bootstrap");
    let model = app_state
        .admin()
        .model
        .create_model(CreateModelInput {
            provider_id,
            public_name: format!("r104-switch-model-{provider_id}"),
            upstream_model_name: "example-vendor/example-chat-model".to_owned(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            billing_profiles: vec![CreateBillingProfileInput {
                scene: BillingScene::Conversation,
                accounting_mode: AccountingMode::CostOnly,
                rate_card_id: None,
            }],
        })
        .await
        .expect("model create");
    let variant = app_state
        .admin()
        .request_patch
        .create_variant(
            provider_id,
            None,
            RequestPatchVariantInput {
                provider_id,
                request_contract: ApiRequestContractId::ChatCompletions,
                model_id: None,
                suffix: None,
                enabled: true,
                expose_in_models: false,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Header,
                    target: "x-r104-regression".to_owned(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(json!("applied"))),
                    description: Some("R10.4 switch regression".to_owned()),
                }],
            },
        )
        .await
        .expect("request patch create");

    // The preview derives the target policy from the Provider's own policy by
    // mapping each API through its request contract, and keeps the caller's
    // connection fields verbatim instead of replacing them with a fresh initial
    // policy or a server default address.
    let target_policy = GenerationApiPolicy::try_new(
        ChannelType::OpencodeZen,
        ChannelApiId::ChatCompletions,
        [ChannelApiId::Responses],
    )
    .expect("Zen can disable Responses");
    let target_config = ChannelConfig::OpencodeZen(KnownApiRootConfig {
        generation_api_policy: GenerationApiPolicy::initial(ChannelType::OpencodeZen),
        base_url_override: Some(format!("{}/v1", upstream.base_url)),
        use_proxy: true,
    });
    let preview = app_state
        .admin()
        .provider
        .preview_channel_switch(provider_id, target_config.clone())
        .await
        .expect("channel switch preview");
    assert_eq!(preview.current_channel_type, ChannelType::Openrouter);
    assert_eq!(preview.target_channel_type, ChannelType::OpencodeZen);
    assert!(!preview.generation_policy_switch.default_reset);
    assert!(
        preview.generation_policy_switch.cleared_apis.is_empty(),
        "{preview:?}"
    );
    assert_eq!(
        preview.proposed_config.generation_api_policy(),
        &target_policy,
        "the source policy maps onto the target channel by request contract"
    );
    match &preview.proposed_config {
        ChannelConfig::OpencodeZen(config) => {
            assert_eq!(
                config.base_url_override,
                target_config.explicit_base_url().map(str::to_owned)
            );
            assert!(config.use_proxy);
        }
        other => panic!("unexpected preview config {other:?}"),
    }
    let applied_config = preview.proposed_config.clone();
    // Models and request patches survive the type switch and are reported.
    assert!(
        preview
            .models
            .iter()
            .any(|impact| impact.model_id == model.id && impact.model_enabled),
        "{preview:?}"
    );
    assert!(
        preview
            .patches
            .iter()
            .any(|impact| impact.variant_id == variant.variant.id),
        "{preview:?}"
    );

    let updated = app_state
        .admin()
        .provider
        .update_provider(
            provider_id,
            ProviderUpdateInput {
                expected_revision: provider.provider.revision,
                name: provider.provider.name.clone(),
                is_enabled: true,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::OpencodeZen,
                channel_config: applied_config,
                balance_query_config: None,
            },
        )
        .await
        .expect("channel switch update");
    assert!(updated.revision > provider.provider.revision);
    assert_eq!(updated.channel_type, ChannelType::OpencodeZen);

    // Saving a Provider never contacts the platform.
    assert_eq!(
        upstream.requests().await,
        0,
        "a Provider save must not probe the upstream"
    );

    let detail = app_state
        .admin()
        .provider
        .get_provider_detail(
            provider_id,
            &app_state.admin().model,
            &app_state.admin().fx_rate,
        )
        .await
        .expect("provider detail");
    assert_eq!(detail.provider.channel_type, ChannelType::OpencodeZen);
    assert!(
        detail
            .models
            .iter()
            .any(|entry| entry.detail.model.id == model.id),
        "the Model survives a channel type switch"
    );
    assert!(
        detail
            .provider_credentials
            .iter()
            .any(|credential| credential.id == provider.created_credential.id),
        "the Provider credential survives a channel type switch"
    );
    assert!(
        detail
            .request_patch_variants
            .iter()
            .any(|entry| entry.variant.id == variant.variant.id),
        "the request patch survives a channel type switch"
    );

    // Switching back clears an API the target channel cannot execute instead of
    // silently keeping a disabled entry that no longer exists.
    let zen_policy = GenerationApiPolicy::try_new(
        ChannelType::OpencodeZen,
        ChannelApiId::ChatCompletions,
        [ChannelApiId::Responses, ChannelApiId::GenerateContent],
    )
    .expect("Zen can disable its Gemini entry");
    let switched_back = app_state
        .admin()
        .provider
        .update_provider(
            provider_id,
            ProviderUpdateInput {
                expected_revision: updated.revision,
                name: updated.name.clone(),
                is_enabled: true,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::OpencodeZen,
                channel_config: ChannelConfig::OpencodeZen(KnownApiRootConfig {
                    generation_api_policy: zen_policy,
                    base_url_override: Some(format!("{}/v1", upstream.base_url)),
                    use_proxy: true,
                }),
                balance_query_config: None,
            },
        )
        .await
        .expect("Zen policy update");
    let back_preview = app_state
        .admin()
        .provider
        .preview_channel_switch(
            provider_id,
            openrouter_config(Some(format!("{}/api/v1", upstream.base_url))),
        )
        .await
        .expect("switch back preview");
    assert_eq!(back_preview.target_channel_type, ChannelType::Openrouter);
    assert_eq!(
        back_preview.generation_policy_switch.cleared_apis,
        vec![ChannelApiId::GenerateContent],
        "{back_preview:?}"
    );
    assert!(
        back_preview
            .proposed_config
            .generation_api_policy()
            .disabled_apis()
            .contains(&ChannelApiId::Responses),
        "{back_preview:?}"
    );
    // A stale revision is a typed conflict, and it writes nothing at all.
    let conflict = app_state
        .admin()
        .provider
        .update_provider(
            provider_id,
            ProviderUpdateInput {
                expected_revision: provider.provider.revision,
                name: "R10.4 stale".to_owned(),
                is_enabled: false,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::Openrouter,
                channel_config: openrouter_config(None),
                balance_query_config: None,
            },
        )
        .await
        .expect_err("a stale revision must conflict");
    assert!(matches!(
        conflict,
        ProviderAdminError::RevisionConflict { .. }
    ));
    let after = app_state
        .admin()
        .provider
        .get_provider(provider_id)
        .await
        .expect("provider reload");
    assert_eq!(after.provider.revision, switched_back.revision);
    assert_eq!(after.provider.channel_type, ChannelType::OpencodeZen);
    assert!(after.provider.is_enabled);
    assert_eq!(after.provider.name, updated.name);
    assert_eq!(upstream.requests().await, 0);

    upstream.stop().await;
}

#[tokio::test]
async fn r104_r107_openrouter_check_uses_the_effective_default_api_exactly_once() {
    let response: Value = serde_json::from_slice(CHAT_RESPONSE).unwrap();
    let upstream = CheckUpstream::spawn(AxumStatus::OK, response).await;
    let app_state = openrouter_state("r104-provider-check.sqlite").await;
    let provider_id = app_state.database().id_generator().generate_id();
    let provider = app_state
        .admin()
        .provider
        .bootstrap_provider_persist(BootstrapProviderCommand {
            provider_id,
            provider_key: format!("r104-check-{provider_id}"),
            name: "R10.4 check".to_owned(),
            channel_type: ChannelType::Openrouter,
            channel_config: openrouter_config(Some(format!("{}/api/v1", upstream.base_url))),
            credential_selection_mode: ProviderApiKeyMode::Queue,
            credential: "r104-provider-secret".to_owned(),
            credential_description: None,
        })
        .await
        .expect("provider bootstrap");

    let payload: super::check::CheckProviderPayload = serde_json::from_value(json!({
        "draft_channel": {
            "channel_type": "OPENROUTER",
            "channel_config": {
                "channel_type": "OPENROUTER",
                "config": {
                    "generation_api_policy": {
                        "default_api": "chat_completions",
                        "disabled_apis": []
                    },
                    "base_url_override": format!("{}/api/v1", upstream.base_url),
                    "use_proxy": false,
                    "options": {"enforce_parameter_support": true}
                }
            }
        },
        "draft_model": {"upstream_model_name": "example-vendor/example-chat-model"},
        "provider_credential": "r104-draft-secret"
    }))
    .expect("check payload");
    let result = super::check::check_provider(
        State(Arc::clone(&app_state)),
        Path(provider_id),
        Ok(Json(payload)),
    )
    .await
    .expect("provider check");
    let checked = result.data;
    assert!(checked.success, "{checked:?}");
    assert_eq!(
        checked.channel_api.api_id,
        cyder_domain::channel::ChannelApiId::ChatCompletions
    );
    assert_eq!(
        checked.request_contract,
        ApiRequestContractId::ChatCompletions
    );
    // Exactly one call, to the effective default API only; the other enabled
    // APIs of the same channel are never probed.
    assert_eq!(upstream.paths().await, vec!["/api/v1/chat/completions"]);
    assert_eq!(provider.provider.revision, 0);
    assert_eq!(
        persisted_request_count(&app_state).await,
        0,
        "a draft connection check remains outside formal request evidence and billing"
    );

    upstream.stop().await;
}

#[tokio::test]
async fn r104_r107_saved_provider_check_uses_saved_model_and_credential_exactly_once() {
    let response: Value = serde_json::from_slice(CHAT_RESPONSE).unwrap();
    let upstream = CheckUpstream::spawn(AxumStatus::OK, response).await;
    let app_state = openrouter_state("r104-provider-saved-check.sqlite").await;
    let provider_id = app_state.database().id_generator().generate_id();
    let provider = app_state
        .admin()
        .provider
        .bootstrap_provider_persist(BootstrapProviderCommand {
            provider_id,
            provider_key: format!("r104-saved-check-{provider_id}"),
            name: "R10.4 saved check".to_owned(),
            channel_type: ChannelType::Openrouter,
            channel_config: openrouter_config(Some(format!("{}/api/v1", upstream.base_url))),
            credential_selection_mode: ProviderApiKeyMode::Queue,
            credential: "r104-provider-secret".to_owned(),
            credential_description: None,
        })
        .await
        .expect("provider bootstrap");
    let model = app_state
        .admin()
        .model
        .create_model(CreateModelInput {
            provider_id,
            public_name: format!("r104-saved-check-model-{provider_id}"),
            upstream_model_name: "example-vendor/example-chat-model".to_owned(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            billing_profiles: vec![CreateBillingProfileInput {
                scene: BillingScene::Conversation,
                accounting_mode: AccountingMode::CostOnly,
                rate_card_id: None,
            }],
        })
        .await
        .expect("model create");

    let payload: super::check::CheckProviderPayload = serde_json::from_value(json!({
        "model_id": model.id,
        "provider_credential_id": provider.created_credential.id
    }))
    .expect("saved check payload");
    let result = super::check::check_provider(
        State(Arc::clone(&app_state)),
        Path(provider_id),
        Ok(Json(payload)),
    )
    .await
    .expect("saved provider check");
    assert!(result.data.success, "{:?}", result.data);
    assert_eq!(
        result.data.provider_credential_id,
        Some(provider.created_credential.id)
    );
    assert_eq!(
        result.data.channel_api.api_id,
        ChannelApiId::ChatCompletions
    );
    assert_eq!(
        result.data.request_contract,
        ApiRequestContractId::ChatCompletions
    );
    assert_eq!(upstream.paths().await, vec!["/api/v1/chat/completions"]);

    upstream.stop().await;
}

#[tokio::test]
async fn r104_r107_zen_check_uses_its_own_default_api_once_without_iterating_apis() {
    let response: Value = serde_json::from_slice(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/transform/src/transform/testdata/r104_r107/opencode-zen-chat-response.json"
    )))
    .unwrap();
    let upstream = CheckUpstream::spawn(AxumStatus::OK, response).await;
    let app_state = openrouter_state("r104-provider-zen-check.sqlite").await;
    let provider_id = app_state.database().id_generator().generate_id();
    app_state
        .admin()
        .provider
        .bootstrap_provider_persist(BootstrapProviderCommand {
            provider_id,
            provider_key: format!("r104-zen-check-{provider_id}"),
            name: "R10.7 check".to_owned(),
            channel_type: ChannelType::OpencodeZen,
            channel_config: zen_config(Some(format!("{}/v1", upstream.base_url))),
            credential_selection_mode: ProviderApiKeyMode::Queue,
            credential: "r104-provider-secret".to_owned(),
            credential_description: None,
        })
        .await
        .expect("Zen provider bootstrap");

    // A caller-supplied instance policy is honored by the check instead of the
    // server's initial default.
    let payload: super::check::CheckProviderPayload = serde_json::from_value(json!({
        "draft_channel": {
            "channel_type": "OPENCODE_ZEN",
            "channel_config": {
                "channel_type": "OPENCODE_ZEN",
                "config": {
                    "generation_api_policy": {
                        "default_api": "messages",
                        "disabled_apis": ["responses"]
                    },
                    "base_url_override": format!("{}/v1", upstream.base_url),
                    "use_proxy": false
                }
            }
        },
        "draft_model": {"upstream_model_name": "example-vendor/example-zen-model"},
        "provider_credential": "r104-draft-secret"
    }))
    .expect("check payload");
    let result = super::check::check_provider(
        State(Arc::clone(&app_state)),
        Path(provider_id),
        Ok(Json(payload)),
    )
    .await
    .expect("Zen provider check");
    assert!(result.data.success, "{:?}", result.data);
    assert_eq!(
        result.data.channel_api.api_id,
        cyder_domain::channel::ChannelApiId::Messages
    );
    // The chosen default API is called once; the disabled and other APIs of the
    // instance are not iterated.
    assert_eq!(upstream.paths().await, vec!["/v1/messages"]);

    upstream.stop().await;
}
