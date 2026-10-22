use super::*;

#[tokio::test]
async fn auth_http_totp_enrollment_status_and_two_stage_login_contract() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("controller-auth-totp-login-enrollment.sqlite")
            .await;
    (async {
        let (app_state, now) = create_totp_test_app_state(test_db_context.clone()).await;
        let enrolled = enroll_totp_over_http(&app_state, now.load(Ordering::SeqCst) - 30).await;
        assert_eq!(
            ManagerAuthInstance::list_active_instances(
                &test_db_context,
                now.load(Ordering::SeqCst)
            )
            .await
            .unwrap()
            .len(),
            1
        );

        let status = send(
            &app_state,
            cookie_request(
                Method::GET,
                "/auth/totp/status",
                &enrolled.cookie,
                Some(&enrolled.access_token),
                json!({}),
            ),
        )
        .await;
        assert_eq!(status.status(), StatusCode::OK);
        assert!(
            status.headers().get(header::SET_COOKIE).is_none(),
            "status must not mutate the mediator cookie"
        );
        let status = response_json(status).await;
        assert_eq!(status["data"]["state"], "enabled");
        assert!(status["data"]["enabled_at"].as_i64().is_some());
        assert!(status["data"].get("manual_secret").is_none());

        let password_stage = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/login/password",
                json!({ "password": INITIAL_PASSWORD }),
            ),
        )
        .await;
        assert_eq!(password_stage.status(), StatusCode::OK);
        assert!(
            password_stage
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|value| value
                    .to_str()
                    .is_ok_and(|value| value.contains("Max-Age=0"))),
            "TOTP-required password stage must clear residual mediator cookies"
        );
        let password_stage = response_json(password_stage).await;
        assert_eq!(password_stage["data"]["state"], "totp_required");
        assert_eq!(password_stage["data"]["expires_in"], 300);
        assert!(password_stage["data"].get("access_token").is_none());
        assert!(password_stage["data"].get("totp_state").is_none());
        let login_challenge = password_stage["data"]["login_challenge"]
            .as_str()
            .expect("login challenge should exist")
            .to_string();
        assert_eq!(
            ManagerAuthInstance::list_active_instances(
                &test_db_context,
                now.load(Ordering::SeqCst)
            )
            .await
            .unwrap()
            .len(),
            1,
            "password stage must not create a database session"
        );

        let invalid_totp = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/login/totp",
                json!({
                    "login_challenge": login_challenge,
                    "totp_code": "abcdef",
                }),
            ),
        )
        .await;
        assert!(
            invalid_totp.headers().get(header::SET_COOKIE).is_none(),
            "failed TOTP login must not issue a cookie"
        );
        assert_error(invalid_totp, StatusCode::UNAUTHORIZED, 1472).await;

        let totp_stage = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/login/totp",
                json!({
                    "login_challenge": login_challenge,
                    "totp_code": totp_code_at(
                        &enrolled.manual_secret,
                        now.load(Ordering::SeqCst),
                    ),
                }),
            ),
        )
        .await;
        assert_eq!(totp_stage.status(), StatusCode::OK);
        let _login_cookie = mediator_cookie(&totp_stage);
        let totp_stage = response_json(totp_stage).await;
        assert_eq!(totp_stage["data"]["totp_state"], "enabled");
        assert!(totp_stage["data"].get("recovery_codes").is_none());
        access_token(&totp_stage);
        assert_eq!(
            ManagerAuthInstance::list_active_instances(
                &test_db_context,
                now.load(Ordering::SeqCst)
            )
            .await
            .unwrap()
            .len(),
            2
        );

        let reused_challenge = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/login/totp",
                json!({
                    "login_challenge": login_challenge,
                    "totp_code": "000000",
                }),
            ),
        )
        .await;
        assert_error(reused_challenge, StatusCode::UNAUTHORIZED, 1477).await;

        for alias in [
            "/auth/login",
            "/auth/recovery",
            "/auth/totp/reset",
            "/auth/totp/recovery/start",
        ] {
            let response = send(&app_state, json_request(Method::POST, alias, json!({}))).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{alias}");
        }
    })
    .await;
}

