use super::*;

#[test]
fn acl_rejection_precedes_masked_request_patch_suffix_validation() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new_with_default_action(
            context,
            &fixture,
            &upstream.base_url,
            Action::Deny,
        )
        .await;
        router
            .app_state
            .admin()
            .request_patch
            .create_source_variant(
                router.source_id,
                RequestPatchVariantInput {
                    source_id: router.source_id,
                    model_id: None,
                    suffix: Some("fast".to_string()),
                    enabled: true,
                    expose_in_models: true,
                    rules: vec![RequestPatchRuleInput {
                        placement: RequestPatchPlacement::Body,
                        target: "/options/temperature".to_string(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(json!(0.2))),
                        description: Some("ACL ordering regression".to_string()),
                    }],
                },
            )
            .await
            .expect("Source suffix should create");
        router
            .app_state
            .admin()
            .request_patch
            .create_model_source_variant(
                router.model_id,
                router.source_id,
                RequestPatchVariantInput {
                    source_id: router.source_id,
                    model_id: Some(router.model_id),
                    suffix: Some("fast".to_string()),
                    enabled: false,
                    expose_in_models: false,
                    rules: Vec::new(),
                },
            )
            .await
            .expect("Model tombstone should create");
        let requested_model = format!("{}-fast", router.requested_model());
        let uri = fixture
            .downstream_path
            .replace("$REQUESTED_MODEL", &requested_model);

        let response = router
            .send_raw_post(
                uri,
                render_value(&fixture.request.downstream, &requested_model),
                fixture.downstream_auth,
            )
            .await;

        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(upstream.requests().await.is_empty());
        let log = router
            .wait_for_record_without_source(RequestRecordStatus::Error)
            .await;
        assert_eq!(log.error_code.as_deref(), Some("permission_error"));
        assert!(
            log.error_summary
                .as_deref()
                .is_some_and(|message| message.contains("Access denied"))
        );
        upstream.shutdown().await;
    });
}

#[test]
fn request_patch_model_suffix_tombstone_records_masked_layers_before_failure() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let source_variant = router
            .app_state
            .admin()
            .request_patch
            .create_source_variant(
                router.source_id,
                RequestPatchVariantInput {
                    source_id: router.source_id,
                    model_id: None,
                    suffix: Some("fast".to_string()),
                    enabled: true,
                    expose_in_models: true,
                    rules: vec![RequestPatchRuleInput {
                        placement: RequestPatchPlacement::Body,
                        target: "/options/temperature".to_string(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(json!(0.2))),
                        description: Some("masked Source suffix".to_string()),
                    }],
                },
            )
            .await
            .expect("Source suffix should create");
        let model_tombstone = router
            .app_state
            .admin()
            .request_patch
            .create_model_source_variant(
                router.model_id,
                router.source_id,
                RequestPatchVariantInput {
                    source_id: router.source_id,
                    model_id: Some(router.model_id),
                    suffix: Some("fast".to_string()),
                    enabled: false,
                    expose_in_models: false,
                    rules: Vec::new(),
                },
            )
            .await
            .expect("Model suffix tombstone should create");
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        let requested_model = format!("{}-fast", router.requested_model());
        let uri = fixture
            .downstream_path
            .replace("$REQUESTED_MODEL", &requested_model);
        let response = router
            .send_raw_post(
                uri,
                render_value(&fixture.request.downstream, &requested_model),
                fixture.downstream_auth,
            )
            .await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let request_id = canonical_request_id(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("masked suffix failure response should be readable");
        assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
        assert!(upstream.requests().await.is_empty());
        router.app_state.flush_request_records().await;
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("masked suffix diagnostics should persist");
        assert_eq!(diagnostics.patch_evaluations.len(), 1);
        let evaluation = &diagnostics.patch_evaluations[0];
        assert_eq!(evaluation.suffix.as_deref(), Some("fast"));
        assert!(!evaluation.executable);
        assert_eq!(evaluation.relevant_layer_count, 2);
        assert_eq!(evaluation.applied_count, 0);
        assert_eq!(evaluation.overridden_count, 0);
        assert_eq!(evaluation.conflict_count, 0);
        assert_eq!(
            evaluation.failure_kind.as_deref(),
            Some("INVALID_CONFIGURATION")
        );
        assert_eq!(diagnostics.patch_layers.len(), 2);
        let source_layer = diagnostics
            .patch_layers
            .iter()
            .find(|layer| layer.origin == "SOURCE_SUFFIX")
            .expect("Source suffix layer should persist");
        assert_eq!(source_layer.variant_id, source_variant.variant.id);
        assert_eq!(source_layer.status, "MASKED");
        assert_eq!(source_layer.rule_count, 1);
        assert!(source_layer.enabled);
        assert!(!source_layer.tombstone);
        let model_layer = diagnostics
            .patch_layers
            .iter()
            .find(|layer| layer.origin == "MODEL_SUFFIX")
            .expect("Model suffix tombstone should persist");
        assert_eq!(model_layer.variant_id, model_tombstone.variant.id);
        assert_eq!(model_layer.status, "MASKED");
        assert_eq!(model_layer.rule_count, 0);
        assert!(!model_layer.enabled);
        assert!(model_layer.tombstone);
        assert!(diagnostics.patch_rules.is_empty());
        assert!(diagnostics.patch_conflicts.is_empty());
        assert!(diagnostics.governance.is_empty());
        assert!(diagnostics.provider_keys.is_empty());
        assert!(diagnostics.truncations.is_empty());
        upstream.shutdown().await;
    });
}

