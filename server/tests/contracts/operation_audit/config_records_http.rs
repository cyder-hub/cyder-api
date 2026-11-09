use super::*;
use diesel::{QueryableByName, RunQueryDsl, connection::SimpleConnection, sql_types::Text};
#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    value: String,
}
fn records(url: &str) -> Vec<Value> {
    diesel::sql_query("SELECT json_object('kind',operation_kind,'actor',CAST(actor_user_id AS TEXT),'result',result,'target',CAST(target_id AS TEXT),'detail',json(detail_json)) AS value FROM operation_audit ORDER BY id")
        .load::<Row>(&mut diesel::SqliteConnection::establish(url).unwrap()).unwrap().into_iter()
        .map(|row| {let value:Value=serde_json::from_str(&row.value).unwrap();cyder_domain::operation_audit::records::RecordDetail::decode(value["detail"].to_string().as_bytes()).unwrap();value}).collect()
}
async fn call(router: &Router, token: &str, method: Method, path: &str, body: Value) -> Value {
    let (status, response) = send(router, request(method, path, Some(token), Some(body))).await;
    assert_eq!(status, StatusCode::OK, "{path}: {response}");
    response["data"].clone()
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
    let mut connection = diesel::SqliteConnection::establish(url).unwrap();
    connection
        .batch_execute("DROP TRIGGER operation_http_log_fault;")
        .unwrap();
    assert!(records(url).is_empty());
    assert_eq!(
        send(
            router,
            request(
                Method::POST,
                "/api/admin/provider",
                Some(user),
                Some(provider::create("selected-denied"))
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert!(records(url).is_empty());
    let input = provider::create("selected-http-provider");
    let created = call(
        router,
        manager,
        Method::POST,
        "/api/admin/provider",
        input.clone(),
    )
    .await;
    let id = created["id"].as_i64().unwrap();
    let path = format!("/api/admin/provider/{id}");
    let rows = records(url);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "PROVIDER_CREATE");
    let initial = cyder_database::provider::ProviderRepository::get_by_id(database, id)
        .await
        .unwrap();
    assert_eq!(
        rows[0]["detail"]["content"]["changes"]["versions"][0]["after"],
        initial.current_version_id.to_string()
    );
    let mut update = input;
    update.as_object_mut().unwrap().remove("provider_key");
    update["expected_revision"] = json!(0);
    call(router, manager, Method::PUT, &path, update.clone()).await;
    assert_eq!(records(url).len(), 1);
    update["name"] = json!("Selected renamed root");
    call(router, manager, Method::PUT, &path, update.clone()).await;
    let rows = records(url);
    assert_eq!(rows.len(), 2);
    assert!(
        rows[1]["detail"]["content"]["changes"]
            .get("versions")
            .is_none()
    );
    assert_eq!(
        send(
            router,
            request(Method::PUT, &path, Some(manager), Some(update.clone()))
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let rows = records(url);
    assert_eq!(rows[2]["result"], "FAILED");
    assert_eq!(rows[2]["detail"]["content"]["reason"], "CONFLICT");
    call(router,manager,Method::POST,&format!("{path}/credentials"),json!({"api_key":"selected-http-credential-secret","description":"selected-http-private-description"})).await;
    let model=call(router,manager,Method::POST,"/api/admin/model",json!({"provider_id":id,"public_name":"SelectedHttpModel","upstream_model_name":"synthetic-upstream","capabilities":["CONVERSATION"],"billing_profiles":[]})).await;
    let mid = model["id"].as_i64().unwrap();
    let rows = records(url);
    assert_eq!(rows[4]["kind"], "MODEL_CREATE");
    assert_eq!(rows[4]["target"], mid.to_string());
    assert_eq!(
        rows[4]["detail"]["content"]["changes"]["versions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let group = call(
        router,
        manager,
        Method::POST,
        "/api/admin/user-groups",
        json!({"name":"Selected HTTP Group","default_action":"ALLOW","rules":[]}),
    )
    .await;
    let gid = group["state"]["id"].as_i64().unwrap();
    let (status, policy) = send(
        router,
        request(
            Method::GET,
            "/api/admin/user-groups/default",
            Some(manager),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    call(
        router,
        manager,
        Method::PUT,
        "/api/admin/user-groups/default",
        json!({"expected_revision":policy["data"]["revision"],"group_id":gid}),
    )
    .await;
    call(
        router,
        manager,
        Method::DELETE,
        &format!("/api/admin/user-groups/{gid}"),
        json!({"expected_revision":0}),
    )
    .await;
    let rows = records(url);
    assert_eq!(rows.len(), 8);
    assert_eq!(rows[7]["kind"], "USER_GROUP_DELETE");
    assert_eq!(
        rows[7]["detail"]["content"]["changes"]["fields"],
        json!([{"field":"DEFAULT_GROUP","change":{"before":gid.to_string(),"after":null}}])
    );
    assert!(
        rows.iter()
            .all(|row| row["actor"] == manager_id.to_string())
    );
    let rendered = serde_json::to_string(&rows).unwrap();
    for private in [
        "selected-http-credential-secret",
        "selected-http-private-description",
        "channel_config",
        "encrypted_secret",
        "synthetic-upstream",
    ] {
        assert!(!rendered.contains(private), "{private}");
    }
    assert_eq!(
        send(
            router,
            request(Method::GET, "/api/admin/provider/list", Some(manager), None)
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        records(url).len(),
        8,
        "ordinary reads do not append records"
    );
    connection.batch_execute("CREATE TRIGGER operation_http_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic log storage failure'); END;").unwrap();
    update["expected_revision"] = json!(1);
    update["is_enabled"] = json!(false);
    call(router, manager, Method::PUT, &path, update).await;
    let saved = cyder_database::provider::ProviderRepository::get_by_id(database, id)
        .await
        .unwrap();
    assert!(!saved.is_enabled);
    assert_eq!(saved.revision, 2);
    assert_eq!(
        records(url).len(),
        8,
        "record storage failure leaves the committed business result intact"
    );
    state.take_operation_actors_for_test();
}
