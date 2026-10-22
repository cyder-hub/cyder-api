use super::*;

#[tokio::test]
async fn auth_http_logout_all_revokes_current_and_other_sessions() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("controller-auth-logout-all.sqlite").await;

    (async {
        let app_state = create_test_app_state(test_db_context.clone()).await;
        let first_response = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/bootstrap",
                json!({ "password": INITIAL_PASSWORD }),
            ),
        )
        .await;
        assert_eq!(first_response.status(), StatusCode::OK);
        let first_cookie = mediator_cookie(&first_response);
        let first_access = access_token(&response_json(first_response).await);
        let second_response = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/login/password",
                json!({ "password": INITIAL_PASSWORD }),
            ),
        )
        .await;
        assert_eq!(second_response.status(), StatusCode::OK);
        let second_cookie = mediator_cookie(&second_response);
        let second_access = access_token(&response_json(second_response).await);

        let mismatch = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/logout_all",
                &first_cookie,
                Some(&second_access),
                json!({ "current_password": INITIAL_PASSWORD }),
            ),
        )
        .await;
        assert_eq!(mismatch.status(), StatusCode::UNAUTHORIZED);
        assert!(
            mismatch
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|value| value
                    .to_str()
                    .is_ok_and(|value| value.contains("Max-Age=0")))
        );
        assert_eq!(response_json(mismatch).await["code"], json!(1441));

        let logout_all_response = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/logout_all",
                &second_cookie,
                Some(&second_access),
                json!({ "current_password": INITIAL_PASSWORD }),
            ),
        )
        .await;
        assert_eq!(logout_all_response.status(), StatusCode::OK);
        assert!(
            logout_all_response
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|value| value
                    .to_str()
                    .is_ok_and(|value| value.contains("Max-Age=0")))
        );
        assert_eq!(
            response_json(logout_all_response).await["data"]["revoked_sessions"],
            json!(2)
        );

        for access_token in [first_access, second_access] {
            let response = send_manager(
                &app_state,
                Request::builder()
                    .method(Method::GET)
                    .uri("/manager/api/system/overview")
                    .header(header::AUTHORIZATION, format!("Bearer {access_token}"))
                    .body(Body::empty())
                    .expect("request should build"),
            )
            .await;
            assert_error(response, StatusCode::UNAUTHORIZED, 1435).await;
        }
    })
    .await;
}

#[tokio::test]
async fn auth_http_sensitive_storage_failures_preserve_or_delete_browser_state_by_contract() {
    let test_db_context = TestDatabase::new_sqlite_source16_default(
        "controller-auth-sensitive-storage-failures.sqlite",
    )
    .await;
    assert!(user_transition::apply(&test_db_context, false).unwrap());

    (async {
        let app_state = create_test_app_state(test_db_context.clone()).await;
        app_state
            .start_background_workers()
            .await
            .expect("auth fixture should satisfy the Manager startup barrier");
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
        let access = access_token(&response_json(bootstrap).await);

        test_db_context
            .execute_sqlite_batch("DROP TABLE manager_auth_instance")
            .await
            .expect("session table should drop");

        let rotate_failure = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/password/rotate",
                &cookie,
                Some(&access),
                json!({
                    "current_password": INITIAL_PASSWORD,
                    "new_password": ROTATED_PASSWORD,
                }),
            ),
        )
        .await;
        assert!(
            rotate_failure.headers().get(header::SET_COOKIE).is_none(),
            "transaction failure must preserve the caller cookie"
        );
        assert_error(rotate_failure, StatusCode::SERVICE_UNAVAILABLE, 1426).await;

        let logout_all_failure = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/logout_all",
                &cookie,
                Some(&access),
                json!({ "current_password": INITIAL_PASSWORD }),
            ),
        )
        .await;
        assert!(
            logout_all_failure
                .headers()
                .get(header::SET_COOKIE)
                .is_none(),
            "logout-all storage failure must preserve the caller cookie"
        );
        assert_error(logout_all_failure, StatusCode::SERVICE_UNAVAILABLE, 1484).await;

        let logout_failure = send(
            &app_state,
            cookie_request(Method::POST, "/auth/logout", &cookie, None, json!({})),
        )
        .await;
        assert!(
            logout_failure
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|value| value
                    .to_str()
                    .is_ok_and(|value| value.contains("Max-Age=0"))),
            "current logout storage failure must delete the caller cookie"
        );
        assert_error(logout_failure, StatusCode::SERVICE_UNAVAILABLE, 1451).await;

        let still_valid = send_manager(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri("/manager/api/system/overview")
                .header(header::AUTHORIZATION, format!("Bearer {access}"))
                .body(Body::empty())
                .expect("request should build"),
        )
        .await;
        assert_eq!(
            still_valid.status(),
            StatusCode::OK,
            "failed persistent mutations must not alter in-memory authentication state"
        );
        app_state.shutdown_persistence().await;
    })
    .await;
}

