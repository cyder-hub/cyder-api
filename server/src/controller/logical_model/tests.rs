use super::*;

#[test]
fn capability_logical_model_routes_build() {
    let _ = create_logical_model_router();
}

#[test]
fn r102_logical_model_openapi_matches_current_routes_and_capability_dto() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../docs/openapi/manager-logical-model.openapi.yaml"
    ))
    .expect("manager Logical Model OpenAPI should parse");
    assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.10"));
    for (path, methods) in [
        ("/api/admin/logical_model/", &["post"][..]),
        ("/api/admin/logical_model/list", &["get"][..]),
        (
            "/api/admin/logical_model/public-name-registry",
            &["get"][..],
        ),
        (
            "/api/admin/logical_model/{id}",
            &["get", "put", "delete"][..],
        ),
        ("/api/admin/logical_model/{id}/availability", &["get"][..]),
    ] {
        for method in methods {
            assert!(document["paths"][path][*method].is_mapping());
        }
    }
    let schemas = &document["components"]["schemas"];
    assert_eq!(
        schemas["ModelCapability"]["enum"]
            .as_sequence()
            .unwrap()
            .len(),
        8
    );
    for field in [
        "version_id",
        "target_model_id",
        "capability_policy",
        "effective_capabilities",
        "operations",
    ] {
        assert!(schemas["LogicalModel"]["properties"][field].is_mapping());
    }
    assert!(schemas["LogicalModelAvailability"]["properties"]["group_access_allowed"].is_mapping());
    assert!(schemas["LogicalModelAvailability"]["properties"]["acl_allowed"].is_null());
    let serialized = serde_yaml::to_string(&document).unwrap();
    for retired in [
        "model_kind",
        "target-switch",
        "rename/preview",
        "deletion/preview",
    ] {
        assert!(!serialized.contains(retired));
    }
}
