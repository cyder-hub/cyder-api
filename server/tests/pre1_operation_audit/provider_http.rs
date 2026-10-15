use super::*;
use diesel::{Connection, QueryableByName, RunQueryDsl, sql_types::Text};

#[derive(QueryableByName)]
struct AuditRow {
    #[diesel(sql_type = Text)]
    root_payload: String,
    #[diesel(sql_type = Text)]
    phase: String,
}

pub(super) fn records(url: &str) -> Vec<(Value, Vec<String>)> {
    let mut conn = diesel::SqliteConnection::establish(url).unwrap();
    let rows = diesel::sql_query("SELECT a.root_payload,s.phase FROM operation_audit a JOIN operation_audit_stage s ON s.operation_id=a.id ORDER BY a.id,s.sequence")
        .load::<AuditRow>(&mut conn).unwrap();
    let mut result: Vec<(Value, Vec<String>)> = Vec::new();
    for row in rows {
        let root: Value = serde_json::from_str(&row.root_payload).unwrap();
        if result
            .last()
            .is_some_and(|(old, _)| old["id"] == root["id"])
        {
            result.last_mut().unwrap().1.push(row.phase);
        } else {
            result.push((root, vec![row.phase]));
        }
    }
    result
}

pub(super) fn create(key: &str) -> Value {
    let channel_config =
        cyder_domain::channel::ChannelConfig::Openai(cyder_domain::channel::KnownApiRootConfig {
            generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                cyder_domain::channel::ChannelType::Openai,
            ),
            base_url_override: None,
            use_proxy: false,
        });
    json!({"provider_key":key,"name":format!("private-provider-display-{key}"),"is_enabled":true,
        "credential_selection_mode":"QUEUE","channel_type":"OPENAI",
        "channel_config":channel_config})
}

fn committed_records(url: &str) -> Vec<(Value, Vec<String>)> {
    records(url)
        .into_iter()
        .filter(|(_, phases)| phases.first().is_some_and(|phase| phase == "COMMITTED"))
        .collect()
}

