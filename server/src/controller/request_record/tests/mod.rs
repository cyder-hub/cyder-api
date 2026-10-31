use super::*;

#[tokio::test]
async fn v24_records_reject_all_retired_ranges_and_keep_saved_money_selector() {
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use cyder_database::{
        TestDatabase, terminal_v24::TerminalStoreV24, test_support::v24_terminal as fixture,
    };
    use tower::ServiceExt;
    let db = TestDatabase::new_sqlite_default("v24-record-http-ranges.sqlite").await;
    let mode = cyder_domain::cost::accounting::AccountingMode::WalletAndCost;
    fixture::seed(&db, mode, true).await;
    fixture::seed_tools(&db, 3).await;
    TerminalStoreV24::persist(&db, fixture::input_with_tools(12345, mode, 3))
        .await
        .unwrap();
    let state = crate::service::app_state::create_test_app_state(db.clone()).await;
    let router = create_request_record_router().with_state(state.clone());
    for retired in [
        "known_token_lower_bound_min",
        "known_token_lower_bound_max",
        "amount_picos_min",
        "amount_picos_max",
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/request-records?page=1&{retired}=0"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{retired}");
    }
    for metric in ["VALUATION", "COST", "WALLET_DEBIT"] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/request-records?page=1&has_tool=true&money_metric={metric}"
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{metric}");
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(body["data"]["total"], 1);
        assert_eq!(body["data"]["items"][0]["tool_count"], 3);
        assert_eq!(
            body["data"]["items"][0]["totals"]["wallet_amount_picos"],
            "13"
        );
        assert!(body["data"]["items"][0].get("billing").is_none());
    }
    state.shutdown_persistence().await;
    assert!(db.runtime().close_and_drain().await.completed);
}

#[tokio::test]
async fn native_detail_cost_and_diagnostic_http_share_the_record_query_slots() {
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;
    let database =
        cyder_database::TestDatabase::new_sqlite_default("native-record-query-slots.sqlite").await;
    let state = crate::service::app_state::create_test_app_state(database.clone()).await;
    let gate = crate::service::query_read::QueryReadTestGate::new();
    state
        .metrics()
        .set_statistics_query_test_gate(Some(gate.clone()));
    let mut holders = Vec::new();
    for _ in 0..2 {
        let state = state.clone();
        holders.push(tokio::spawn(async move {
            state
                .metrics()
                .read_record(|| async { Ok(serde_json::json!({})) })
                .await
        }));
    }
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while gate.entered() < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("two existing record slots reach the test gate");
    state.metrics().set_statistics_query_test_gate(None);
    let router = create_request_record_router().with_state(state.clone());
    let id = "00000000-0000-4000-8000-000000000001";
    let mut requests = Vec::new();
    for suffix in ["", "/cost-facts", "/diagnostics"] {
        let router = router.clone();
        requests.push((
            suffix,
            tokio::spawn(async move {
                router
                    .oneshot(
                        Request::builder()
                            .uri(format!("/request-records/{id}{suffix}"))
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap()
            }),
        ));
    }
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while state.metrics().statistics_query_test_snapshot().0 < 5 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("all three HTTP reads join the same bounded queue");
    assert_eq!(state.metrics().statistics_query_test_snapshot(), (5, 2));
    assert_eq!(state.metrics().statistics_query_test_started(), 2);
    assert!(requests.iter().all(|(_, request)| !request.is_finished()));
    gate.release();
    for holder in holders {
        assert!(holder.await.unwrap().is_ok());
    }
    for (suffix, request) in requests {
        let response = tokio::time::timeout(std::time::Duration::from_secs(5), request)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{suffix}");
        if suffix == "/cost-facts" {
            let body: serde_json::Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap())
                    .unwrap();
            assert_eq!(
                body["code"], 1515,
                "the cost endpoint retains its missing-record code"
            );
        }
    }
    state.shutdown_persistence().await;
    assert!(database.runtime().close_and_drain().await.completed);
}

#[test]
fn current_request_evidence_routes_build() {
    let _ = create_request_record_router();
}