#[tokio::test]
async fn auth_http_rejects_bad_headers_and_oversized_or_legacy_bodies() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("controller-auth-rejections.sqlite").await;

    (async {
        let app_state = create_test_app_state(test_db_context.clone()).await;
        let missing_mediator = send(&app_state, empty_request(Method::POST, "/auth/access")).await;
        assert_error(missing_mediator, StatusCode::UNAUTHORIZED, 1441).await;

        let bad_logout = send(
            &app_state,
            auth_request(Method::POST, "/auth/logout", "invalid", json!({})),
        )
        .await;
        assert_eq!(bad_logout.status(), StatusCode::OK);
        assert!(
            bad_logout
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|value| value
                    .to_str()
                    .is_ok_and(|value| value.contains("Max-Age=0")))
        );

        let oversized = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/bootstrap",
                json!({ "password": "x".repeat(5_000) }),
            ),
        )
        .await;
        assert_error(oversized, StatusCode::UNPROCESSABLE_ENTITY, 1402).await;
    })
    .await;
}

#[test]
fn mediator_cookie_policy_uses_secure_prefix_and_matching_delete_attributes_in_production() {
    let policy = mediator_cookie_policy_for(Some("https://admin.example.com"), "/ai/");
    assert_eq!(policy.name, "__Secure-cyder_manager_session");
    assert_eq!(policy.path, "/ai/manager/api/auth");
    assert!(policy.secure);

    let expires_at = get_current_timestamp() + 3_600;
    let cookie = mediator_cookie_value_for(&policy, "mediator-token", expires_at)
        .to_str()
        .expect("cookie should be text")
        .to_string();
    assert!(cookie.starts_with("__Secure-cyder_manager_session=mediator-token;"));
    assert!(cookie.contains("Path=/ai/manager/api/auth"));
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Strict"));
    assert!(cookie.contains("Secure"));
    assert!(cookie.contains("Max-Age="));
    assert!(cookie.contains("Expires="));
    assert!(!cookie.contains("Domain="));

    let deleted = deleted_mediator_cookie_value_for(&policy)
        .to_str()
        .expect("deletion cookie should be text")
        .to_string();
    assert!(deleted.starts_with("__Secure-cyder_manager_session=;"));
    assert!(deleted.contains("Path=/ai/manager/api/auth"));
    assert!(deleted.contains("Max-Age=0"));
    assert!(deleted.contains("HttpOnly"));
    assert!(deleted.contains("SameSite=Strict"));
    assert!(deleted.contains("Secure"));
    assert!(!deleted.contains("Domain="));
}

