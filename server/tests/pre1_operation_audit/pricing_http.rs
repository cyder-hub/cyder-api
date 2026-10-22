use super::*;
use diesel::{Connection, connection::SimpleConnection};
fn execute(url: &str, sql: &str) {
    diesel::SqliteConnection::establish(url)
        .unwrap()
        .batch_execute(sql)
        .unwrap();
}

fn records(url: &str) -> Vec<(Value, Vec<String>)> {
    provider::records(url)
        .into_iter()
        .filter(|(root, _)| {
            root["kind"].as_str().is_some_and(|kind| {
                kind.starts_with("RATE_CARD_")
                    || kind.starts_with("PRICING_")
                    || kind.starts_with("FX_")
            })
        })
        .collect()
}
fn price() -> Value {
    json!({"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":"0","items":[{
        "selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":"123"},
        "charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]},"scheduled":null})
}
fn schedule() -> Value {
    json!({"timezone":"Asia/Shanghai","rules":[{"rule_key":"private-rule","name":"private-name","day_kind":"EVERY_DAY",
        "intervals":[{"start_minute":0,"end_minute":1440}]}],"include_dates":[],"exclude_dates":[]})
}
async fn call(router: &Router, manager: &str, method: Method, path: &str, payload: Value) -> Value {
    let (status, body) = send(router, request(method, path, Some(manager), Some(payload))).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body["data"].clone()
}
pub(super) async fn contract(
    router: &Router,
    state: &Arc<AppState>,
    _database: &Arc<DatabaseRuntime>,
    url: &str,
    manager_id: i64,
    manager: &str,
    user: &str,
) {
    assert!(records(url).is_empty());
    let now = chrono::Utc::now().timestamp_millis();
    let effective = now + 1000;
    let create = json!({"pricing_schema_version":5,"schedule_id":null,"name":"private-price-card","description":"private-description",
        "scene":"CONVERSATION","currency_code":"USD","effective_from":effective,"pricing":price()});
    assert_eq!(
        send(
            router,
            request(
                Method::POST,
                "/api/admin/rate-card",
                Some(user),
                Some(create.clone())
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let mut forged = create.clone();
    forged["actor"] = json!({"role":"admin","user_id":manager_id});
    assert_eq!(
        send(
            router,
            request(
                Method::POST,
                "/api/admin/rate-card",
                Some(manager),
                Some(forged)
            )
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    execute(
        url,
        "CREATE TRIGGER pricing_audit_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.sequence=0 BEGIN SELECT RAISE(ABORT,'controlled audit fault'); END;",
    );
    let rejected = send(
        router,
        request(
            Method::POST,
            "/api/admin/rate-card",
            Some(manager),
            Some(create.clone()),
        ),
    )
    .await;
    assert_eq!(
        rejected.0,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        rejected.1
    );
    execute(url, "DROP TRIGGER pricing_audit_fault;");
    let card = call(
        router,
        manager,
        Method::POST,
        "/api/admin/rate-card",
        create,
    )
    .await;
    let id = card["id"].as_i64().unwrap();
    assert_eq!(card["revision"], 0);
    tokio::time::sleep(std::time::Duration::from_millis(
        (effective - chrono::Utc::now().timestamp_millis() + 1).max(0) as u64,
    ))
    .await;
    let path = format!("/api/admin/rate-card/{id}/version");
    let publish = json!({"pricing_schema_version":5,"schedule_id":null,"expected_revision":0,"effective_from":effective+600_000,"pricing":price()});
    let updated = call(router, manager, Method::POST, &path, publish.clone()).await;
    assert_eq!(updated["revision"], 1);
    assert_ne!(
        send(
            router,
            request(Method::POST, &path, Some(manager), Some(publish))
        )
        .await
        .0,
        StatusCode::OK
    );
    let version = updated["versions"][1]["id"].as_i64().unwrap();
    let cancelled = call(
        router,
        manager,
        Method::POST,
        &format!("/api/admin/rate-card/{id}/version/{version}/cancel"),
        json!({"expected_revision":1,"cancellation_reason":"private-cancel-reason"}),
    )
    .await;
    assert_eq!(cancelled["revision"], 2);
    assert!(cancelled["versions"][1]["cancelled_at"].is_i64());
    assert_eq!(cancelled["versions"][0], card["versions"][0]);

    let effective = chrono::Utc::now().timestamp_millis() + 1000;
    let create = json!({"name":"private-schedule","description":null,
        "effective_from":effective,"payload":schedule()});
    let created = call(
        router,
        manager,
        Method::POST,
        "/api/admin/pricing-schedule/",
        create,
    )
    .await;
    let id = created["id"].as_i64().unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(
        (effective - chrono::Utc::now().timestamp_millis() + 1).max(0) as u64,
    ))
    .await;
    let updated = call(router, manager, Method::PUT, &format!("/api/admin/pricing-schedule/{id}"),
        json!({"expected_revision":0,"name":"private-updated-name","description":null,"archive":false})).await;
    assert_eq!(updated["revision"], 1);
    let published = call(
        router,
        manager,
        Method::POST,
        &format!("/api/admin/pricing-schedule/{id}/version"),
        json!({"expected_revision":1,"effective_from":effective+600_000,"payload":schedule()}),
    )
    .await;
    assert_eq!(published["revision"], 2);
    let version = published["versions"][1]["id"].as_i64().unwrap();
    let cancelled = call(
        router,
        manager,
        Method::POST,
        &format!("/api/admin/pricing-schedule/{id}/version/{version}/cancel"),
        json!({"expected_revision":2,"reason":"private-cancel-reason"}),
    )
    .await;
    assert_eq!(cancelled["revision"], 3);
    assert_eq!(cancelled["versions"][0], created["versions"][0]);
    let before = records(url).len();
    call(
        router,
        manager,
        Method::POST,
        "/api/admin/pricing-schedule/preview",
        json!({"pricing_at":effective,"payload":schedule(),"version_id":null}),
    )
    .await;
    assert_eq!(records(url).len(), before);

    // Force a real post-commit schedule load failure in this isolated database.
    execute(
        url,
        "CREATE TRIGGER pricing_committed_fault AFTER INSERT ON operation_audit_stage WHEN NEW.sequence=0 AND EXISTS(SELECT 1 FROM operation_audit a WHERE a.id=NEW.operation_id AND a.operation_kind='PRICING_SCHEDULE_CREATE') BEGIN UPDATE pricing_schedule SET name=' ' WHERE id=(SELECT json_extract(root_payload,'$.target.id') FROM operation_audit WHERE id=NEW.operation_id); END;",
    );
    let (status, saved) = send(router, request(Method::POST, "/api/admin/pricing-schedule", Some(manager),
        Some(json!({"name":"private-saved-schedule","description":null,"effective_from":effective+600_000,"payload":schedule()})))).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{saved}");
    assert_eq!(saved["committed"], true);
    let saved_id = saved["resource"]["id"].as_i64().unwrap();
    execute(url, "DROP TRIGGER pricing_committed_fault;");
    execute(
        url,
        &format!("UPDATE pricing_schedule SET name='private-saved-schedule' WHERE id={saved_id};"),
    );
    let (status, read_back) = send(
        router,
        request(
            Method::GET,
            &format!("/api/admin/pricing-schedule/{saved_id}"),
            Some(manager),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{read_back}");
    assert_eq!(read_back["data"]["id"], saved_id);

    let provider = call(
        router,
        manager,
        Method::POST,
        "/api/admin/provider",
        provider::create("audit-pricing-model-provider"),
    )
    .await;
    let model = call(router, manager, Method::POST, "/api/admin/model", json!({"provider_id":provider["id"],"public_name":"audit-pricing-model",
        "upstream_model_name":"private-upstream","is_enabled":true,"direct_access_enabled":true,"capabilities":["CONVERSATION"],
        "default_image_tool_model_id":null,"billing_profiles":[{"scene":"CONVERSATION","accounting_mode":"COST_ONLY","rate_card_id":null}]})).await;
    let effective = chrono::Utc::now().timestamp_millis() + 1000;
    let adjustment = call(router, manager, Method::POST, "/api/admin/pricing-adjustment",
        json!({"model_id":model["id"],"name":"private-adjustment","description":null,"factor_ppm":0,"starts_at":effective,"ends_at":effective+300_000})).await;
    assert_eq!(adjustment["factor_ppm"], 0);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let stop_started = chrono::Utc::now().timestamp_millis();
    let stopped = call(
        router,
        manager,
        Method::POST,
        &format!(
            "/api/admin/pricing-adjustment/{}/stop",
            adjustment["id"].as_i64().unwrap()
        ),
        json!({}),
    )
    .await;
    let stopped_at = stopped["stopped_at"].as_i64().unwrap();
    assert!((stop_started..=chrono::Utc::now().timestamp_millis()).contains(&stopped_at));
    let second = call(router, manager, Method::POST, "/api/admin/pricing-adjustment",
        json!({"model_id":model["id"],"name":"private-adjustment-second","description":null,"factor_ppm":500_000,"starts_at":effective+400_000,"ends_at":effective+500_000})).await;
    call(
        router,
        manager,
        Method::DELETE,
        &format!(
            "/api/admin/pricing-adjustment/{}",
            second["id"].as_i64().unwrap()
        ),
        Value::Null,
    )
    .await;

    let (_, status) = send(
        router,
        request(
            Method::GET,
            "/api/admin/fx-rates/status",
            Some(manager),
            None,
        ),
    )
    .await;
    let revision = status["data"]["revision"].as_i64().unwrap();
    let configured = call(
        router,
        manager,
        Method::PUT,
        "/api/admin/fx-rates/automatic-source",
        json!({"expected_revision":revision,"expected_fact_id":status["data"]["current_fact_id"],"enabled":false}),
    )
    .await;
    assert_eq!(configured["status"]["automatic_enabled"], false);
    let manual_input = json!({"expected_revision":configured["status"]["revision"],"expected_fact_id":configured["status"]["current_fact_id"],"rate_picos":"7000000000000","reason":"private-manual-reason"});
    let manual = call(
        router,
        manager,
        Method::POST,
        "/api/admin/fx-rates/manual",
        manual_input.clone(),
    )
    .await;
    assert_eq!(manual["created"], true);
    let before = records(url).len();
    assert_eq!(
        call(
            router,
            manager,
            Method::POST,
            "/api/admin/fx-rates/manual",
            manual_input
        )
        .await["created"],
        false
    );
    assert_eq!(records(url).len(), before);
    let revision = manual["status"]["revision"].as_i64().unwrap();
    call(
        router,
        manager,
        Method::PUT,
        "/api/admin/fx-rates/automatic-source",
        json!({"expected_revision":revision,"expected_fact_id":manual["status"]["current_fact_id"],"enabled":false}),
    )
    .await;
    assert_eq!(records(url).len(), before);
    for (root, phases) in records(url) {
        assert_eq!(root["actor"]["identity"]["user_id"], manager_id);
        assert_eq!(root["actor"]["role"], "manager");
        let encoded = root.to_string();
        assert!(!encoded.contains("private-") && !encoded.contains("Asia/Shanghai"));
        if phases.first().is_some_and(|phase| phase == "COMMITTED") {
            assert_eq!(phases.len(), 2);
            assert!(matches!(
                phases[1].as_str(),
                "RUNTIME_SYNCHRONIZED" | "COMMITTED_SYNC_FAILED"
            ));
        }
    }
    assert!(
        records(url)
            .iter()
            .any(|(root, phases)| root["target"]["id"] == saved_id
                && phases.last().unwrap() == "COMMITTED_SYNC_FAILED")
    );
    state.take_operation_actors_for_test();
}
