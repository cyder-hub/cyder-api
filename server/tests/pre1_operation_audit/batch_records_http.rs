use super::*;
use diesel::{QueryableByName, RunQueryDsl, connection::SimpleConnection, sql_types::Text};
#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    value: String,
}
fn execute(url: &str, sql: &str) {
    diesel::SqliteConnection::establish(url)
        .unwrap()
        .batch_execute(sql)
        .unwrap();
}
fn records(url: &str) -> Vec<Value> {
    diesel::sql_query("SELECT json_object('kind',operation_kind,'actor',CAST(actor_user_id AS TEXT),'target',CAST(target_id AS TEXT),'result',result,'detail',json(detail_json)) AS value FROM operation_audit ORDER BY id").load::<Row>(&mut diesel::SqliteConnection::establish(url).unwrap()).unwrap().into_iter().map(|row|{let value:Value=serde_json::from_str(&row.value).unwrap();cyder_domain::operation_audit::records::RecordDetail::decode(value["detail"].to_string().as_bytes()).unwrap();value}).collect()
}
async fn call(router: &Router, token: &str, path: &str, body: Value) -> Value {
    let (status, result) = send(router, request(Method::POST, path, Some(token), Some(body))).await;
    assert_eq!(status, StatusCode::OK, "{path}: {result}");
    result["data"].clone()
}
fn batch(targets: &[(i64, i64)], patch: Value) -> Value {
    json!({"kind":"MODEL_STATE","targets":targets.iter().map(|(id,rev)|json!({"model_id":id,"expected_revision":rev})).collect::<Vec<_>>(),"patch":patch})
}
pub(super) async fn contract(
    router: &Router,
    state: &Arc<AppState>,
    database: &Arc<DatabaseRuntime>,
    url: &str,
    manager_id: i64,
    manager: &str,
    user: &str,
) {
    let provider = call(
        router,
        manager,
        "/api/admin/provider",
        provider::create("selected-batch-provider"),
    )
    .await;
    let pid = provider["id"].as_i64().unwrap();
    let import = format!("/api/admin/provider/{pid}/models/import");
    execute(url, "DROP TRIGGER operation_http_log_fault;");
    assert!(records(url).is_empty());
    for path in [import.as_str(), "/api/admin/model/batch-update"] {
        assert_eq!(
            send(
                router,
                request(Method::POST, path, Some(user), Some(json!({})))
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
    for body in [
        json!({"kind":"MODEL_STATE","targets":[{"model_id":1,"expected_revision":0}],"patch":{"is_enabled":null}}),
        json!({"kind":"MODEL_STATE","targets":[{"model_id":0,"expected_revision":0}],"patch":{"is_enabled":false}}),
    ] {
        assert_eq!(
            send(
                router,
                request(
                    Method::POST,
                    "/api/admin/model/batch-update",
                    Some(manager),
                    Some(body)
                )
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    assert!(records(url).is_empty());
    let imported=call(router,manager,&import,json!({"expected_provider_revision":0,"upstream_ids":["HttpFirst","HttpFirst","HttpSecond","","bad\nname"]})).await;
    assert_eq!(imported["results"].as_array().unwrap().len(), 4);
    let first = imported["results"][0]["model_id"].as_i64().unwrap();
    let second = imported["results"][1]["model_id"].as_i64().unwrap();
    let rows = records(url);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "MODEL_IMPORT");
    assert_eq!(rows[0]["result"], "PARTIAL");
    assert_eq!(rows[0]["actor"], manager_id.to_string());
    assert_eq!(rows[0]["target"], pid.to_string());
    assert_eq!(
        rows[0]["detail"]["content"]["items"][0]["target"]["id"],
        first.to_string()
    );
    assert!(
        rows[0]["detail"]["content"]["items"][3]
            .get("unresolved_public_name")
            .is_none()
    );
    call(
        router,
        manager,
        &import,
        json!({"expected_provider_revision":0,"upstream_ids":["HttpFirst","HttpSecond"]}),
    )
    .await;
    let rows = records(url);
    assert_eq!(rows.len(), 2);
    let counts = cyder_domain::operation_audit::records::RecordDetail::decode(
        rows[1]["detail"].to_string().as_bytes(),
    )
    .unwrap()
    .batch_counts()
    .unwrap();
    assert_eq!((counts.modified, counts.noop), (0, 2));
    assert_eq!(rows[1]["result"], "SUCCESS");
    let old = cyder_database::catalog_v2::CatalogV2Repository::get_model(database, first)
        .await
        .unwrap();
    let input = batch(&[(first, 0), (second, 99)], json!({"is_enabled":false}));
    call(
        router,
        manager,
        "/api/admin/model/batch-update/preview",
        input.clone(),
    )
    .await;
    assert_eq!(records(url).len(), 2);
    call(router, manager, "/api/admin/model/batch-update", input).await;
    let rows = records(url);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2]["result"], "PARTIAL");
    assert!(rows[2]["target"].is_null());
    let item = &rows[2]["detail"]["content"]["items"][0];
    assert_eq!(item["target"]["kind"], "PHYSICAL_MODEL");
    assert_eq!(item["target"]["id"], first.to_string());
    let saved = cyder_database::catalog_v2::CatalogV2Repository::get_model(database, first)
        .await
        .unwrap();
    assert_eq!(
        item["outcome"]["changes"]["versions"][0]["before"],
        old.current.id.to_string()
    );
    assert_eq!(
        item["outcome"]["changes"]["versions"][0]["after"],
        saved.current.id.to_string()
    );
    call(
        router,
        manager,
        "/api/admin/model/batch-update",
        batch(&[(first, 1)], json!({"is_enabled":false})),
    )
    .await;
    assert_eq!(records(url)[3]["result"], "SUCCESS");
    call(
        router,
        manager,
        "/api/admin/model/batch-update",
        batch(&[(first, 0)], json!({"is_enabled":true})),
    )
    .await;
    assert_eq!(records(url)[4]["result"], "FAILED");
    execute(
        url,
        &format!(
            "CREATE TRIGGER selected_batch_business_fault BEFORE INSERT ON model_version WHEN NEW.model_id={first} BEGIN SELECT RAISE(ABORT,'synthetic item failure'); END;"
        ),
    );
    call(
        router,
        manager,
        "/api/admin/model/batch-update",
        batch(
            &[(first, 1), (second, 0)],
            json!({"direct_access_enabled":false}),
        ),
    )
    .await;
    let rows = records(url);
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[5]["result"], "UNKNOWN");
    assert_eq!(
        rows[5]["detail"]["content"]["items"][1]["outcome"]["outcome"],
        "APPLIED"
    );
    assert!(
        cyder_database::catalog_v2::CatalogV2Repository::get_model(database, first)
            .await
            .unwrap()
            .current
            .direct_access_enabled
    );
    assert!(
        !cyder_database::catalog_v2::CatalogV2Repository::get_model(database, second)
            .await
            .unwrap()
            .current
            .direct_access_enabled
    );
    execute(
        url,
        "DROP TRIGGER selected_batch_business_fault; CREATE TRIGGER selected_batch_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic log failure'); END;",
    );
    let committed = call(
        router,
        manager,
        &import,
        json!({"expected_provider_revision":0,"upstream_ids":["StillCommits"]}),
    )
    .await;
    assert_eq!(committed["results"][0]["status"], "CREATED");
    assert_eq!(records(url).len(), 6);
    assert_eq!(
        cyder_database::catalog_v2::CatalogV2Repository::list_models(database, false)
            .await
            .unwrap()
            .len(),
        3
    );
    state.take_operation_actors_for_test();
}