fn update(revision: i64, enabled: bool) -> Value {
    let mut value = create("unused");
    value.as_object_mut().unwrap().remove("provider_key");
    value["expected_revision"] = json!(revision);
    value["is_enabled"] = json!(enabled);
    value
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
    assert!(committed_records(url).is_empty());
    let mut forged = create("forged-input");
    forged["actor"] = json!({"user_id":manager_id,"role":"admin"});
    assert_eq!(
        send(
            router,
            request(
                Method::POST,
                "/api/admin/provider",
                Some(manager),
                Some(forged)
            )
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(
            router,
            request(
                Method::POST,
                "/api/admin/provider",
                Some(user),
                Some(create("forged-user"))
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert!(committed_records(url).is_empty());
    let (status, body) = send(
        router,
        request(
            Method::POST,
            "/api/admin/provider",
            Some(manager),
            Some(create("audited-provider")),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["data"]["id"].as_i64().unwrap();
    let path = format!("/api/admin/provider/{id}");
    let observed = committed_records(url);
    assert_eq!(observed.len(), 1);
    assert_eq!(observed[0].0["actor"]["identity"]["user_id"], manager_id);
    assert_eq!(observed[0].0["actor"]["role"], "manager");
    assert_eq!(observed[0].0["kind"], "PROVIDER_CREATE");
    assert_eq!(observed[0].1, ["COMMITTED", "RUNTIME_SYNCHRONIZED"]);
    let mut denied = request(Method::PUT, &path, Some(manager), Some(update(0, false)));
    denied.headers_mut().insert(
        "x-cyder-approval",
        uuid::Uuid::new_v4().to_string().parse().unwrap(),
    );
    assert_eq!(send(router, denied).await.0, StatusCode::FORBIDDEN);
    let denied = records(url)
        .into_iter()
        .filter(|(_, stages)| stages == &["DENIED"])
        .collect::<Vec<_>>();
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].0["kind"], "PROVIDER_UPDATE");
    assert_eq!(denied[0].0["target"]["requested_id"], id);
    assert_eq!(denied[0].0["summary"]["kind"], "ATTEMPT");
    assert_eq!(
        send(
            router,
            request(Method::PUT, &path, Some(manager), Some(update(0, false)))
        )
        .await
        .0,
        StatusCode::OK
    );
    let (status, body) = send(
        router,
        request(Method::PUT, &path, Some(manager), Some(update(0, true))),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        send(
            router,
            request(Method::PUT, &path, Some(manager), Some(update(1, false)))
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        committed_records(url).len(),
        2,
        "CAS conflict and NOOP do not invent a commit"
    );

    let failed = records(url)
        .into_iter()
        .filter(|(_, stages)| stages == &["FAILED"])
        .collect::<Vec<_>>();
    assert!(
        failed
            .iter()
            .any(|(root, _)| root["kind"] == "PROVIDER_CREATE"
                && root["target"]["kind"] == "UNRESOLVED"
                && root["summary"]["kind"] == "ATTEMPT")
    );
    assert!(
        failed
            .iter()
            .any(|(root, _)| root["kind"] == "PROVIDER_UPDATE"
                && root["target"]["requested_id"] == id)
    );
    let key_path = format!("{path}/credentials");
    let (status,body)=send(router,request(Method::POST,&key_path,Some(manager),Some(json!({"api_key":"sk-fixture-audit-http-secret-never-record","description":"private credential description"})))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let key_id = body["data"]["id"].as_i64().unwrap();
    let key_item = format!("{key_path}/{key_id}");
    let (status,updated)=send(router,request(Method::PUT,&key_item,Some(manager),Some(json!({"expected_revision":body["data"]["revision"],"is_enabled":false,"description":"changed private credential description"})))).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(
        send(
            router,
            request(
                Method::DELETE,
                &key_item,
                Some(manager),
                Some(json!({"expected_revision":updated["data"]["revision"]}))
            )
        )
        .await
        .0,
        StatusCode::OK
    );
    let mut balance = update(1, false);
    balance["balance_query_config"] = serde_json::to_value(
        cyder_domain::provider::balance::ProviderBalanceQueryConfig {
            url: "https://balance.example.test/private-secret?token=fixture".into(),
            auth_type: cyder_domain::provider::balance::ProviderBalanceAuthType::BearerApiKey,
            currency: cyder_domain::cost::rate_card::CurrencyCode::parse("USD").unwrap(),
            use_proxy: false,
            expression: "num(\"/balance\")".into(),
        },
    )
    .unwrap();
    let (status, body) = send(
        router,
        request(Method::PUT, &path, Some(manager), Some(balance)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "retired balance configuration must be rejected: {body}"
    );
    let mut renamed = update(1, false);
    renamed["name"] = json!("private-provider-renamed");
    let (status, body) = send(
        router,
        request(Method::PUT, &path, Some(manager), Some(renamed)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["revision"], 2);
    let before = committed_records(url).len();
    // Controlled persistence failure precedes every successful business commit.
    let mut conn = diesel::SqliteConnection::establish(url).unwrap();
    diesel::sql_query("CREATE TRIGGER operation_http_fault BEFORE INSERT ON operation_audit_stage BEGIN SELECT RAISE(ABORT,'controlled operation audit failure'); END").execute(&mut conn).unwrap();
    let bootstrap = json!({"provider_key":"audited-bootstrap","name":"bootstrap private display","channel_type":"OPENAI","channel_config":create("unused")["channel_config"],"credential_selection_mode":"QUEUE","credential":"sk-bootstrap-http-secret-never-record","credential_description":"private bootstrap description"});
    for (method, route, payload) in [
        (
            Method::POST,
            "/api/admin/provider".into(),
            Some(create("rolled-back-provider")),
        ),
        (Method::PUT, path.clone(), Some(update(2, true))),
        (
            Method::POST,
            key_path.clone(),
            Some(json!({"api_key":"sk-second-http-secret-never-record","description":null})),
        ),
        (Method::DELETE, path.clone(), None),
        (
            Method::POST,
            "/api/admin/provider/bootstrap".into(),
            Some(bootstrap.clone()),
        ),
    ] {
        let (status, body) = send(router, request(method, &route, Some(manager), payload)).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{route}: {body}");
        assert_eq!(committed_records(url).len(), before);
    }
    assert_eq!(
        cyder_database::provider::ProviderRepository::get_by_id(database, id)
            .await
            .unwrap()
            .revision,
        2
    );
    assert!(
        cyder_database::provider::ProviderRepository::get_by_key(database, "rolled-back-provider")
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        cyder_database::provider::ProviderRepository::get_by_key(database, "audited-bootstrap")
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        cyder_database::provider::ProviderApiKeyRepository::list_summaries_by_provider_id(
            database, id
        )
        .await
        .unwrap()
        .is_empty()
    );
    diesel::sql_query("DROP TRIGGER operation_http_fault")
        .execute(&mut conn)
        .unwrap();
    let mut failed_bootstrap = bootstrap.clone();
    failed_bootstrap["provider_key"] = json!("committed-bootstrap-sync-failed");
    failed_bootstrap["name"] = json!("Bootstrap synchronization failure");
    let (status, body) = send(
        router,
        request(
            Method::POST,
            "/api/admin/provider/bootstrap",
            Some(manager),
            Some(bootstrap),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        committed_records(url).last().unwrap().0["kind"],
        "PROVIDER_BOOTSTRAP"
    );

    state.fail_operation_catalog_sync_once_for_test();
    let (status, body) = send(
        router,
        request(
            Method::POST,
            "/api/admin/provider/bootstrap",
            Some(manager),
            Some(failed_bootstrap),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["committed"], true);
    assert_eq!(body["resource"]["receipt"]["resource_kind"], "provider");
    let committed_bootstrap = committed_records(url);
    assert_eq!(
        committed_bootstrap.last().unwrap().0["kind"],
        "PROVIDER_BOOTSTRAP"
    );
    assert_eq!(
        committed_bootstrap.last().unwrap().1,
        ["COMMITTED", "COMMITTED_SYNC_FAILED"]
    );

    // A failed publication is an already committed mutation, never a rollback.
    state.fail_operation_catalog_sync_once_for_test();
    let (status, body) = send(
        router,
        request(
            Method::POST,
            "/api/admin/provider",
            Some(manager),
            Some(create("committed-sync-failed")),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["symbol"], "RUNTIME_SYNC_FAILED");
    assert_eq!(body["committed"], true);
    let committed_id = body["resource"]["receipt"]["resource_id"].as_i64().unwrap();
    assert!(
        cyder_database::provider::ProviderRepository::get_by_id(database, committed_id)
            .await
            .is_ok()
    );
    let committed = committed_records(url);
    let last = committed.last().unwrap();
    assert_eq!(last.0["target"]["id"], committed_id);
    assert_eq!(last.1, ["COMMITTED", "COMMITTED_SYNC_FAILED"]);
    assert_ne!(
        send(
            router,
            request(
                Method::POST,
                "/api/admin/provider",
                Some(manager),
                Some(create("committed-sync-failed"))
            )
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        committed_records(url).len(),
        committed.len(),
        "retry cannot duplicate creation"
    );

    // A failed supplementary stage cannot undo COMMITTED or manufacture a
    // cache failure when publication actually succeeded.
    diesel::sql_query("CREATE TRIGGER operation_http_followup_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.phase='RUNTIME_SYNCHRONIZED' BEGIN SELECT RAISE(ABORT,'controlled followup failure'); END").execute(&mut conn).unwrap();
    let (status, body) = send(
        router,
        request(Method::PUT, &path, Some(manager), Some(update(2, true))),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["revision"], 3);
    assert_eq!(committed_records(url).last().unwrap().1, ["COMMITTED"]);
    diesel::sql_query("DROP TRIGGER operation_http_followup_fault")
        .execute(&mut conn)
        .unwrap();
    assert_eq!(
        send(router, request(Method::DELETE, &path, Some(manager), None))
            .await
            .0,
        StatusCode::OK
    );
    let rows = committed_records(url);
    assert_eq!(rows.last().unwrap().0["kind"], "PROVIDER_DELETE");
    let payload = serde_json::to_string(&rows).unwrap();
    for forbidden in [
        "private-provider-display",
        "private credential",
        "private bootstrap",
        "sk-fixture",
        "sk-bootstrap",
        "balance.example",
        "token=",
        "ciphertext",
        "secret_hmac",
    ] {
        assert!(!payload.contains(forbidden), "{forbidden}");
    }
    let count = rows.len();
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
        committed_records(url).len(),
        count,
        "ordinary lists are not mutation records"
    );
    state.take_operation_actors_for_test();
}