#[test]
fn r102_request_record_openapi_matches_current_query_and_artifact_contracts() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../../docs/openapi/manager-request-record.openapi.yaml"
    ))
    .expect("manager RequestRecord OpenAPI should parse");
    assert_eq!(
        document["info"]["version"].as_str(),
        Some("4.0.0-record-format24")
    );
    for path in [
        "/api/admin/request-evidence/runtime",
        "/api/admin/request-artifacts/runtime",
        "/api/admin/request-records",
        "/api/admin/request-records/{request_id}",
        "/api/admin/request-records/{request_id}/cost-facts",
        "/api/admin/request-records/{request_id}/diagnostics",
        "/api/admin/request-records/{request_id}/artifacts",
        "/api/admin/request-records/{request_id}/artifacts/{artifact_kind}/content",
    ] {
        assert!(document["paths"][path]["get"].is_mapping());
    }
    let schemas = &document["components"]["schemas"];
    let image_fields = schemas["SavedImage"]["required"].as_sequence().unwrap();
    for field in [
        "result_id",
        "result_class",
        "source",
        "downstream_materialized",
    ] {
        assert!(image_fields.iter().any(|name| name.as_str() == Some(field)));
    }
    for field in ["dimensions", "resolution", "quality"] {
        assert!(
            schemas["SavedImageSpec"]["properties"][field]["properties"]["source"]["enum"]
                .is_sequence()
        );
    }
    let list_parameters = document["paths"]["/api/admin/request-records"]["get"]["parameters"]
        .as_sequence()
        .expect("request list parameters should be explicit");
    let parameter_names = list_parameters
        .iter()
        .filter_map(|parameter| parameter["name"].as_str())
        .collect::<std::collections::BTreeSet<_>>();
    for name in [
        "view",
        "grouping",
        "group_kind",
        "group_id",
        "primary_model_id",
        "response_mode",
        "source",
        "failure_category",
        "user_id",
        "api_key_id",
        "provider_id",
        "model_id",
        "status",
        "received_at_from",
        "money_metric",
        "has_tool",
        "tool_model_id",
        "has_pricing_adjustment",
        "page",
        "page_size",
        "snapshot_at",
        "request_transform_status",
        "response_transform_status",
    ] {
        assert!(
            parameter_names.contains(name),
            "missing list parameter {name}"
        );
    }
    assert_eq!(
        schemas["RequestEvidenceRuntime"]["properties"]["evidence_schema_version"]["const"]
            .as_u64(),
        Some(24)
    );
    for field in [
        "billing_profile_version_id",
        "rate_card_version_id",
        "schedule",
        "pricing_adjustment_id",
        "adjustment_factor_ppm",
        "usage",
        "images",
        "fx",
    ] {
        assert!(
            schemas["RequestBilling"]["properties"][field].is_mapping(),
            "{field}"
        );
    }
    for name in [
        "stream_mode",
        "upstream_protocol",
        "terminal_stage",
        "transform_outcome",
        "transform_failure_origin_is_null",
        "known_token_lower_bound_min",
        "known_token_lower_bound_max",
        "amount_picos_min",
        "amount_picos_max",
    ] {
        assert!(!parameter_names.contains(name), "retired filter {name}");
    }
    for schema in ["DiagnosticFacts", "ArtifactList"] {
        assert_eq!(
            schemas[schema]["properties"]["record_format_version"]["const"],
            serde_yaml::to_value(24).unwrap()
        );
        assert!(
            schemas[schema]["properties"]["record_format_version"]
                .get("enum")
                .is_none()
        );
    }
    let diagnostic = &schemas["DiagnosticFacts"];
    assert!(diagnostic["properties"].get("billing").is_none());
    assert_eq!(diagnostic["additionalProperties"].as_bool(), Some(false));
    for field in [
        "request_transform_status",
        "response_transform_status",
        "transform",
        "detail",
    ] {
        assert!(diagnostic["properties"][field].is_mapping());
    }
    for name in [
        "TransformDiagnosticSide",
        "TransformDiagnosticEvent",
        "TransformDiagnosticParameters",
    ] {
        assert_eq!(schemas[name]["additionalProperties"].as_bool(), Some(false));
    }
    assert_eq!(
        schemas["TransformDiagnosticEvent"]["properties"]["occurrence_count"]["type"].as_str(),
        Some("string")
    );
    assert_eq!(
        schemas["TransformDiagnosticSide"]["properties"]["availability"]["enum"],
        serde_yaml::to_value([
            "HISTORICAL_NOT_COLLECTED",
            "COMPLETE",
            "PARTIAL",
            "UNAVAILABLE"
        ])
        .unwrap()
    );
    for old in [
        "diagnostic_case_id",
        "diagnostic_entry_kind",
        "diagnostic_template_version",
        "diagnostic_step_ordinal",
    ] {
        for schema in ["RequestSummary", "RequestRecordDetail", "CostFact"] {
            assert!(schemas[schema]["properties"].get(old).is_none());
        }
    }
    for field in ["detail", "billing", "tools", "sensitive_content"] {
        assert!(schemas["RequestRecordDetail"]["properties"][field].is_mapping());
    }
    for field in ["unit_amount_picos", "amount_picos"] {
        assert_eq!(
            schemas["SavedPrice"]["properties"][field]["type"].as_str(),
            Some("string")
        );
    }
    for field in [
        "quantity",
        "accounting_role",
        "price",
        "unknown_reason",
        "issues",
    ] {
        assert!(schemas["SavedUsage"]["properties"][field].is_mapping());
    }
    for field in [
        "requested_model_name",
        "logical_model_name",
        "physical_model_name",
        "upstream_model_name",
    ] {
        assert!(
            schemas["RequestSummary"]["properties"][field].is_mapping(),
            "missing RequestSummary model identity property {field}"
        );
    }
    let serialized = serde_yaml::to_string(&document).unwrap();
    for retired in [
        "model_kind",
        "usage_meters",
        "billing_mode",
        "non_billable_reason",
        "usage_quantities",
        "image_results",
        "cost_components",
        "cost_lines",
        "credit_settlement",
        "diagnostics_schema_version",
        "pricing_quantity",
    ] {
        assert!(!serialized.contains(retired));
    }
}

