use super::*;

#[tokio::test]
async fn provider_http_source_routes_are_explicit_and_ownership_scoped() {
    let test_db_context =
        TestDatabase::new_sqlite_default("controller-provider-source-http.sqlite").await;

    (async {
        let app_state = create_test_app_state(test_db_context.clone()).await;
        let create_response = send(
            &app_state,
            json_request(
                Method::POST,
                "/provider",
                json!({
                    "name": "Source HTTP Provider",
                    "key": "source-http-provider",
                    "credential_selection_mode": "QUEUE"
                }),
            ),
        )
        .await;
        assert_eq!(create_response.status(), StatusCode::OK);
        let create_body = response_json(create_response).await;
        assert_eq!(create_body["data"]["upstream_sources"], json!([]));
        let provider_id = create_body["data"]["id"]
            .as_i64()
            .expect("provider id should be returned");

        let source_response = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources"),
                json!({
                    "profile_type": "OPENAI",
                    "use_proxy": false,
                    "is_enabled": true,
                    "is_default": false
                }),
            ),
        )
        .await;
        let source_status = source_response.status();
        let source_body = response_json(source_response).await;
        assert_eq!(source_status, StatusCode::OK, "{source_body}");
        assert_eq!(source_body["data"]["profile_type"], "OPENAI");
        assert_eq!(source_body["data"]["reported_cost_profile"], "NONE");
        assert_eq!(source_body["data"]["base_url"], "https://api.openai.com/v1");
        assert_eq!(source_body["data"]["base_url_is_default"], true);
        assert_eq!(source_body["data"]["chat_completions_enabled"], true);
        assert_eq!(source_body["data"]["embeddings_enabled"], true);
        assert!(source_body["data"].get("rerank_enabled").is_none());
        let source_id = source_body["data"]["id"]
            .as_i64()
            .expect("source id should be returned");
        let set_default = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("/provider/{provider_id}"),
                json!({
                    "expected_revision": 0,
                    "name": "Source HTTP Provider",
                    "default_source_id": source_id
                }),
            ),
        )
        .await;
        assert_eq!(set_default.status(), StatusCode::OK);

        let invalid_reported_cost_profile = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("/provider/{provider_id}/sources/{source_id}"),
                json!({
                    "expected_revision": 0,
                    "reported_cost_profile": "OPENROUTER_USAGE_COST_USD"
                }),
            ),
        )
        .await;
        assert_eq!(
            invalid_reported_cost_profile.status(),
            StatusCode::BAD_REQUEST
        );
        let invalid_reported_cost_profile_body = response_json(invalid_reported_cost_profile).await;
        assert_eq!(invalid_reported_cost_profile_body["code"], 1001);
        assert_eq!(
            invalid_reported_cost_profile_body["msg"],
            "OPENROUTER_USAGE_COST_USD requires an OPENAI_COMPATIBLE upstream Source"
        );

        let immutable_profile_response = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("/provider/{provider_id}/sources/{source_id}"),
                json!({"expected_revision": 0, "profile_type": "OPENAI_COMPATIBLE"}),
            ),
        )
        .await;
        assert_eq!(immutable_profile_response.status(), StatusCode::BAD_REQUEST);
        let immutable_profile_body = response_json(immutable_profile_response).await;
        assert_eq!(immutable_profile_body["code"], 1001);
        assert_eq!(
            immutable_profile_body["msg"],
            "upstream source profile_type is immutable after creation"
        );

        let default_only_response = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("/provider/{provider_id}/sources/{source_id}"),
                json!({
                    "expected_revision": 0,
                    "base_url": "https://api.example.com/v1",
                    "use_proxy": false,
                    "is_enabled": true
                }),
            ),
        )
        .await;
        assert_eq!(default_only_response.status(), StatusCode::OK);

        let update_response = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("/provider/{provider_id}/sources/{source_id}"),
                json!({
                    "expected_revision": 1,
                    "base_url": "https://api.example.com/v1/updated",
                    "use_proxy": true,
                    "is_enabled": true
                }),
            ),
        )
        .await;
        assert_eq!(update_response.status(), StatusCode::OK);
        let update_body = response_json(update_response).await;
        assert_eq!(
            update_body["data"]["base_url"],
            "https://api.example.com/v1/updated"
        );
        assert_eq!(update_body["data"]["is_default"], true);

        let clear_default = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("/provider/{provider_id}"),
                json!({
                    "expected_revision": 1,
                    "name": "Source HTTP Provider",
                    "default_source_id": null
                }),
            ),
        )
        .await;
        assert_eq!(clear_default.status(), StatusCode::OK);

        let disable_response = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("/provider/{provider_id}/sources/{source_id}"),
                json!({
                    "expected_revision": 2,
                    "use_proxy": true,
                    "is_enabled": false
                }),
            ),
        )
        .await;
        assert_eq!(disable_response.status(), StatusCode::OK);

        let enable_response = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("/provider/{provider_id}/sources/{source_id}"),
                json!({
                    "expected_revision": 3,
                    "use_proxy": true,
                    "is_enabled": true
                }),
            ),
        )
        .await;
        assert_eq!(enable_response.status(), StatusCode::OK);

        let second_provider_response = send(
            &app_state,
            json_request(
                Method::POST,
                "/provider",
                json!({
                    "name": "Second Source HTTP Provider",
                    "key": "second-source-http-provider"
                }),
            ),
        )
        .await;
        assert_eq!(second_provider_response.status(), StatusCode::OK);
        let second_provider_id = response_json(second_provider_response).await["data"]["id"]
            .as_i64()
            .expect("second provider id should be returned");

        let missing_compatible_base_url = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{second_provider_id}/sources"),
                json!({
                    "profile_type": "OPENAI_COMPATIBLE",
                    "rerank_enabled": true,
                    "is_enabled": true,
                    "is_default": true
                }),
            ),
        )
        .await;
        assert_eq!(
            missing_compatible_base_url.status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            response_json(missing_compatible_base_url).await["code"],
            1001
        );

        let compatible_source = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{second_provider_id}/sources"),
                json!({
                    "profile_type": "OPENAI_COMPATIBLE",
                    "reported_cost_profile": "OPENROUTER_USAGE_COST_USD",
                    "base_url": "https://compat.example.test/api/",
                    "rerank_enabled": true,
                    "rerank_path_override": "rerank/v2/",
                    "is_enabled": true,
                    "is_default": false
                }),
            ),
        )
        .await;
        assert_eq!(compatible_source.status(), StatusCode::OK);
        let compatible_body = response_json(compatible_source).await;
        assert_eq!(
            compatible_body["data"]["base_url"],
            "https://compat.example.test/api"
        );
        assert_eq!(compatible_body["data"]["base_url_is_default"], false);
        assert_eq!(
            compatible_body["data"]["reported_cost_profile"],
            "OPENROUTER_USAGE_COST_USD"
        );
        assert_eq!(compatible_body["data"]["rerank_enabled"], true);
        assert_eq!(compatible_body["data"]["rerank_path_override"], "rerank/v2");
        let compatible_source_id = compatible_body["data"]["id"]
            .as_i64()
            .expect("compatible source id should be returned");

        let disable_reported_cost = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("/provider/{second_provider_id}/sources/{compatible_source_id}"),
                json!({"expected_revision": 0, "reported_cost_profile": "NONE"}),
            ),
        )
        .await;
        assert_eq!(disable_reported_cost.status(), StatusCode::OK);
        assert_eq!(
            response_json(disable_reported_cost).await["data"]["reported_cost_profile"],
            "NONE"
        );

        let restore_reported_cost = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("/provider/{second_provider_id}/sources/{compatible_source_id}"),
                json!({
                    "expected_revision": 1,
                    "reported_cost_profile": "OPENROUTER_USAGE_COST_USD",
                    "is_enabled": false
                }),
            ),
        )
        .await;
        assert_eq!(restore_reported_cost.status(), StatusCode::OK);
        assert_eq!(
            response_json(restore_reported_cost).await["data"]["reported_cost_profile"],
            "OPENROUTER_USAGE_COST_USD"
        );

        let provider_detail = send(
            &app_state,
            empty_request(Method::GET, &format!("/provider/{second_provider_id}")),
        )
        .await;
        assert_eq!(provider_detail.status(), StatusCode::OK);
        let provider_detail_body = response_json(provider_detail).await;
        let detailed_source = provider_detail_body["data"]["upstream_sources"]
            .as_array()
            .expect("provider detail sources should be an array")
            .iter()
            .find(|source| source["id"] == compatible_source_id)
            .expect("compatible Source should be present in provider detail");
        assert_eq!(
            detailed_source["reported_cost_profile"],
            "OPENROUTER_USAGE_COST_USD"
        );

        let native_operation_field = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{second_provider_id}/sources"),
                json!({
                    "profile_type": "RESPONSES",
                    "base_url": "https://responses.example.test/v1",
                    "embeddings_enabled": true
                }),
            ),
        )
        .await;
        assert_eq!(native_operation_field.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response_json(native_operation_field).await["code"], 1001);

        let wrong_owner_response = send(
            &app_state,
            empty_request(
                Method::POST,
                &format!("/provider/{second_provider_id}/sources/{source_id}/deletion/preview"),
            ),
        )
        .await;
        assert_eq!(wrong_owner_response.status(), StatusCode::NOT_FOUND);

        let old_check_response = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/check"),
                json!({}),
            ),
        )
        .await;
        assert_eq!(old_check_response.status(), StatusCode::NOT_FOUND);
        let old_discovery_response = send(
            &app_state,
            empty_request(
                Method::GET,
                &format!("/provider/{provider_id}/remote_models"),
            ),
        )
        .await;
        assert_eq!(old_discovery_response.status(), StatusCode::NOT_FOUND);
        let removed_source_discovery_response = send(
            &app_state,
            empty_request(
                Method::GET,
                &format!("/provider/{provider_id}/sources/{source_id}/remote_models"),
            ),
        )
        .await;
        assert_eq!(
            removed_source_discovery_response.status(),
            StatusCode::NOT_FOUND
        );
        for uri in [
            format!("/provider/{provider_id}/sources/{source_id}/price"),
            format!("/provider/{provider_id}/sources/{source_id}/promotion"),
        ] {
            assert_eq!(
                send(&app_state, empty_request(Method::GET, &uri))
                    .await
                    .status(),
                StatusCode::NOT_FOUND,
                "{uri}"
            );
        }

        let direct_delete = send(
            &app_state,
            empty_request(
                Method::DELETE,
                &format!("/provider/{provider_id}/sources/{source_id}"),
            ),
        )
        .await;
        assert_eq!(direct_delete.status(), StatusCode::METHOD_NOT_ALLOWED);

        let delete_preview = send(
            &app_state,
            empty_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{source_id}/deletion/preview"),
            ),
        )
        .await;
        assert_eq!(delete_preview.status(), StatusCode::OK);
        let delete_preview = response_json(delete_preview).await;
        assert_eq!(delete_preview["data"]["action"], "DELETE");
        let delete_response = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{source_id}/deletion/apply"),
                json!({
                    "contract_version": delete_preview["data"]["public_name_impact"]
                        ["contract_version"],
                    "state_fingerprint": delete_preview["data"]["state_fingerprint"]
                }),
            ),
        )
        .await;
        assert_eq!(delete_response.status(), StatusCode::OK);
        assert!(response_json(delete_response).await["data"].is_null());
        let provider_after_delete =
            cyder_database::provider::ProviderRepository::get_by_id(&test_db_context, provider_id)
                .await
                .expect("provider should remain after deleting its final source");
        assert!(provider_after_delete.upstream_sources.is_empty());

        let bootstrap_without_source = send(
            &app_state,
            json_request(
                Method::POST,
                "/provider/bootstrap",
                json!({
                    "credential_secret": "bootstrap-secret",
                    "public_name": "bootstrap-model"
                }),
            ),
        )
        .await;
        assert_eq!(bootstrap_without_source.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response_json(bootstrap_without_source).await["code"], 1001);
    })
    .await;
}

