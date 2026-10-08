use super::*;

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
        Some("1.1.0-sensitive-content-summary")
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
    let image_fields = schemas["ImageResult"]["required"]
        .as_sequence()
        .expect("image provenance fields are required")
        .iter()
        .filter_map(serde_yaml::Value::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    for field in [
        "width_source",
        "height_source",
        "resolution_source",
        "quality_source",
    ] {
        assert!(image_fields.contains(field));
        assert!(schemas["ImageResult"]["properties"][field].is_mapping());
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
        "known_token_lower_bound_min",
        "transform_outcome",
        "page",
        "page_size",
        "snapshot_at",
    ] {
        assert!(
            parameter_names.contains(name),
            "missing list parameter {name}"
        );
    }
    assert_eq!(
        schemas["RequestEvidenceRuntime"]["properties"]["evidence_schema_version"]["const"]
            .as_u64(),
        Some(19)
    );
    for field in [
        "rate_card_id",
        "rate_card_version_id",
        "rate_card_schema_version",
        "price_profile",
        "schedule",
    ] {
        assert!(schemas["CostComponent"]["properties"][field].is_mapping());
    }
    assert!(schemas["CostScheduleRef"]["properties"]["digest"].is_mapping());
    assert_eq!(
        schemas["DiagnosticTimeline"]["properties"]["diagnostics_schema_version"]["const"].as_u64(),
        Some(17)
    );
    assert_eq!(
        schemas["ArtifactList"]["properties"]["artifact_schema_version"]["const"].as_u64(),
        Some(4)
    );
    for field in [
        "usage_quantities",
        "image_results",
        "cost_components",
        "cost_lines",
        "credit_settlement",
        "diagnostics",
        "sensitive_content",
    ] {
        assert!(schemas["RequestRecordDetail"]["allOf"][1]["properties"][field].is_mapping());
    }
    for field in [
        "selector_kind",
        "quantity",
        "pricing_quantity",
        "unit_amount_picos",
        "amount_picos",
        "unit_price_source",
    ] {
        assert!(
            schemas["CostLine"]["properties"][field].is_mapping(),
            "missing CostLine property {field}"
        );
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
    let detail = &schemas["RequestRecordDetail"]["allOf"][1];
    assert!(
        detail["required"]
            .as_sequence()
            .unwrap()
            .iter()
            .any(|field| field.as_str() == Some("sensitive_content"))
    );
    let variants = detail["properties"]["sensitive_content"]["oneOf"]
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
            "manager-cost-analysis.openapi.yaml",
            include_str!("../../../../../docs/openapi/manager-cost-analysis.openapi.yaml"),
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

#[test]
fn cost_analysis_openapi_retains_operational_contract_without_period_view() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../../docs/openapi/manager-cost-analysis.openapi.yaml"
    ))
    .expect("manager Cost Analysis OpenAPI should parse");
    assert_eq!(
        document["info"]["version"].as_str(),
        Some("1.0.0-home-usage")
    );
    assert!(document["paths"]["/api/admin/cost-analysis/dashboard-period"].is_null());
    assert!(document["paths"]["/api/admin/cost-analysis/status"]["get"].is_mapping());
    assert!(document["paths"]["/api/admin/cost-analysis/reconciliation/run"]["post"].is_mapping());
    assert!(document["paths"]["/api/admin/cost-analysis/usd-backfill"]["post"].is_mapping());
    let schemas = &document["components"]["schemas"];
    assert!(schemas["DashboardPeriodOverview"].is_null());
    assert!(schemas["ReconciliationResult"].is_mapping());
    assert!(schemas["UsdBackfillRun"].is_mapping());
}
