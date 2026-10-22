use super::*;

#[tokio::test]
async fn user_foundation_manager_route_requires_current_secret_governance_reauth() {
    let database = TestDatabase::new_sqlite_source16_default(
        "controller-user-secret-governance-reauth.sqlite",
    )
    .await;
    let (state, now) = create_totp_test_app_state(database.clone()).await;
    let enrolled = enroll_totp_over_http(&state, now.load(Ordering::SeqCst) - 30).await;
    now.fetch_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC, Ordering::SeqCst);

    let expired = send_manager(
        &state,
        manager_command_request(
            Method::POST,
            "/manager/api/user",
            &enrolled.access_token,
            Some(json!({})),
            None,
        ),
    )
    .await;
    assert_error(expired, StatusCode::FORBIDDEN, 1491).await;

    let code = totp_code_at(&enrolled.manual_secret, now.load(Ordering::SeqCst));
    let reauthenticated = send(
        &state,
        cookie_request(
            Method::POST,
            "/auth/reauth",
            &enrolled.cookie,
            Some(&enrolled.access_token),
            json!({"method":"totp","totp_code":code}),
        ),
    )
    .await;
    assert_eq!(reauthenticated.status(), StatusCode::OK);

    let authorized = send_manager(
        &state,
        manager_command_request(
            Method::POST,
            "/manager/api/user",
            &enrolled.access_token,
            Some(json!({})),
            None,
        ),
    )
    .await;
    assert_eq!(authorized.status(), StatusCode::BAD_REQUEST);

    state.evidence_writer().close_and_drain().await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn user_foundation_secret_grant_protects_user_key_issue_and_reveal() {
    let database =
        TestDatabase::new_sqlite_source16_default("controller-user-key-secret-reauth.sqlite").await;
    assert!(user_transition::apply(&database, false).unwrap());
    user_transition::install_key_policy_for_test(&database, 100).await;
    user_transition::install_operation_audit_for_test(&database).await;
    let (state, now) = create_totp_test_app_state(database.clone()).await;
    let enrolled = enroll_totp_over_http(&state, now.load(Ordering::SeqCst) - 30).await;
    now.fetch_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC, Ordering::SeqCst);

    let create_user = || {
        json!({
            "username": "sensitive_user", "nickname": "Sensitive User",
            "currency_code": "USD", "opening_balance_micros": 100
        })
    };
    let expired = send_manager(
        &state,
        manager_command_request(
            Method::POST,
            "/manager/api/user",
            &enrolled.access_token,
            Some(create_user()),
            None,
        ),
    )
    .await;
    assert_error(expired, StatusCode::FORBIDDEN, 1491).await;

    let code = totp_code_at(&enrolled.manual_secret, now.load(Ordering::SeqCst));
    let reauthenticated = send(
        &state,
        cookie_request(
            Method::POST,
            "/auth/reauth",
            &enrolled.cookie,
            Some(&enrolled.access_token),
            json!({"method":"totp","totp_code":code}),
        ),
    )
    .await;
    assert_eq!(reauthenticated.status(), StatusCode::OK);
    let created = send_manager(
        &state,
        manager_command_request(
            Method::POST,
            "/manager/api/user",
            &enrolled.access_token,
            Some(create_user()),
            None,
        ),
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    let user_id = response_json(created).await["data"]["id"].as_i64().unwrap();
    let key_path = format!("/manager/api/user/{user_id}/keys");
    let issue_key = || {
        json!({
            "name":"sensitive-user-key", "description":null,
            "is_enabled":true,
            "expires_at":null
        })
    };

    now.fetch_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC, Ordering::SeqCst);
    let expired_issue = send_manager(
        &state,
        manager_command_request(
            Method::POST,
            &key_path,
            &enrolled.access_token,
            Some(issue_key()),
            None,
        ),
    )
    .await;
    assert_error(expired_issue, StatusCode::FORBIDDEN, 1491).await;
    let listed = send_manager(
        &state,
        manager_command_request(Method::GET, &key_path, &enrolled.access_token, None, None),
    )
    .await;
    assert_eq!(
        response_json(listed).await["data"]["items"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    let code = totp_code_at(&enrolled.manual_secret, now.load(Ordering::SeqCst));
    let reauthenticated = send(
        &state,
        cookie_request(
            Method::POST,
            "/auth/reauth",
            &enrolled.cookie,
            Some(&enrolled.access_token),
            json!({"method":"totp","totp_code":code}),
        ),
    )
    .await;
    assert_eq!(reauthenticated.status(), StatusCode::OK);
    let issued = send_manager(
        &state,
        manager_command_request(
            Method::POST,
            &key_path,
            &enrolled.access_token,
            Some(issue_key()),
            None,
        ),
    )
    .await;
    let status = issued.status();
    let issued = response_json(issued).await;
    assert_eq!(status, StatusCode::OK, "{issued}");
    let key_id = issued["data"]["key"]["id"].as_i64().unwrap();
    let secret = issued["data"]["api_key"].as_str().unwrap();
    assert!(secret.starts_with("cyder-"));

    now.fetch_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC, Ordering::SeqCst);
    let reveal_path = format!("/manager/api/user/{user_id}/keys/{key_id}/reveal");
    let expired_reveal = send_manager(
        &state,
        manager_command_request(
            Method::POST,
            &reveal_path,
            &enrolled.access_token,
            None,
            None,
        ),
    )
    .await;
    assert_error(expired_reveal, StatusCode::FORBIDDEN, 1491).await;
    let code = totp_code_at(&enrolled.manual_secret, now.load(Ordering::SeqCst));
    let reauthenticated = send(
        &state,
        cookie_request(
            Method::POST,
            "/auth/reauth",
            &enrolled.cookie,
            Some(&enrolled.access_token),
            json!({"method":"totp","totp_code":code}),
        ),
    )
    .await;
    assert_eq!(reauthenticated.status(), StatusCode::OK);
    let revealed = send_manager(
        &state,
        manager_command_request(
            Method::POST,
            &reveal_path,
            &enrolled.access_token,
            None,
            None,
        ),
    )
    .await;
    assert_eq!(revealed.status(), StatusCode::OK);
    assert_eq!(response_json(revealed).await["data"]["api_key"], secret);

    let retired = send_manager(
        &state,
        manager_command_request(
            Method::POST,
            "/manager/api/api_key",
            &enrolled.access_token,
            Some(json!({})),
            None,
        ),
    )
    .await;
    assert_eq!(retired.status(), StatusCode::NOT_FOUND);
    state.evidence_writer().close_and_drain().await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn provider_reveal_uses_secret_governance_grant_while_other_mutations_do_not() {
    let test_db_context = TestDatabase::new_sqlite_source16_default(
        "controller-provider-reveal-secret-governance.sqlite",
    )
    .await;
    // Keep the frozen Manager auth fixture. Add just the independent audit
    // storage it needs; this is not production Actor/permission acceptance.
    test_db_context.execute_batch(include_str!("../../../../../crates/database/migrations/sqlite_r102/2026-10-02-090000_operation_audit/up.sql")).await.unwrap();
    (async {
        let (app_state, now) = create_totp_test_app_state(test_db_context.clone()).await;
        let enrolled = enroll_totp_over_http(&app_state, now.load(Ordering::SeqCst) - 30).await;
        // This frozen pre-User Manager router has both old cache classifiers.
        // Current /api/admin no-store behavior is covered by production HTTP tests.
        let assert_legacy_cache = |response: &axum::response::Response| {
            assert!(matches!(
                response.headers().get(axum::http::header::CACHE_CONTROL).and_then(|value| value.to_str().ok()),
                Some("no-cache" | "no-store")
            ));
        };
        now.fetch_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC, Ordering::SeqCst);

        let provider = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                "/manager/api/provider",
                &enrolled.access_token,
                Some(json!({
                    "name": "Sensitive Provider",
                    "provider_key": "sensitive-provider",
                    "channel_type": "OPENAI_COMPATIBLE",
                    "channel_config": {
                        "channel_type": "OPENAI_COMPATIBLE",
                        "config": {
                            "base_url": "https://api.example.com/v1",
                            "generation_api_policy": {"default_api": "chat_completions", "disabled_apis": []},
                            "use_proxy": false
                        }
                    },
                    "credential_selection_mode": "QUEUE"
                })),
                None,
            ),
        )
        .await;
        assert_eq!(provider.status(), StatusCode::OK);
        let provider_id = response_json(provider).await["data"]["id"]
            .as_i64()
            .expect("provider id should exist");

        let collection = format!("/manager/api/provider/{provider_id}/credentials");
        let created_key = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                &collection,
                &enrolled.access_token,
                Some(json!({
                    "api_key": "sk-provider-original",
                    "description": "primary"
                })),
                None,
            ),
        )
        .await;
        assert_eq!(
            created_key.status(),
            StatusCode::OK,
            "provider key creation must not require TOTP"
        );
        assert_legacy_cache(&created_key);
        let created_key = response_json(created_key).await;
        assert!(
            !created_key.to_string().contains("sk-provider-original"),
            "ordinary Provider Credential output must not contain secret material"
        );
        let original_key_id = created_key["data"]["id"]
            .as_i64()
            .expect("provider key id should exist");

        let retired_replace = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                &format!(
                    "/manager/api/provider/{provider_id}/credentials/{original_key_id}/replace"
                ),
                &enrolled.access_token,
                Some(json!({ "api_key": "sk-provider-replaced" })),
                None,
            ),
        )
        .await;
        assert_eq!(retired_replace.status(), StatusCode::NOT_FOUND);
        let rotated = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                &collection,
                &enrolled.access_token,
                Some(json!({
                    "api_key": "sk-provider-replaced",
                    "description": "rotated"
                })),
                None,
            ),
        )
        .await;
        assert_eq!(
            rotated.status(),
            StatusCode::OK,
            "provider credential rotation by creation must not require TOTP"
        );
        assert_legacy_cache(&rotated);
        let rotated = response_json(rotated).await;
        assert!(
            !rotated.to_string().contains("sk-provider-replaced"),
            "ordinary Provider Credential output must not contain secret material"
        );
        let key_id = rotated["data"]["id"]
            .as_i64()
            .expect("rotated provider credential id should exist");

        let reveal_path =
            format!("/manager/api/provider/{provider_id}/credentials/{key_id}/reveal");
        let missing = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                &reveal_path,
                &enrolled.access_token,
                None,
                None,
            ),
        )
        .await;
        assert_error(missing, StatusCode::FORBIDDEN, 1491).await;
        let invalid = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                &reveal_path,
                &enrolled.access_token,
                None,
                Some("abcdef"),
            ),
        )
        .await;
        assert_error(invalid, StatusCode::FORBIDDEN, 1491).await;

        let reauth_code = totp_code_at(&enrolled.manual_secret, now.load(Ordering::SeqCst));
        let reauthenticated = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/reauth",
                &enrolled.cookie,
                Some(&enrolled.access_token),
                json!({ "method": "totp", "totp_code": reauth_code }),
            ),
        )
        .await;
        assert_eq!(reauthenticated.status(), StatusCode::OK);

        let missing_target = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                &format!("/manager/api/provider/{provider_id}/credentials/999999/reveal"),
                &enrolled.access_token,
                None,
                None,
            ),
        )
        .await;
        assert_eq!(missing_target.status(), StatusCode::NOT_FOUND);
        assert_legacy_cache(&missing_target);
        let revealed = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                &reveal_path,
                &enrolled.access_token,
                None,
                None,
            ),
        )
        .await;
        assert_eq!(revealed.status(), StatusCode::OK);
        assert_legacy_cache(&revealed);
        assert_eq!(
            response_json(revealed).await["data"]["api_key"],
            "sk-provider-replaced"
        );

        let key_path = format!("/manager/api/provider/{provider_id}/credentials/{key_id}");
        let updated = send_manager(
            &app_state,
            manager_command_request(
                Method::PUT,
                &key_path,
                &enrolled.access_token,
                Some(json!({ "expected_revision":rotated["data"]["revision"],"description": "updated", "is_enabled": true })),
                None,
            ),
        )
        .await;
        assert_eq!(
            updated.status(),
            StatusCode::OK,
            "provider metadata update must not require TOTP"
        );
        assert_legacy_cache(&updated);
        let updated = response_json(updated).await;
        assert!(
            !updated.to_string().contains("sk-provider-replaced"),
            "ordinary Provider Credential metadata output must not contain secret material"
        );

        let second_key = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                &collection,
                &enrolled.access_token,
                Some(json!({
                    "api_key": "sk-provider-delete",
                    "description": null
                })),
                None,
            ),
        )
        .await;
        assert_eq!(second_key.status(), StatusCode::OK);
        assert_legacy_cache(&second_key);
        let second_key = response_json(second_key).await;
        assert!(
            !second_key.to_string().contains("sk-provider-delete"),
            "ordinary Provider Credential output must not contain secret material"
        );
        let second_key_id = second_key["data"]["id"]
            .as_i64()
            .expect("second provider key id should exist");
        let deleted_key = send_manager(
            &app_state,
            manager_command_request(
                Method::DELETE,
                &format!("/manager/api/provider/{provider_id}/credentials/{second_key_id}"),
                &enrolled.access_token,
                Some(json!({"expected_revision":second_key["data"]["revision"]})),
                None,
            ),
        )
        .await;
        assert_eq!(
            deleted_key.status(),
            StatusCode::OK,
            "provider key deletion must not require TOTP"
        );

    })
    .await;
}