#[tokio::test]
async fn source_impact_http_preview_covers_all_actions_without_side_effects() {
    let test_db_context =
        TestDatabase::new_sqlite_default("controller-provider-source-impact-http.sqlite").await;

    (async {
        let provider_id = 24301;
        let default_source_id = 24302;
        let responses_source_id = 24303;
        let provider = cyder_database::provider::ProviderRepository::create(
            &test_db_context,
            &cyder_database::provider::NewProvider {
                id: provider_id,
                provider_key: "source-impact-provider".to_string(),
                name: "Source Impact Provider".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &cyder_database::provider::NewUpstreamSource {
                id: default_source_id,
                provider_id,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://impact-openai.example.com/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..cyder_database::provider::NewUpstreamSource::test_defaults(
                    UpstreamProfileType::Openai,
                )
            },
        )
        .await
        .expect("provider seed should succeed")
        .provider;
        cyder_database::provider::UpstreamSourceRepository::create(
            &test_db_context,
            &cyder_database::provider::NewUpstreamSource {
                id: responses_source_id,
                provider_id,
                profile_type: UpstreamProfileType::Responses,
                base_url: "https://impact-responses.example.com/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: false,
                created_at: 1,
                updated_at: 1,
                ..cyder_database::provider::NewUpstreamSource::test_defaults(
                    UpstreamProfileType::Responses,
                )
            },
        )
        .await
        .expect("secondary source seed should succeed");

        let inherit_model = cyder_database::model::ModelRepository::create(
            &test_db_context,
            provider.id,
            "impact-inherit",
            None,
            cyder_domain::enums::ModelKind::Chat,
            cyder_domain::enums::BillingMode::Metered,
            true,
        )
        .await
        .expect("inherit model should seed");
        let disabled_inherit_model = cyder_database::model::ModelRepository::create(
            &test_db_context,
            provider.id,
            "impact-disabled-inherit",
            None,
            cyder_domain::enums::ModelKind::Chat,
            cyder_domain::enums::BillingMode::Metered,
            false,
        )
        .await
        .expect("disabled inherit model should seed");
        let explicit_default_model =
            cyder_database::model::ModelRepository::create_with_source_config(
                &test_db_context,
                provider.id,
                "impact-explicit-default",
                None,
                cyder_domain::enums::ModelKind::Chat,
                cyder_domain::enums::BillingMode::Metered,
                true,
                Some(&ModelSourceConfig::explicit(vec![
                    ModelSourceBindingInput {
                        source_id: default_source_id,
                        is_default: true,
                    },
                ])),
            )
            .await
            .expect("explicit default model should seed");
        let explicit_other_model =
            cyder_database::model::ModelRepository::create_with_source_config(
                &test_db_context,
                provider.id,
                "impact-explicit-other",
                None,
                cyder_domain::enums::ModelKind::Chat,
                cyder_domain::enums::BillingMode::Metered,
                true,
                Some(&ModelSourceConfig::explicit(vec![
                    ModelSourceBindingInput {
                        source_id: responses_source_id,
                        is_default: true,
                    },
                ])),
            )
            .await
            .expect("explicit other model should seed");
        let explicit_empty_model =
            cyder_database::model::ModelRepository::create_with_source_config(
                &test_db_context,
                provider.id,
                "impact-explicit-empty",
                None,
                cyder_domain::enums::ModelKind::Chat,
                cyder_domain::enums::BillingMode::Metered,
                true,
                Some(&ModelSourceConfig::explicit(Vec::new())),
            )
            .await
            .expect("explicit empty model should seed");
        let app_state = create_test_app_state(test_db_context.clone()).await;

        let mut reports = Vec::new();
        for action in ["DISABLE", "DELETE", "SET_DEFAULT", "UNSET_DEFAULT"] {
            let response = send(
                &app_state,
                json_request(
                    Method::POST,
                    &format!("/provider/{provider_id}/sources/{default_source_id}/model-impact"),
                    json!({"action": action}),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK, "action {action}");
            let body = response_json(response).await;
            assert_eq!(body["code"], 0, "action {action}");
            assert_eq!(body["data"]["action"], action, "action {action}");
            assert_eq!(body["data"]["provider_id"], provider_id);
            assert_eq!(body["data"]["source_id"], default_source_id);
            assert_eq!(body["data"]["inherit_all_model_count"], 2);
            assert_eq!(body["data"]["explicit_binding_model_count"], 3);
            assert_eq!(body["data"]["explicit_default_model_count"], 2);
            assert_eq!(body["data"].get("model_ids"), None);
            assert_eq!(body["data"]["protocols"].as_array().unwrap().len(), 4);
            reports.push((action, body));
        }

        let disable_openai = reports
            .iter()
            .find(|(action, _)| *action == "DISABLE")
            .map(|(_, body)| body)
            .unwrap();
        let openai_disable = disable_openai["data"]["protocols"]
            .as_array()
            .unwrap()
            .iter()
            .find(|protocol| protocol["downstream_protocol"] == "OPENAI")
            .unwrap();
        assert_eq!(openai_disable["selection_changed_count"], 3);
        assert_eq!(openai_disable["would_become_unselectable_count"], 3);

        let set_default = reports
            .iter()
            .find(|(action, _)| *action == "SET_DEFAULT")
            .map(|(_, body)| body)
            .unwrap();
        assert!(
            set_default["data"]["protocols"]
                .as_array()
                .unwrap()
                .iter()
                .all(|protocol| protocol["selection_changed_count"] == 0
                    && protocol["would_become_unselectable_count"] == 0)
        );

        let unset_default = reports
            .iter()
            .find(|(action, _)| *action == "UNSET_DEFAULT")
            .map(|(_, body)| body)
            .unwrap();
        let anthropic_unset = unset_default["data"]["protocols"]
            .as_array()
            .unwrap()
            .iter()
            .find(|protocol| protocol["downstream_protocol"] == "ANTHROPIC")
            .unwrap();
        assert_eq!(anthropic_unset["selection_changed_count"], 2);
        assert_eq!(anthropic_unset["would_become_unselectable_count"], 2);

        let delete_openai = reports
            .iter()
            .find(|(action, _)| *action == "DELETE")
            .map(|(_, body)| body)
            .unwrap();
        let openai_delete = delete_openai["data"]["protocols"]
            .as_array()
            .unwrap()
            .iter()
            .find(|protocol| protocol["downstream_protocol"] == "OPENAI")
            .unwrap();
        assert_eq!(openai_delete["selection_changed_count"], 3);
        assert_eq!(openai_delete["would_become_unselectable_count"], 3);

        let unchanged_provider =
            cyder_database::provider::ProviderRepository::get_by_id(&test_db_context, provider_id)
                .await
                .expect("provider should remain readable after previews");
        let unchanged_source = unchanged_provider
            .upstream_sources
            .iter()
            .find(|source| source.id == default_source_id)
            .expect("target source should remain visible");
        assert!(unchanged_source.is_enabled);
        assert!(unchanged_source.is_default);
        assert!(
            cyder_database::model::ModelRepository::get_by_id(&test_db_context, inherit_model.id)
                .await
                .is_ok()
        );
        assert!(
            cyder_database::model::ModelRepository::get_by_id(
                &test_db_context,
                disabled_inherit_model.id
            )
            .await
            .is_ok()
        );
        assert!(
            cyder_database::model::ModelRepository::get_by_id(
                &test_db_context,
                explicit_default_model.id
            )
            .await
            .is_ok()
        );
        assert!(
            cyder_database::model::ModelRepository::get_by_id(
                &test_db_context,
                explicit_other_model.id
            )
            .await
            .is_ok()
        );
        assert!(
            cyder_database::model::ModelRepository::get_by_id(
                &test_db_context,
                explicit_empty_model.id
            )
            .await
            .is_ok()
        );
        assert_eq!(
            cyder_database::model_source_binding::ModelSourceBindingRepository::get_config(
                &test_db_context,
                explicit_default_model.id,
            )
            .await
            .expect("binding should remain readable")
            .bindings
            .len(),
            1
        );
    })
    .await;
}