#[test]
fn request_patch_large_rule_set_streams_into_exact_truncation_counts() {
    const RULE_COUNT: usize = 300;
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let rules = (0..RULE_COUNT)
            .map(|index| RequestPatchRuleInput {
                placement: RequestPatchPlacement::Query,
                target: format!("r43_{index:03}"),
                operation: RequestPatchOperation::Set,
                value_json: Some(Some(json!(index))),
                description: Some("large diagnostic set private description".to_string()),
            })
            .collect();
        let variant = router
            .app_state
            .admin()
            .request_patch
            .create_source_variant(
                router.source_id,
                RequestPatchVariantInput {
                    source_id: router.source_id,
                    model_id: None,
                    suffix: None,
                    enabled: true,
                    expose_in_models: false,
                    rules,
                },
            )
            .await
            .expect("large Request Patch Variant should create");
        assert_eq!(variant.rules.len(), RULE_COUNT);

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("large Patch response should be readable");
        let captured = upstream.requests().await;
        assert_eq!(captured.len(), 1);
        let query = captured[0]
            .query
            .as_deref()
            .expect("large Query Patch should reach upstream");
        assert!(query.contains("r43_000=0"));
        assert!(query.contains("r43_299=299"));

        router.app_state.flush_request_records().await;
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("large Patch diagnostics should persist");
        assert_eq!(diagnostics.patch_evaluations.len(), 1);
        assert_eq!(
            diagnostics.patch_evaluations[0].applied_count,
            RULE_COUNT as i64
        );
        assert_eq!(diagnostics.patch_evaluations[0].relevant_layer_count, 1);
        assert_eq!(diagnostics.patch_layers.len(), 1);
        assert_eq!(diagnostics.patch_layers[0].rule_count, RULE_COUNT as i64);
        assert_eq!(diagnostics.patch_rules.len(), 44);
        assert!(
            diagnostics
                .patch_rules
                .iter()
                .all(|rule| rule.disposition == "APPLIED")
        );
        let mut orders = diagnostics
            .patch_rules
            .iter()
            .map(|rule| rule.application_order.expect("applied Rule order"))
            .collect::<Vec<_>>();
        orders.sort_unstable();
        assert_eq!(orders, (1_i64..=44).collect::<Vec<_>>());
        assert_eq!(diagnostics.truncations.len(), 1);
        let truncation = &diagnostics.truncations[0];
        assert_eq!(truncation.event_limit, 128);
        assert_eq!(truncation.observed, 308);
        assert_eq!(truncation.recorded, 52);
        assert_eq!(truncation.omitted, 256);
        assert_eq!(truncation.omitted_applied, 256);
        assert_eq!(truncation.omitted_overridden, 0);
        assert_eq!(truncation.omitted_conflict, 0);
        assert_eq!(diagnostics.events.len(), 53);
        assert_eq!(
            diagnostics.events.last().map(|event| event.kind.as_str()),
            Some("COLLECTION_TRUNCATED")
        );
        assert!(
            diagnostics
                .events
                .iter()
                .all(|event| !event.summary.contains("private description"))
        );
        upstream.shutdown().await;
    });
}