#[tokio::test]
async fn password_rotation_and_logout_all_verify_totp_at_the_required_command_boundary() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("controller-sensitive-auth-commands-totp.sqlite")
            .await;
    (async {
        let (app_state, now) = create_totp_test_app_state(test_db_context.clone()).await;
        let enrolled = enroll_totp_over_http(&app_state, now.load(Ordering::SeqCst) - 30).await;

        let rotate_request = |current_password: &str, totp_code: Option<&str>| {
            let request = cookie_request(
                Method::POST,
                "/auth/password/rotate",
                &enrolled.cookie,
                Some(&enrolled.access_token),
                json!({
                    "current_password": current_password,
                    "new_password": ROTATED_PASSWORD,
                }),
            );
            match totp_code {
                Some(code) => with_totp_header(request, code),
                None => request,
            }
        };

        let missing = send(&app_state, rotate_request(INITIAL_PASSWORD, None)).await;
        assert_error(missing, StatusCode::PRECONDITION_REQUIRED, 1471).await;
        let invalid = send(&app_state, rotate_request(INITIAL_PASSWORD, Some("abcdef"))).await;
        assert_error(invalid, StatusCode::UNAUTHORIZED, 1472).await;

        let current_code = totp_code_at(&enrolled.manual_secret, now.load(Ordering::SeqCst));
        let wrong_password = send(
            &app_state,
            rotate_request("wrong horse battery staple", Some(&current_code)),
        )
        .await;
        assert_error(wrong_password, StatusCode::UNAUTHORIZED, 1421).await;

        let rotated = send(
            &app_state,
            rotate_request(INITIAL_PASSWORD, Some(&current_code)),
        )
        .await;
        assert_eq!(
            rotated.status(),
            StatusCode::OK,
            "wrong current password must not consume the TOTP step"
        );
        let rotated_cookie = mediator_cookie(&rotated);
        let rotated = response_json(rotated).await;
        assert_eq!(rotated["data"]["totp_state"], "enabled");
        let rotated_access = access_token(&rotated);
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

        let logout_request = |current_password: &str, totp_code: Option<&str>| {
            let request = cookie_request(
                Method::POST,
                "/auth/logout_all",
                &rotated_cookie,
                Some(&rotated_access),
                json!({ "current_password": current_password }),
            );
            match totp_code {
                Some(code) => with_totp_header(request, code),
                None => request,
            }
        };
        let missing = send(&app_state, logout_request(ROTATED_PASSWORD, None)).await;
        assert_error(missing, StatusCode::PRECONDITION_REQUIRED, 1471).await;
        let invalid = send(&app_state, logout_request(ROTATED_PASSWORD, Some("000000"))).await;
        assert_error(invalid, StatusCode::UNAUTHORIZED, 1472).await;
        assert_eq!(
            ManagerAuthInstance::list_active_instances(
                &test_db_context,
                now.load(Ordering::SeqCst)
            )
            .await
            .unwrap()
            .len(),
            1,
            "failed TOTP must not revoke sessions"
        );

        now.fetch_add(30, Ordering::SeqCst);
        let logout_code = totp_code_at(&enrolled.manual_secret, now.load(Ordering::SeqCst));
        let wrong_password = send(
            &app_state,
            logout_request("wrong horse battery staple", Some(&logout_code)),
        )
        .await;
        assert_error(wrong_password, StatusCode::UNAUTHORIZED, 1481).await;
        let logged_out = send(
            &app_state,
            logout_request(ROTATED_PASSWORD, Some(&logout_code)),
        )
        .await;
        assert_eq!(logged_out.status(), StatusCode::OK);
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
    })
    .await;
}

