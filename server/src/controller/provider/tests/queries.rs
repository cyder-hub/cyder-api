use super::*;

#[test]
fn provider_summary_api_contract_serializes_lightweight_rows() {
    let payload = HttpResult::new(vec![ProviderSummaryItem {
        id: 42,
        provider_key: "openai-api-example-com".to_string(),
        name: "OpenAI api.example.com".to_string(),
        is_enabled: true,
        source_count: 1,
        enabled_source_count: 1,
        default_source_id: Some(43),
        default_source_profile_type: Some(UpstreamProfileType::Openai),
    }]);

    let value = serde_json::to_value(payload).expect("summary payload should serialize");
    let root = value.as_object().expect("payload should be an object");
    assert_eq!(
        root.keys().cloned().collect::<BTreeSet<_>>(),
        BTreeSet::from(["code".to_string(), "data".to_string()])
    );
    assert_eq!(root["code"], 0);

    let items = root["data"].as_array().expect("data should be an array");
    let item = items[0]
        .as_object()
        .expect("summary row should be an object");
    assert_eq!(
        item.keys().cloned().collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "id".to_string(),
            "provider_key".to_string(),
            "name".to_string(),
            "is_enabled".to_string(),
            "source_count".to_string(),
            "enabled_source_count".to_string(),
            "default_source_id".to_string(),
            "default_source_profile_type".to_string(),
        ])
    );
    assert_eq!(item["source_count"], 1);
    assert_eq!(item["default_source_profile_type"], "OPENAI");
    assert!(item.get("models").is_none());
    assert!(item.get("provider_keys").is_none());
    assert!(item.get("custom_fields").is_none());
}

#[tokio::test]
async fn provider_http_write_rejects_query_endpoint_before_persistence() {
    let test_db_context =
        TestDatabase::new_sqlite_default("controller-provider-invalid-endpoint-http.sqlite").await;

    (async {
        let app_state = create_test_app_state(test_db_context.clone()).await;
        let response = send(
            &app_state,
            json_request(
                Method::POST,
                "/provider",
                json!({
                    "name": "Invalid Provider",
                    "key": "invalid-provider",
                    "initial_source": {
                        "base_url": "https://api.example.com/v1?tenant=one",
                        "use_proxy": false,
                        "profile_type": "OPENAI"
                    },
                    "credential_selection_mode": "QUEUE"
                }),
            ),
        )
        .await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = response_json(response).await;
        assert_eq!(body["code"], 1001);
        assert_eq!(
            body["msg"],
            "upstream source base URL must not contain a query string"
        );
        assert!(
            cyder_database::provider::ProviderRepository::list_all(&test_db_context,)
                .await
                .expect("providers should list")
                .is_empty()
        );
    })
    .await;
}