#[test]
fn sensitive_content_openapi_details_share_closed_summary_and_historical_null() {
    let manager: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../../docs/openapi/manager-request-record.openapi.yaml"
    ))
    .unwrap();
    let own: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../../docs/openapi/self-account.openapi.yaml"
    ))
    .unwrap();
    let schemas = &manager["components"]["schemas"];
    for name in ["SensitiveContentSummaryV1", "SensitivePresetId"] {
        assert_eq!(schemas[name], own["components"]["schemas"][name]);
    }
    assert_eq!(
        schemas["SensitiveContentSummaryV1"]["additionalProperties"].as_bool(),
        Some(false)
    );
    let detail = &schemas["RequestRecordDetail"];
    assert!(
        detail["required"]
            .as_sequence()
            .unwrap()
            .iter()
            .any(|field| field.as_str() == Some("sensitive_content"))
    );
    let variants = detail["properties"]["sensitive_content"]["anyOf"]
        .as_sequence()
        .unwrap();
    assert_eq!(variants.len(), 2);
    assert!(
        variants
            .iter()
            .any(|value| value["type"].as_str() == Some("null"))
    );
    assert!(
        variants.iter().any(|value| value["$ref"].as_str()
            == Some("#/components/schemas/SensitiveContentSummaryV1"))
    );
}

#[test]
fn current_manager_openapi_local_references_are_closed() {
    fn walk(
        value: &serde_yaml::Value,
        root_name: &str,
        documents: &std::collections::BTreeMap<&str, serde_yaml::Value>,
        count: &mut usize,
    ) {
        match value {
            serde_yaml::Value::Mapping(mapping) => {
                if let Some(reference) = mapping
                    .get(serde_yaml::Value::String("$ref".to_string()))
                    .and_then(serde_yaml::Value::as_str)
                {
                    let (file, pointer) = reference
                        .split_once('#')
                        .unwrap_or_else(|| panic!("reference needs a local fragment: {reference}"));
                    assert!(pointer.starts_with('/'));
                    let name = if file.is_empty() { root_name } else { file };
                    let mut target = documents
                        .get(name)
                        .unwrap_or_else(|| panic!("unknown local OpenAPI file: {reference}"));
                    for part in pointer[1..].split('/') {
                        let key = part.replace("~1", "/").replace("~0", "~");
                        target = target
                            .get(key.as_str())
                            .unwrap_or_else(|| panic!("unresolved local reference {reference}"));
                    }
                    assert!(!target.is_null());
                    *count += 1;
                }
                for child in mapping.values() {
                    walk(child, root_name, documents, count);
                }
            }
            serde_yaml::Value::Sequence(items) => {
                for child in items {
                    walk(child, root_name, documents, count);
                }
            }
            _ => {}
        }
    }
    let sources = [
        (
            "manager-provider.openapi.yaml",
            include_str!("../../../../../docs/openapi/manager-provider.openapi.yaml"),
        ),
        (
            "manager-request-record.openapi.yaml",
            include_str!("../../../../../docs/openapi/manager-request-record.openapi.yaml"),
        ),
        (
            "manager-logical-model.openapi.yaml",
            include_str!("../../../../../docs/openapi/manager-logical-model.openapi.yaml"),
        ),
        (
            "manager-rate-card.openapi.yaml",
            include_str!("../../../../../docs/openapi/manager-rate-card.openapi.yaml"),
        ),
        (
            "manager-user.openapi.yaml",
            include_str!("../../../../../docs/openapi/manager-user.openapi.yaml"),
        ),
        (
            "manager-statistics.openapi.yaml",
            include_str!("../../../../../docs/openapi/manager-statistics.openapi.yaml"),
        ),
        (
            "manager-system.openapi.yaml",
            include_str!("../../../../../docs/openapi/manager-system.openapi.yaml"),
        ),
        (
            "manager-user-group.openapi.yaml",
            include_str!("../../../../../docs/openapi/manager-user-group.openapi.yaml"),
        ),
        (
            "self-account.openapi.yaml",
            include_str!("../../../../../docs/openapi/self-account.openapi.yaml"),
        ),
    ];
    let documents: std::collections::BTreeMap<_, serde_yaml::Value> = sources
        .into_iter()
        .map(|(name, source)| (name, serde_yaml::from_str(source).unwrap()))
        .collect();
    for (name, document) in &documents {
        let mut count = 0;
        walk(document, name, &documents, &mut count);
        assert!(count > 0, "{name} should contain checked references");
    }
}
