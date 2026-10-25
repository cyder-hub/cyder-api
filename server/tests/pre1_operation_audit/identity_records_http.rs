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
async fn call(router: &Router, token: &str, method: Method, path: &str, body: Value) -> Value {
    let (status, result) = send(router, request(method, path, Some(token), Some(body))).await;
    assert_eq!(status, StatusCode::OK, "{path}: {result}");
    result["data"].clone()
}
async fn command(router: &Router, admin: &str, path: &str, scope: &str, mut body: Value) -> Value {
    body["approval_ticket"] = json!(approval(router, admin, ADMIN_PASSWORD, scope).await);
    call(router, admin, Method::POST, path, body).await
}
async fn secret_command(
    router: &Router,
    token: &str,
    password: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> axum::response::Response {
    let ticket = approval(router, token, password, "secret_governance").await;
    let mut req = request(method, path, Some(token), body);
    req.headers_mut()
        .insert("x-cyder-approval", ticket.parse().unwrap());
    router.clone().oneshot(req).await.unwrap()
}
pub(super) async fn contract(
    router: &Router,
    state: &Arc<AppState>,
    database: &Arc<DatabaseRuntime>,
    url: &str,
    admin_id: i64,
    admin: &str,
    manager: &str,
    user: &str,
) {
    let group = call(
        router,
        manager,
        Method::POST,
        "/api/admin/user-groups",
        json!({"name":"Selected identity default group","default_action":"ALLOW","rules":[]}),
    )
    .await;
    let gid = group["state"]["id"].as_i64().unwrap();
    let default = send(
        router,
        request(
            Method::GET,
            "/api/admin/user-groups/default",
            Some(manager),
            None,
        ),
    )
    .await
    .1["data"]
        .clone();
    call(
        router,
        manager,
        Method::PUT,
        "/api/admin/user-groups/default",
        json!({"expected_revision":default["revision"],"group_id":gid}),
    )
    .await;
    execute(url, "DROP TRIGGER operation_http_log_fault;");
    assert!(records(url).is_empty());
    let input = json!({"username":"selected_http_identity","nickname":"Owner","currency_code":"USD","opening_balance_micros":0});
    for token in [manager, user] {
        assert_eq!(
            send(
                router,
                request(
                    Method::POST,
                    "/api/admin/user",
                    Some(token),
                    Some(input.clone())
                )
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
    let created = command(router, admin, "/api/admin/user", "user_create", input).await;
    let uid = created["user"]["id"].as_i64().unwrap();
    let root = format!("/api/admin/user/{uid}");
    let rows = records(url);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "USER_CREATE");
    assert_eq!(rows[0]["actor"], admin_id.to_string());
    assert_eq!(rows[0]["target"], uid.to_string());
    assert_eq!(
        rows[0]["detail"]["content"]["changes"]["sets"][0],
        json!({"field":"USER_GROUPS","change":{"added":[gid.to_string()],"removed":[]}})
    );
    let updated=call(router,admin,Method::PUT,&root,json!({"expected_revision":0,"expected_policy_revision":1,"nickname":"Changed","is_enabled":true,"rate_limit_rpm":7,"max_concurrent_requests":2})).await;
    assert_eq!(updated["revision"], 1);
    let reset = command(
        router,
        admin,
        &format!("{root}/password/reset"),
        "user_password_reset",
        json!({"expected_credential_revision":1}),
    )
    .await;
    let password = reset["password"].as_str().unwrap().to_owned();
    let role = command(
        router,
        admin,
        &format!("{root}/role"),
        "user_role_change",
        json!({"expected_revision":1,"expected_credential_revision":2,"role":"manager"}),
    )
    .await;
    assert_eq!(role["changed"], true);
    command(
        router,
        admin,
        &format!("{root}/role"),
        "user_role_change",
        json!({"expected_revision":2,"expected_credential_revision":3,"role":"manager"}),
    )
    .await;
    assert_eq!(records(url).len(), 4);
    let key_path = format!("{root}/keys");
    let issued=secret_command(router,admin,ADMIN_PASSWORD,Method::POST,&key_path,Some(json!({"name":"Selected Key","description":"private key description","is_enabled":true,"expires_at":null}))).await;
    assert_eq!(issued.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(issued.into_body(), 1024 * 1024).await.unwrap()).unwrap();
    let kid = body["data"]["key"]["id"].as_i64().unwrap();
    let secret = body["data"]["api_key"].as_str().unwrap().to_owned();
    let key = format!("{key_path}/{kid}");
    let reveal = format!("{key}/reveal");
    assert_eq!(
        send(router, request(Method::POST, &reveal, Some(admin), None))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    for token in [manager, user] {
        assert_eq!(
            send(router, request(Method::POST, &reveal, Some(token), None))
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    let foreign = approval(router, manager, USER_PASSWORD, "secret_governance").await;
    let wrong = approval(router, admin, ADMIN_PASSWORD, "totp_manage").await;
    let expired = approval(router, admin, ADMIN_PASSWORD, "secret_governance").await;
    state.expire_operation_approval_for_test(uuid::Uuid::parse_str(&expired).unwrap());
    for ticket in [foreign, wrong, expired] {
        let mut req = request(Method::POST, &reveal, Some(admin), None);
        req.headers_mut()
            .insert("x-cyder-approval", ticket.parse().unwrap());
        assert_eq!(send(router, req).await.0, StatusCode::FORBIDDEN);
    }
    assert_eq!(records(url).len(), 5);
    let response = secret_command(router, admin, ADMIN_PASSWORD, Method::POST, &reveal, None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        records(url).len(),
        6,
        "record is complete before response consumption"
    );
    drop(response);
    let rotated = secret_command(
        router,
        admin,
        ADMIN_PASSWORD,
        Method::POST,
        &format!("{key}/rotate"),
        Some(json!({"expected_revision":0})),
    )
    .await;
    assert_eq!(rotated.status(), StatusCode::OK);
    drop(rotated);
    let revoked = secret_command(
        router,
        admin,
        ADMIN_PASSWORD,
        Method::POST,
        &format!("{key}/revoke"),
        Some(json!({"expected_revision":1})),
    )
    .await;
    assert_eq!(revoked.status(), StatusCode::OK);
    drop(revoked);
    assert_eq!(records(url).len(), 8);
    let adjustment = json!({"operation_id":uuid::Uuid::new_v4().to_string(),"operation":"ADD","amount_micros":10,"reason":"private financial note"});
    let wallet = format!("{root}/wallet/adjustments");
    assert_eq!(
        call(router, admin, Method::POST, &wallet, adjustment.clone()).await["created"],
        true
    );
    assert_eq!(
        call(router, admin, Method::POST, &wallet, adjustment).await["created"],
        false
    );
    assert_eq!(records(url).len(), 9);
    let plan=call(router,admin,Method::PUT,&format!("{root}/plan"),json!({"expected_revision":null,"initial_enabled":false,"plan":{"mode":"FIXED_GRANT","interval":"DAILY","grant_amount_micros":10}})).await;
    call(
        router,
        admin,
        Method::POST,
        &format!("{root}/plan/enable"),
        json!({"expected_revision":plan["revision"]}),
    )
    .await;
    assert_eq!(records(url).len(), 11);
    let policy = send(
        router,
        request(Method::GET, "/api/admin/user-key-policy", Some(admin), None),
    )
    .await
    .1["data"]
        .clone();
    call(
        router,
        admin,
        Method::PUT,
        "/api/admin/user-key-policy",
        json!({"expected_revision":policy["revision"],"max_keys_per_user":6}),
    )
    .await;
    assert_eq!(records(url).len(), 12);
    let fx = send(
        router,
        request(
            Method::GET,
            "/api/admin/fx-rates/status",
            Some(manager),
            None,
        ),
    )
    .await
    .1["data"]
        .clone();
    let fx=call(router,manager,Method::POST,"/api/admin/fx-rates/manual",json!({"expected_revision":fx["revision"],"expected_fact_id":fx["current_fact_id"],"rate_picos":"7000000000000","reason":"private financial note"})).await;
    call(router,manager,Method::PUT,"/api/admin/fx-rates/automatic-source",json!({"expected_revision":fx["status"]["revision"],"expected_fact_id":fx["status"]["current_fact_id"],"enabled":false})).await;
    assert_eq!(records(url).len(), 13);
    for token in [admin, manager, user] {
        let own = call(
            router,
            token,
            Method::POST,
            "/api/me/keys",
            json!({"name":"personal"}),
        )
        .await;
        let id = own["key"]["id"].as_i64().unwrap();
        call(
            router,
            token,
            Method::POST,
            &format!("/api/me/keys/{id}/rotate"),
            json!({"expected_revision":0}),
        )
        .await;
        call(
            router,
            token,
            Method::POST,
            &format!("/api/me/keys/{id}/revoke"),
            json!({"expected_revision":1}),
        )
        .await;
    }
    assert_eq!(
        records(url).len(),
        13,
        "all roles' personal Key commands are excluded"
    );
    let login = call(
        router,
        admin,
        Method::POST,
        "/api/auth/login/password",
        json!({"username":"selected_http_identity","password":password}),
    )
    .await;
    let access = login["access_token"].as_str().unwrap();
    let next = "personal selected HTTP password 12345";
    let ticket = approval(router, access, &password, "change_password").await;
    let changed = call(
        router,
        access,
        Method::POST,
        "/api/me/password",
        json!({"current_password":password,"new_password":next,"approval_ticket":ticket}),
    )
    .await;
    let access = changed["access_token"].as_str().unwrap();
    let ticket = approval(router, access, next, "totp_manage").await;
    let setup = call(
        router,
        access,
        Method::POST,
        "/api/auth/totp/enroll/start",
        json!({"approval_ticket":ticket}),
    )
    .await;
    let seed = setup["manual_secret"].as_str().unwrap();
    let code = cyder_domain::auth::generate_manager_totp_code(seed, chrono::Utc::now().timestamp())
        .unwrap();
    call(
        router,
        access,
        Method::POST,
        "/api/auth/totp/enroll/confirm",
        json!({"setup_challenge":setup["setup_challenge"],"totp_code":code.to_string()}),
    )
    .await;
    assert_eq!(
        records(url).len(),
        13,
        "personal password and TOTP enrollment are excluded"
    );
    let snapshot = cyder_database::user::UserRepository::get(database, uid)
        .await
        .unwrap();
    command(router,admin,&format!("{root}/totp/clear"),"user_totp_clear",json!({"expected_revision":snapshot.user.revision(),"expected_credential_revision":snapshot.credential_revision})).await;
    let rows = records(url);
    assert_eq!(rows.len(), 14);
    assert_eq!(rows[13]["kind"], "USER_TOTP_CLEAR");
    assert!(
        cyder_database::user_auth::UserTotpRepository::load_enabled(database, uid)
            .await
            .unwrap()
            .is_none()
    );
    let provider = call(
        router,
        manager,
        Method::POST,
        "/api/admin/provider",
        provider::create("selected-identity-provider"),
    )
    .await;
    let pid = provider["id"].as_i64().unwrap();
    let credential = call(
        router,
        manager,
        Method::POST,
        &format!("/api/admin/provider/{pid}/credentials"),
        json!({"api_key":"private selected upstream secret","description":"private upstream note"}),
    )
    .await;
    let cid = credential["id"].as_i64().unwrap();
    let provider_reveal = format!("/api/admin/provider/{pid}/credentials/{cid}/reveal");
    assert_eq!(
        send(
            router,
            request(Method::POST, &provider_reveal, Some(user), None)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let response = secret_command(
        router,
        manager,
        USER_PASSWORD,
        Method::POST,
        &provider_reveal,
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    drop(response);
    let rows = records(url);
    assert_eq!(rows.len(), 17);
    assert_eq!(rows[16]["kind"], "PROVIDER_CREDENTIAL_REVEAL");
    let rendered = serde_json::to_string(&rows).unwrap();
    for private in [
        password.as_str(),
        secret.as_str(),
        seed,
        next,
        "private financial note",
        "private key description",
        "private selected upstream secret",
        "private upstream note",
    ] {
        assert!(!rendered.contains(private));
    }
    execute(
        url,
        "CREATE TRIGGER selected_identity_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic log failure'); END;",
    );
    call(router,admin,Method::POST,&wallet,json!({"operation_id":uuid::Uuid::new_v4().to_string(),"operation":"ADD","amount_micros":2,"reason":"private financial note"})).await;
    assert_eq!(records(url).len(), 17);
    assert_eq!(
        cyder_database::credit_account::v2::WalletRepositoryV2::get(database, uid)
            .await
            .unwrap()
            .amounts()
            .available(),
        22_000_000
    );
    assert_eq!(
        provider::count(
            url,
            "user_group_member",
            &format!("user_id={uid} AND group_id={gid}")
        ),
        1
    );
    state.take_operation_actors_for_test();
}