#[tokio::test]
async fn auth_http_totp_replacement_rotates_epoch_session_and_recovery_material() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("controller-auth-totp-replacement.sqlite").await;
    (async {
        let (app_state, now) = create_totp_test_app_state(test_db_context.clone()).await;
        let enrolled = enroll_totp_over_http(&app_state, now.load(Ordering::SeqCst) - 30).await;
        let old_recovery_rows = ManagerTotpRecoveryCode::list(&test_db_context)
            .await
            .unwrap();

        let missing_header = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/totp/replace/start",
                &enrolled.cookie,
                Some(&enrolled.access_token),
                json!({ "current_password": INITIAL_PASSWORD }),
            ),
        )
        .await;
        assert_error(missing_header, StatusCode::PRECONDITION_REQUIRED, 1471).await;
        assert_eq!(
            ManagerTotpRecoveryCode::list(&test_db_context,)
                .await
                .unwrap(),
            old_recovery_rows
        );

        let replace_start = send(
            &app_state,
            with_totp_header(
                cookie_request(
                    Method::POST,
                    "/auth/totp/replace/start",
                    &enrolled.cookie,
                    Some(&enrolled.access_token),
                    json!({ "current_password": INITIAL_PASSWORD }),
                ),
                &totp_code_at(&enrolled.manual_secret, now.load(Ordering::SeqCst)),
            ),
        )
        .await;
        assert_eq!(replace_start.status(), StatusCode::OK);
        assert!(replace_start.headers().get(header::SET_COOKIE).is_none());
        let replace_start = response_json(replace_start).await;
        let setup_challenge = replace_start["data"]["setup_challenge"]
            .as_str()
            .expect("replacement challenge should exist");
        let replacement_secret = replace_start["data"]["manual_secret"]
            .as_str()
            .expect("replacement secret should exist")
            .to_string();
        assert_eq!(
            ManagerTotpRecoveryCode::list(&test_db_context,)
                .await
                .unwrap(),
            old_recovery_rows
        );

        now.fetch_add(30, Ordering::SeqCst);
        let replace_confirm = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/totp/replace/confirm",
                &enrolled.cookie,
                Some(&enrolled.access_token),
                json!({
                    "setup_challenge": setup_challenge,
                    "totp_code": totp_code_at(
                        &replacement_secret,
                        now.load(Ordering::SeqCst) + 30,
                    ),
                }),
            ),
        )
        .await;
        assert_eq!(replace_confirm.status(), StatusCode::OK);
        let replacement_cookie = mediator_cookie(&replace_confirm);
        let replace_confirm = response_json(replace_confirm).await;
        assert_eq!(replace_confirm["data"]["totp_state"], "enabled");
        assert_eq!(
            replace_confirm["data"]["recovery_codes"]
                .as_array()
                .expect("replacement codes should exist")
                .len(),
            10
        );
        assert!(replace_confirm["data"].get("manual_secret").is_none());
        let replacement_access = access_token(&replace_confirm);
        assert_ne!(
            ManagerTotpRecoveryCode::list(&test_db_context,)
                .await
                .unwrap(),
            old_recovery_rows
        );
        assert_eq!(
            ManagerAuthInstance::list_active_instances(
                &test_db_context,
                now.load(Ordering::SeqCst)
            )
            .await
            .unwrap()
            .len(),
            1
        );

        let old_status = send(
            &app_state,
            cookie_request(
                Method::GET,
                "/auth/totp/status",
                &enrolled.cookie,
                Some(&enrolled.access_token),
                json!({}),
            ),
        )
        .await;
        assert_eq!(old_status.status(), StatusCode::UNAUTHORIZED);
        let new_status = send(
            &app_state,
            cookie_request(
                Method::GET,
                "/auth/totp/status",
                &replacement_cookie,
                Some(&replacement_access),
                json!({}),
            ),
        )
        .await;
        assert_eq!(new_status.status(), StatusCode::OK);
    })
    .await;
}

