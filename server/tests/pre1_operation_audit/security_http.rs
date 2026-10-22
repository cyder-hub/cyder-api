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
                kind.starts_with("USER_")
                    || kind.starts_with("SELF_")
                    || kind == "DEFAULT_GROUP_SET"
            })
        })
        .collect()
}
async fn call(
    router: &Router,
    token: Option<&str>,
    method: Method,
    path: &str,
    body: Value,
) -> Value {
    let (status, result) = send(router, request(method, path, token, Some(body))).await;
    assert_eq!(status, StatusCode::OK, "{path}: {result}");
    result["data"].clone()
}
async fn command(router: &Router, admin: &str, path: &str, scope: &str, mut body: Value) -> Value {
    body["approval_ticket"] = json!(approval(router, admin, ADMIN_PASSWORD, scope).await);
    call(router, Some(admin), Method::POST, path, body).await
}
async fn me_password(router: &Router, token: &str, password: &str, next: &str) -> Value {
    let ticket = approval(router, token, password, "change_password").await;
    call(
        router,
        Some(token),
        Method::POST,
        "/api/me/password",
        json!({"current_password":password,"new_password":next,"approval_ticket":ticket}),
    )
    .await
}
fn code(secret: &str, next: bool) -> String {
    cyder_domain::auth::generate_manager_totp_code(
        secret,
        chrono::Utc::now().timestamp() + if next { 30 } else { 0 },
    )
    .unwrap()
    .to_string()
}
async fn totp_ticket(router: &Router, token: &str, scope: &str, secret: &str) -> String {
    call(
        router,
        Some(token),
        Method::POST,
        "/api/auth/reauth",
        json!({"scope":scope,"method":"totp","totp_code":code(secret,true)}),
    )
    .await["approval_ticket"]
        .as_str()
        .unwrap()
        .to_owned()
}
async fn setup(router: &Router, token: &str, operation: &str, ticket: &str) -> Value {
    call(
        router,
        Some(token),
        Method::POST,
        &format!("/api/auth/totp/{operation}/start"),
        json!({"approval_ticket":ticket}),
    )
    .await
}
async fn confirm(router: &Router, operation: &str, setup: &Value) -> Value {
    let secret = setup["manual_secret"].as_str().unwrap();
    call(
        router,
        None,
        Method::POST,
        &format!("/api/auth/{operation}/confirm"),
        json!({"setup_challenge":setup["setup_challenge"],"totp_code":code(secret,false)}),
    )
    .await
}

