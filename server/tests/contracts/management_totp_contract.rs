#![cfg(unix)]

use argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{PasswordHasher, SaltString},
};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::connect_info::ConnectInfo,
    http::{Method, Request, StatusCode, header},
};
use cyder_database::user_auth::{
    CreateAuthenticatedUserInput, UserAuthRepository, UserSecurityMutationInput,
};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    user::{ExpectedUserRevisions, UserRole},
};
use serde_json::{Value, json};
use std::net::SocketAddr;
use tower::ServiceExt;

const PASSWORD: &str = "synthetic User TOTP HTTP password 123";
fn request(method: Method, path: &str, access: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut b = Request::builder()
        .method(method)
        .uri(path)
        .header(header::ORIGIN, "http://127.0.0.1:29528")
        .header("sec-fetch-site", "same-origin")
        .header("x-cyder-auth", "1");
    if let Some(token) = access {
        b = b.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let body = if let Some(body) = body {
        b = b.header(header::CONTENT_TYPE, "application/json");
        Body::from(body.to_string())
    } else {
        Body::empty()
    };
    let mut request = b.body(body).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 32100))));
    request
}
async fn send(router: &Router, request: Request<Body>) -> (StatusCode, Value, Option<String>) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .map(|v| v.to_str().unwrap().to_owned());
    let body =
        serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap()).unwrap();
    (status, body, cookie)
}
fn code(secret: &str, following_step: bool) -> zeroize::Zeroizing<String> {
    let now = chrono::Utc::now().timestamp();
    cyder_domain::auth::generate_totp_code(secret, now + if following_step { 30 } else { 0 })
        .unwrap()
}
async fn approval(router: &Router, access: &str, scope: &str, secret: Option<&str>) -> String {
    let body = if let Some(secret) = secret {
        json!({"scope":scope,"method":"totp","totp_code":code(secret,true).as_str()})
    } else {
        json!({"scope":scope,"method":"password","password":PASSWORD})
    };
    let (status, result, _) = send(
        router,
        request(Method::POST, "/api/auth/reauth", Some(access), Some(body)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    result["data"]["approval_ticket"]
        .as_str()
        .unwrap()
        .to_owned()
}
async fn setup(router: &Router, access: &str, operation: &str, prior: Option<&str>) -> Value {
    let ticket = approval(router, access, "totp_manage", prior).await;
    let (status, result, _) = send(
        router,
        request(
            Method::POST,
            &format!("/api/auth/totp/{operation}/start"),
            Some(access),
            Some(json!({"approval_ticket":ticket})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    result["data"].clone()
}
async fn confirm(router: &Router, path: &str, setup: &Value) -> Value {
    let secret = setup["manual_secret"].as_str().unwrap();
    let (status,result,cookie)=send(router,request(Method::POST,path,None,Some(json!({"setup_challenge":setup["setup_challenge"],"totp_code":code(secret,false).as_str()})))).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(cookie.is_some());
    assert_eq!(
        result["data"]["recovery_codes"].as_array().unwrap().len(),
        10
    );
    result["data"].clone()
}

// Each identity owns a fresh process and the same bounded lifecycle deadline.
async fn role_totp_lifecycle(selected_role: UserRole) {
    let (database, state, router) = crate::native_http::application().await;
    let (status, bootstrap, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/bootstrap",
            None,
            Some(json!({"password":PASSWORD})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{bootstrap}");
    let mut actors = vec![];
    if selected_role == UserRole::Admin {
        actors.push((
            "admin".to_owned(),
            "admin",
            bootstrap["data"]["access_token"]
                .as_str()
                .unwrap()
                .to_owned(),
        ));
    }
    let params = Params::new(65_536, 3, 4, Some(32)).unwrap();
    let verifier = Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(
            PASSWORD.as_bytes(),
            &SaltString::encode_b64(b"totp-http-salt01").unwrap(),
        )
        .unwrap()
        .to_string();
    for (name, role) in [
        ("totp_manager", UserRole::Manager),
        ("totp_user", UserRole::User),
    ]
    .into_iter()
    .filter(|(_, role)| *role == selected_role)
    {
        let now = chrono::Utc::now().timestamp_millis();
        let created = UserAuthRepository::create_user(
            &database,
            CreateAuthenticatedUserInput {
                username: name.into(),
                nickname: name.into(),
                currency: AccountCurrency::Usd,
                opening_balance: ManagerAmountMicros::try_new(25).unwrap(),
                password_verifier: verifier.clone(),
                credential_epoch: uuid::Uuid::new_v4().to_string(),
                now_ms: now,
            },
        )
        .await
        .unwrap();
        if role == UserRole::Manager {
            UserAuthRepository::change_user_role(
                &database,
                UserSecurityMutationInput {
                    user_id: created.user_id,
                    expected: ExpectedUserRevisions {
                        revision: 0,
                        credential_revision: 1,
                    },
                    new_epoch: uuid::Uuid::new_v4().to_string(),
                    now_ms: now,
                },
                role,
            )
            .await
            .unwrap();
        }
        let (status, login, _) = send(
            &router,
            request(
                Method::POST,
                "/api/auth/login/password",
                None,
                Some(json!({"username":name,"password":PASSWORD})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{login}");
        actors.push((
            name.to_owned(),
            role.as_str(),
            login["data"]["access_token"].as_str().unwrap().to_owned(),
        ));
    }
    for (name, role, mut access) in actors {
        let (status, initial, _) = send(
            &router,
            request(Method::GET, "/api/auth/totp/status", Some(&access), None),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{initial}");
        assert_eq!(initial["data"]["enabled"], false);
        if role != "admin" {
            for scope in [
                "user_create",
                "user_password_reset",
                "user_role_change",
                "user_totp_clear",
            ] {
                assert_eq!(
                    send(
                        &router,
                        request(
                            Method::POST,
                            "/api/auth/reauth",
                            Some(&access),
                            Some(json!({"scope":scope,"method":"password","password":PASSWORD}))
                        )
                    )
                    .await
                    .0,
                    StatusCode::FORBIDDEN
                );
            }
        }
        let enrolled_setup = setup(&router, &access, "enroll", None).await;
        assert!(
            enrolled_setup["otpauth_uri"]
                .as_str()
                .unwrap()
                .starts_with(&format!("otpauth://totp/Cyder:{name}?"))
        );
        let enrolled = confirm(&router, "/api/auth/totp/enroll/confirm", &enrolled_setup).await;
        assert_eq!(enrolled["subject"]["username"], name);
        assert_eq!(enrolled["subject"]["role"], role);
        assert_eq!(
            send(
                &router,
                request(Method::GET, "/api/me", Some(&access), None)
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        access = enrolled["access_token"].as_str().unwrap().to_owned();
        let replaced_setup = setup(
            &router,
            &access,
            "replace",
            Some(enrolled_setup["manual_secret"].as_str().unwrap()),
        )
        .await;
        let replaced = confirm(&router, "/api/auth/totp/replace/confirm", &replaced_setup).await;
        assert_eq!(replaced["subject"]["role"], role);
        access = replaced["access_token"].as_str().unwrap().to_owned();
        let (status, challenge, cookie) = send(
            &router,
            request(
                Method::POST,
                "/api/auth/login/password",
                None,
                Some(json!({"username":name,"password":PASSWORD})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{challenge}");
        assert_eq!(challenge["data"]["state"], "totp_required");
        assert!(
            cookie.is_some_and(
                |value| value.starts_with("cyder_session_dev=;") && value.contains("Max-Age=0")
            ),
            "TOTP challenge clears the previous browser cookie"
        );
        let login_body = json!({"login_challenge":challenge["data"]["login_challenge"],"totp_code":code(replaced_setup["manual_secret"].as_str().unwrap(),true).as_str()});
        let (status, login, cookie) = send(
            &router,
            request(
                Method::POST,
                "/api/auth/login/totp",
                None,
                Some(login_body.clone()),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{login}");
        assert!(cookie.is_some());
        assert_eq!(login["data"]["subject"]["role"], role);
        if role == "user" {
            assert_eq!(
                send(
                    &router,
                    request(Method::POST, "/api/auth/login/totp", None, Some(login_body))
                )
                .await
                .0,
                StatusCode::UNAUTHORIZED
            );
        }
        let recovery_body = json!({"username":name,"password":PASSWORD,"recovery_code":replaced["recovery_codes"][0]});
        let (status, recovery, _) = send(
            &router,
            request(
                Method::POST,
                "/api/auth/recovery/start",
                None,
                Some(recovery_body.clone()),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{recovery}");
        assert_eq!(
            send(
                &router,
                request(Method::GET, "/api/me", Some(&access), None)
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        if role == "user" {
            assert_eq!(
                send(
                    &router,
                    request(
                        Method::POST,
                        "/api/auth/recovery/start",
                        None,
                        Some(recovery_body)
                    )
                )
                .await
                .0,
                StatusCode::UNAUTHORIZED
            );
        }
        let recovered = confirm(&router, "/api/auth/recovery/confirm", &recovery["data"]).await;
        assert_eq!(recovered["subject"]["role"], role);
        access = recovered["access_token"].as_str().unwrap().to_owned();
        let ticket = approval(
            &router,
            &access,
            "totp_manage",
            Some(recovery["data"]["manual_secret"].as_str().unwrap()),
        )
        .await;
        let (status, disabled, _) = send(
            &router,
            request(
                Method::POST,
                "/api/auth/totp/disable",
                Some(&access),
                Some(json!({"approval_ticket":ticket})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{disabled}");
        assert_eq!(disabled["data"]["subject"]["role"], role);
        let access = disabled["data"]["access_token"].as_str().unwrap();
        let (status, status_body, _) = send(
            &router,
            request(Method::GET, "/api/auth/totp/status", Some(access), None),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{status_body}");
        assert_eq!(status_body["data"]["enabled"], false);
        let (status, login, _) = send(
            &router,
            request(
                Method::POST,
                "/api/auth/login/password",
                None,
                Some(json!({"username":name,"password":PASSWORD})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{login}");
        assert_eq!(login["data"]["state"], "authenticated");
        assert_eq!(login["data"]["subject"]["role"], role);
    }
    state.shutdown_persistence().await;
    database.close_and_drain().await;
}

#[tokio::test]
#[ignore = "exact native contract child; independent CONFIG process"]
async fn admin_totp_lifecycle_child() {
    role_totp_lifecycle(UserRole::Admin).await;
}

#[tokio::test]
#[ignore = "exact native contract child; independent CONFIG process"]
async fn manager_totp_lifecycle_child() {
    role_totp_lifecycle(UserRole::Manager).await;
}

#[tokio::test]
#[ignore = "exact native contract child; independent CONFIG process"]
async fn user_totp_lifecycle_child() {
    role_totp_lifecycle(UserRole::User).await;
}

#[test]
fn production_three_roles_totp_enroll_replace_login_recover_disable() {
    for case in [
        "management_totp_contract::admin_totp_lifecycle_child",
        "management_totp_contract::manager_totp_lifecycle_child",
        "management_totp_contract::user_totp_lifecycle_child",
    ] {
        crate::native_http::run_child(case);
    }
}
