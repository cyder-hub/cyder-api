//! Fixed authorization for each management HTTP method and matched route.
//! Paths are Axum routing metadata, never client-supplied target strings.

use axum::http::Method;
use cyder_domain::user::UserOperation;

#[derive(Clone, Copy, Debug)]
pub struct ManagementRoutePermission {
    pub method: &'static str,
    pub path: &'static str,
    pub operation: UserOperation,
}

macro_rules! management_routes {
    ($($operation:ident => [$(($method:literal, $path:literal)),* $(,)?]),* $(,)?) => {
        pub const MANAGEMENT_ROUTES: &[ManagementRoutePermission] = &[
            $($(ManagementRoutePermission { method: $method, path: $path, operation: UserOperation::$operation },)*)*
        ];
    };
}

management_routes! {
    ProviderManagement => [
        ("POST", "/provider"),
        ("POST", "/provider/bootstrap"),
        ("GET", "/provider/channel-definitions"),
        ("GET", "/provider/summary/list"),
        ("POST", "/provider/balances/query"),
        ("GET", "/provider/list"),
        ("GET", "/provider/detail/list"),
        ("GET", "/provider/{id}"),
        ("PUT", "/provider/{id}"),
        ("DELETE", "/provider/{id}"),
        ("GET", "/provider/{id}/detail"),
        ("POST", "/provider/{id}/channel-switch/preview"),
        ("POST", "/provider/{id}/check"),
        ("GET", "/provider/{id}/credentials"),
        ("POST", "/provider/{id}/credentials"),
        ("GET", "/provider/{id}/credentials/{key_id}"),
        ("PUT", "/provider/{id}/credentials/{key_id}"),
        ("DELETE", "/provider/{id}/credentials/{key_id}"),
        ("POST", "/provider/{id}/model-discovery"),
        ("POST", "/provider/{id}/models/import"),
    ],
    SecretReveal => [
        ("POST", "/provider/{id}/credentials/{key_id}/reveal"),
    ],
    ModelManagement => [
        ("POST", "/model"),
        ("GET", "/model/list"),
        ("GET", "/model/{id}"),
        ("PUT", "/model/{id}"),
        ("DELETE", "/model/{id}"),
        ("PUT", "/model/{id}/billing-profile/{scene}"),
        ("POST", "/model/batch-update/preview"),
        ("POST", "/model/batch-update"),
        ("POST", "/logical_model"),
        ("GET", "/logical_model/list"),
        ("GET", "/logical_model/public-name-registry"),
        ("GET", "/logical_model/{id}"),
        ("PUT", "/logical_model/{id}"),
        ("DELETE", "/logical_model/{id}"),
        ("GET", "/logical_model/{id}/availability"),
    ],
    PricingManagement => [
        ("POST", "/model/{id}/price-simulation"),
        ("POST", "/rate-card/price-simulation"),
        ("POST", "/rate-card"),
        ("GET", "/rate-card/list"),
        ("GET", "/rate-card/{id}"),
        ("POST", "/rate-card/{id}/version"),
        ("POST", "/rate-card/{id}/version/{version_id}/cancel"),
        ("POST", "/pricing-schedule"),
        ("POST", "/pricing-schedule/"),
        ("GET", "/pricing-schedule/list"),
        ("POST", "/pricing-schedule/preview"),
        ("GET", "/pricing-schedule/{id}"),
        ("PUT", "/pricing-schedule/{id}"),
        ("POST", "/pricing-schedule/{id}/version"),
        ("POST", "/pricing-schedule/{id}/version/{version_id}/cancel"),
        ("GET", "/pricing-adjustment/list"),
        ("POST", "/pricing-adjustment"),
        ("POST", "/pricing-adjustment/{id}/stop"),
        ("DELETE", "/pricing-adjustment/{id}"),
        ("GET", "/fx-rates/status"),
        ("GET", "/fx-rates/current"),
        ("GET", "/fx-rates/facts"),
        ("GET", "/fx-rates/facts/{id}"),
        ("POST", "/fx-rates/manual"),
        ("PUT", "/fx-rates/automatic-source"),
        ("POST", "/fx-rates/refresh"),
    ],
    RequestPatchManagement => [
        ("GET", "/provider/{provider_id}/request-patches"),
        ("POST", "/provider/{provider_id}/request-patches"),
        ("GET", "/provider/{provider_id}/request-patches/explain"),
        ("PUT", "/provider/{provider_id}/request-patches/{variant_id}"),
        ("DELETE", "/provider/{provider_id}/request-patches/{variant_id}"),
        ("GET", "/provider/{provider_id}/models/{model_id}/request-patches"),
        ("POST", "/provider/{provider_id}/models/{model_id}/request-patches"),
        ("GET", "/provider/{provider_id}/models/{model_id}/request-patches/explain"),
        ("PUT", "/provider/{provider_id}/models/{model_id}/request-patches/{variant_id}"),
        ("DELETE", "/provider/{provider_id}/models/{model_id}/request-patches/{variant_id}"),
    ],
    GroupManagement => [
        ("GET", "/user-groups"),
        ("POST", "/user-groups"),
        ("GET", "/user-groups/default"),
        ("PUT", "/user-groups/default"),
        ("GET", "/user-groups/users"),
        ("GET", "/user-groups/{group_id}"),
        ("PUT", "/user-groups/{group_id}"),
        ("DELETE", "/user-groups/{group_id}"),
        ("GET", "/user/{user_id}/groups"),
        ("PATCH", "/user/{user_id}/groups"),
    ],
    DiagnosticsExecute => [
        ("POST", "/provider/{provider_id}/diagnostics/plan"),
        ("POST", "/provider/{provider_id}/diagnostics/execute"),
    ],
    DiagnosticsSettingsRead => [
        ("GET", "/model-diagnostics/settings"),
    ],
    DiagnosticsSettingsWrite => [
        ("PUT", "/model-diagnostics/settings"),
    ],
    OperationsRead => [
        ("GET", "/provider/runtime/snapshot"),
        ("GET", "/request-evidence/runtime"),
        ("GET", "/request-artifacts/runtime"),
        ("GET", "/request-records"),
        ("GET", "/request-records/{request_id}"),
        ("GET", "/request-records/{request_id}/cost-facts"),
        ("GET", "/request-records/{request_id}/artifacts"),
        ("GET", "/request-records/{request_id}/artifacts/{artifact_kind}/content"),
        ("GET", "/request-records/{request_id}/diagnostics"),
        ("GET", "/statistics/context"),
        ("POST", "/statistics/options"),
        ("POST", "/statistics/resolve-range"),
        ("GET", "/statistics/overview"),
        ("POST", "/statistics/today"),
        ("POST", "/statistics/lifetime"),
        ("POST", "/statistics/current"),
        ("POST", "/statistics/previous"),
        ("POST", "/statistics/models"),
        ("POST", "/statistics/analysis"),
        ("GET", "/system/dashboard"),
        ("GET", "/system/overview"),
        ("GET", "/system/today_record_stats"),
    ],
    OperationAuditRead => [
        ("GET", "/operation-records"),
        ("GET", "/operation-records/options"),
        ("GET", "/operation-records/{id}"),
    ],
    UserManagement => [
        ("GET", "/user"),
        ("GET", "/user/"),
        ("POST", "/user"),
        ("POST", "/user/"),
        ("GET", "/user/defaults"),
        ("GET", "/user/{user_id}"),
        ("PUT", "/user/{user_id}"),
        ("POST", "/user/{user_id}/password/reset"),
        ("GET", "/user/{user_id}/keys"),
        ("POST", "/user/{user_id}/keys"),
        ("GET", "/user/{user_id}/keys/{key_id}"),
        ("PUT", "/user/{user_id}/keys/{key_id}"),
        ("POST", "/user/{user_id}/keys/{key_id}/rotate"),
        ("POST", "/user/{user_id}/keys/{key_id}/secret"),
        ("POST", "/user/{user_id}/keys/{key_id}/reveal"),
        ("POST", "/user/{user_id}/keys/{key_id}/revoke"),
    ],
    UserRoleChange => [
        ("POST", "/user/{user_id}/role"),
    ],
    UserTotpClear => [
        ("POST", "/user/{user_id}/totp/clear"),
    ],
    WalletManagement => [
        ("GET", "/user/{user_id}/wallet"),
        ("POST", "/user/{user_id}/wallet/adjustments"),
        ("GET", "/user/{user_id}/plan"),
        ("PUT", "/user/{user_id}/plan"),
        ("POST", "/user/{user_id}/plan/disable"),
        ("POST", "/user/{user_id}/plan/enable"),
    ],
    KeyPolicyManagement => [
        ("GET", "/user-key-policy"),
        ("PUT", "/user-key-policy"),
    ],
    SystemGovernance => [
        ("GET", "/performance-logs/status"),
        ("POST", "/performance-logs/export"),
        ("GET", "/portable-config/status"),
        ("POST", "/portable-config/inspect"),
        ("POST", "/portable-config/export"),
        ("POST", "/portable-config/import/preview"),
        ("POST", "/portable-config/import/apply"),
    ],
}