#[tokio::test]
async fn auth_http_totp_disable_returns_disabled_access_and_clears_recovery_codes() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("controller-auth-totp-disable.sqlite").await;
    (async {
        let (app_state, now) = create_totp_test_app_state(test_db_context.clone()).await;
        let enrolled = enroll_totp_over_http(&app_state, now.load(Ordering::SeqCst) - 30).await;
        let disable = send(
            &app_state,
            with_totp_header(
                cookie_request(
                    Method::POST,
                    "/auth/totp/disable",
                    &enrolled.cookie,
                    Some(&enrolled.access_token),
                    json!({ "current_password": INITIAL_PASSWORD }),
                ),
                &totp_code_at(&enrolled.manual_secret, now.load(Ordering::SeqCst)),
            ),
        )
        .await;
        assert_eq!(disable.status(), StatusCode::OK);
        let disabled_cookie = mediator_cookie(&disable);
        let disable = response_json(disable).await;
        assert_eq!(disable["data"]["totp_state"], "disabled");
        assert!(disable["data"].get("recovery_codes").is_none());
        let disabled_access = access_token(&disable);
        assert_eq!(
            ManagerTotpRecoveryCode::list(&test_db_context,)
                .await
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            ManagerAuthInstance::list_active_instances(
                &test_db_context,
                now.load(Ordering::SeqCst)
            )
            .await
            .unwrap()
            .len(),
            1
        );

        let status = send(
            &app_state,
            cookie_request(
                Method::GET,
                "/auth/totp/status",
                &disabled_cookie,
                Some(&disabled_access),
                json!({}),
            ),
        )
        .await;
        assert_eq!(response_json(status).await["data"]["state"], "disabled");
    })
    .await;
}

#[tokio::test]
async fn auth_http_password_reauth_contract_tracks_access_state() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("controller-auth-password-reauth.sqlite").await;
    assert!(user_transition::apply(&test_db_context, false).unwrap());
    (async {
        let (app_state, now) = create_totp_test_app_state(test_db_context.clone()).await;
        let bootstrap = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/bootstrap",
                json!({ "password": INITIAL_PASSWORD }),
            ),
        )
        .await;
        assert_eq!(bootstrap.status(), StatusCode::OK);
        let cookie = mediator_cookie(&bootstrap);
        let bootstrap = response_json(bootstrap).await;
        let access = access_token(&bootstrap);
        assert_eq!(bootstrap["data"]["reauth"]["scope"], "secret_governance");
        assert_eq!(bootstrap["data"]["reauth"]["method"], "password");

        let wrong_method = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/reauth",
                &cookie,
                Some(&access),
                json!({ "method": "totp", "totp_code": "000000" }),
            ),
        )
        .await;
        assert_error(wrong_method, StatusCode::CONFLICT, 1492).await;

        now.fetch_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC, Ordering::SeqCst);
        let expired_access = send(
            &app_state,
            cookie_request(Method::POST, "/auth/access", &cookie, None, json!({})),
        )
        .await;
        assert_eq!(expired_access.status(), StatusCode::OK);
        assert!(response_json(expired_access).await["data"]["reauth"].is_null());

        let blocked_create = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                "/manager/api/user",
                &access,
                Some(json!({
                    "username":"password_reauth_user", "nickname":"Password Reauth User",
                    "currency_code":"USD", "opening_balance_micros":0
                })),
                None,
            ),
        )
        .await;
        assert_error(blocked_create, StatusCode::FORBIDDEN, 1491).await;
        assert!(
            app_state
                .admin()
                .user
                .search_users(cyder_database::user::UserSearch {
                    name: Some("password_reauth_user".to_owned()),
                    key_mask: None,
                    limit: 10,
                    offset: 0,
                })
                .await
                .unwrap()
                .items
                .is_empty()
        );

        let invalid_password = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/reauth",
                &cookie,
                Some(&access),
                json!({
                    "method": "password",
                    "password": "wrong horse battery staple",
                }),
            ),
        )
        .await;
        assert_error(invalid_password, StatusCode::UNAUTHORIZED, 1481).await;

        let reauthenticated = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/reauth",
                &cookie,
                Some(&access),
                json!({
                    "method": "password",
                    "password": INITIAL_PASSWORD,
                }),
            ),
        )
        .await;
        assert_eq!(reauthenticated.status(), StatusCode::OK);
        let reauthenticated = response_json(reauthenticated).await;
        assert_eq!(reauthenticated["data"]["scope"], "secret_governance");
        assert_eq!(reauthenticated["data"]["method"], "password");
        assert_eq!(
            reauthenticated["data"]["verified_until"].as_i64(),
            Some(now.load(Ordering::SeqCst) + SECRET_GOVERNANCE_REAUTH_TTL_SEC)
        );

        let created = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                "/manager/api/user",
                &access,
                Some(json!({
                    "username":"password_reauth_user", "nickname":"Password Reauth User",
                    "currency_code":"USD", "opening_balance_micros":0
                })),
                None,
            ),
        )
        .await;
        assert_eq!(created.status(), StatusCode::OK);
    })
    .await;
}