#[tokio::test]
async fn sensitive_command_matrix_fails_closed_when_totp_is_unavailable() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("controller-sensitive-totp-unavailable.sqlite")
            .await;
    assert!(user_transition::apply(&test_db_context, false).unwrap());
    user_transition::install_key_policy_for_test(&test_db_context, 100).await;
    user_transition::install_operation_audit_for_test(&test_db_context).await;
    (async {
        let (app_state, now) = create_totp_test_app_state(test_db_context.clone()).await;
        let enrolled = enroll_totp_over_http(&app_state, now.load(Ordering::SeqCst) - 30).await;
        let create_code = totp_code_at(&enrolled.manual_secret, now.load(Ordering::SeqCst));
        let user = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                "/manager/api/user",
                &enrolled.access_token,
                Some(json!({
                    "username":"unavailable_user", "nickname":"Unavailable User",
                    "currency_code":"USD", "opening_balance_micros":0
                })),
                Some(&create_code),
            ),
        )
        .await;
        assert_eq!(user.status(), StatusCode::OK);
        let user_id = response_json(user).await["data"]["id"]
            .as_i64()
            .expect("User id should exist");
        let key_path = format!("/manager/api/user/{user_id}/keys");
        let created = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                &key_path,
                &enrolled.access_token,
                Some(json!({
                    "name":"unavailable-api-key", "description":null,
                    "is_enabled":true,
                    "expires_at":null
                })),
                Some(&create_code),
            ),
        ).await;
        let status = created.status();
        let created = response_json(created).await;
        assert_eq!(status, StatusCode::OK, "{created}");
        let api_key_id = created["data"]["key"]["id"]
            .as_i64()
            .expect("API key id should exist");
        let api_key_secret = created["data"]["api_key"]
            .as_str()
            .expect("API key secret should exist")
            .to_string();

        let provider = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                "/manager/api/provider",
                &enrolled.access_token,
                Some(json!({
                    "name": "Unavailable Provider",
                    "provider_key": "unavailable-provider",
                    "channel_type": "OPENAI_COMPATIBLE",
                    "channel_config": {
                        "channel_type": "OPENAI_COMPATIBLE",
                        "config": {
                            "base_url": "https://api.example.com/v1",
                            "generation_api_policy": {"default_api": "chat_completions", "disabled_apis": []},
                            "use_proxy": false
                        }
                    },
                    "credential_selection_mode": "QUEUE"
                })),
                None,
            ),
        )
        .await;
        assert_eq!(provider.status(), StatusCode::OK);
        let provider_id = response_json(provider).await["data"]["id"]
            .as_i64()
            .expect("provider id should exist");
        let provider_key = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                &format!("/manager/api/provider/{provider_id}/credentials"),
                &enrolled.access_token,
                Some(json!({
                    "api_key": "sk-unavailable-provider",
                    "description": null
                })),
                None,
            ),
        )
        .await;
        assert_eq!(provider_key.status(), StatusCode::OK);
        let provider_key_id = response_json(provider_key).await["data"]["id"]
            .as_i64()
            .expect("provider key id should exist");

        let credential_before = ManagerCredential::load(&test_db_context)
            .await
            .unwrap()
            .expect("manager credential should exist");
        let sessions_before = ManagerAuthInstance::list_active_instances(
            &test_db_context,
            now.load(Ordering::SeqCst),
        )
        .await
        .unwrap()
        .len();
        let enrolled_context =
            decode_access_token(&enrolled.access_token).expect("enrollment access should decode");
        let app_state = restart_with_corrupt_totp(&app_state, &now).await;
        let restarted_access = app_state
            .admin()
            .auth
            .access_for_session(
                enrolled_context.login_instance_id,
                enrolled_context.credential_epoch,
            )
            .await
            .expect("mediator recovery should rebuild page access after restart");

        let api_commands = [
            (
                Method::POST,
                "/manager/api/user".to_string(),
                Some(json!({
                    "username":"must_not_create", "nickname":"Must Not Create",
                    "currency_code":"USD", "opening_balance_micros":0
                })),
            ),
            (
                Method::POST,
                key_path.clone(),
                Some(json!({
                    "name":"must-not-create", "description":null,
                    "is_enabled":true,
                    "expires_at":null
                })),
            ),
            (
                Method::POST,
                format!("{key_path}/{api_key_id}/reveal"),
                None,
            ),
            (
                Method::POST,
                format!("{key_path}/{api_key_id}/rotate"),
                Some(json!({"expected_revision":0})),
            ),
            (
                Method::POST,
                format!("{key_path}/{api_key_id}/secret"),
                Some(json!({ "expected_revision":0, "api_key": "must-not-replace" })),
            ),
            (
                Method::POST,
                format!("{key_path}/{api_key_id}/revoke"),
                Some(json!({"expected_revision":0})),
            ),
        ];
        for (method, path, payload) in api_commands {
            let response = send_manager(
                &app_state,
                manager_command_request(method.clone(), &path, &restarted_access, payload, None),
            )
            .await;
            let status = response.status();
            let body = response_json(response).await;
            assert_eq!(
                status,
                StatusCode::SERVICE_UNAVAILABLE,
                "{method} {path}: {body}"
            );
            assert_eq!(body["code"].as_u64(), Some(1479), "{method} {path}");
        }
        assert_eq!(app_state.admin().user.list_keys(user_id, 10, 0).await.unwrap().items.len(), 1);
        assert_eq!(
            app_state
                .admin()
                .user
                .reveal_key(user_id, api_key_id)
                .await
                .unwrap()
                .api_key,
            api_key_secret,
            "unavailable TOTP must precede reveal, rotation, replacement, and deletion"
        );

        let provider_reveal = send_manager(
            &app_state,
            manager_command_request(
                Method::POST,
                &format!(
                    "/manager/api/provider/{provider_id}/credentials/{provider_key_id}/reveal"
                ),
                &restarted_access,
                None,
                None,
            ),
        )
        .await;
        assert_error(provider_reveal, StatusCode::SERVICE_UNAVAILABLE, 1479).await;
        assert_eq!(
            app_state
                .admin()
                .provider
                .reveal_provider_credential(provider_id, provider_key_id)
                .await
                .unwrap()
                .api_key,
            "sk-unavailable-provider"
        );

        let rotate = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/password/rotate",
                &enrolled.cookie,
                Some(&restarted_access),
                json!({
                    "current_password": INITIAL_PASSWORD,
                    "new_password": ROTATED_PASSWORD,
                }),
            ),
        )
        .await;
        assert_error(rotate, StatusCode::SERVICE_UNAVAILABLE, 1479).await;

        let logout_all = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/logout_all",
                &enrolled.cookie,
                Some(&restarted_access),
                json!({ "current_password": INITIAL_PASSWORD }),
            ),
        )
        .await;
        assert_error(logout_all, StatusCode::SERVICE_UNAVAILABLE, 1479).await;
        let credential_after = ManagerCredential::load(&test_db_context)
            .await
            .unwrap()
            .expect("manager credential should remain");
        assert_eq!(
            credential_after.password_verifier, credential_before.password_verifier,
            "unavailable TOTP must precede password mutation"
        );
        assert_eq!(
            ManagerAuthInstance::list_active_instances(
                &test_db_context,
                now.load(Ordering::SeqCst)
            )
            .await
            .unwrap()
            .len(),
            sessions_before,
            "unavailable TOTP must precede logout-all revocation"
        );
    })
    .await;
}
