use crate::{
    identity::approval,
    native_http::{application, request, send},
};
use axum::{
    Router,
    http::{Method, StatusCode},
};
use cyder_database::{
    runtime::DatabaseRuntime, terminal::TerminalStore, test_support::terminal as fixture,
    user::UserKeyRepository,
};
use cyder_domain::{
    cost::accounting::AccountingMode, enums::*, request_evidence::facts::FactId,
    usage::owners::NormalizedRequestUsage,
};
use serde_json::{Value, json};

#[test]
fn personal_statistics_presets_zero_wallet_and_ownership_use_real_http() {
    crate::native_http::run_child("statistics::statistics_child");
}
async fn call(
    router: &Router,
    method: Method,
    path: &str,
    access: &str,
    body: Option<Value>,
) -> Value {
    let (status, value, no_store) = send(router, request(method, path, Some(access), body)).await;
    assert_eq!(status, StatusCode::OK, "{path}: {value}");
    assert!(no_store);
    value["data"].clone()
}
async fn cancelled(database: &DatabaseRuntime, key_id: i64, at: i64) {
    let key = UserKeyRepository::get_by_id(database, key_id)
        .await
        .unwrap();
    let value = fixture::input(
        database.id_generator().generate_id(),
        AccountingMode::CostOnly,
        None,
    );
    let mut graph = value.terminal().input().clone();
    graph.artifacts.clear();
    let root = &mut graph.record;
    root.user_id = FactId::try_new(key.user_id).unwrap();
    root.api_key_id = Some(FactId::try_new(key.id).unwrap());
    root.api_key_credential_id = Some(FactId::try_new(key.credential_id).unwrap());
    root.provider_id = None;
    root.provider_version_id = None;
    root.provider_credential_id = None;
    root.model_id = None;
    root.model_version_id = None;
    root.api_id = None;
    root.status = RequestRecordStatus::Cancelled;
    root.upstream_outcome = UpstreamOutcome::NotDispatched;
    root.actual_response_mode = ActualResponseMode::NotFormed;
    root.visibility = ResponseVisibility::NotVisible;
    root.upstream_http_status = None;
    root.error_code = Some(ProxyErrorCode::ClientCancelledError);
    root.received_at = at;
    root.persisted_at = at + 1;
    root.total_duration_ms = 1;
    root.upstream_request_sent_after_ms = None;
    graph.data.first_response_body_after_ms = None;
    graph.data.first_token_after_ms = None;
    graph.data.detail_json =
        serde_json::from_value(json!({"terminal_stage":"PRE_DISPATCH"})).unwrap();
    TerminalStore::persist(
        database,
        fixture::rated_input(graph, NormalizedRequestUsage::default(), None),
    )
    .await
    .unwrap();
}
#[tokio::test]
#[ignore = "exact native HTTP child; independent CONFIG process"]
async fn statistics_child() {
    let (database, _state, router) = application().await;
    let (status, boot, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/bootstrap",
            None,
            Some(json!({"password":crate::native_http::password()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let admin = boot["data"]["access_token"].as_str().unwrap();
    let ticket = approval(&router, admin, "user_create").await;
    let foreign=call(&router,Method::POST,"/api/admin/user/",admin,
        Some(json!({"username":"stats_foreign","nickname":"Foreign","currency_code":"CNY","opening_balance_micros":0,"approval_ticket":ticket}))).await;
    let (status, login, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/login/password",
            None,
            Some(json!({"username":"stats_foreign","password":foreign["password"]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let other = login["data"]["access_token"].as_str().unwrap();
    let context = call(
        &router,
        Method::GET,
        "/api/me/statistics/context?kind=API_KEY",
        admin,
        None,
    )
    .await;
    assert_eq!(context["presets"].as_array().unwrap().len(), 6);
    assert!(context["options"]["total"].is_number());
    for preset in [
        "LAST_HOUR",
        "LAST_TWENTY_FOUR_HOURS",
        "TODAY",
        "YESTERDAY",
        "LAST_SEVEN_DAYS",
        "LAST_THIRTY_DAYS",
        "THIS_MONTH",
        "LAST_MONTH",
    ] {
        let resolved = call(
            &router,
            Method::POST,
            "/api/me/statistics/resolve",
            admin,
            Some(json!({"time":{"kind":"PRESET","preset":preset}})),
        )
        .await;
        assert_eq!(resolved["as_of_ms"].as_i64().unwrap() % 1000, 0);
    }
    let resolved = call(
        &router,
        Method::POST,
        "/api/me/statistics/resolve",
        admin,
        Some(json!({"time":{"kind":"PRESET","preset":"LAST_SEVEN_DAYS"}})),
    )
    .await;
    let anchor = resolved["as_of_ms"].as_i64().unwrap();
    let mut keys = Vec::new();
    for (index, token) in [admin, other].into_iter().enumerate() {
        let key = call(
            &router,
            Method::POST,
            "/api/me/keys",
            token,
            Some(json!({"name":"Statistics"})),
        )
        .await;
        let id = key["key"]["id"].as_i64().unwrap();
        keys.push(id);
        for offset in 0..=index {
            cancelled(&database, id, anchor - 1000 - offset as i64).await;
        }
    }
    for (index, token) in [admin, other].into_iter().enumerate() {
        let input = json!({"time":resolved["time"],"as_of_ms":anchor});
        let current = call(
            &router,
            Method::POST,
            "/api/me/statistics/current",
            token,
            Some(input.clone()),
        )
        .await;
        assert_eq!(current["requests"]["total"], (index + 1).to_string());
        assert_eq!(current["query_complete"], true);
        assert_eq!(current["summary"]["wallet"]["state"], "KNOWN");
        assert_eq!(current["summary"]["wallet"]["complete_debit_picos"], "0");
        let models = call(
            &router,
            Method::POST,
            "/api/me/statistics/models",
            token,
            Some(input.clone()),
        )
        .await;
        assert!(models["models"]["total"].is_number());
        let mut filter = input.clone();
        filter["filters"] = json!({"api_key_id":keys[1-index].to_string()});
        let foreign = call(
            &router,
            Method::POST,
            "/api/me/statistics/current",
            token,
            Some(filter),
        )
        .await;
        assert_eq!(foreign["requests"]["total"], "0");
        let mut bad = input;
        bad["future_dimension"] = json!(true);
        let (status, _, no_store) = send(
            &router,
            request(
                Method::POST,
                "/api/me/statistics/current",
                Some(token),
                Some(bad),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(no_store);
        for block in ["today", "lifetime"] {
            let value = call(
                &router,
                Method::GET,
                &format!("/api/me/statistics/{block}"),
                token,
                None,
            )
            .await;
            assert_eq!(value["query_complete"], true);
        }
    }
    let (status, _, no_store) = send(
        &router,
        request(
            Method::GET,
            "/api/me/statistics/today?user_id=1",
            Some(admin),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(no_store);
}