#[tokio::test]
async fn auth_http_browser_boundary_rejects_unsafe_requests_before_credentials_change() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("controller-auth-browser-boundary.sqlite").await;

    (async {
        let app_state = create_test_app_state(test_db_context.clone()).await;

        for path in [
            "/auth/bootstrap",
            "/auth/login/password",
            "/auth/login/totp",
            "/auth/reauth",
            "/auth/recovery/start",
            "/auth/recovery/confirm",
            "/auth/totp/enroll/start",
            "/auth/totp/enroll/confirm",
            "/auth/totp/replace/start",
            "/auth/totp/replace/confirm",
            "/auth/totp/disable",
            "/auth/access",
            "/auth/password/rotate",
            "/auth/logout",
            "/auth/logout_all",
        ] {
            let mut missing_origin =
                json_request(Method::POST, path, json!({ "password": INITIAL_PASSWORD }));
            missing_origin.headers_mut().remove(header::ORIGIN);
            assert_error(
                send(&app_state, missing_origin).await,
                StatusCode::FORBIDDEN,
                1461,
            )
            .await;
        }

        let mut origin_with_path = json_request(
            Method::POST,
            "/auth/bootstrap",
            json!({ "password": INITIAL_PASSWORD }),
        );
        origin_with_path.headers_mut().insert(
            header::ORIGIN,
            "http://127.0.0.1:29528/path"
                .parse()
                .expect("origin should parse as a header"),
        );
        assert_error(
            send(&app_state, origin_with_path).await,
            StatusCode::FORBIDDEN,
            1461,
        )
        .await;

        let mut cross_site = json_request(
            Method::POST,
            "/auth/bootstrap",
            json!({ "password": INITIAL_PASSWORD }),
        );
        cross_site.headers_mut().insert(
            "sec-fetch-site",
            "cross-site".parse().expect("fetch site should parse"),
        );
        assert_error(
            send(&app_state, cross_site).await,
            StatusCode::FORBIDDEN,
            1461,
        )
        .await;

        let mut missing_custom_header = json_request(
            Method::POST,
            "/auth/bootstrap",
            json!({ "password": INITIAL_PASSWORD }),
        );
        missing_custom_header
            .headers_mut()
            .remove("x-cyder-manager-auth");
        assert_error(
            send(&app_state, missing_custom_header).await,
            StatusCode::FORBIDDEN,
            1461,
        )
        .await;

        let mut wrong_content_type = json_request(
            Method::POST,
            "/auth/bootstrap",
            json!({ "password": INITIAL_PASSWORD }),
        );
        wrong_content_type.headers_mut().insert(
            header::CONTENT_TYPE,
            "text/plain".parse().expect("content type should parse"),
        );
        assert_error(
            send(&app_state, wrong_content_type).await,
            StatusCode::FORBIDDEN,
            1461,
        )
        .await;

        let non_loopback = send_from(
            &app_state,
            json_request(
                Method::POST,
                "/auth/bootstrap",
                json!({ "password": INITIAL_PASSWORD }),
            ),
            SocketAddr::from(([192, 0, 2, 10], 31_004)),
        )
        .await;
        assert_error(non_loopback, StatusCode::FORBIDDEN, 1461).await;

        let valid = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/bootstrap",
                json!({ "password": INITIAL_PASSWORD }),
            ),
        )
        .await;
        assert_eq!(valid.status(), StatusCode::OK);
    })
    .await;
}

#[tokio::test]
async fn auth_http_login_rate_limit_uses_peer_ip_and_ignores_forwarded_headers() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("controller-auth-peer-rate-limit.sqlite").await;

    (async {
        let app_state = create_test_app_state(test_db_context.clone()).await;
        app_state
            .admin()
            .auth
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("bootstrap should succeed");
        let first_peer = SocketAddr::from(([127, 0, 0, 10], 31_001));
        let second_peer = SocketAddr::from(([127, 0, 0, 11], 31_002));

        for index in 0..5 {
            let mut request = json_request(
                Method::POST,
                "/auth/login/password",
                json!({ "password": "wrong horse battery staple" }),
            );
            request.headers_mut().insert(
                "x-forwarded-for",
                format!("198.51.100.{}", index + 1)
                    .parse()
                    .expect("forwarded header should parse"),
            );
            request.headers_mut().insert(
                "x-real-ip",
                format!("203.0.113.{}", index + 1)
                    .parse()
                    .expect("real ip header should parse"),
            );
            let response = send_from(&app_state, request, first_peer).await;
            assert_error(response, StatusCode::UNAUTHORIZED, 1412).await;
        }

        let mut locked_request = json_request(
            Method::POST,
            "/auth/login/password",
            json!({ "password": INITIAL_PASSWORD }),
        );
        locked_request.headers_mut().insert(
            "forwarded",
            "for=203.0.113.200"
                .parse()
                .expect("forwarded header should parse"),
        );
        let locked = send_from(&app_state, locked_request, first_peer).await;
        let retry_after = locked
            .headers()
            .get(header::RETRY_AFTER)
            .expect("source lock should expose Retry-After")
            .to_str()
            .expect("Retry-After should be text")
            .parse::<u64>()
            .expect("Retry-After should be numeric");
        assert!((1..=60).contains(&retry_after));
        assert_error(locked, StatusCode::TOO_MANY_REQUESTS, 1417).await;

        let independent = send_from(
            &app_state,
            json_request(
                Method::POST,
                "/auth/login/password",
                json!({ "password": INITIAL_PASSWORD }),
            ),
            second_peer,
        )
        .await;
        assert_eq!(independent.status(), StatusCode::OK);
    })
    .await;
}

