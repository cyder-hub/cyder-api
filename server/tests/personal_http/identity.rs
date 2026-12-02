use crate::native_http::{application, request, send};
use axum::{
    body::to_bytes,
    http::{Method, StatusCode, header},
};
use serde_json::json;
use tower::ServiceExt;

#[test]
fn all_roles_keep_their_own_personal_identity_and_keys() {
    crate::native_http::run_child("identity::personal_identity_child");
}

pub(super) async fn approval(router: &axum::Router, access: &str, scope: &str) -> String {
    let (status,value,no_store)=send(router,request(Method::POST,"/api/auth/reauth",Some(access),Some(json!({"scope":scope,"method":"password","password":crate::native_http::password()})))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(no_store);
    value["data"]["approval_ticket"].as_str().unwrap().into()
}

#[tokio::test]
#[ignore = "exact child entry invoked by the native HTTP parent; owns its CONFIG process"]
async fn personal_identity_child() {
    let (_database, _state, router) = application().await;
    let (status, admin, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/bootstrap",
            None,
            Some(json!({"password":crate::native_http::password()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let admin_access = admin["data"]["access_token"].as_str().unwrap();
    let (status, me, _) = send(
        &router,
        request(Method::GET, "/api/me", Some(admin_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["data"]["role"], "admin");
    let mut accounts = Vec::new();
    let mut password_a = String::new();
    for name in ["owner_a", "owner_b", "owner_manager"] {
        let ticket = approval(&router, admin_access, "user_create").await;
        let (status,created,no_store)=send(&router,request(Method::POST,"/api/admin/user/",Some(admin_access),Some(json!({"username":name,"nickname":name,"opening_balance_micros":0,"approval_ticket":ticket})))).await;
        assert_eq!(status, StatusCode::OK);
        assert!(no_store);
        assert!(created["data"]["user"].get("has_password").is_none());
        let id = created["data"]["user"]["id"].as_i64().unwrap();
        if name == "owner_manager" {
            let ticket = approval(&router, admin_access, "user_role_change").await;
            let (status,_,_)=send(&router,request(Method::POST,&format!("/api/admin/user/{id}/role"),Some(admin_access),Some(json!({"role":"manager","expected_revision":0,"expected_credential_revision":1,"approval_ticket":ticket})))).await;
            assert_eq!(status, StatusCode::OK);
        }
        let password = created["data"]["password"].as_str().unwrap();
        if name == "owner_a" {
            password_a = password.into();
        }
        let (status, login, no_store) = send(
            &router,
            request(
                Method::POST,
                "/api/auth/login/password",
                None,
                Some(json!({"username":name,"password":password})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(no_store);
        let access = login["data"]["access_token"].as_str().unwrap().to_owned();
        let (status, me, _) = send(
            &router,
            request(Method::GET, "/api/me", Some(&access), None),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(me["data"]["user_id"], id);
        assert_eq!(
            me["data"]["role"],
            if name == "owner_manager" {
                "manager"
            } else {
                "user"
            }
        );
        // Personal accounts cannot reach admin performance exports; ordinary Users cannot run diagnostics.
        for (method, path, body) in [
            (Method::GET, "/api/admin/performance-logs/status", None),
            (
                Method::POST,
                "/api/admin/performance-logs/export",
                Some(json!({"from_ms":0,"to_ms":1})),
            ),
        ] {
            let (status, _, _) = send(&router, request(method, path, Some(&access), body)).await;
            assert_eq!(status, StatusCode::FORBIDDEN);
        }
        if name != "owner_manager" {
            for (method, path, body) in [
                (Method::GET, "/api/admin/model-diagnostics/settings", None),
                (
                    Method::POST,
                    "/api/admin/provider/1/diagnostics/plan",
                    Some(json!({"intent":"PREVIEW","entry_kind":"MODEL_QUICK","model_id":1})),
                ),
                (
                    Method::POST,
                    "/api/admin/provider/1/diagnostics/execute",
                    Some(json!({"execution_credential":"invalid"})),
                ),
            ] {
                let (status, _, _) =
                    send(&router, request(method, path, Some(&access), body)).await;
                assert_eq!(status, StatusCode::FORBIDDEN);
            }
        }
        accounts.push((id, access));
    }
    let (owner_a, access_a) = &accounts[0];
    let (status, issued, no_store) = send(
        &router,
        request(
            Method::POST,
            "/api/me/keys",
            Some(access_a),
            Some(json!({"name":"Private A key"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(no_store);
    let key = issued["data"]["key"]["id"].as_i64().unwrap();
    let secret = issued["data"]["api_key"].as_str().unwrap();
    for (id, access) in accounts.iter().skip(1) {
        let (status, _, _) = send(
            &router,
            request(
                Method::GET,
                &format!("/api/me?user_id={owner_a}"),
                Some(access),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, me, _) =
            send(&router, request(Method::GET, "/api/me", Some(access), None)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(me["data"]["user_id"], *id);
        let (status, page, no_store) = send(
            &router,
            request(Method::GET, "/api/me/keys", Some(access), None),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(no_store);
        assert_eq!(page["data"]["total"], 0);
        assert!(!page.to_string().contains(secret));
        let (status, _, _) = send(
            &router,
            request(
                Method::POST,
                &format!("/api/me/keys/{key}/rotate"),
                Some(access),
                Some(json!({"expected_revision":0})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _, _) = send(
            &router,
            request(
                Method::POST,
                "/api/me/keys",
                Some(access),
                Some(json!({"name":"forged owner","user_id":owner_a})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _, _) = send(
            &router,
            request(
                Method::GET,
                &format!("/api/admin/user/{owner_a}"),
                Some(access),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let (status, page, _) = send(
        &router,
        request(Method::GET, "/api/me/keys", Some(access_a), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["data"]["total"], 1);
    assert_eq!(page["data"]["items"][0]["id"], key);
    assert_eq!(page["data"]["items"][0]["revision"], 0);
    assert!(!page.to_string().contains(secret));
    let (status, _, _) = send(&router, request(Method::GET, "/api/me", Some(secret), None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = send(&router, request(Method::GET, "/api/me", None, None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, second, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/login/password",
            None,
            Some(json!({"username":"owner_a","password":password_a})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let second = second["data"]["access_token"].as_str().unwrap();
    let (status, proof, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/reauth",
            Some(second),
            Some(json!({"scope":"logout_all","method":"password","password":password_a})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let response = router
        .clone()
        .oneshot(request(
            Method::POST,
            "/api/auth/logout_all",
            Some(second),
            Some(json!({"approval_ticket":proof["data"]["approval_ticket"]})),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    let value: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap()).unwrap();
    assert!(value["data"]["revoked_sessions"].as_u64().unwrap() >= 2);
    for access in [access_a.as_str(), second] {
        let (status, _, _) =
            send(&router, request(Method::GET, "/api/me", Some(access), None)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    for (_, access) in accounts.iter().skip(1) {
        let (status, _, _) =
            send(&router, request(Method::GET, "/api/me", Some(access), None)).await;
        assert_eq!(status, StatusCode::OK);
    }
}
