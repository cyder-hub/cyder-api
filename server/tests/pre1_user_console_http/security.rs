use super::*;
use cyder_domain::user::UserRole;

async fn scoped_approval(router: &Router, admin: &str, scope: &str) -> String {
    let (status, response, no_store) = send(
        router,
        request(
            Method::POST,
            "/api/auth/reauth",
            Some(admin),
            Some(json!({"scope":scope,"method":"password","password":ADMIN_PASSWORD})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert!(no_store);
    response["data"]["approval_ticket"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn login(router: &Router, password: &str) -> (String, String, Value) {
    let mut response = router
        .clone()
        .oneshot(request(
            Method::POST,
            "/api/auth/login/password",
            None,
            Some(json!({"username":"security_http","password":password})),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut cookie = response.headers().get(header::SET_COOKIE).map(|value| {
        value
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    });
    let mut body: Value = serde_json::from_slice(
        &to_bytes(response.into_body(), RESPONSE_LIMIT_BYTES)
            .await
            .unwrap(),
    )
    .unwrap();
    if body["data"]["state"] == "totp_required" {
        let code = cyder_domain::auth::generate_manager_totp_code(
            "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
            chrono::Utc::now().timestamp(),
        )
        .unwrap();
        response=router.clone().oneshot(request(Method::POST,"/api/auth/login/totp",None,Some(json!({"login_challenge":body["data"]["login_challenge"],"totp_code":code.as_str()})))).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        cookie = Some(
            response
                .headers()
                .get(header::SET_COOKIE)
                .unwrap()
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_owned(),
        );
        body = serde_json::from_slice(
            &to_bytes(response.into_body(), RESPONSE_LIMIT_BYTES)
                .await
                .unwrap(),
        )
        .unwrap();
    }
    (
        body["data"]["access_token"].as_str().unwrap().to_owned(),
        cookie.unwrap(),
        body["data"]["subject"].clone(),
    )
}

async fn command(
    router: &Router,
    admin: &str,
    id: i64,
    role: Option<&str>,
    versions: (i64, i64),
) -> (StatusCode, Value, bool) {
    let (path, scope) = if role.is_some() {
        (format!("/api/admin/user/{id}/role"), "user_role_change")
    } else {
        (
            format!("/api/admin/user/{id}/totp/clear"),
            "user_totp_clear",
        )
    };
    let mut body = json!({"expected_revision":versions.0,"expected_credential_revision":versions.1,
        "approval_ticket":scoped_approval(router, admin, scope).await});
    if let Some(role) = role {
        body["role"] = role.into();
    }
    send(
        router,
        request(Method::POST, &path, Some(admin), Some(body)),
    )
    .await
}

async fn old_session_rejected(router: &Router, access: &str, cookie: &str) {
    let (status, _, no_store) =
        send(router, request(Method::GET, "/api/me", Some(access), None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(no_store);
    for (method, path, body) in [
        (Method::POST, "/api/me/statistics/current", Some(json!({}))),
        (Method::GET, "/api/me/statistics/context", None),
        (Method::GET, "/api/me/credit-account", None),
        (
            Method::GET,
            "/api/me/models/connection?name=self-provider%2Fself-chat",
            None,
        ),
        (Method::GET, "/api/me/credit-account/transactions", None),
    ] {
        let (status, body, no_store) =
            send(router, request(method, path, Some(access), body)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert!(no_store);
    }
    let mut refresh = request(Method::POST, "/api/auth/access", None, Some(json!({})));
    refresh
        .headers_mut()
        .insert(header::COOKIE, cookie.parse().unwrap());
    let (status, body, no_store) = send(router, refresh).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert!(no_store);
}

fn assert_receipt(body: &Value, id: i64, role: &str, changed: bool, versions: (i64, i64)) {
    let receipt = &body["data"];
    assert_eq!(receipt["user_id"], id);
    assert_eq!(receipt["role"], role);
    assert_eq!(receipt["changed"], changed);
    assert_eq!(receipt["revision"], versions.0);
    assert_eq!(receipt["credential_revision"], versions.1);
    assert_eq!(
        receipt
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>(),
        [
            "user_id",
            "role",
            "changed",
            "revision",
            "credential_revision",
            "revoked_sessions"
        ]
        .into_iter()
        .collect()
    );
}

fn non_auth_assets(db: &str) -> Vec<String> {
    business_snapshot(db)
        .into_iter()
        .filter(|table| {
            ![
                // Operation evidence is appended; existing business assets stay exact.
                "operation_audit:",
                "operation_audit_stage:",
                "users:",
                "user_auth_session:",
                "user_totp:",
                "user_totp_recovery_code:",
            ]
            .iter()
            .any(|prefix| table.starts_with(prefix))
        })
        .collect()
}

fn seed_binding(db: &str, id: i64) {
    use cyder_api::service::secret_encryption::{
        SecretDomain, SecretEncryptionService, SensitiveSecret,
    };
    use diesel::{
        RunQueryDsl,
        sql_types::{BigInt, Binary, Integer, Text},
    };
    let now = chrono::Utc::now().timestamp();
    let encrypted = SecretEncryptionService::from_config(&CONFIG.secret_encryption)
        .encrypt_current(
            SecretDomain::UserTotp(id),
            &SensitiveSecret::new("JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP".into()),
        )
        .unwrap();
    let mut conn = diesel::SqliteConnection::establish(db).unwrap();
    diesel::sql_query("INSERT INTO user_totp(user_id,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,last_accepted_step,enabled_at,binding_version) VALUES($1,$2,$3,$4,$5,$6,$7,'USER_V1')")
        .bind::<BigInt,_>(id).bind::<Binary,_>(encrypted.ciphertext()).bind::<Binary,_>(encrypted.nonce().as_slice())
        .bind::<Integer,_>(encrypted.format_version()).bind::<Text,_>(encrypted.key_fingerprint().as_str())
        .bind::<BigInt,_>(now/30-1).bind::<BigInt,_>(now*1000).execute(&mut conn).unwrap();
    diesel::sql_query(
        "INSERT INTO user_totp_recovery_code(user_id,code_id,code_verifier) VALUES($1,'ABCD',$2)",
    )
    .bind::<BigInt, _>(id)
    .bind::<Text, _>(verifier(USER_PASSWORD))
    .execute(&mut conn)
    .unwrap();
}

pub(super) async fn verify(
    router: &Router,
    database: &DatabaseRuntime,
    db: &str,
    admin: &str,
    group_id: i64,
) {
    let (status, created, _) = send(router, request(Method::POST, "/api/admin/user", Some(admin),
        Some(json!({"username":"security_http","nickname":"Security HTTP","currency_code":"USD","opening_balance_micros":250,
            "approval_ticket":scoped_approval(router,admin,"user_create").await})))).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let id = created["data"]["user"]["id"].as_i64().unwrap();
    let password = created["data"]["password"].as_str().unwrap();
    let initial = UserAuthRepository::load(database, id).await.unwrap();
    let (old, old_cookie, subject) = login(router, password).await;
    assert_eq!(subject["role"], "user");
    for (method, path, body) in [
        (
            Method::POST,
            "/api/me/statistics/current",
            Some(
                json!({"time":{"kind":"PRESET","preset":"LAST_SEVEN_DAYS"},"as_of_ms":chrono::Utc::now().timestamp_millis()/1000*1000}),
            ),
        ),
        (Method::GET, "/api/me/statistics/context", None),
        (Method::GET, "/api/me/credit-account", None),
        (Method::GET, "/api/me/credit-account/transactions", None),
    ] {
        assert_eq!(
            send(router, request(method, path, Some(&old), body))
                .await
                .0,
            StatusCode::OK,
            "warm statistics before role/session cutover"
        );
    }
    let (status, key, _) = send(
        router,
        request(
            Method::POST,
            "/api/me/keys",
            Some(&old),
            Some(json!({"name":"preserved credential","description":"security command fixture"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{key}");
    let (status, membership, _) = send(
        router,
        request(
            Method::GET,
            &format!("/api/admin/user/{id}/groups"),
            Some(admin),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{membership}");
    assert!(membership["data"].get("access_revision").is_none());
    let (status, groups, _) = send(
        router,
        request(
            Method::PATCH,
            &format!("/api/admin/user/{id}/groups"),
            Some(admin),
            Some(json!({"add_group_ids":[group_id],"remove_group_ids":[]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{groups}");
    let assets = non_auth_assets(db);
    let path = format!("/api/admin/user/{id}/role");
    let wrong = scoped_approval(router, admin, "user_totp_clear").await;
    assert_eq!(send(router,request(Method::POST,&path,Some(admin),Some(json!({"role":"manager","expected_revision":0,"expected_credential_revision":1,"approval_ticket":wrong})))).await.0,StatusCode::FORBIDDEN);
    let (status, promoted, no_store) = command(router, admin, id, Some("manager"), (0, 1)).await;
    assert_eq!(status, StatusCode::OK, "{promoted}");
    assert!(no_store);
    assert_receipt(&promoted, id, "manager", true, (1, 2));
    old_session_rejected(router, &old, &old_cookie).await;
    let (manager, manager_cookie, subject) = login(router, password).await;
    assert_eq!(subject["role"], "manager");
    assert_eq!(
        send(
            router,
            request(
                Method::GET,
                "/api/admin/provider/list",
                Some(&manager),
                None
            )
        )
        .await
        .0,
        StatusCode::OK
    );
    let (status, no_op, _) = command(router, admin, id, Some("manager"), (1, 2)).await;
    assert_eq!(status, StatusCode::OK, "{no_op}");
    assert_receipt(&no_op, id, "manager", false, (1, 2));
    assert_eq!(no_op["data"]["revoked_sessions"], 0);
    assert_eq!(
        send(
            router,
            request(Method::GET, "/api/me", Some(&manager), None)
        )
        .await
        .0,
        StatusCode::OK
    );
    for (versions, kind) in [
        ((0, 2), "BUSINESS_REVISION"),
        ((1, 1), "CREDENTIAL_REVISION"),
    ] {
        let (status, error, no_store) = command(router, admin, id, Some("manager"), versions).await;
        assert_eq!(status, StatusCode::CONFLICT, "{error}");
        assert_eq!(error["code"], 1541);
        assert_eq!(error["conflict_kind"], kind);
        assert!(no_store);
    }
    // Each command independently rejects manager, including a borrowed admin proof.
    for tail in ["role", "totp/clear"] {
        assert_eq!(send(router,request(Method::POST,&format!("/api/admin/user/{id}/{tail}"),Some(&manager),
            Some(json!({"role":"user","expected_revision":1,"expected_credential_revision":2,"approval_ticket":scoped_approval(router,admin,"user_role_change").await})))).await.0,StatusCode::FORBIDDEN);
    }
    let old_proof = approval(router, &manager, password).await;
    seed_binding(db, id);
    let binding_before = business_snapshot(db)
        .into_iter()
        .filter(|s| s.starts_with("user_totp:") || s.starts_with("user_totp_recovery_code:"))
        .collect::<Vec<_>>();
    let (status, demoted, _) = command(router, admin, id, Some("user"), (1, 2)).await;
    assert_eq!(status, StatusCode::OK, "{demoted}");
    assert_receipt(&demoted, id, "user", true, (2, 3));
    assert_eq!(
        business_snapshot(db)
            .into_iter()
            .filter(|s| s.starts_with("user_totp:") || s.starts_with("user_totp_recovery_code:"))
            .collect::<Vec<_>>(),
        binding_before
    );
    old_session_rejected(router, &manager, &manager_cookie).await;
    let mut reveal = request(
        Method::POST,
        "/api/admin/provider/1/credentials/999999999/reveal",
        Some(&manager),
        None,
    );
    reveal
        .headers_mut()
        .insert("x-cyder-approval", old_proof.parse().unwrap());
    assert_eq!(send(router, reveal).await.0, StatusCode::UNAUTHORIZED);
    let (ordinary, ordinary_cookie, subject) = login(router, password).await;
    assert_eq!(subject["role"], "user");
    assert_eq!(
        send(
            router,
            request(
                Method::GET,
                "/api/admin/provider/list",
                Some(&ordinary),
                None
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, cleared, _) = command(router, admin, id, None, (2, 3)).await;
    assert_eq!(status, StatusCode::OK, "{cleared}");
    assert_receipt(&cleared, id, "user", true, (3, 4));
    old_session_rejected(router, &ordinary, &ordinary_cookie).await;
    let current = UserAuthRepository::load(database, id).await.unwrap();
    assert_eq!(current.role(), UserRole::User);
    assert_eq!(current.password_verifier(), initial.password_verifier());
    assert_eq!(
        non_auth_assets(db),
        assets,
        "role round trip and TOTP clear retain all business assets and facts"
    );
    use diesel::{RunQueryDsl, sql_types::BigInt};
    #[derive(diesel::QueryableByName)]
    struct Count {
        #[diesel(sql_type=BigInt)]
        value: i64,
    }
    let mut conn = diesel::SqliteConnection::establish(db).unwrap();
    for table in ["user_totp", "user_totp_recovery_code"] {
        assert_eq!(
            diesel::sql_query(format!(
                "SELECT COUNT(*) AS value FROM {table} WHERE user_id={id}"
            ))
            .get_result::<Count>(&mut conn)
            .unwrap()
            .value,
            0
        );
    }
    drop(conn);
    let (fresh, fresh_cookie, subject) = login(router, password).await;
    assert_eq!(subject["role"], "user");
    let (status, no_op, _) = command(router, admin, id, None, (3, 4)).await;
    assert_eq!(status, StatusCode::OK, "{no_op}");
    assert_receipt(&no_op, id, "user", false, (3, 4));
    assert_eq!(no_op["data"]["revoked_sessions"], 0);
    assert_eq!(
        send(router, request(Method::GET, "/api/me", Some(&fresh), None))
            .await
            .0,
        StatusCode::OK
    );
    let mut refresh = request(Method::POST, "/api/auth/access", None, Some(json!({})));
    refresh
        .headers_mut()
        .insert(header::COOKIE, fresh_cookie.parse().unwrap());
    assert_eq!(send(router, refresh).await.0, StatusCode::OK);
    let (status, stale, _) = command(router, admin, id, None, (2, 3)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{stale}");
    let (status, _, _) = command(router, admin, id, Some("admin"), (3, 4)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (_, me, _) = send(router, request(Method::GET, "/api/me", Some(admin), None)).await;
    let admin_id = me["data"]["user_id"].as_i64().unwrap();
    for role in [Some("user"), None] {
        let (status, error, _) = command(router, admin, admin_id, role, (0, 1)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{error}");
        assert_eq!(error["code"], 1542);
    }
}
