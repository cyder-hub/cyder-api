use super::*;
use diesel::{Connection, QueryableByName, RunQueryDsl};

pub(super) fn count(url: &str, table: &str, filter: &str) -> i64 {
    #[derive(QueryableByName)]
    struct Number {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        value: i64,
    }
    diesel::sql_query(format!(
        "SELECT COUNT(*) AS value FROM {table} WHERE {filter}"
    ))
    .get_result::<Number>(&mut diesel::SqliteConnection::establish(url).unwrap())
    .unwrap()
    .value
}
pub(super) fn assert_no_logs(url: &str) {
    assert_eq!(count(url, "operation_audit", "1=1"), 0);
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
    assert_no_logs(url);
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
    assert_no_logs(url);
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
    let original = cyder_database::provider::ProviderRepository::get_by_id(database, id)
        .await
        .unwrap();
    assert_eq!(original.revision, 0);
    assert_no_logs(url);
    let mut denied = request(Method::PUT, &path, Some(manager), Some(update(0, false)));
    denied.headers_mut().insert(
        "x-cyder-approval",
        uuid::Uuid::new_v4().to_string().parse().unwrap(),
    );
    assert_eq!(send(router, denied).await.0, StatusCode::FORBIDDEN);
    assert_no_logs(url);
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
        cyder_database::provider::ProviderRepository::get_by_id(database, id)
            .await
            .unwrap()
            .revision,
        1,
        "CAS and NOOP keep the actual revision"
    );
    assert_no_logs(url);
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
    assert_no_logs(url);
    // Controlled persistence failure precedes every successful business commit.
    let mut conn = diesel::SqliteConnection::establish(url).unwrap();
    diesel::sql_query("CREATE TRIGGER operation_http_version_fault BEFORE INSERT ON provider_version BEGIN SELECT RAISE(ABORT,'synthetic provider version failure'); END").execute(&mut conn).unwrap();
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
            "/api/admin/provider/bootstrap".into(),
            Some(bootstrap.clone()),
        ),
    ] {
        let (status, body) = send(router, request(method, &route, Some(manager), payload)).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{route}: {body}");
        assert_no_logs(url);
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
    diesel::sql_query("DROP TRIGGER operation_http_version_fault")
        .execute(&mut conn)
        .unwrap();
    for (table, event, method, route, payload) in [
        (
            "provider_credential",
            "INSERT",
            Method::POST,
            key_path.clone(),
            Some(json!({"api_key":"sk-second-http-secret-never-record","description":null})),
        ),
        ("provider", "UPDATE", Method::DELETE, path.clone(), None),
    ] {
        diesel::sql_query(format!("CREATE TRIGGER operation_http_business_fault BEFORE {event} ON {table} BEGIN SELECT RAISE(ABORT,'synthetic provider failure'); END")).execute(&mut conn).unwrap();
        let (status, body) = send(router, request(method, &route, Some(manager), payload)).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{route}: {body}");
        diesel::sql_query("DROP TRIGGER operation_http_business_fault")
            .execute(&mut conn)
            .unwrap();
        assert_eq!(
            cyder_database::provider::ProviderRepository::get_by_id(database, id)
                .await
                .unwrap()
                .revision,
            2
        );
        assert!(
            cyder_database::provider::ProviderApiKeyRepository::list_summaries_by_provider_id(
                database, id
            )
            .await
            .unwrap()
            .is_empty()
        );
    }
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
    let boot_id = body["data"]["provider"]["id"].as_i64().unwrap();
    assert!(
        cyder_database::provider::ProviderRepository::get_by_id(database, boot_id)
            .await
            .is_ok()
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
    let boot_receipt_id = body["resource"]["receipt"]["resource_id"].as_i64().unwrap();
    assert!(
        cyder_database::provider::ProviderRepository::get_by_id(database, boot_receipt_id)
            .await
            .is_ok()
    );
    assert_no_logs(url);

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
    let provider_count = count(url, "provider", "1=1");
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
        count(url, "provider", "1=1"),
        provider_count,
        "retry cannot duplicate creation"
    );
    // Log storage remains unavailable throughout a successful later update.
    let (status, body) = send(
        router,
        request(Method::PUT, &path, Some(manager), Some(update(2, true))),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["revision"], 3);
    assert_no_logs(url);
    assert_eq!(
        send(router, request(Method::DELETE, &path, Some(manager), None))
            .await
            .0,
        StatusCode::OK
    );
    assert!(
        cyder_database::provider::ProviderRepository::get_by_id(database, id)
            .await
            .is_err()
    );
    assert_no_logs(url);
    assert_eq!(
        send(
            router,
            request(Method::GET, "/api/admin/provider/list", Some(manager), None)
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_no_logs(url);
    state.take_operation_actors_for_test();
}