#[tokio::test]
async fn provider_model_details_expose_server_owned_billing_readiness() {
    let database =
        TestDatabase::new_sqlite_default("controller-provider-model-readiness.sqlite").await;
    let provider_id = 28_001;
    let provider = cyder_database::provider::ProviderRepository::create(
        &database,
        &cyder_database::provider::NewProvider {
            id: provider_id,
            provider_key: "readiness-provider".to_string(),
            name: "Readiness Provider".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &cyder_database::provider::NewUpstreamSource {
            id: 28_002,
            provider_id,
            profile_type: UpstreamProfileType::Openai,
            base_url: "https://readiness.example.test/v1".to_string(),
            is_enabled: true,
            is_default: true,
            ..cyder_database::provider::NewUpstreamSource::test_defaults(
                UpstreamProfileType::Openai,
            )
        },
    )
    .await
    .unwrap()
    .provider;
    let free = cyder_database::model::ModelRepository::create(
        &database,
        provider.id,
        "free-provider-model",
        None,
        ModelKind::Chat,
        cyder_domain::enums::BillingMode::Free,
        true,
    )
    .await
    .unwrap();
    let metered = cyder_database::model::ModelRepository::create(
        &database,
        provider.id,
        "metered-provider-model",
        None,
        ModelKind::Chat,
        cyder_domain::enums::BillingMode::Metered,
        true,
    )
    .await
    .unwrap();
    let app_state = create_test_app_state(database.clone()).await;

    let models = super::provider_model_details(&app_state, provider.id)
        .await
        .unwrap();
    let free_detail = models
        .iter()
        .find(|detail| detail.detail.model.id == free.id)
        .unwrap();
    let metered_detail = models
        .iter()
        .find(|detail| detail.detail.model.id == metered.id)
        .unwrap();
    assert_eq!(
        free_detail.billing_readiness,
        crate::service::admin::model::ModelBillingReadiness::Free
    );
    assert_eq!(
        metered_detail.billing_readiness,
        crate::service::admin::model::ModelBillingReadiness::RateCardNotReady
    );
    assert!(free_detail.rate_card.is_none());
    assert!(metered_detail.rate_card.is_none());
}

#[tokio::test]
async fn r99_terminal_manager_provider_openapi_matches_routes_safe_dtos_and_errors() {
    use axum::response::IntoResponse;

    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../../docs/openapi/manager-provider.openapi.yaml"
    ))
    .expect("manager Provider OpenAPI should parse");
    assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
    assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.8"));
    assert_eq!(
        document["x-cyder-default-cache-control"].as_str(),
        Some("no-store")
    );

    let expected_operations = [
        ("/ai/manager/api/provider/{id}/credentials", "get"),
        ("/ai/manager/api/provider/{id}/credentials", "post"),
        ("/ai/manager/api/provider/{id}/credentials/{key_id}", "get"),
        ("/ai/manager/api/provider/{id}/credentials/{key_id}", "put"),
        (
            "/ai/manager/api/provider/{id}/credentials/{key_id}",
            "delete",
        ),
        (
            "/ai/manager/api/provider/{id}/credentials/{key_id}/reveal",
            "post",
        ),
    ];
    for (path, method) in expected_operations {
        let operation = &document["paths"][path][method];
        assert!(operation.is_mapping(), "missing {method} {path}");
        assert!(operation["x-cyder-error-codes"].is_sequence());
        let success_ref = operation["responses"]["200"]["$ref"]
            .as_str()
            .expect("success response must reference an explicit DTO");
        let response_name = success_ref
            .rsplit('/')
            .next()
            .expect("response ref should contain a name");
        assert_eq!(
            document["components"]["responses"][response_name]["headers"]["Cache-Control"]["$ref"]
                .as_str(),
            Some("#/components/headers/NoStore")
        );
    }

    let provider_operations = [
        ("/ai/manager/api/provider", "post"),
        ("/ai/manager/api/provider/list", "get"),
        ("/ai/manager/api/provider/summary/list", "get"),
        ("/ai/manager/api/provider/bootstrap", "post"),
        ("/ai/manager/api/provider/{id}", "get"),
        ("/ai/manager/api/provider/{id}", "put"),
        ("/ai/manager/api/provider/{id}/detail", "get"),
        ("/ai/manager/api/provider/detail/list", "get"),
        ("/ai/manager/api/provider/{id}/sources", "post"),
        ("/ai/manager/api/provider/{id}/sources/{source_id}", "put"),
        (
            "/ai/manager/api/provider/{id}/sources/{source_id}/deletion/preview",
            "post",
        ),
        (
            "/ai/manager/api/provider/{id}/sources/{source_id}/deletion/apply",
            "post",
        ),
        (
            "/ai/manager/api/provider/{id}/sources/{source_id}/model-impact",
            "post",
        ),
        (
            "/ai/manager/api/provider/{id}/sources/{source_id}/check",
            "post",
        ),
    ];
    for (path, method) in provider_operations {
        let operation = &document["paths"][path][method];
        assert!(operation.is_mapping(), "missing {method} {path}");
        let success_ref = operation["responses"]["200"]["$ref"]
            .as_str()
            .expect("Provider success response must reference an explicit DTO");
        let response_name = success_ref
            .rsplit('/')
            .next()
            .expect("response ref should contain a name");
        assert_eq!(
            document["components"]["responses"][response_name]["headers"]["Cache-Control"]["$ref"]
                .as_str(),
            Some("#/components/headers/NoStore")
        );
    }
    for (path, method) in [
        ("/ai/manager/api/provider", "post"),
        ("/ai/manager/api/provider/bootstrap", "post"),
        ("/ai/manager/api/provider/{id}/sources", "post"),
        ("/ai/manager/api/provider/{id}/sources/{source_id}", "put"),
    ] {
        let operation = &document["paths"][path][method];
        let codes = operation["x-cyder-error-codes"]
            .as_sequence()
            .expect("R7.4 Source operation error codes should be explicit");
        assert!(codes.contains(&serde_yaml::Value::from(1001)));
        assert!(codes.contains(&serde_yaml::Value::from(1431)));
        for status in ["200", "400", "401", "404", "500", "503"] {
            assert!(operation["responses"][status].is_mapping());
        }
        assert!(operation["responses"]["422"].is_null());
    }

    let model_operations = [
        ("/ai/manager/api/model", "post"),
        ("/ai/manager/api/model/list", "get"),
        ("/ai/manager/api/model/summary/list", "get"),
        ("/ai/manager/api/model/{id}", "put"),
        ("/ai/manager/api/model/{id}/detail", "get"),
        ("/ai/manager/api/model/{id}/source-config", "get"),
        ("/ai/manager/api/model/{id}/source-config/preview", "post"),
        ("/ai/manager/api/model/{id}/source-config/apply", "post"),
        ("/ai/manager/api/model/{id}/source-config/explain", "get"),
    ];
    for (path, method) in model_operations {
        let operation = &document["paths"][path][method];
        assert!(operation.is_mapping(), "missing {method} {path}");
        let success_ref = operation["responses"]["200"]["$ref"]
            .as_str()
            .expect("Model success response must reference an explicit DTO");
        let response_name = success_ref
            .rsplit('/')
            .next()
            .expect("Model response ref should contain a name");
        assert_eq!(
            document["components"]["responses"][response_name]["headers"]["Cache-Control"]["$ref"]
                .as_str(),
            Some("#/components/headers/NoStore")
        );
    }
    for (path, method) in [
        ("/ai/manager/api/model", "post"),
        ("/ai/manager/api/model/{id}", "put"),
    ] {
        assert_eq!(
            document["paths"][path][method]["responses"]["503"]["$ref"].as_str(),
            Some("#/components/responses/ModelRuntimeSyncFailed")
        );
    }
    assert!(document["paths"]["/ai/manager/api/model/{id}/source-config"]["put"].is_null());
    assert!(
        document["paths"]["/ai/manager/api/provider/{id}/sources/{source_id}"]["delete"].is_null()
    );
    for schema in [
        "ModelSourceConfigApply",
        "PublicNameApply",
        "RequestPatchMutationPreviewCreate",
        "RequestPatchMutationPreviewReplace",
        "RequestPatchMutationPreviewDelete",
        "RequestPatchMutationApplyCreate",
        "RequestPatchMutationApplyReplace",
        "RequestPatchMutationApplyDelete",
    ] {
        assert_eq!(
            document["components"]["schemas"][schema]["additionalProperties"].as_bool(),
            Some(false),
            "{schema} must be strict"
        );
    }
    assert_eq!(
        document["components"]["responses"]["ModelRuntimeSyncFailed"]["content"]
            ["application/json"]["schema"]["$ref"]
            .as_str(),
        Some(
            "./manager-logical-model.openapi.yaml#/components/schemas/RuntimeSyncFailedError"
        )
    );
    for path in [
        "/ai/manager/api/model/{id}",
        "/ai/manager/api/provider/{id}",
    ] {
        assert!(
            document["paths"][path]["delete"].is_null(),
            "root DELETE must be absent for {path}"
        );
    }
    for path in [
        "/ai/manager/api/model/{id}/deletion/preview",
        "/ai/manager/api/model/{id}/deletion/apply",
        "/ai/manager/api/provider/{id}/deletion/preview",
        "/ai/manager/api/provider/{id}/deletion/apply",
    ] {
        let operation = &document["paths"][path]["post"];
        assert!(operation.is_mapping(), "missing POST {path}");
        assert!(operation["x-cyder-error-codes"].is_sequence());
        assert!(operation["responses"]["200"].is_mapping());
    }
    let target_in_use = &document["components"]["schemas"]["LogicalModelTargetInUseError"];
    assert_eq!(target_in_use["additionalProperties"].as_bool(), Some(false));
    assert_eq!(target_in_use["properties"]["code"]["const"], 1212);
    assert_eq!(
        target_in_use["properties"]["symbol"]["const"].as_str(),
        Some("LOGICAL_MODEL_TARGET_IN_USE")
    );
    assert_eq!(target_in_use["properties"]["references"]["minItems"], 1);
    let model_update = &document["components"]["schemas"]["ModelUpdate"];
    assert_eq!(model_update["additionalProperties"].as_bool(), Some(false));
    assert!(model_update["properties"]["model_kind"].is_null());
    assert!(
        model_update["required"]
            .as_sequence()
            .unwrap()
            .contains(&serde_yaml::Value::from("direct_access_enabled"))
    );

    let aggregate_properties = document["components"]["schemas"]["ProviderAggregate"]["properties"]
        .as_mapping()
        .expect("Provider aggregate properties should exist");
    assert!(aggregate_properties.contains_key(serde_yaml::Value::from("upstream_sources")));
    assert!(!aggregate_properties.contains_key(serde_yaml::Value::from("upstream_source")));
    for forbidden in ["endpoint", "provider_type", "profile_type", "use_proxy"] {
        assert!(!aggregate_properties.contains_key(serde_yaml::Value::from(forbidden)));
    }
    let upsert = &document["components"]["schemas"]["ProviderUpsert"];
    assert_eq!(upsert["additionalProperties"].as_bool(), Some(false));
    let upsert_properties = upsert["properties"]
        .as_mapping()
        .expect("Provider upsert properties should exist");
    assert!(upsert_properties.contains_key(serde_yaml::Value::from("initial_source")));
    for forbidden in ["endpoint", "provider_type", "profile_type", "use_proxy"] {
        assert!(!upsert_properties.contains_key(serde_yaml::Value::from(forbidden)));
    }
    let profile_values = document["components"]["schemas"]["UpstreamProfileType"]["enum"]
        .as_sequence()
        .expect("upstream Profile enum should exist");
    assert_eq!(profile_values.len(), 7);
    assert!(profile_values.contains(&serde_yaml::Value::from("OPENAI_COMPATIBLE")));
    assert!(!profile_values.contains(&serde_yaml::Value::from("VERTEX_OPENAI")));
    let reported_cost_profile_values =
        document["components"]["schemas"]["ReportedCostProfile"]["enum"]
            .as_sequence()
            .expect("reported-cost Profile enum should exist");
    assert_eq!(reported_cost_profile_values.len(), 2);
    assert!(reported_cost_profile_values.contains(&serde_yaml::Value::from("NONE")));
    assert!(
        reported_cost_profile_values
            .contains(&serde_yaml::Value::from("OPENROUTER_USAGE_COST_USD"))
    );
    assert_eq!(
        document["components"]["schemas"]["OpenAiCompatibleSourceInput"]["allOf"][1]["properties"]
            ["reported_cost_profile"]["default"]
            .as_str(),
        Some("NONE")
    );
    for schema in [
        "OpenAiSourceInput",
        "GeminiOpenAiSourceInput",
        "NativeSourceInput",
    ] {
        assert_eq!(
                document["components"]["schemas"][schema]["allOf"][1]["properties"]
                    ["reported_cost_profile"]["const"]
                    .as_str(),
                Some("NONE")
            );
    }
    assert!(
            document["components"]["schemas"]["UpstreamSourceUpdate"]["properties"]
                ["reported_cost_profile"]
                .is_mapping()
        );

    let provider_check = &document["components"]["schemas"]["ProviderCheck"];
    assert_eq!(
        provider_check["oneOf"]
            .as_sequence()
            .expect("Provider Check must distinguish saved and draft models")
            .len(),
        2
    );
    let draft_check = &document["components"]["schemas"]["ProviderCheckDraftModelValue"];
    assert_eq!(
        draft_check["properties"]["model_kind"]["const"].as_str(),
        Some("CHAT")
    );
    assert!(
        draft_check["required"]
            .as_sequence()
            .expect("draft check required fields should exist")
            .contains(&serde_yaml::Value::from("upstream_model_name"))
    );
    let bootstrap_check = &document["components"]["schemas"]["BootstrapCheckResult"];
    assert!(
        bootstrap_check["properties"]["status"]["enum"]
            .as_sequence()
            .expect("bootstrap check statuses should exist")
            .contains(&serde_yaml::Value::from("check_skipped"))
    );

    for schema in ["UpstreamSourceInput", "UpstreamSource"] {
        assert_eq!(
            document["components"]["schemas"][schema]["oneOf"]
                .as_sequence()
                .expect("Source contract must be a tagged oneOf")
                .len(),
            4
        );
        assert_eq!(
            document["components"]["schemas"][schema]["discriminator"]["propertyName"].as_str(),
            Some("profile_type")
        );
    }
    let openai_input = &document["components"]["schemas"]["OpenAiSourceInput"]["allOf"][1];
    assert!(openai_input["properties"]["base_url"].is_mapping());
    assert!(
        !openai_input["required"]
            .as_sequence()
            .expect("OPENAI required fields should exist")
            .contains(&serde_yaml::Value::from("base_url"))
    );
    for schema in ["OpenAiCompatibleSourceInput", "NativeSourceInput"] {
        assert!(
            document["components"]["schemas"][schema]["allOf"][1]["required"]
                .as_sequence()
                .expect("required fields should exist")
                .contains(&serde_yaml::Value::from("base_url"))
        );
    }
    let source_common = document["components"]["schemas"]["SourceCommon"]["properties"]
        .as_mapping()
        .expect("Source common properties should exist");
    for field in [
        "base_url",
        "base_url_is_default",
        "use_proxy",
        "is_enabled",
        "is_default",
    ] {
        assert!(source_common.contains_key(serde_yaml::Value::from(field)));
    }
    for forbidden in ["endpoint", "source_key"] {
        assert!(!source_common.contains_key(serde_yaml::Value::from(forbidden)));
    }
    let compatible_properties =
        document["components"]["schemas"]["OpenAiCompatibleSource"]["allOf"][1]["properties"]
            .as_mapping()
            .expect("compatible Source properties should exist");
    for field in [
        "reported_cost_profile",
        "chat_completions_enabled",
        "chat_completions_path_override",
        "embeddings_enabled",
        "embeddings_path_override",
        "rerank_enabled",
        "rerank_path_override",
    ] {
        assert!(compatible_properties.contains_key(serde_yaml::Value::from(field)));
    }
    for schema in ["OpenAiSource", "GeminiOpenAiSource", "NativeSource"] {
        assert_eq!(
                document["components"]["schemas"][schema]["allOf"][1]["properties"]
                    ["reported_cost_profile"]["const"]
                    .as_str(),
                Some("NONE")
            );
    }
    for path in [
        "/ai/manager/api/cost",
        "/ai/manager/api/cost-catalog",
        "/ai/manager/api/provider/{id}/sources/{source_id}/price",
    ] {
        assert!(document["paths"][path].is_null());
    }
    assert!(
        document["components"]["schemas"]["ProviderAggregate"]["properties"]["upstream_sources"]
            .is_mapping()
    );
    let model_properties = document["components"]["schemas"]["Model"]["properties"]
        .as_mapping()
        .expect("Model properties should exist");
    assert!(model_properties.contains_key(serde_yaml::Value::from("source_selection_mode")));
    for forbidden in [
        "supports_streaming",
        "supports_tools",
        "supports_reasoning",
        "supports_image_input",
        "supports_embeddings",
        "supports_rerank",
    ] {
        assert!(
            !model_properties.contains_key(serde_yaml::Value::from(forbidden)),
            "Model OpenAPI must not expose {forbidden}"
        );
    }
    let source_config_properties =
        document["components"]["schemas"]["ModelSourceConfig"]["properties"]
            .as_mapping()
            .expect("Model Source Config properties should exist");
    assert!(
        source_config_properties.contains_key(serde_yaml::Value::from("source_selection_mode"))
    );
    assert!(source_config_properties.contains_key(serde_yaml::Value::from("bindings")));
    assert_eq!(
        document["components"]["schemas"]["ModelSourceSelectionMode"]["enum"]
            .as_sequence()
            .expect("Source selection mode enum should exist")
            .len(),
        2
    );
    let source_impact_actions = document["components"]["schemas"]["SourceImpactAction"]["enum"]
        .as_sequence()
        .expect("Source impact actions should exist");
    for action in ["DISABLE", "DELETE", "SET_DEFAULT", "UNSET_DEFAULT"] {
        assert!(source_impact_actions.contains(&serde_yaml::Value::from(action)));
    }
    assert!(document["components"]["schemas"]["ModelSourceProtocolExplain"]
            ["properties"]["selection_reason"]
            .is_mapping());
    assert!(document["components"]["schemas"]["ModelSourceProtocolExplain"]
            ["properties"]["decision_trace"]
            .is_mapping());
    assert_eq!(
        document["components"]["schemas"]["ModelKind"]["enum"]
            .as_sequence()
            .expect("Model kind enum should exist"),
        &vec![
            serde_yaml::Value::from("CHAT"),
            serde_yaml::Value::from("EMBEDDING"),
            serde_yaml::Value::from("RERANK"),
        ]
    );
    for schema in ["ModelCreate", "ProviderBootstrap"] {
        assert!(
            document["components"]["schemas"][schema]["required"]
                .as_sequence()
                .expect("create required fields should exist")
                .contains(&serde_yaml::Value::from("model_kind"))
        );
    }
    assert!(model_properties.contains_key(serde_yaml::Value::from("model_kind")));
    let readiness_values = document["components"]["schemas"]["ModelBillingReadiness"]["enum"]
        .as_sequence()
        .expect("Model billing readiness values should be closed");
    assert_eq!(
        readiness_values,
        &[
            "FREE",
            "METERED_READY",
            "RATE_CARD_NOT_READY",
            "FX_NOT_READY",
        ]
        .map(serde_yaml::Value::from)
    );
    for schema in ["ModelResponse", "ModelSummary", "ModelDetail"] {
        let required = document["components"]["schemas"][schema]["required"]
            .as_sequence()
            .expect("Model response required fields should exist");
        for field in ["billing_readiness", "rate_card"] {
            assert!(
                required.contains(&serde_yaml::Value::from(field)),
                "{schema} must require {field}"
            );
        }
    }
    assert!(
        document["components"]["schemas"]["ModelRateCardSummary"]["properties"]["amount_picos"]
            .is_null(),
        "Model readiness DTO must not expose price details"
    );
    for schema in ["SourceEvidence"] {
        let properties = document["components"]["schemas"][schema]["properties"]
            .as_mapping()
            .expect("Source evidence properties should exist");
        for field in ["source_id", "profile_type", "provider_credential_id"] {
            assert!(properties.contains_key(serde_yaml::Value::from(field)));
        }
        let key_id = &properties["provider_credential_id"];
        assert_eq!(
            key_id["type"].as_sequence(),
            Some(&vec![
                serde_yaml::Value::from("integer"),
                serde_yaml::Value::from("null"),
            ])
        );
        assert!(!properties.contains_key(serde_yaml::Value::from("source_key")));
    }

    let reveal =
        &document["paths"]["/ai/manager/api/provider/{id}/credentials/{key_id}/reveal"]["post"];
    assert!(
        reveal["parameters"].is_null(),
        "provider reveal must use the session grant instead of a TOTP header"
    );
    let reveal_codes = reveal["x-cyder-error-codes"]
        .as_sequence()
        .expect("reveal error codes should be a sequence")
        .iter()
        .filter_map(serde_yaml::Value::as_u64)
        .collect::<Vec<_>>();
    for code in [1479, 1480, 1491] {
        assert!(reveal_codes.contains(&code), "reveal must include {code}");
    }
    for code in [1471, 1472, 1473, 1474, 1475, 1476, 1484, 1485] {
        assert!(
            !reveal_codes.contains(&code),
            "reveal must not expose per-command TOTP error {code}"
        );
    }
    for (path, method) in expected_operations.into_iter().filter(|(path, method)| {
        !(*path == "/ai/manager/api/provider/{id}/credentials/{key_id}/reveal" && *method == "post")
    }) {
        assert!(
            document["paths"][path][method]["parameters"].is_null(),
            "{method} {path} must not require sensitive TOTP"
        );
    }

    assert!(
        document["paths"]["/ai/manager/api/provider/{id}/provider_key"].is_null(),
        "legacy singular collection must not be documented"
    );
    assert!(
        document["paths"]["/ai/manager/api/provider/{id}/provider_keys"].is_null(),
        "retired provider_keys collection must not be documented"
    );
    assert!(
        document["paths"]["/ai/manager/api/provider/{id}/credentials/{key_id}/replace"].is_null(),
        "Provider Credential secret replacement must not be documented"
    );
    assert!(
        document["paths"]["/ai/manager/api/provider/{id}/check"].is_null(),
        "legacy provider check route must not be documented"
    );
    assert!(
        document["paths"]["/ai/manager/api/provider/{id}/remote_models"].is_null(),
        "legacy provider discovery route must not be documented"
    );
    assert!(
        document["paths"]["/ai/manager/api/provider/{id}/credentials/{key_id}/reveal"]["get"]
            .is_null(),
        "GET Reveal must not be documented"
    );
    assert!(
            document["paths"]
                ["/ai/manager/api/provider/{id}/credentials/{key_id}/reveal"]["post"]
                ["requestBody"]
                .is_null(),
            "POST Reveal must have no body"
        );

    let summary_properties =
        document["components"]["schemas"]["ProviderCredentialSummary"]["properties"]
            .as_mapping()
            .expect("summary properties should exist");
    for forbidden in [
        "api_key",
        "secret_ciphertext",
        "secret_nonce",
        "secret_format_version",
        "secret_key_fingerprint",
        "secret_hmac",
        "can_reveal",
    ] {
        assert!(!summary_properties.contains_key(serde_yaml::Value::from(forbidden)));
    }
    let update_properties =
        document["components"]["schemas"]["ProviderCredentialMetadataUpdate"]["properties"]
            .as_mapping()
            .expect("metadata update properties should exist");
    assert_eq!(update_properties.len(), 2);
    assert!(update_properties.contains_key(serde_yaml::Value::from("description")));
    assert!(update_properties.contains_key(serde_yaml::Value::from("is_enabled")));

    let unavailable = ManagerApiError::ProviderApiKeySecretUnavailable.into_response();
    assert_eq!(unavailable.status(), StatusCode::CONFLICT);
    let unavailable_body = response_json(unavailable).await;
    assert_eq!(unavailable_body["code"], 1005);
    let refresh_failed = ManagerApiError::ProviderRuntimeRefreshFailed.into_response();
    assert_eq!(refresh_failed.status(), StatusCode::SERVICE_UNAVAILABLE);
    let refresh_body = response_json(refresh_failed).await;
    assert_eq!(refresh_body["code"], 1201);
}