fn same_matched_route(left: &str, right: &str) -> bool {
    fn single_parameter(segment: &str) -> bool {
        segment.starts_with('{')
            && segment.ends_with('}')
            && segment.len() > 2
            && !segment.contains('*')
    }
    let mut left = left.split('/');
    let mut right = right.split('/');
    loop {
        match (left.next(), right.next()) {
            (None, None) => return true,
            (Some(a), Some(b)) if a == b || (single_parameter(a) && single_parameter(b)) => {}
            _ => return false,
        }
    }
}

/// New or unclassified routes remain sole-admin operations. HEAD follows the
/// GET permission because Axum serves it through the same read handler.
pub(crate) fn operation(method: &Method, matched_path: Option<&str>) -> UserOperation {
    let Some(path) = matched_path.and_then(|path| path.strip_prefix("/api/admin")) else {
        return UserOperation::SystemGovernance;
    };
    let method = if *method == Method::HEAD {
        "GET"
    } else {
        method.as_str()
    };
    MANAGEMENT_ROUTES
        .iter()
        .find(|entry| entry.method == method && same_matched_route(entry.path, path))
        .map_or(UserOperation::SystemGovernance, |entry| entry.operation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::user::UserRole;

    #[tokio::test]
    async fn retired_notification_routes_do_not_match_any_handler() {
        use axum::{
            body::Body,
            http::{Request, StatusCode},
        };
        use tower::ServiceExt;
        let db =
            cyder_database::TestDatabase::new_sqlite_default("retired-operations-routes.sqlite")
                .await;
        let app = std::sync::Arc::new(
            crate::service::bootstrap::TestAppStateBuilder::new(db)
                .build()
                .await,
        );
        let resolver = std::sync::Arc::new(
            crate::ingress::client_identity::ClientIdentityResolver::new(
                &crate::config::ClientIdentityConfig::default(),
            ),
        );
        let router =
            crate::controller::create_application_router(std::sync::Arc::clone(&app), resolver)
                .with_state(std::sync::Arc::clone(&app));
        for (method, route) in [
            ("GET", "/operations/settings"),
            ("PUT", "/operations/settings"),
            ("POST", "/operations/settings/test"),
            ("GET", "/operations/events"),
            ("GET", "/operations/events/1"),
            ("POST", "/operations/events/1/silence"),
            ("POST", "/operations/events/1/unsilence"),
            ("POST", "/operations/events/1/resend"),
            ("GET", "/operations/deliveries"),
            ("GET", "/operations/deliveries/1"),
        ] {
            assert!(
                !MANAGEMENT_ROUTES
                    .iter()
                    .any(|entry| same_matched_route(entry.path, route))
            );
            let response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(format!("/api/admin{route}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {route}");
        }
        app.shutdown_persistence().await;
    }

    #[test]
    fn openapi_operation_permissions_and_member_selector_are_closed() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/openapi");
        let mut checked = 0;
        for entry in std::fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "yaml") {
                continue;
            }
            let doc: serde_yaml::Value =
                serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(doc["openapi"].as_str(), Some("3.1.0"), "{}", path.display());
            let Some(paths) = doc["paths"].as_mapping() else {
                panic!("paths in {}", path.display());
            };
            for (route, operations) in paths {
                let route = route.as_str().unwrap();
                if !route.starts_with("/api/admin/") {
                    continue;
                }
                for (method, command) in operations.as_mapping().unwrap() {
                    let method = method.as_str().unwrap().to_ascii_uppercase();
                    if !["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD"].contains(&method.as_str())
                    {
                        continue;
                    }
                    assert!(
                        MANAGEMENT_ROUTES.iter().any(|entry| {
                            entry.method == method
                                && same_matched_route(
                                    entry.path,
                                    route.strip_prefix("/api/admin").unwrap(),
                                )
                        }),
                        "unclassified documented operation: {method} {route}"
                    );
                    let roles = command
                        .get("x-cyder-roles")
                        .unwrap_or(&doc["x-cyder-roles"])
                        .as_sequence()
                        .unwrap_or_else(|| {
                            panic!("roles missing: {} {method} {route}", path.display())
                        });
                    let expected_manager =
                        roles.iter().any(|role| role.as_str() == Some("manager"));
                    let expected_admin = roles.iter().any(|role| role.as_str() == Some("admin"));
                    let permission =
                        operation(&Method::from_bytes(method.as_bytes()).unwrap(), Some(route));
                    assert_eq!(
                        UserRole::Manager.allows(permission),
                        expected_manager,
                        "{method} {route}"
                    );
                    assert_eq!(
                        UserRole::Admin.allows(permission),
                        expected_admin,
                        "{method} {route}"
                    );
                    assert!(!UserRole::User.allows(permission), "{method} {route}");
                    checked += 1;
                }
            }
        }
        assert!(
            checked > 100,
            "management contract must have nonzero broad coverage"
        );
        let doc: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/manager-user-group.openapi.yaml"
        ))
        .unwrap();
        let schema = &doc["components"]["schemas"]["GroupUserOption"];
        assert_eq!(schema["additionalProperties"].as_bool(), Some(false));
        let fields = schema["properties"]
            .as_mapping()
            .unwrap()
            .keys()
            .map(|key| key.as_str().unwrap())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            fields,
            [
                "user_id",
                "username",
                "nickname",
                "is_enabled",
                "role",
                "group_ids"
            ]
            .into_iter()
            .collect()
        );
    }

    #[test]
    fn group_openapi_local_references_and_patch_body_are_complete() {
        let doc: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/manager-user-group.openapi.yaml"
        ))
        .unwrap();
        fn walk(value: &serde_yaml::Value, root: &serde_yaml::Value) {
            match value {
                serde_yaml::Value::Mapping(map) => {
                    if let Some(reference) = map
                        .get(serde_yaml::Value::String("$ref".into()))
                        .and_then(serde_yaml::Value::as_str)
                    {
                        if let Some(pointer) = reference.strip_prefix("#/") {
                            let mut resolved = root;
                            for name in pointer.split('/') {
                                resolved = resolved.get(name).unwrap_or_else(|| {
                                    panic!("missing OpenAPI reference: {reference}")
                                });
                            }
                        }
                    }
                    for child in map.values() {
                        walk(child, root);
                    }
                }
                serde_yaml::Value::Sequence(values) => {
                    for child in values {
                        walk(child, root);
                    }
                }
                _ => {}
            }
        }
        walk(&doc, &doc);
        assert_eq!(
            doc["components"]["schemas"]["PatchMembers"]["required"],
            serde_yaml::to_value(["add_group_ids", "remove_group_ids"]).unwrap()
        );
        assert!(doc["components"]["schemas"].get("ReplaceMembers").is_none());
        assert_eq!(
            doc["components"]["schemas"]["Membership"]["required"],
            serde_yaml::to_value(["user_id", "group_ids"]).unwrap()
        );
    }
    #[test]
    fn memberships_allow_patch_and_close_the_retired_put() {
        assert_eq!(
            operation(&Method::PATCH, Some("/api/admin/user/{user_id}/groups")),
            UserOperation::GroupManagement
        );
        let retired = operation(&Method::PUT, Some("/api/admin/user/{user_id}/groups"));
        assert_ne!(retired, UserOperation::GroupManagement);
        assert!(!UserRole::Manager.allows(retired));
        assert!(
            !MANAGEMENT_ROUTES
                .iter()
                .any(|entry| entry.method == "PUT" && entry.path == "/user/{user_id}/groups")
        );
        assert!(UserRole::Manager.allows(UserOperation::GroupManagement));
        assert!(!UserRole::User.allows(UserOperation::GroupManagement));
    }
    #[test]
    fn patch_crud_and_explain_have_closed_admin_and_manager_permissions() {
        for root in [
            "/api/admin/provider/{provider_id}/request-patches",
            "/api/admin/provider/{provider_id}/models/{model_id}/request-patches",
        ] {
            for (method, path) in [
                (Method::GET, root.to_owned()),
                (Method::POST, root.to_owned()),
                (Method::PUT, format!("{root}/{{variant_id}}")),
                (Method::DELETE, format!("{root}/{{variant_id}}")),
                (Method::GET, format!("{root}/explain")),
            ] {
                let allowed = operation(&method, Some(&path));
                assert_eq!(allowed, UserOperation::RequestPatchManagement);
                assert!(UserRole::Admin.allows(allowed));
                assert!(UserRole::Manager.allows(allowed));
                assert!(!UserRole::User.allows(allowed));
            }
            for retired in ["preview", "apply"] {
                let path = format!("{root}/{retired}");
                assert!(!UserRole::Manager.allows(operation(&Method::POST, Some(&path))));
                assert!(
                    !MANAGEMENT_ROUTES
                        .iter()
                        .any(|route| format!("/api/admin{}", route.path) == path)
                );
            }
        }
    }
    #[test]
    fn mixed_routes_and_unclassified_operations_have_independent_permissions() {
        assert_eq!(
            operation(&Method::GET, Some("/api/admin/user/{id}/groups")),
            UserOperation::GroupManagement
        );
        assert_eq!(
            operation(&Method::GET, Some("/api/admin/user/{id}")),
            UserOperation::UserManagement
        );
        assert_eq!(
            operation(&Method::GET, Some("/api/admin/model-diagnostics/settings")),
            UserOperation::DiagnosticsSettingsRead
        );
        assert_eq!(
            operation(&Method::PUT, Some("/api/admin/model-diagnostics/settings")),
            UserOperation::DiagnosticsSettingsWrite
        );
        for path in [
            "/api/admin/provider/{id}/new-operation",
            "/api/admin/user/{id}/wallet",
            "/api/admin/provider/{id}/request-patches/preview/extra",
        ] {
            assert!(!UserRole::Manager.allows(operation(&Method::POST, Some(path))));
        }
        assert!(
            !UserRole::Manager.allows(operation(&Method::GET, Some("/api/admin/provider/{*rest}")))
        );
        assert!(
            !UserRole::Manager.allows(operation(&Method::PATCH, Some("/api/admin/provider/{id}")))
        );
        assert_eq!(
            operation(&Method::GET, None),
            UserOperation::SystemGovernance
        );
        assert_eq!(
            operation(&Method::GET, Some("/ai/manager/api/provider/list")),
            UserOperation::SystemGovernance
        );
        for entry in MANAGEMENT_ROUTES {
            assert!(UserRole::Admin.allows(entry.operation));
            assert!(!UserRole::User.allows(entry.operation));
            assert_eq!(
                operation(
                    &Method::from_bytes(entry.method.as_bytes()).unwrap(),
                    Some(&format!("/api/admin{}", entry.path))
                ),
                entry.operation
            );
        }
        let unique = MANAGEMENT_ROUTES
            .iter()
            .map(|e| (e.method, e.path))
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(unique.len(), MANAGEMENT_ROUTES.len());
    }
}