#[tokio::test]
async fn auth_http_login_rate_limit_uses_client_identity_from_trusted_proxy() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("controller-auth-forwarded-rate-limit.sqlite")
            .await;

    (async {
        let app_state = create_test_app_state(test_db_context.clone()).await;
        app_state
            .admin()
            .auth
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("bootstrap should succeed");
        let resolver = Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig {
            trusted_proxy_cidrs: vec!["127.0.0.9/32".parse().expect("test CIDR should parse")],
            max_forwarded_hops: 8,
        }));
        let trusted_peer = SocketAddr::from(([127, 0, 0, 9], 31_003));

        for _ in 0..5 {
            let mut request = json_request(
                Method::POST,
                "/manager/api/auth/login/password",
                json!({ "password": "wrong horse battery staple" }),
            );
            request.headers_mut().insert(
                "forwarded",
                "for=198.51.100.10"
                    .parse()
                    .expect("forwarded header should parse"),
            );
            let response = send_manager_with_resolver(
                &app_state,
                request,
                Arc::clone(&resolver),
                trusted_peer,
            )
            .await;
            assert_error(response, StatusCode::UNAUTHORIZED, 1412).await;
        }

        let mut locked_request = json_request(
            Method::POST,
            "/manager/api/auth/login/password",
            json!({ "password": INITIAL_PASSWORD }),
        );
        locked_request.headers_mut().insert(
            "forwarded",
            "for=198.51.100.10"
                .parse()
                .expect("forwarded header should parse"),
        );
        let locked = send_manager_with_resolver(
            &app_state,
            locked_request,
            Arc::clone(&resolver),
            trusted_peer,
        )
        .await;
        assert_error(locked, StatusCode::TOO_MANY_REQUESTS, 1417).await;

        let mut independent_request = json_request(
            Method::POST,
            "/manager/api/auth/login/password",
            json!({ "password": INITIAL_PASSWORD }),
        );
        independent_request.headers_mut().insert(
            "forwarded",
            "for=198.51.100.11"
                .parse()
                .expect("forwarded header should parse"),
        );
        let independent =
            send_manager_with_resolver(&app_state, independent_request, resolver, trusted_peer)
                .await;
        assert_eq!(independent.status(), StatusCode::OK);
    })
    .await;
}