#[tokio::test]
async fn auth_http_totp_recovery_consumes_code_revokes_sessions_and_returns_one_new_session() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("controller-auth-totp-recovery.sqlite").await;
    (async {
        let (app_state, now) = create_totp_test_app_state(test_db_context.clone()).await;
        let enrolled = enroll_totp_over_http(&app_state, now.load(Ordering::SeqCst) - 30).await;
        let recovery_start = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/recovery/start",
                json!({
                    "password": INITIAL_PASSWORD,
                    "recovery_code": enrolled.recovery_codes[0],
                }),
            ),
        )
        .await;
        assert_eq!(recovery_start.status(), StatusCode::OK);
        assert!(
            recovery_start
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|value| value
                    .to_str()
                    .is_ok_and(|value| value.contains("Max-Age=0")))
        );
        let recovery_start = response_json(recovery_start).await;
        assert!(recovery_start["data"].get("access_token").is_none());
        assert!(recovery_start["data"].get("recovery_codes").is_none());
        let recovery_challenge = recovery_start["data"]["recovery_challenge"]
            .as_str()
            .expect("recovery challenge should exist");
        let recovery_secret = recovery_start["data"]["manual_secret"]
            .as_str()
            .expect("recovery secret should exist")
            .to_string();
        assert_eq!(
            ManagerTotpRecoveryCode::list(&test_db_context,)
                .await
                .unwrap()
                .len(),
            9
        );
        assert_eq!(
            ManagerAuthInstance::list_active_instances(
                &test_db_context,
                now.load(Ordering::SeqCst)
            )
            .await
            .unwrap()
            .len(),
            0
        );

        let recovery_confirm = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/recovery/confirm",
                json!({
                    "recovery_challenge": recovery_challenge,
                    "totp_code": totp_code_at(
                        &recovery_secret,
                        now.load(Ordering::SeqCst),
                    ),
                }),
            ),
        )
        .await;
        assert_eq!(recovery_confirm.status(), StatusCode::OK);
        mediator_cookie(&recovery_confirm);
        let recovery_confirm = response_json(recovery_confirm).await;
        assert_eq!(recovery_confirm["data"]["totp_state"], "enabled");
        assert_eq!(
            recovery_confirm["data"]["recovery_codes"]
                .as_array()
                .expect("new recovery codes should exist")
                .len(),
            10
        );
        access_token(&recovery_confirm);
        assert_eq!(
            ManagerTotpRecoveryCode::list(&test_db_context,)
                .await
                .unwrap()
                .len(),
            10
        );
        assert_eq!(
            ManagerAuthInstance::list_active_instances(
                &test_db_context,
                now.load(Ordering::SeqCst)
            )
            .await
            .unwrap()
            .len(),
            1
        );
    })
    .await;
}
