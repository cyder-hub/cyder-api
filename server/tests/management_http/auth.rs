use axum::{
    body::to_bytes,
    http::{Method, StatusCode, header},
};
use cyder_database::{
    api_key::{ApiKeyIssuance, generate_api_key_secret},
    user::{CreateUserKeyInput, UserKeyRepository},
};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::native_http::{application, request, send};

#[test]
fn native_user_login_routes_create_reset_and_admin_guard() {
    crate::native_http::run_child("auth::user_login_child");
}

#[tokio::test]
#[ignore = "exact child entry invoked by the native HTTP parent; owns its CONFIG process"]
async fn user_login_child() {
    let (database, _, router) = application().await;
    let auth = "/api/auth";
    let admin = "/api/admin";

    let mut invalid = request(Method::POST, "/api/auth/access", None, Some(json!({})));
    invalid.headers_mut().insert(
        header::COOKIE,
        format!("{}=invalid-old-mediator", "cyder_session_dev")
            .parse()
            .unwrap(),
    );
    let failed = router.clone().oneshot(invalid).await.unwrap();
    assert_eq!(failed.status(), StatusCode::UNAUTHORIZED);
    assert!(failed.headers().get(header::SET_COOKIE).is_none());
    let failed: Value =
        serde_json::from_slice(&to_bytes(failed.into_body(), 64 * 1024).await.unwrap()).unwrap();
    assert_eq!(failed["code"], 1410);

    let (status, bootstrapped, no_store) = send(
        &router,
        request(
            Method::POST,
            &format!("{auth}/bootstrap"),
            None,
            Some(json!({"password": crate::native_http::password()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(no_store);
    let admin_access = bootstrapped["data"]["access_token"].as_str().unwrap();

    let (status, defaults, _) = send(
        &router,
        request(
            Method::GET,
            &format!("{admin}/user/defaults"),
            Some(admin_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(defaults["data"]["default_currency"], "USD");

    let (status, approval, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{auth}/reauth"),
            Some(admin_access),
            Some(json!({"scope":"user_create","method":"password","password":crate::native_http::password()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ticket = approval["data"]["approval_ticket"].as_str().unwrap();
    let (status, _, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{admin}/user/"),
            Some(admin_access),
            Some(json!({"username":"http_user","nickname":"HTTP User","opening_balance_micros":0,"approval_ticket":ticket,"role":"admin"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let password_canary = "UNTRUSTED_CREATE_PASSWORD_CANARY";
    let (status, invalid, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{admin}/user/"),
            Some(admin_access),
            Some(json!({"username":"http_user","nickname":"HTTP User","opening_balance_micros":0,"approval_ticket":ticket,"password":password_canary})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(!invalid.to_string().contains(password_canary));
    let (status, created, no_store) = send(
        &router,
        request(
            Method::POST,
            &format!("{admin}/user/"),
            Some(admin_access),
            Some(json!({"username":"http_user","nickname":"HTTP User","opening_balance_micros":0,"approval_ticket":ticket})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(no_store);
    assert_eq!(created["data"]["user"]["role"], "user");
    assert!(created["data"]["user"].get("has_password").is_none());
    assert_eq!(created["data"]["user"]["credential_revision"], 1);
    assert_eq!(created["data"]["user"]["wallet"]["currency_code"], "USD");
    let user_id = created["data"]["user"]["id"].as_i64().unwrap();
    let password = created["data"]["password"].as_str().unwrap();
    let downstream_secret = generate_api_key_secret();
    let issuance = ApiKeyIssuance::new(
        database.id_generator().generate_id(),
        &downstream_secret,
        None,
    );
    UserKeyRepository::issue(
        &database,
        CreateUserKeyInput {
            user_id,
            name: "http-contract-key".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: chrono::Utc::now().timestamp_millis(),
        },
        &issuance,
    )
    .await
    .unwrap();
    let (status, _, _) = send(
        &router,
        request(Method::GET, "/api/me", Some(&downstream_secret), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, fetched, _) = send(
        &router,
        request(
            Method::GET,
            &format!("{admin}/user/{user_id}"),
            Some(admin_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(fetched["data"].get("password").is_none());
    let (status, logged_in, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{auth}/login/password"),
            None,
            Some(json!({"username":"http_user","password":password})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let user_access = logged_in["data"]["access_token"].as_str().unwrap();
    let (status, _, _) = send(
        &router,
        request(Method::GET, "/ai/models", Some(user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = send(
        &router,
        request(
            Method::GET,
            &format!("{admin}/user/"),
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, me, _) = send(
        &router,
        request(Method::GET, "/api/me", Some(user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["data"]["username"], "http_user");

    let (status, approval, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{auth}/reauth"),
            Some(admin_access),
            Some(json!({"scope":"user_password_reset","method":"password","password":crate::native_http::password()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ticket = approval["data"]["approval_ticket"].as_str().unwrap();
    let (status, reset, no_store) = send(
        &router,
        request(
            Method::POST,
            &format!("{admin}/user/{user_id}/password/reset"),
            Some(admin_access),
            Some(json!({"expected_credential_revision":1,"approval_ticket":ticket})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(no_store);
    assert_eq!(reset["data"]["credential_revision"], 2);
    assert_ne!(reset["data"]["password"], password);
    let (status, approval, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{auth}/reauth"),
            Some(admin_access),
            Some(json!({"scope":"user_password_reset","method":"password","password":crate::native_http::password()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let admin_id = bootstrapped["data"]["subject"]["user_id"].as_i64().unwrap();
    let (status, rejected, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{admin}/user/{admin_id}/password/reset"),
            Some(admin_access),
            Some(json!({"expected_credential_revision":1,"approval_ticket":approval["data"]["approval_ticket"]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(rejected.get("password").is_none());
    let (status, _, _) = send(
        &router,
        request(Method::GET, "/api/me", Some(user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{auth}/login/password"),
            None,
            Some(json!({"username":"http_user","password":password})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, new_login, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{auth}/login/password"),
            None,
            Some(json!({"username":"http_user","password":reset["data"]["password"]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let new_user_access = new_login["data"]["access_token"].as_str().unwrap();
    let (status, disabled, _) = send(
        &router,
        request(
            Method::PUT,
            &format!("{admin}/user/{user_id}"),
            Some(admin_access),
            Some(json!({
                "expected_revision": 0,
                "expected_policy_revision": 1,
                "nickname": "HTTP User",
                "is_enabled": false,
                "rate_limit_rpm": null,
                "max_concurrent_requests": null
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(disabled["data"]["is_enabled"], false);
    let (status, _, _) = send(
        &router,
        request(Method::GET, "/api/me", Some(new_user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
