use super::*;

#[tokio::test]
async fn auth_http_bootstrap_login_access_rotate_and_legacy_refresh_removal_contract() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("controller-auth-contract.sqlite").await;

    (async {
        let app_state = create_test_app_state(test_db_context.clone()).await;
        let status = send(
            &app_state,
            empty_request(Method::GET, "/auth/bootstrap/status"),
        )
        .await;
        assert_eq!(
            response_json(status).await["data"]["state"],
            "uninitialized"
        );

        let bootstrap_response = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/bootstrap",
                json!({ "password": INITIAL_PASSWORD }),
            ),
        )
        .await;
        assert_eq!(bootstrap_response.status(), StatusCode::OK);
        let bootstrap_cookie = mediator_cookie(&bootstrap_response);
        let bootstrap_set_cookie = bootstrap_response
            .headers()
            .get(header::SET_COOKIE)
            .expect("bootstrap should set mediator cookie")
            .to_str()
            .expect("cookie should be text")
            .to_string();
        assert!(bootstrap_set_cookie.contains("Path=/ai/manager/api/auth"));
        assert!(bootstrap_set_cookie.contains("HttpOnly"));
        assert!(bootstrap_set_cookie.contains("SameSite=Strict"));
        assert!(!bootstrap_set_cookie.contains("Secure"));
        let bootstrap_body = response_json(bootstrap_response).await;
        assert_eq!(bootstrap_body["data"]["totp_state"], "disabled");
        let bootstrap_access = access_token(&bootstrap_body);

        let duplicate = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/bootstrap",
                json!({ "password": ROTATED_PASSWORD }),
            ),
        )
        .await;
        assert_error(duplicate, StatusCode::CONFLICT, 1401).await;

        let legacy_key = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/login/password",
                json!({ "key": INITIAL_PASSWORD }),
            ),
        )
        .await;
        assert_error(legacy_key, StatusCode::UNPROCESSABLE_ENTITY, 1416).await;

        let removed_single_stage_login = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/login",
                json!({ "password": INITIAL_PASSWORD }),
            ),
        )
        .await;
        assert_eq!(removed_single_stage_login.status(), StatusCode::NOT_FOUND);

        let login_response = send(
            &app_state,
            json_request(
                Method::POST,
                "/auth/login/password",
                json!({ "password": INITIAL_PASSWORD }),
            ),
        )
        .await;
        assert_eq!(login_response.status(), StatusCode::OK);
        let login_cookie = mediator_cookie(&login_response);
        let login_body = response_json(login_response).await;
        assert_eq!(login_body["data"]["state"], "authenticated");
        assert_eq!(login_body["data"]["totp_state"], "disabled");
        let login_access = access_token(&login_body);

        let mismatched_rotate = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/password/rotate",
                &bootstrap_cookie,
                Some(&login_access),
                json!({
                    "current_password": INITIAL_PASSWORD,
                    "new_password": ROTATED_PASSWORD,
                }),
            ),
        )
        .await;
        assert_eq!(mismatched_rotate.status(), StatusCode::UNAUTHORIZED);
        assert!(
            mismatched_rotate
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|value| value
                    .to_str()
                    .is_ok_and(|value| value.contains("Max-Age=0")))
        );
        assert_eq!(response_json(mismatched_rotate).await["code"], json!(1441));

        let rotate_response = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/password/rotate",
                &login_cookie,
                Some(&login_access),
                json!({
                    "current_password": INITIAL_PASSWORD,
                    "new_password": ROTATED_PASSWORD,
                }),
            ),
        )
        .await;
        assert_eq!(rotate_response.status(), StatusCode::OK);
        let rotated_cookie = mediator_cookie(&rotate_response);
        let rotated_access = access_token(&response_json(rotate_response).await);

        let stale_cookie_access = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/access",
                &bootstrap_cookie,
                None,
                json!({}),
            ),
        )
        .await;
        assert_eq!(stale_cookie_access.status(), StatusCode::UNAUTHORIZED);
        assert!(
            stale_cookie_access
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|value| value
                    .to_str()
                    .is_ok_and(|value| value.contains("Max-Age=0")))
        );
        assert_eq!(
            response_json(stale_cookie_access).await["code"],
            json!(1441)
        );

        let access_response = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/access",
                &rotated_cookie,
                None,
                json!({}),
            ),
        )
        .await;
        assert_eq!(access_response.status(), StatusCode::OK);
        assert!(
            access_response.headers().get(header::SET_COOKIE).is_none(),
            "ordinary access retrieval must not reissue mediator cookie"
        );
        let recovered_access = access_token(&response_json(access_response).await);
        assert_eq!(recovered_access, rotated_access);

        let removed_refresh_route = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/refresh_token",
                &rotated_cookie,
                None,
                json!({}),
            ),
        )
        .await;
        assert_eq!(removed_refresh_route.status(), StatusCode::NOT_FOUND);

        let logout_response = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/logout",
                &rotated_cookie,
                None,
                json!({}),
            ),
        )
        .await;
        assert_eq!(logout_response.status(), StatusCode::OK);
        assert!(
            logout_response
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|value| value
                    .to_str()
                    .is_ok_and(|value| value.contains("Max-Age=0")))
        );

        let idempotent_logout = send(
            &app_state,
            cookie_request(
                Method::POST,
                "/auth/logout",
                &rotated_cookie,
                None,
                json!({}),
            ),
        )
        .await;
        assert_eq!(idempotent_logout.status(), StatusCode::OK);
        assert!(
            idempotent_logout
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|value| value
                    .to_str()
                    .is_ok_and(|value| value.contains("Max-Age=0")))
        );

        let stale_bootstrap_access = send_manager(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri("/manager/api/system/overview")
                .header(header::AUTHORIZATION, format!("Bearer {bootstrap_access}"))
                .body(Body::empty())
                .expect("request should build"),
        )
        .await;
        assert_error(stale_bootstrap_access, StatusCode::UNAUTHORIZED, 1433).await;
    })
    .await;
}