#[tokio::test]
async fn manager_router_access_guard_enforces_the_in_memory_credential_epoch() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-access-guard.sqlite").await;
    assert!(user_transition::apply(&test_db_context, false).unwrap());

    (async {
        let app_state = create_test_app_state(test_db_context.clone()).await;
        app_state
            .start_background_workers()
            .await
            .expect("manager access fixture should satisfy the startup barrier");
        let public_status = send_manager(
            &app_state,
            empty_request(Method::GET, "/manager/api/auth/bootstrap/status"),
        )
        .await;
        assert_eq!(public_status.status(), StatusCode::OK);

        let missing = send_manager(
            &app_state,
            empty_request(Method::GET, "/manager/api/system/overview"),
        )
        .await;
        assert_error(missing, StatusCode::UNAUTHORIZED, 1431).await;

        let invalid = send_manager(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri("/manager/api/system/overview")
                .header(header::AUTHORIZATION, "Bearer invalid")
                .body(Body::empty())
                .expect("request should build"),
        )
        .await;
        assert_error(invalid, StatusCode::UNAUTHORIZED, 1432).await;

        let initial = app_state
            .admin()
            .auth
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("bootstrap should succeed");
        let initial_context =
            decode_access_token(&initial.access_token).expect("initial access should decode");
        let accepted = send_manager(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri("/manager/api/system/overview")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", initial.access_token),
                )
                .body(Body::empty())
                .expect("request should build"),
        )
        .await;
        assert_eq!(accepted.status(), StatusCode::OK);

        let rotated = app_state
            .admin()
            .auth
            .rotate_password(
                &initial_context,
                SocketAddr::from(([127, 0, 0, 1], 31_000)).ip(),
                None,
                INITIAL_PASSWORD,
                ROTATED_PASSWORD,
            )
            .await
            .expect("rotation should succeed");
        let stale = send_manager(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri("/manager/api/system/overview")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", initial.access_token),
                )
                .body(Body::empty())
                .expect("request should build"),
        )
        .await;
        assert_error(stale, StatusCode::UNAUTHORIZED, 1433).await;

        let accepted_after_rotation = send_manager(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri("/manager/api/system/overview")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", rotated.access_token),
                )
                .body(Body::empty())
                .expect("request should build"),
        )
        .await;
        assert_eq!(accepted_after_rotation.status(), StatusCode::OK);

        let rotated_context =
            decode_access_token(&rotated.access_token).expect("rotated access should decode");
        app_state
            .admin()
            .auth
            .logout_session(
                rotated_context.login_instance_id,
                rotated_context.credential_epoch,
            )
            .await
            .expect("logout should revoke the rotated session");
        let revoked = send_manager(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri("/manager/api/system/overview")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", rotated.access_token),
                )
                .body(Body::empty())
                .expect("request should build"),
        )
        .await;
        assert_error(revoked, StatusCode::UNAUTHORIZED, 1435).await;
        app_state.shutdown_persistence().await;
    })
    .await;
}

#[tokio::test]
async fn manager_router_access_guard_reports_unavailable_session_registry() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-access-session-unavailable.sqlite")
            .await;

    (async {
        let initial_state = create_test_app_state(test_db_context.clone()).await;
        let tokens = initial_state
            .admin()
            .auth
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("bootstrap should succeed");

        test_db_context
            .execute_sqlite_batch("DROP TABLE manager_auth_instance")
            .await
            .expect("session table should drop");

        let unavailable_state = create_test_app_state(test_db_context.clone()).await;
        let response = send_manager(
            &unavailable_state,
            Request::builder()
                .method(Method::GET)
                .uri("/manager/api/system/overview")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", tokens.access_token),
                )
                .body(Body::empty())
                .expect("request should build"),
        )
        .await;
        assert_error(response, StatusCode::SERVICE_UNAVAILABLE, 1436).await;
        assert!(unavailable_state.max_body_size() > 0);
    })
    .await;
}

#[tokio::test]
async fn manager_router_access_guard_reports_unavailable_corrupt_credential() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-access-guard-corrupt.sqlite").await;

    (async {
        ManagerCredential::insert_unchecked_for_test(
            &test_db_context,
            NewManagerCredential {
                password_verifier: "not-a-phc-but-long-enough".to_string(),
                credential_epoch: uuid::Uuid::new_v4().to_string(),
                now: 1,
            },
        )
        .await
        .expect("corrupt fixture should persist");
        let app_state = create_test_app_state(test_db_context.clone()).await;
        let now = get_current_timestamp();
        let access_token = issue_access_token(
            MANAGER_ID,
            1,
            &generate_token_jti(),
            cyder_database::manager_auth::INITIAL_SESSION_VERSION,
            &uuid::Uuid::new_v4(),
            now,
        );
        let response = send_manager(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri("/manager/api/system/overview")
                .header(header::AUTHORIZATION, format!("Bearer {access_token}"))
                .body(Body::empty())
                .expect("request should build"),
        )
        .await;
        assert_error(response, StatusCode::SERVICE_UNAVAILABLE, 1434).await;
    })
    .await;
}
