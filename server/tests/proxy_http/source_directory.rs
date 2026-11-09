use crate::native_http::{application, request, send};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
    routing::get,
};
use serde_json::json;
use std::sync::{Arc, Mutex};

#[test]
fn go_and_command_directories_use_exact_roots_and_never_send_generation_sessions() {
    crate::native_http::run_child("source_directory::directory_child");
}

type Captured = Arc<Mutex<Vec<(String, HeaderMap)>>>;

async fn directory(
    State(captured): State<Captured>,
    uri: Uri,
    headers: HeaderMap,
) -> Json<serde_json::Value> {
    captured.lock().unwrap().push((uri.path().into(), headers));
    Json(json!({"data":[{"id":"native-model"}]}))
}

#[tokio::test]
#[ignore = "exact native HTTP child; independent CONFIG process"]
async fn directory_child() {
    let captured: Captured = Arc::new(Mutex::new(Vec::new()));
    let upstream = Router::new()
        .route("/go/v1/models", get(directory))
        .route("/command/models", get(directory))
        .with_state(captured.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, upstream).await.unwrap();
    });
    let (_database, _state, router) = application().await;
    let (status, boot, _) = send(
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
    let access = boot["data"]["access_token"].as_str().unwrap();
    for (index, channel, root, path) in [
        (0, "OPENCODE_GO", "go", "/go/v1/models"),
        (1, "COMMAND_CODE", "command", "/command/models"),
    ] {
        let mut config = json!({"base_url_override":format!("http://{address}/{root}"),"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}});
        if channel == "OPENCODE_GO" {
            config["options"] = json!({"fixed_session_id":"generation-only-session"});
        }
        let (status, provider, _) = send(&router,request(Method::POST,"/api/admin/provider",Some(access),Some(json!({"name":channel,"provider_key":format!("directory-{index}"),"channel_type":channel,"channel_config":{"channel_type":channel,"config":config}})))).await;
        assert_eq!(status, StatusCode::OK);
        let id = provider["data"]["id"].as_i64().unwrap();
        let credential = if channel == "OPENCODE_GO" {
            let (status, credential, _) = send(&router,request(Method::POST,&format!("/api/admin/provider/{id}/credentials"),Some(access),Some(json!({"api_key":"native-upstream-credential","description":"Native directory"})))).await;
            assert_eq!(status, StatusCode::OK);
            Some(credential["data"]["id"].as_i64().unwrap())
        } else {
            None
        };
        let (status, result, _) = send(
            &router,
            request(
                Method::POST,
                &format!("/api/admin/provider/{id}/model-discovery"),
                Some(access),
                Some(json!({"credential_id":credential})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(result["data"]["models"][0]["id"], "native-model");
        assert_eq!(result["data"]["public_catalog"], channel == "COMMAND_CODE");
        let requests = captured.lock().unwrap();
        assert_eq!(requests.len(), index + 1);
        let (actual_path, headers) = &requests[index];
        assert_eq!(actual_path, path);
        assert!(!headers.contains_key("x-opencode-session"));
        assert!(!headers.contains_key("openai-organization"));
        if channel == "OPENCODE_GO" {
            assert_eq!(
                headers["authorization"],
                "Bearer native-upstream-credential"
            );
        } else {
            assert!(!headers.contains_key("authorization"));
        }
    }
    server.abort();
    let _ = server.await;
}
