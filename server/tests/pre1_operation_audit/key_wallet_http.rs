use super::*;
use diesel::{Connection, RunQueryDsl, connection::SimpleConnection};

fn execute(url: &str, sql: &str) {
    diesel::SqliteConnection::establish(url)
        .unwrap()
        .batch_execute(sql)
        .unwrap();
}
fn count(url: &str, table: &str, filter: &str) -> i64 {
    #[derive(diesel::QueryableByName)]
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
async fn call(router: &Router, token: &str, method: Method, path: &str, body: Value) -> Value {
    let (status, result) = send(router, request(method, path, Some(token), Some(body))).await;
    assert_eq!(status, StatusCode::OK, "{path}: {result}");
    result["data"].clone()
}
async fn key_command(
    router: &Router,
    admin: &str,
    method: Method,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    let ticket = approval(router, admin, ADMIN_PASSWORD, "secret_governance").await;
    let mut req = request(method, path, Some(admin), Some(body));
    req.headers_mut()
        .insert("x-cyder-approval", ticket.parse().unwrap());
    send(router, req).await
}
async fn proxy_directory(router: &Router, credential: &str) -> StatusCode {
    router
        .clone()
        .oneshot(request(Method::GET, "/ai/models", Some(credential), None))
        .await
        .unwrap()
        .status()
}

pub(super) async fn contract(
    router: &Router,
    state: &Arc<AppState>,
    _database: &Arc<DatabaseRuntime>,
    url: &str,
    admin: &str,
    manager: &str,
    ordinary: &str,
) {
    let mut create = json!({"username":"key_wallet_http_owner","nickname":"private-key-wallet-name","currency_code":"USD","opening_balance_micros":0});
    create["approval_ticket"] = json!(approval(router, admin, ADMIN_PASSWORD, "user_create").await);
    let created = call(router, admin, Method::POST, "/api/admin/user", create).await;
    let uid = created["user"]["id"].as_i64().unwrap();
    let account = created["user"]["wallet"]["account_id"].as_i64().unwrap();
    let root = format!("/api/admin/user/{uid}");
    let key_path = format!("{root}/keys");
    let key_body = json!({"name":"private-key-name","description":"private-key-description","is_enabled":true,"expires_at":null});
    for token in [manager, ordinary] {
        assert_eq!(
            send(
                router,
                request(Method::POST, &key_path, Some(token), Some(key_body.clone()))
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            send(
                router,
                request(
                    Method::POST,
                    &format!("{root}/wallet/adjustments"),
                    Some(token),
                    Some(json!({}))
                )
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            send(
                router,
                request(
                    Method::PUT,
                    "/api/admin/user-key-policy",
                    Some(token),
                    Some(json!({"expected_revision":0,"max_keys_per_user":5}))
                )
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        send(
            router,
            request(Method::POST, &key_path, Some(admin), Some(key_body.clone()))
        )
        .await
        .0,
        StatusCode::FORBIDDEN,
        "secondary approval remains mandatory"
    );
    let mut forged = key_body.clone();
    forged["source"] = json!("personal");
    assert_eq!(
        key_command(router, admin, Method::POST, &key_path, forged)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    execute(
        url,
        "CREATE TRIGGER key_wallet_audit_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.sequence=0 BEGIN SELECT RAISE(ABORT,'controlled audit failure'); END;",
    );
    let rejected = key_command(router, admin, Method::POST, &key_path, key_body.clone()).await;
    assert_ne!(rejected.0, StatusCode::OK);
    assert!(rejected.1["data"]["api_key"].is_null());
    assert_eq!(count(url, "api_key", &format!("user_id={uid}")), 0);
    execute(url, "DROP TRIGGER key_wallet_audit_fault;");
    let (status, issued) =
        key_command(router, admin, Method::POST, &key_path, key_body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{issued}");
    let key = &issued["data"]["key"];
    let kid = key["id"].as_i64().unwrap();
    let old = issued["data"]["api_key"].as_str().unwrap().to_owned();
    assert_eq!(proxy_directory(router, &old).await, StatusCode::OK);
    let path = format!("{key_path}/{kid}");
    let mut update = key_body.clone();
    update["expected_revision"] = json!(0);
    update["is_enabled"] = json!(false);
    assert_eq!(
        key_command(router, admin, Method::PUT, &path, update.clone())
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(proxy_directory(router, &old).await, StatusCode::FORBIDDEN);
    update["expected_revision"] = json!(1);
    update["is_enabled"] = json!(true);
    assert_eq!(
        key_command(router, admin, Method::PUT, &path, update)
            .await
            .0,
        StatusCode::OK
    );
    let (status, rotated) = key_command(
        router,
        admin,
        Method::POST,
        &format!("{path}/rotate"),
        json!({"expected_revision":2}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rotated}");
    let rotated_secret = rotated["data"]["api_key"].as_str().unwrap();
    assert_eq!(
        proxy_directory(router, &old).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        proxy_directory(router, rotated_secret).await,
        StatusCode::OK
    );
    let invalid = key_command(
        router,
        admin,
        Method::POST,
        &format!("{path}/secret"),
        json!({"expected_revision":3,"api_key":""}),
    )
    .await;
    assert_eq!(invalid.0, StatusCode::BAD_REQUEST);
    let failures = provider::records(url)
        .into_iter()
        .filter(|(root, stages)| root["kind"] == "USER_KEY_SECRET_REPLACE" && stages == &["FAILED"])
        .collect::<Vec<_>>();
    assert_eq!(
        failures.len(),
        1,
        "the whole owner captures a pre-writer failure exactly once"
    );
    assert_eq!(failures[0].0["target"]["requested_id"], kid);
    let replacement = "private-fixed-key-secret";
    let (status, replaced) = key_command(
        router,
        admin,
        Method::POST,
        &format!("{path}/secret"),
        json!({"expected_revision":3,"api_key":replacement}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replaced}");
    assert_eq!(
        proxy_directory(router, rotated_secret).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(proxy_directory(router, replacement).await, StatusCode::OK);
    assert_eq!(
        key_command(
            router,
            admin,
            Method::POST,
            &format!("{path}/revoke"),
            json!({"expected_revision":4})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        proxy_directory(router, replacement).await,
        StatusCode::UNAUTHORIZED
    );
    // Each role uses its session-bound personal writer without global records.
    let before_personal = provider::records(url).len();
    for token in [admin, manager, ordinary] {
        let personal = call(
            router,
            token,
            Method::POST,
            "/api/me/keys",
            json!({"name":"private-personal-key"}),
        )
        .await;
        let id = personal["key"]["id"].as_i64().unwrap();
        let own_path = format!("/api/me/keys/{id}");
        let own_secret = personal["api_key"].as_str().unwrap();
        let rotated = call(
            router,
            token,
            Method::POST,
            &format!("{own_path}/rotate"),
            json!({"expected_revision":0}),
        )
        .await;
        assert_eq!(
            proxy_directory(router, own_secret).await,
            StatusCode::UNAUTHORIZED
        );
        call(
            router,
            token,
            Method::POST,
            &format!("{own_path}/revoke"),
            json!({"expected_revision":1}),
        )
        .await;
        assert_eq!(
            proxy_directory(router, rotated["api_key"].as_str().unwrap()).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            send(
                router,
                request(
                    Method::POST,
                    &format!("/api/me/keys/{kid}/rotate"),
                    Some(token),
                    Some(json!({"expected_revision":5}))
                )
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(provider::records(url).len(), before_personal);
    state.take_operation_actors_for_test();
    let policy = send(
        router,
        request(Method::GET, "/api/admin/user-key-policy", Some(admin), None),
    )
    .await
    .1["data"]
        .clone();
    let updated_policy = call(
        router,
        admin,
        Method::PUT,
        "/api/admin/user-key-policy",
        json!({"expected_revision":policy["revision"],"max_keys_per_user":policy["max_keys_per_user"].as_u64().unwrap()+1}),
    )
    .await;
    assert_eq!(
        updated_policy["revision"].as_u64().unwrap(),
        policy["revision"].as_u64().unwrap() + 1
    );
    let adjustment = json!({"operation_id":uuid::Uuid::new_v4().to_string(),"operation":"ADD","amount_micros":10,"reason":"private-wallet-reason"});
    let wallet_path = format!("{root}/wallet/adjustments");
    let committed = call(
        router,
        admin,
        Method::POST,
        &wallet_path,
        adjustment.clone(),
    )
    .await;
    assert_eq!(committed["created"], true);
    assert_eq!(committed["applied_delta_micros"], 10);
    let before_replay = provider::records(url).len();
    let replay = call(
        router,
        admin,
        Method::POST,
        &wallet_path,
        adjustment.clone(),
    )
    .await;
    assert_eq!(replay["created"], false);
    assert_eq!(provider::records(url).len(), before_replay);
    let mut zero = adjustment.clone();
    zero["operation_id"] = json!(uuid::Uuid::new_v4().to_string());
    zero["operation"] = json!("SET_TO");
    assert_eq!(
        call(router, admin, Method::POST, &wallet_path, zero).await["applied_delta_micros"],
        0
    );
    assert_eq!(
        count(
            url,
            "credit_transaction",
            &format!("credit_account_id={account} AND manager_operation_id IS NOT NULL")
        ),
        1
    );
    let plan_path = format!("{root}/plan");
    let plan_body = json!({"expected_revision":0,"plan":{"mode":"TOP_UP_TO","interval":"DAILY","grant_amount_micros":null,"target_amount_micros":100,"cap_amount_micros":null}});
    let plan = call(router, admin, Method::PUT, &plan_path, plan_body).await;
    assert_eq!(plan["enabled"], true);
    assert_eq!(
        count(
            url,
            "credit_transaction",
            &format!("credit_account_id={account} AND replenishment_cycle_id IS NOT NULL")
        ),
        1
    );
    call(
        router,
        admin,
        Method::POST,
        &format!("{plan_path}/disable"),
        json!({"expected_revision":plan["revision"]}),
    )
    .await;
    state.take_operation_actors_for_test();
    #[derive(diesel::QueryableByName)]
    struct PolicyRestore {
        #[diesel(sql_type=diesel::sql_types::Text)]
        value: String,
    }
    let restore_policy=diesel::sql_query(format!("SELECT 'INSERT INTO user_admission_policy(user_id,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at) VALUES(' || user_id || ',' || COALESCE(CAST(rate_limit_rpm AS TEXT),'NULL') || ',' || COALESCE(CAST(max_concurrent_requests AS TEXT),'NULL') || ',' || revision || ',' || created_at || ',' || updated_at || ')' AS value FROM user_admission_policy WHERE user_id={uid}"))
        .get_result::<PolicyRestore>(&mut diesel::SqliteConnection::establish(url).unwrap()).unwrap().value;
    // Real post-commit read/publication failure, changing only fixture metadata.
    execute(
        url,
        &format!(
            "CREATE TRIGGER wallet_saved_fault AFTER INSERT ON credit_adjustment_receipt WHEN NEW.credit_account_id={account} BEGIN DELETE FROM user_admission_policy WHERE user_id={uid}; END;"
        ),
    );
    let mut saved_adjustment = adjustment;
    saved_adjustment["operation_id"] = json!(uuid::Uuid::new_v4().to_string());
    let (status, saved) = send(
        router,
        request(
            Method::POST,
            &wallet_path,
            Some(admin),
            Some(saved_adjustment),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{saved}");
    assert_eq!(saved["code"], 1548);
    assert_eq!(saved["committed"], true);
    assert_eq!(saved["resource"]["user_id"], uid);
    assert_eq!(saved["resource"]["id"], account);
    execute(url, "DROP TRIGGER wallet_saved_fault;");
    execute(url, &restore_policy);
    let committed = provider::records(url)
        .into_iter()
        .filter(|(root, stages)| {
            root["kind"].as_str().is_some_and(|kind| {
                kind.starts_with("USER_KEY_")
                    || kind == "KEY_POLICY_UPDATE"
                    || kind == "USER_WALLET_ADJUST"
                    || kind.starts_with("USER_PLAN_")
            }) && stages.first().is_some_and(|stage| stage == "COMMITTED")
        })
        .collect::<Vec<_>>();
    for kind in [
        "USER_KEY_CREATE",
        "USER_KEY_UPDATE",
        "USER_KEY_ROTATE",
        "USER_KEY_SECRET_REPLACE",
        "USER_KEY_REVOKE",
        "KEY_POLICY_UPDATE",
        "USER_WALLET_ADJUST",
        "USER_PLAN_REPLACE",
        "USER_PLAN_DISABLE",
    ] {
        assert!(
            committed.iter().any(|(root, _)| root["kind"] == kind),
            "missing production {kind}"
        );
    }
    for (root, stages) in &committed {
        assert_eq!(stages.len(), 2);
        let body = root.to_string();
        for secret in [
            "private-key",
            "private-personal",
            "private-wallet",
            replacement,
            old.as_str(),
            rotated_secret,
        ] {
            assert!(!body.contains(secret));
        }
    }
    assert!(
        committed
            .iter()
            .any(|(root, stages)| root["kind"] == "USER_WALLET_ADJUST"
                && root["summary"]["amount_picos"] == 0
                && stages == &["COMMITTED", "RUNTIME_SYNCHRONIZED"])
    );
    assert!(
        committed
            .iter()
            .any(|(root, stages)| root["kind"] == "USER_WALLET_ADJUST"
                && stages == &["COMMITTED", "COMMITTED_SYNC_FAILED"])
    );
    state.take_operation_actors_for_test();
}
