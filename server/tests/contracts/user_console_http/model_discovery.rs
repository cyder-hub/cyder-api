use super::*;

pub(super) async fn verify(router: &Router, admin: &str, user: &str) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("formal directory HTTP regression must bind");
    let address = listener.local_addr().unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let observed = count.clone();
    let upstream = Router::new().fallback(move |headers: axum::http::HeaderMap, uri: axum::http::Uri| {
        let observed = observed.clone();
        async move {
            observed.fetch_add(1, Ordering::SeqCst);
            assert_eq!(uri.path(), "/saved/ai/cline/recommended-models");
            assert!(!headers.contains_key("authorization"));
            assert!(!headers.contains_key("x-api-key"));
            assert!(!headers.contains_key("x-goog-api-key"));
            axum::Json(json!({"clinePass":[{"id":"cline-pass/org/Model-V1"}],"free":[{"id":"excluded"}]}))
        }
    });
    let upstream_task = tokio::spawn(async move {
        axum::serve(listener, upstream).await.unwrap();
    });
    let provider_payload = json!({"name":"Directory HTTP","provider_key":"directory-http","channel_type":"CLINEPASS","channel_config":{"channel_type":"CLINEPASS","config":{"base_url_override":format!("http://{address}/saved"),"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}}});
    let (status, provider, _) = send(
        router,
        request(
            Method::POST,
            "/api/admin/provider",
            Some(admin),
            Some(provider_payload),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{provider}");
    let id = provider["data"]["id"].as_i64().unwrap();
    let (status, credential, _) = send(
        router,
        request(
            Method::POST,
            &format!("/api/admin/provider/{id}/credentials"),
            Some(admin),
            Some(json!({"api_key":"synthetic-public-context","description":null})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{credential}");
    let key = credential["data"]["id"].as_i64().unwrap();
    let path = format!("/api/admin/provider/{id}/model-discovery");
    for (access, expected) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some(user), StatusCode::FORBIDDEN),
        (Some(admin), StatusCode::OK),
    ] {
        let (status, result, no_store) = send(
            router,
            request(
                Method::POST,
                &path,
                access,
                Some(json!({"credential_id":key})),
            ),
        )
        .await;
        assert_eq!(status, expected, "{result}");
        assert!(no_store);
        if status == StatusCode::OK {
            assert_eq!(result["data"]["completeness"], "COMPLETE");
            assert_eq!(result["data"]["public_catalog"], true);
            assert_eq!(result["data"]["models"][0]["id"], "cline-pass/org/Model-V1");
            assert_eq!(result["data"]["models"].as_array().unwrap().len(), 1);
            assert!(!result.to_string().contains("synthetic-public-context"));
            for excluded in [
                "usage_fact",
                "cost_fact",
                "settlement",
                "wallet",
                "request_id",
                "secret",
            ] {
                assert!(result["data"].get(excluded).is_none());
            }
        }
    }
    assert_eq!(count.load(Ordering::SeqCst), 1);
    let import_path = format!("/api/admin/provider/{id}/models/import");
    let import_payload = json!({"expected_provider_revision":0,"upstream_ids":["cline-pass/org/HTTP-Imported-V1"," bad "]});
    let mut imported_id = None;
    for (access, expected) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some(user), StatusCode::FORBIDDEN),
        (Some(admin), StatusCode::OK),
    ] {
        let (status, result, no_store) = send(
            router,
            request(
                Method::POST,
                &import_path,
                access,
                Some(import_payload.clone()),
            ),
        )
        .await;
        assert_eq!(status, expected, "{result}");
        assert!(no_store);
        if status == StatusCode::OK {
            assert_eq!(result["data"]["results"][0]["status"], "CREATED");
            assert_eq!(result["data"]["results"][1]["reason"], "INVALID_NAME");
            imported_id = result["data"]["results"][0]["model_id"].as_i64();
        }
    }
    let imported_id = imported_id.unwrap();
    let (status, detail, _) = send(
        router,
        request(
            Method::GET,
            &format!("/api/admin/model/{imported_id}"),
            Some(admin),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(
        detail["data"]["public_name"],
        "cline-pass/org/HTTP-Imported-V1"
    );
    assert_eq!(
        detail["data"]["upstream_model_name"],
        "cline-pass/org/HTTP-Imported-V1"
    );
    assert_eq!(detail["data"]["is_enabled"], true);
    assert_eq!(detail["data"]["direct_access_enabled"], true);
    assert_eq!(detail["data"]["capabilities"], json!(["CONVERSATION"]));
    assert!(detail["data"]["default_image_tool_model_id"].is_null());
    assert_eq!(
        detail["data"]["billing_profiles"][0]["accounting_mode"],
        "COST_ONLY"
    );
    assert!(detail["data"]["billing_profiles"][0]["rate_card_id"].is_null());
    let (status, retry, _) = send(
        router,
        request(
            Method::POST,
            &import_path,
            Some(admin),
            Some(import_payload),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{retry}");
    assert_eq!(retry["data"]["results"][0]["status"], "EXISTS");
    assert_eq!(retry["data"]["results"][0]["model_id"], imported_id);
    assert_eq!(
        count.load(Ordering::SeqCst),
        1,
        "default import must not re-read or dispatch upstream"
    );
    let batch = json!({"kind":"MODEL_STATE","targets":[{"model_id":imported_id,"expected_revision":0}],"patch":{"direct_access_enabled":false}});
    for path in [
        "/api/admin/model/batch-update/preview",
        "/api/admin/model/batch-update",
    ] {
        for (access, expected) in [
            (None, StatusCode::UNAUTHORIZED),
            (Some(user), StatusCode::FORBIDDEN),
            (Some(admin), StatusCode::OK),
        ] {
            let (status, result, no_store) = send(
                router,
                request(Method::POST, path, access, Some(batch.clone())),
            )
            .await;
            assert_eq!(status, expected, "{result}");
            assert!(no_store);
            if status == StatusCode::OK {
                assert_eq!(
                    result["data"]["results"][0]["status"],
                    if path.ends_with("preview") {
                        "READY"
                    } else {
                        "APPLIED"
                    }
                );
            }
        }
    }
    let (status, rejected, _) = send(
        router,
        request(
            Method::PUT,
            &format!("/api/admin/model/{imported_id}/billing-profile/CONVERSATION"),
            Some(admin),
            Some(
                json!({"expected_revision":0,"accounting_mode":"WALLET_ONLY","rate_card_id":null}),
            ),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{rejected}");
    // Keep the later personal-console fixture's original directory stable.
    let (status, deleted, _) = send(
        router,
        request(
            Method::DELETE,
            &format!("/api/admin/model/{imported_id}"),
            Some(admin),
            Some(json!({"expected_revision":1})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    upstream_task.abort();
}
