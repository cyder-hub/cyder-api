use super::*;

#[allow(dead_code)]
const PRIVATE_CANARY: &str = "R102_PRIVATE_TASK_CANARY";

#[test]
fn current_stat_routes_build() {
    let _ = routes();
}

#[test]
fn manager_overview_exposes_user_resources_without_key_counts() {
    let source = cyder_database::statistics::facts::FactManagementOverview {
        provider_count: 1,
        enabled_provider_count: 1,
        model_count: 2,
        enabled_model_count: 2,
        provider_credential_count: 4,
        enabled_provider_credential_count: 4,
        user_count: 3,
        enabled_user_count: 2,
    };
    let overview = dashboard::ManagerSystemOverview::from_facts(source);
    let value = serde_json::to_value(overview).unwrap();
    assert_eq!(value["user_count"], 3);
    assert_eq!(value["enabled_user_count"], 2);
    assert!(value.get("api_key_count").is_none());
    assert!(value.get("enabled_api_key_count").is_none());
}
