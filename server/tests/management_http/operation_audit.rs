use crate::{
    native_http::{application, request, send},
    patch::{account, command},
};
use axum::http::{Method, StatusCode};
use cyder_database::{
    operation_audit::OperationRecordRepository, test_support::SqliteFixtureConnection,
};
use cyder_domain::{
    channel::{ChannelConfig, ChannelType, GenerationApiPolicy, KnownApiRootConfig},
    operation_audit::records::*,
};
use diesel::{QueryableByName, sql_types::Text};
use serde_json::{Value, json};

#[test]
fn native_results_permissions_batch_counts_and_audit_failure_use_management_http() {
    crate::native_http::run_child("operation_audit::records_child");
}
#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    value: String,
}
fn fixture() -> SqliteFixtureConnection {
    let path = std::path::PathBuf::from(std::env::var_os("CYDER_DATA_DIR").unwrap())
        .join("db/test.sqlite");
    SqliteFixtureConnection::connect(path.to_str().unwrap()).unwrap()
}
fn rows(sql: &str) -> Vec<String> {
    fixture()
        .load::<Row>(sql)
        .unwrap()
        .into_iter()
        .map(|r| r.value)
        .collect()
}
fn config() -> Value {
    serde_json::to_value(ChannelConfig::Openai(KnownApiRootConfig {
        base_url_override: None,
        use_proxy: false,
        generation_api_policy: GenerationApiPolicy::initial(ChannelType::Openai),
    }))
    .unwrap()
}
#[tokio::test]
#[ignore = "exact native HTTP child; independent CONFIG process"]
async fn records_child() {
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
    let manager = account(&router, admin, "audit_manager", true).await;
    let user = account(&router, admin, "audit_user", false).await;
    for path in [
        "/api/admin/operation-records",
        "/api/admin/operation-records/options",
        "/api/admin/operation-records/1",
    ] {
        let (status, _, _) = send(&router, request(Method::GET, path, Some(&user), None)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let provider=command(&router,Method::POST,"/api/admin/provider",&manager,
        Some(json!({"name":"Audit","provider_key":"audit-http","channel_type":"OPENAI","channel_config":config()}))).await;
    let provider_id = provider["id"].as_i64().unwrap();
    let provider_path = format!("/api/admin/provider/{provider_id}");
    let update = |revision, name| {
        json!({"expected_revision":revision,"name":name,"is_enabled":true,
        "credential_selection_mode":"QUEUE","channel_type":"OPENAI","channel_config":config()})
    };
    let single_count = rows("SELECT CAST(count(*) AS TEXT) AS value FROM operation_audit");
    command(
        &router,
        Method::PUT,
        &provider_path,
        &manager,
        Some(update(0, "Audit")),
    )
    .await;
    assert_eq!(
        rows("SELECT CAST(count(*) AS TEXT) AS value FROM operation_audit"),
        single_count
    );
    command(
        &router,
        Method::POST,
        &format!("{provider_path}/credentials"),
        &manager,
        Some(json!({"api_key":"synthetic-audit-secret-canary","description":"Test"})),
    )
    .await;
    assert!(
        rows("SELECT detail_json AS value FROM operation_audit")
            .iter()
            .all(|value| !value.contains("synthetic-audit-secret-canary"))
    );
    let (status, _, _) = send(
        &router,
        request(
            Method::PUT,
            &provider_path,
            Some(&manager),
            Some(update(99, "Conflict")),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let failed = command(
        &router,
        Method::GET,
        "/api/admin/operation-records?kind=PROVIDER_UPDATE&result=FAILED",
        &manager,
        None,
    )
    .await;
    assert_eq!(failed["total"], 1);
    let mut models = Vec::new();
    for name in ["audit-one", "audit-two"] {
        let model=command(&router,Method::POST,"/api/admin/model",&manager,
            Some(json!({"provider_id":provider_id,"public_name":name,"upstream_model_name":name,
                "capabilities":["CONVERSATION"],"billing_profiles":[{"scene":"CONVERSATION","accounting_mode":"COST_ONLY","rate_card_id":null}]}))).await;
        models.push(model["id"].as_i64().unwrap());
    }
    command(&router,Method::POST,"/api/admin/model/batch-update",&manager,
        Some(json!({"kind":"MODEL_STATE","targets":[{"model_id":models[0],"expected_revision":0},{"model_id":models[1],"expected_revision":99}],"patch":{"is_enabled":false}}))).await;
    command(&router,Method::POST,"/api/admin/model/batch-update",&manager,
        Some(json!({"kind":"MODEL_STATE","targets":[{"model_id":models[0],"expected_revision":1}],"patch":{"is_enabled":false}}))).await;
    let batch = command(
        &router,
        Method::GET,
        "/api/admin/operation-records?kind=MODEL_BATCH_UPDATE",
        &manager,
        None,
    )
    .await;
    assert_eq!(batch["total"], 2);
    assert_eq!(batch["items"][0]["result"], "SUCCESS");
    assert_eq!(batch["items"][0]["batch_counts"]["noop"], 1);
    assert_eq!(batch["items"][1]["result"], "PARTIAL");
    assert_eq!(batch["items"][1]["batch_counts"]["modified"], 1);
    assert_eq!(batch["items"][1]["batch_counts"]["failed"], 1);
    for item in batch["items"].as_array().unwrap() {
        let detail = command(
            &router,
            Method::GET,
            &format!(
                "/api/admin/operation-records/{}",
                item["id"].as_str().unwrap()
            ),
            &manager,
            None,
        )
        .await;
        let detail = &detail["record"]["detail_json"];
        assert_eq!(detail.as_object().unwrap().len(), 1);
        for item in detail["content"]["items"].as_array().unwrap() {
            assert!(item["outcome"]["kind"].is_string());
            assert!(item["outcome"].get("outcome").is_none());
            assert!(item["outcome"].get("known_changes").is_none());
        }
    }
    let target = RecordTarget {
        kind: TargetKind::PhysicalModel,
        id: Some(EntityId::new(models[1]).unwrap()),
    };
    let target = base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        serde_json::to_vec(&target).unwrap(),
    );
    let selected = command(
        &router,
        Method::GET,
        &format!("/api/admin/operation-records?kind=MODEL_BATCH_UPDATE&target={target}"),
        &manager,
        None,
    )
    .await;
    assert_eq!(selected["total"], 1);
    assert_eq!(selected["items"][0]["result"], "PARTIAL");
    // A typed UNKNOWN fixture exercises HTTP reads without pretending to force an uncertain commit.
    let actor_id = rows("SELECT CAST(id AS TEXT) AS value FROM users WHERE role='admin'")[0]
        .parse()
        .unwrap();
    let unknown_id = database.id_generator().generate_id();
    let unknown = RecordContext {
        id: EntityId::new(unknown_id).unwrap(),
        occurred_at: chrono::Utc::now().timestamp_millis(),
        actor_user_id: EntityId::new(actor_id).unwrap(),
        operation_kind: OperationKind::ProviderUpdate,
        target: RecordTarget {
            kind: TargetKind::Provider,
            id: Some(EntityId::new(provider_id).unwrap()),
        },
    }
    .finish(SingleOutcome::Unknown {
        reason: UnknownReason::CommitUnconfirmed,
    })
    .unwrap()
    .unwrap();
    OperationRecordRepository::insert(&database, unknown)
        .await
        .unwrap();
    let unknown_path = format!("/api/admin/operation-records/{unknown_id}");
    let before = command(&router, Method::GET, &unknown_path, &manager, None).await;
    assert_eq!(
        before["record"]["detail_json"]["content"],
        json!({"kind":"UNKNOWN","reason":"COMMIT_UNCONFIRMED"})
    );
    let count = rows("SELECT CAST(count(*) AS TEXT) AS value FROM operation_audit");
    fixture().batch_execute("CREATE TRIGGER native_audit_write_failure BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic audit failure'); END;").unwrap();
    let updated = command(
        &router,
        Method::PUT,
        &provider_path,
        &manager,
        Some(update(0, "After audit failure")),
    )
    .await;
    assert_eq!(updated["revision"], 1);
    assert_eq!(
        rows("SELECT CAST(count(*) AS TEXT) AS value FROM operation_audit"),
        count
    );
    let after = command(&router, Method::GET, &unknown_path, &manager, None).await;
    assert_eq!(
        after["record"]["detail_json"],
        before["record"]["detail_json"]
    );
    let list = command(
        &router,
        Method::GET,
        "/api/admin/operation-records",
        &manager,
        None,
    )
    .await;
    assert!(
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| !matches!(
                row["operation_kind"].as_str(),
                Some("USER_CREATE" | "USER_ROLE_CHANGE")
            ))
    );
    let admin_list = command(
        &router,
        Method::GET,
        "/api/admin/operation-records?kind=USER_CREATE",
        admin,
        None,
    )
    .await;
    assert_eq!(admin_list["total"], 2);
}
