use crate::native_http::{application, request, send};
use axum::{
    body::to_bytes,
    http::{Method, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[test]
fn browser_boundary_and_client_attribution_are_enforced_before_credentials() {
    crate::native_http::run_child("boundary::browser_boundary_child");
}

#[tokio::test]
#[ignore = "exact child entry invoked by the native HTTP parent; owns its CONFIG process"]
async fn browser_boundary_child() {
    let (_database, state, router) = application().await;
    for path in [
        "bootstrap",
        "login/password",
        "login/totp",
        "access",
        "logout",
        "logout_all",
        "reauth",
        "recovery/start",
        "recovery/confirm",
        "totp/enroll/start",
        "totp/enroll/confirm",
        "totp/replace/start",
        "totp/replace/confirm",
        "totp/disable",
    ] {
        for mutation in 0..6 {
            let mut req = request(
                Method::POST,
                &format!("/api/auth/{path}"),
                None,
                Some(json!({"password":"a sufficiently long admin password 123"})),
            );
            match mutation {
                0 => {
                    req.headers_mut().remove(header::ORIGIN);
                }
                1 => {
                    req.headers_mut()
                        .insert(header::ORIGIN, "https://foreign.example".parse().unwrap());
                }
                2 => {
                    req.headers_mut().insert(
                        header::ORIGIN,
                        "http://127.0.0.1:29528/path".parse().unwrap(),
                    );
                }
                3 => {
                    req.headers_mut()
                        .insert("sec-fetch-site", "cross-site".parse().unwrap());
                }
                4 => {
                    req.headers_mut().remove("x-cyder-auth");
                }
                _ => {
                    req.headers_mut()
                        .insert(header::CONTENT_TYPE, "text/plain".parse().unwrap());
                }
            }
            let response = router.clone().oneshot(req).await.unwrap();
            assert_eq!(
                response.status(),
                StatusCode::FORBIDDEN,
                "{path}/{mutation}"
            );
            assert!(response.headers().get(header::SET_COOKIE).is_none());
            let value: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap())
                    .unwrap();
            assert_eq!(value["code"], 1403);
        }
    }
    for body in [
        json!({"password":"synthetic","legacy":true}),
        json!({"password":"x".repeat(5000)}),
    ] {
        let (status, value, _) = send(
            &router,
            request(Method::POST, "/api/auth/bootstrap", None, Some(body)),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(value["code"], 1400);
    }
    for authorization in ["Token synthetic", "Bearer synthetic extra"] {
        let mut req = request(Method::GET, "/api/me", None, None);
        req.headers_mut()
            .insert(header::AUTHORIZATION, authorization.parse().unwrap());
        let (status, _, _) = send(&router, req).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    // Untrusted forwarded headers cannot move the five-failure budget off the peer.
    for index in 0..6 {
        let mut req = request(
            Method::POST,
            "/api/auth/login/password",
            None,
            Some(
                json!({"username":format!("probe_{index}"),"password":"synthetic wrong password for attribution"}),
            ),
        );
        req.headers_mut().insert(
            "x-forwarded-for",
            format!("203.0.113.{}", index + 1).parse().unwrap(),
        );
        let (status, value, _) = send(&router, req).await;
        assert_eq!(
            status,
            if index < 5 {
                StatusCode::UNAUTHORIZED
            } else {
                StatusCode::TOO_MANY_REQUESTS
            }
        );
        assert!(!value.to_string().contains("synthetic wrong password"));
    }
    let trusted = cyder_api::config::ClientIdentityConfig {
        trusted_proxy_cidrs: vec!["127.0.0.1/32".parse().unwrap()],
        ..Default::default()
    };
    let trusted = cyder_api::controller::create_application_router(
        state.clone(),
        std::sync::Arc::new(
            cyder_api::ingress::client_identity::ClientIdentityResolver::new(&trusted),
        ),
    )
    .with_state(state);
    let mut req = request(
        Method::POST,
        "/api/auth/login/password",
        None,
        Some(
            json!({"username":"trusted_probe","password":"synthetic wrong password for attribution"}),
        ),
    );
    req.headers_mut()
        .insert("x-forwarded-for", "198.51.100.9".parse().unwrap());
    let (status, _, _) = send(&trusted, req).await;
    assert_eq!(
        status,
        StatusCode::TOO_MANY_REQUESTS,
        "browser authentication throttles the TCP peer even with trusted forwarding"
    );
    let mut other_peer = request(
        Method::POST,
        "/api/auth/login/password",
        None,
        Some(
            json!({"username":"other_peer_probe","password":"synthetic wrong password for attribution"}),
        ),
    );
    other_peer
        .extensions_mut()
        .insert(axum::extract::connect_info::ConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 2], 32100)),
        ));
    let (status, _, _) = send(&trusted, other_peer).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, value, _) = send(
        &router,
        request(Method::GET, "/api/auth/bootstrap/status", None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value["data"]["initialized"], false);
}