pub(super) async fn contract(
    router: &Router,
    state: &Arc<AppState>,
    database: &Arc<DatabaseRuntime>,
    url: &str,
    admin_id: i64,
    admin: &str,
    manager_id: i64,
    manager: &str,
    ordinary: &str,
) {
    let create = json!({"username":"audit_security_http","nickname":"private-security-nickname","currency_code":"USD","opening_balance_micros":25});
    assert_eq!(
        send(
            router,
            request(
                Method::POST,
                "/api/admin/user",
                Some(manager),
                Some(create.clone())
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
                Method::POST,
                "/api/admin/user",
                Some(ordinary),
                Some(create.clone())
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let denials = records(url)
        .into_iter()
        .filter(|(root, _)| {
            root["kind"] == "USER_CREATE" && root["actor"]["identity"]["user_id"] == manager_id
        })
        .collect::<Vec<_>>();
    assert_eq!(denials.len(), 1);
    assert_eq!(denials[0].1, ["DENIED"]);
    assert_eq!(denials[0].0["denied"], true);
    assert_eq!(denials[0].0["actor"]["role"], "manager");
    assert_eq!(denials[0].0["target"]["kind"], "UNRESOLVED");
    assert!(
        !denials[0]
            .0
            .to_string()
            .contains("private-security-nickname")
    );
    let mut forged = create.clone();
    forged["actor"] = json!({"user_id":admin_id,"role":"admin"});
    forged["approval_ticket"] = json!(approval(router, admin, ADMIN_PASSWORD, "user_create").await);
    assert_eq!(
        send(
            router,
            request(Method::POST, "/api/admin/user", Some(admin), Some(forged))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    execute(
        url,
        "CREATE TRIGGER security_audit_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.sequence=0 BEGIN SELECT RAISE(ABORT,'controlled audit failure'); END;",
    );
    let mut rejected = create.clone();
    rejected["approval_ticket"] =
        json!(approval(router, admin, ADMIN_PASSWORD, "user_create").await);
    assert_ne!(
        send(
            router,
            request(Method::POST, "/api/admin/user", Some(admin), Some(rejected))
        )
        .await
        .0,
        StatusCode::OK
    );
    execute(url, "DROP TRIGGER security_audit_fault;");
    assert!(
        cyder_database::user::UserRepository::search(
            database,
            cyder_database::user::UserSearch {
                name: Some("audit_security_http".into()),
                limit: 10,
                ..Default::default()
            }
        )
        .await
        .unwrap()
        .users
        .is_empty()
    );
    // This uses AuthService's product create handler, including password issuance,
    // wallet, default membership and all runtime owners.
    let created = command(router, admin, "/api/admin/user", "user_create", create).await;
    let id = created["user"]["id"].as_i64().unwrap();
    assert_eq!(created["user"]["credential_revision"], 1);
    assert_eq!(
        created["user"]["wallet"]["available_amount_picos"],
        "25000000"
    );
    let updated=call(router,Some(admin),Method::PUT,&format!("/api/admin/user/{id}"),json!({"expected_revision":0,"expected_policy_revision":1,"nickname":"private-renamed-nickname","is_enabled":true,"rate_limit_rpm":7,"max_concurrent_requests":2})).await;
    assert_eq!(updated["revision"], 1);
    for (revision, rpm) in [(0, 7), (1, 0)] {
        assert_ne!(send(router,request(Method::PUT,&format!("/api/admin/user/{id}"),Some(admin),Some(json!({"expected_revision":revision,"expected_policy_revision":2,"nickname":"private-rejected-nickname","is_enabled":true,"rate_limit_rpm":rpm,"max_concurrent_requests":2})))).await.0,StatusCode::OK);
    }
    let failures = records(url)
        .into_iter()
        .filter(|(root, phases)| {
            root["kind"] == "USER_UPDATE"
                && root["target"]["requested_id"] == id
                && phases == &["FAILED"]
        })
        .collect::<Vec<_>>();
    assert_eq!(failures.len(), 2);
    let mut failure_results = Vec::new();
    for (root, _) in failures {
        assert_eq!(root["summary"]["kind"], "ATTEMPT");
        assert!(!root.to_string().contains("private-rejected-nickname"));
        use cyder_domain::operation_audit::{OperationActor, OperationId, OperationReadScope};
        let scope = OperationReadScope::from_verified_actor(
            OperationActor::from_verified_identity(
                cyder_domain::user::UserIdentity::try_new(admin_id, "admin").unwrap(),
                UserRole::Admin,
            )
            .unwrap(),
        );
        let record = cyder_database::operation_audit::OperationAuditRepository::get(
            database,
            OperationId::new(root["id"].as_i64().unwrap()).unwrap(),
            scope,
        )
        .await
        .unwrap()
        .unwrap();
        failure_results.push(record.stages[0].result());
    }
    assert!(failure_results.contains(&cyder_domain::operation_audit::OperationResult::Conflict));
    assert!(
        failure_results.contains(&cyder_domain::operation_audit::OperationResult::InvalidInput)
    );

    let reset = command(
        router,
        admin,
        &format!("/api/admin/user/{id}/password/reset"),
        "user_password_reset",
        json!({"expected_credential_revision":1}),
    )
    .await;
    let password = reset["password"].as_str().unwrap().to_owned();
    assert_eq!(reset["credential_revision"], 2);
    let role = command(
        router,
        admin,
        &format!("/api/admin/user/{id}/role"),
        "user_role_change",
        json!({"expected_revision":1,"expected_credential_revision":2,"role":"manager"}),
    )
    .await;
    assert_eq!(role["revision"], 2);
    assert_eq!(role["credential_revision"], 3);
    let same = command(
        router,
        admin,
        &format!("/api/admin/user/{id}/role"),
        "user_role_change",
        json!({"expected_revision":2,"expected_credential_revision":3,"role":"manager"}),
    )
    .await;
    assert_eq!(same["changed"], false);
    let actor = call(
        router,
        None,
        Method::POST,
        "/api/auth/login/password",
        json!({"username":"audit_security_http","password":password}),
    )
    .await;
    let mut access = actor["access_token"].as_str().unwrap().to_owned();
    let next = "new sufficiently long audit self password 123";
    let changed = me_password(router, &access, &password, next).await;
    access = changed["access_token"].as_str().unwrap().to_owned();

    let ticket = approval(router, &access, next, "totp_manage").await;
    execute(
        url,
        "CREATE TRIGGER totp_issue_audit_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.sequence=0 AND EXISTS(SELECT 1 FROM operation_audit WHERE id=NEW.operation_id AND operation_kind='SELF_TOTP_SECRET_ISSUE') BEGIN SELECT RAISE(ABORT,'controlled issue audit failure'); END;",
    );
    let (failed, body) = send(
        router,
        request(
            Method::POST,
            "/api/auth/totp/enroll/start",
            Some(&access),
            Some(json!({"approval_ticket":ticket})),
        ),
    )
    .await;
    assert_eq!(failed, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert!(!body.to_string().contains("manual_secret"));
    assert!(!body.to_string().contains("otpauth"));
    assert!(
        cyder_database::user_auth::UserTotpRepository::load_enabled(database, id)
            .await
            .unwrap()
            .is_none()
    );
    execute(url, "DROP TRIGGER totp_issue_audit_fault;");
    let ticket = approval(router, &access, next, "totp_manage").await;
    let enrollment = setup(router, &access, "enroll", &ticket).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some((root, _phases)) = records(url).into_iter().find(|(root, phases)| {
                root["kind"] == "SELF_TOTP_SECRET_ISSUE"
                    && phases == &["READ_STARTED", "READ_COMPLETED"]
            }) {
                assert_eq!(root["actor"]["identity"]["user_id"], id);
                assert_eq!(root["summary"]["kind"], "ACCESS");
                assert!(
                    !root
                        .to_string()
                        .contains(enrollment["manual_secret"].as_str().unwrap())
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        !records(url)
            .iter()
            .any(|(root, phases)| root["kind"] == "SELF_TOTP_ENROLL"
                && phases.contains(&"COMMITTED".to_owned())),
        "issuing a seed cannot claim enrollment"
    );
    let enrolled = confirm(router, "totp/enroll", &enrollment).await;
    access = enrolled["access_token"].as_str().unwrap().to_owned();
    let ticket = totp_ticket(
        router,
        &access,
        "totp_manage",
        enrollment["manual_secret"].as_str().unwrap(),
    )
    .await;
    let replacement = setup(router, &access, "replace", &ticket).await;
    let replaced = confirm(router, "totp/replace", &replacement).await;
    let recovery=call(router,None,Method::POST,"/api/auth/recovery/start",json!({"username":"audit_security_http","password":next,"recovery_code":replaced["recovery_codes"][0]})).await;
    let recovered = confirm(router, "recovery", &recovery).await;
    access = recovered["access_token"].as_str().unwrap().to_owned();
    let ticket = totp_ticket(
        router,
        &access,
        "totp_manage",
        recovery["manual_secret"].as_str().unwrap(),
    )
    .await;
    let disabled = call(
        router,
        Some(&access),
        Method::POST,
        "/api/auth/totp/disable",
        json!({"approval_ticket":ticket}),
    )
    .await;
    access = disabled["access_token"].as_str().unwrap().to_owned();
    let ticket = approval(router, &access, next, "logout_all").await;
    call(
        router,
        Some(&access),
        Method::POST,
        "/api/auth/logout_all",
        json!({"approval_ticket":ticket}),
    )
    .await;
    assert_eq!(
        send(router, request(Method::GET, "/api/me", Some(&access), None))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let actor = call(
        router,
        None,
        Method::POST,
        "/api/auth/login/password",
        json!({"username":"audit_security_http","password":next}),
    )
    .await;
    let access = actor["access_token"].as_str().unwrap();
    let ticket = approval(router, access, next, "totp_manage").await;
    let enrollment = setup(router, access, "enroll", &ticket).await;
    confirm(router, "totp/enroll", &enrollment).await;
    let current = cyder_database::user_auth::UserAuthRepository::summary(database, id)
        .await
        .unwrap();
    let cleared = command(
        router,
        admin,
        &format!("/api/admin/user/{id}/totp/clear"),
        "user_totp_clear",
        json!({"expected_revision":2,"expected_credential_revision":current.credential_revision}),
    )
    .await;
    assert_eq!(cleared["changed"], true);

    let group = call(
        router,
        Some(manager),
        Method::POST,
        "/api/admin/user-groups",
        json!({"name":"private-audit-group","default_action":"ALLOW","rules":[]}),
    )
    .await;
    let gid = group["state"]["id"].as_i64().unwrap();
    call(router,Some(manager),Method::PUT,&format!("/api/admin/user-groups/{gid}"),json!({"expected_revision":0,"name":"private-audit-group","description":"private-audit-rule","default_action":"DENY","is_enabled":true,"rules":[]})).await;
    let policy = send(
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
        Some(manager),
        Method::PUT,
        "/api/admin/user-groups/default",
        json!({"expected_revision":policy["revision"],"group_id":gid}),
    )
    .await;
    call(
        router,
        Some(manager),
        Method::PATCH,
        &format!("/api/admin/user/{id}/groups"),
        json!({"add_group_ids":[gid,gid],"remove_group_ids":[]}),
    )
    .await;
    assert_eq!(
        send(
            router,
            request(
                Method::GET,
                &format!("/api/admin/user/{id}"),
                Some(manager),
                None
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    call(
        router,
        Some(manager),
        Method::DELETE,
        &format!("/api/admin/user-groups/{gid}"),
        json!({"expected_revision":1}),
    )
    .await;

    assert!(
        state
            .take_operation_actors_for_test()
            .iter()
            .any(
                |(actor, permission)| *permission == UserOperation::GroupManagement
                    && actor.user_id() == manager_id
            )
    );
    // Ordinary User self commands use the same credential/session repositories
    // while remaining outside management audit, including after owner admission.
    let ordinary_created=command(router,admin,"/api/admin/user","user_create",json!({"username":"audit_ordinary_self_http","nickname":"ordinary self","currency_code":"USD","opening_balance_micros":0})).await;
    let ordinary_password = ordinary_created["password"].as_str().unwrap();
    let ordinary_id = ordinary_created["user"]["id"].as_i64().unwrap();
    let login = call(
        router,
        None,
        Method::POST,
        "/api/auth/login/password",
        json!({"username":"audit_ordinary_self_http","password":ordinary_password}),
    )
    .await;
    let before = records(url).len();
    let ordinary_next = "audit ordinary next password 12345";
    let changed = me_password(
        router,
        login["access_token"].as_str().unwrap(),
        ordinary_password,
        ordinary_next,
    )
    .await;
    let ordinary_access = changed["access_token"].as_str().unwrap();
    let ticket = approval(router, ordinary_access, ordinary_next, "logout_all").await;
    call(
        router,
        Some(ordinary_access),
        Method::POST,
        "/api/auth/logout_all",
        json!({"approval_ticket":ticket}),
    )
    .await;
    assert_eq!(
        records(url).len(),
        before,
        "ordinary User self work does not add global operation evidence"
    );
    assert_eq!(
        cyder_database::user_auth::UserAuthRepository::load(database, ordinary_id)
            .await
            .unwrap()
            .credential_revision(),
        2
    );

    // A mutable policy read failure after the real create commit gives a stable
    // saved identity. No historical financial or credential facts are altered.
    execute(
        url,
        "CREATE TRIGGER user_saved_fault AFTER INSERT ON operation_audit_stage WHEN NEW.sequence=0 AND EXISTS(SELECT 1 FROM operation_audit WHERE id=NEW.operation_id AND operation_kind='USER_CREATE') BEGIN DELETE FROM user_admission_policy WHERE user_id=(SELECT json_extract(root_payload,'$.target.id') FROM operation_audit WHERE id=NEW.operation_id); END;",
    );
    let ticket = approval(router, admin, ADMIN_PASSWORD, "user_create").await;
    let (status,saved)=send(router,request(Method::POST,"/api/admin/user",Some(admin),Some(json!({"username":"audit_user_saved_http","nickname":"saved user","currency_code":"USD","opening_balance_micros":0,"approval_ticket":ticket})))).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{saved}");
    assert_eq!(saved["code"], 1547);
    assert_eq!(saved["committed"], true);
    let saved_id = saved["resource"]["id"].as_i64().unwrap();
    execute(url, "DROP TRIGGER user_saved_fault;");
    execute(
        url,
        &format!(
            "INSERT INTO user_admission_policy(user_id,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at) SELECT id,NULL,NULL,1,created_at,updated_at FROM users WHERE id={saved_id}"
        ),
    );
    assert_eq!(
        send(
            router,
            request(
                Method::GET,
                &format!("/api/admin/user/{saved_id}"),
                Some(admin),
                None
            )
        )
        .await
        .0,
        StatusCode::OK
    );
    let committed = records(url)
        .into_iter()
        .filter(|(_, phases)| phases.first().is_some_and(|phase| phase == "COMMITTED"))
        .collect::<Vec<_>>();
    for kind in [
        "USER_CREATE",
        "USER_UPDATE",
        "USER_PASSWORD_RESET",
        "USER_ROLE_CHANGE",
        "USER_TOTP_CLEAR",
        "USER_GROUP_CREATE",
        "USER_GROUP_UPDATE",
        "USER_GROUP_DELETE",
        "USER_GROUP_MEMBERS_REPLACE",
        "DEFAULT_GROUP_SET",
        "SELF_PASSWORD_CHANGE",
        "SELF_TOTP_ENROLL",
        "SELF_TOTP_REPLACE",
        "SELF_TOTP_DISABLE",
        "SELF_TOTP_RECOVERY",
        "SELF_LOGOUT_ALL",
    ] {
        assert!(
            committed.iter().any(|(root, _)| root["kind"] == kind),
            "missing production {kind}"
        );
    }
    for (root, phases) in &committed {
        assert_eq!(phases.len(), 2);
        if root["kind"].as_str().unwrap().starts_with("SELF_") {
            assert_eq!(root["actor"]["identity"]["user_id"], id);
            assert_eq!(root["actor"]["role"], "manager");
            assert_eq!(root["target"]["id"], id);
        }
        let body = root.to_string();
        for forbidden in [
            &password,
            next,
            "private-security-nickname",
            "private-renamed-nickname",
            "private-audit-group",
            "private-audit-rule",
            enrollment["manual_secret"].as_str().unwrap(),
        ] {
            assert!(!body.contains(forbidden));
        }
    }
    assert!(
        committed
            .iter()
            .any(|(root, phases)| root["target"]["id"] == saved_id
                && phases == &["COMMITTED", "COMMITTED_SYNC_FAILED"])
    );
    assert_eq!(
        records(url)
            .iter()
            .filter(|(root, _)| root["kind"] == "USER_ROLE_CHANGE" && root["target"]["id"] == id)
            .count(),
        1,
        "role NOOP has no second commit"
    );
    state.take_operation_actors_for_test();
}