#[test]
fn request_patch_conflict_rejection_does_not_decrypt_provider_credential() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let patch = |model_id: Option<i64>, target: &str| RequestPatchVariantInput {
            source_id: router.source_id,
            model_id,
            suffix: None,
            enabled: true,
            expose_in_models: false,
            rules: vec![RequestPatchRuleInput {
                placement: RequestPatchPlacement::Body,
                target: target.to_string(),
                operation: RequestPatchOperation::Set,
                value_json: Some(Some(json!({"temperature": 0.2}))),
                description: Some("decrypt ordering regression".to_string()),
            }],
        };
        let source_variant = router
            .app_state
            .admin()
            .request_patch
            .create_source_variant(router.source_id, patch(None, "/generation_config"))
            .await
            .expect("source patch should create");
        let model_variant = router
            .app_state
            .admin()
            .request_patch
            .create_model_source_variant(
                router.model_id,
                router.source_id,
                patch(Some(router.model_id), "/safe"),
            )
            .await
            .expect("model source patch should create");
        RequestPatchVariantRepository::replace_rule_target_for_test(
            &router.app_state.database(),
            model_variant.rules[0].id,
            "/generation_config/temperature".to_string(),
        )
        .await
        .expect("test corruption should update the model rule target");
        router
            .app_state
            .catalog()
            .invalidate_models_catalog()
            .await
            .expect("corrupted catalog should be invalidated");
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("Patch conflict response should be readable");
        assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
        assert!(upstream.requests().await.is_empty());
        router.app_state.flush_request_records().await;
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("Patch conflict diagnostics should persist");
        assert_eq!(diagnostics.patch_evaluations.len(), 1);
        let evaluation = &diagnostics.patch_evaluations[0];
        assert!(!evaluation.executable);
        assert_eq!(evaluation.relevant_layer_count, 2);
        assert_eq!(evaluation.applied_count, 0);
        assert_eq!(evaluation.overridden_count, 0);
        assert_eq!(evaluation.conflict_count, 1);
        assert_eq!(evaluation.failure_kind.as_deref(), Some("CONFLICT"));
        assert_eq!(diagnostics.patch_layers.len(), 2);
        assert!(
            diagnostics
                .patch_layers
                .iter()
                .all(|layer| layer.status == "CONFLICTED" && layer.enabled && !layer.tombstone)
        );
        assert_eq!(diagnostics.patch_conflicts.len(), 1);
        let conflict = &diagnostics.patch_conflicts[0];
        assert_eq!(conflict.lower_variant_id, source_variant.variant.id);
        assert_eq!(conflict.lower_rule_id, source_variant.rules[0].id);
        assert_eq!(conflict.lower_origin, "SOURCE_BASE");
        assert_eq!(conflict.higher_variant_id, model_variant.variant.id);
        assert_eq!(conflict.higher_rule_id, model_variant.rules[0].id);
        assert_eq!(conflict.higher_origin, "MODEL_BASE");
        assert_eq!(conflict.lower_target, "/generation_config");
        assert_eq!(conflict.higher_target, "/generation_config/temperature");
        assert_eq!(conflict.target_relation, "LOWER_ANCESTOR_OF_HIGHER");
        assert!(diagnostics.patch_rules.is_empty());
        assert!(diagnostics.governance.is_empty());
        assert!(diagnostics.provider_keys.is_empty());
        assert!(diagnostics.truncations.is_empty());
        upstream.shutdown().await;
    });
}

#[test]
fn utility_execution_does_not_resolve_or_apply_request_patch() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: json!({
                "object": "list",
                "data": [],
                "model": UPSTREAM_MODEL,
                "usage": {"prompt_tokens": 1, "total_tokens": 1}
            }),
        })
        .await;
        let router = RouterFixture::new_with_model_kind(
            context,
            &fixture,
            &upstream.base_url,
            ModelKind::Embedding,
        )
        .await;
        router
            .app_state
            .admin()
            .request_patch
            .create_source_variant(
                router.source_id,
                RequestPatchVariantInput {
                    source_id: router.source_id,
                    model_id: None,
                    suffix: None,
                    enabled: true,
                    expose_in_models: false,
                    rules: vec![RequestPatchRuleInput {
                        placement: RequestPatchPlacement::Body,
                        target: "/metadata/from_patch".to_string(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(json!(true))),
                        description: Some("utility scope regression".to_string()),
                    }],
                },
            )
            .await
            .expect("generation Patch should persist independently of model kind");
        router
            .app_state
            .catalog()
            .invalidate_models_catalog()
            .await
            .expect("Patch catalog should invalidate");

        let response = router
            .send_raw_post(
                "/openai/v1/embeddings".to_string(),
                json!({"model": router.requested_model(), "input": "hello"}),
                DownstreamAuth::Bearer,
            )
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let request_id = canonical_request_id(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("utility response should be consumed");
        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].path, "/v1/embeddings");
        let upstream_body: Value = serde_json::from_slice(&requests[0].body)
            .expect("captured utility request should contain JSON");
        assert!(upstream_body.get("metadata").is_none());
        router.app_state.flush_request_records().await;
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("utility diagnostics should persist");
        assert!(diagnostics.patch_evaluations.is_empty());
        assert!(diagnostics.patch_layers.is_empty());
        assert!(diagnostics.patch_rules.is_empty());
        assert!(diagnostics.patch_conflicts.is_empty());
        assert!(diagnostics.truncations.is_empty());
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}
