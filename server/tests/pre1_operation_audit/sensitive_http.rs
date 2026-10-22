use super::*;
use axum::Json;
use diesel::{Connection, connection::SimpleConnection};
use futures::StreamExt;

fn execute(url: &str, sql: &str) {
    diesel::SqliteConnection::establish(url)
        .unwrap()
        .batch_execute(sql)
        .unwrap();
}

fn reads(url: &str) -> Vec<(Value, Vec<String>)> {
    provider::records(url)
        .into_iter()
        .filter(|(root, phases)| {
            phases.first().is_some_and(|phase| phase == "READ_STARTED")
                && matches!(
                    root["kind"].as_str(),
                    Some("PROVIDER_CREDENTIAL_REVEAL" | "USER_KEY_REVEAL" | "ARTIFACT_READ")
                )
        })
        .collect()
}

async fn terminal(url: &str, id: &Value, phase: &str) {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some((_, stages)) = reads(url).iter().find(|(root, _)| &root["id"] == id) {
                if stages.last().is_some_and(|last| last == phase) {
                    return;
                }
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "sensitive result {id} did not reach {phase}: {:?}",
            reads(url)
        )
    });
}

async fn call(router: &Router, token: &str, method: Method, path: &str, body: Value) -> Value {
    let (status, value) = send(router, request(method, path, Some(token), Some(body))).await;
    assert_eq!(status, StatusCode::OK, "{path}: {value}");
    value["data"].clone()
}

async fn reveal(
    router: &Router,
    token: &str,
    password: &str,
    path: &str,
) -> axum::response::Response {
    let ticket = approval(router, token, password, "secret_governance").await;
    let mut req = request(Method::POST, path, Some(token), None);
    req.headers_mut()
        .insert("x-cyder-approval", ticket.parse().unwrap());
    router.clone().oneshot(req).await.unwrap()
}

pub(super) async fn contract(
    router: &Router,
    state: &Arc<AppState>,
    database: &Arc<DatabaseRuntime>,
    url: &str,
    artifacts: &std::path::Path,
    admin: &str,
    manager: &str,
    ordinary: &str,
    owner: i64,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    // The actual gateway producer persists a sufficiently large Artifact to
    // exercise bounded streaming and cancellation before its final chunk.
    let mut random = 0x104293849292_u64;
    let mut content = String::from("private-sensitive-artifact-marker");
    for _ in 0..8_000_000 {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        content.push(char::from(b'!' + (random % 90) as u8));
    }
    let expected_content = content.clone();
    let upstream = Router::new().fallback(move |Json(_): Json<Value>| {
        let content = content.clone();
        async move { Json(json!({"id":"sensitive-upstream","object":"chat.completion","created":1,"model":"sensitive-model","choices":[{"index":0,"message":{"role":"assistant","content":content},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}})) }
    });
    let upstream_task = tokio::spawn(async move {
        axum::serve(listener, upstream).await.unwrap();
    });
    let provider = call(router, manager, Method::POST, "/api/admin/provider", json!({
        "provider_key":"sensitive-http-provider","name":"private-sensitive-provider","channel_type":"OPENAI_COMPATIBLE",
        "channel_config":{"channel_type":"OPENAI_COMPATIBLE","config":{"base_url":format!("http://{address}/v1"),"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}}
    })).await;
    let pid = provider["id"].as_i64().unwrap();
    let credential = call(router, manager, Method::POST, &format!("/api/admin/provider/{pid}/credentials"),
        json!({"api_key":"synthetic-sensitive-upstream-secret","description":"private-sensitive-credential"})).await;
    let cid = credential["id"].as_i64().unwrap();
    call(router, manager, Method::POST, "/api/admin/model", json!({
        "provider_id":pid,"public_name":"sensitive-http-model","upstream_model_name":"sensitive-model","capabilities":["CONVERSATION"],
        "billing_profiles":[{"scene":"CONVERSATION","accounting_mode":"COST_ONLY","rate_card_id":null}]
    })).await;
    let group = call(
        router,
        manager,
        Method::POST,
        "/api/admin/user-groups",
        json!({"name":"sensitive-http-allow","default_action":"ALLOW","rules":[]}),
    )
    .await;
    let (membership_status, membership) = send(
        router,
        request(
            Method::GET,
            &format!("/api/admin/user/{owner}/groups"),
            Some(manager),
            None,
        ),
    )
    .await;
    assert_eq!(membership_status, StatusCode::OK, "{membership}");
    call(
        router,
        manager,
        Method::PATCH,
        &format!("/api/admin/user/{owner}/groups"),
        json!({"add_group_ids":[group["state"]["id"]],"remove_group_ids":[]}),
    )
    .await;
    let issued = call(
        router,
        ordinary,
        Method::POST,
        "/api/me/keys",
        json!({"name":"sensitive-http-consumer","description":null,"expires_at":null}),
    )
    .await;
    let kid = issued["key"]["id"].as_i64().unwrap();
    let secret = issued["api_key"].as_str().unwrap();
    let downstream = router.clone().oneshot(request(Method::POST, "/ai/chat/completions", Some(secret),
        Some(json!({"model":"sensitive-http-provider/sensitive-http-model","messages":[{"role":"user","content":"private-sensitive-request-marker"}]})))).await.unwrap();
    let downstream_status = downstream.status();
    let request_id = downstream.headers()["x-request-id"]
        .to_str()
        .unwrap()
        .to_owned();
    let downstream_bytes = to_bytes(downstream.into_body(), 20_000_000).await.unwrap();
    assert_eq!(
        downstream_status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&downstream_bytes)
    );
    let output: Value = serde_json::from_slice(&downstream_bytes).unwrap();
    assert_eq!(output["choices"][0]["message"]["content"], expected_content);
    state.flush_request_records().await;
    let provider_reveal = format!("/api/admin/provider/{pid}/credentials/{cid}/reveal");
    let key_reveal = format!("/api/admin/user/{owner}/keys/{kid}/reveal");
    let path =
        format!("/api/admin/request-records/{request_id}/artifacts/downstream-response/content");

    // Authorization and secondary verification remain ahead of admission.
    for denied in [manager, ordinary] {
        assert_eq!(
            send(
                router,
                request(Method::POST, &key_reveal, Some(denied), None)
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        send(
            router,
            request(Method::POST, &provider_reveal, Some(manager), None)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let before = reads(url).len();
    assert_eq!(
        send(router, request(Method::GET, &path, Some(ordinary), None))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(reads(url).len(), before);

    // Request validation and absent resource checks do not establish a
    // persisted request/Artifact association in access evidence.
    for (name, value, expected) in [
        (
            header::RANGE,
            "bytes=0-4",
            StatusCode::RANGE_NOT_SATISFIABLE,
        ),
        (
            header::ACCEPT_ENCODING,
            "identity",
            StatusCode::NOT_ACCEPTABLE,
        ),
    ] {
        let mut invalid = request(Method::GET, &path, Some(manager), None);
        invalid.headers_mut().insert(name, value.parse().unwrap());
        assert_eq!(
            router.clone().oneshot(invalid).await.unwrap().status(),
            expected
        );
        assert_eq!(reads(url).len(), before);
    }
    let absent = format!(
        "/api/admin/request-records/{}/artifacts/downstream-response/content",
        uuid::Uuid::new_v4()
    );
    assert_eq!(
        send(router, request(Method::GET, &absent, Some(manager), None))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(reads(url).len(), before);

    execute(
        url,
        "CREATE TRIGGER sensitive_audit_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.sequence=0 BEGIN SELECT RAISE(ABORT,'controlled read barrier failure'); END;",
    );
    for (token, password, target, forbidden_secret) in [
        (
            manager,
            USER_PASSWORD,
            provider_reveal.as_str(),
            "synthetic-sensitive-upstream-secret",
        ),
        (admin, ADMIN_PASSWORD, key_reveal.as_str(), secret),
    ] {
        let response = reveal(router, token, password, target).await;
        assert!(!response.status().is_success());
        let body = to_bytes(response.into_body(), 100_000).await.unwrap();
        assert!(!String::from_utf8_lossy(&body).contains(forbidden_secret));
    }
    let response = router
        .clone()
        .oneshot(request(Method::GET, &path, Some(manager), None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(!response.headers().contains_key(header::CONTENT_ENCODING));
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 100_000).await.unwrap()).unwrap();
    assert_eq!(body["code"], 1312);
    assert_eq!(reads(url).len(), before);
    execute(url, "DROP TRIGGER sensitive_audit_fault;");

    for (token, password, target, expected) in [
        (
            manager,
            USER_PASSWORD,
            provider_reveal.as_str(),
            "synthetic-sensitive-upstream-secret",
        ),
        (admin, ADMIN_PASSWORD, key_reveal.as_str(), secret),
    ] {
        let response = reveal(router, token, password, target).await;
        assert_eq!(response.status(), StatusCode::OK);
        let (root, phases) = reads(url).last().unwrap().clone();
        assert_eq!(phases, ["READ_STARTED"]);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 100_000).await.unwrap())
                .unwrap();
        assert_eq!(body["data"]["api_key"], expected);
        terminal(url, &root["id"], "READ_COMPLETED").await;
    }
    let cancelled_reveal = reveal(router, manager, USER_PASSWORD, &provider_reveal).await;
    let id = reads(url).last().unwrap().0["id"].clone();
    drop(cancelled_reveal);
    terminal(url, &id, "READ_INTERRUPTED").await;

    // GET and HEAD share current authorization; HEAD releases no saved bytes.
    let head = router
        .clone()
        .oneshot(request(Method::HEAD, &path, Some(manager), None))
        .await
        .unwrap();
    assert_eq!(head.status(), StatusCode::OK);
    assert!(to_bytes(head.into_body(), 100).await.unwrap().is_empty());
    let id = reads(url).last().unwrap().0["id"].clone();
    terminal(url, &id, "READ_INTERRUPTED").await;
    for token in [admin, manager] {
        let response = router
            .clone()
            .oneshot(request(Method::GET, &path, Some(token), None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_ENCODING], "gzip");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let id = reads(url).last().unwrap().0["id"].clone();
        let compressed = to_bytes(response.into_body(), 20_000_000).await.unwrap();
        let mut decoded = String::new();
        std::io::Read::read_to_string(
            &mut flate2::read::GzDecoder::new(compressed.as_ref()),
            &mut decoded,
        )
        .unwrap();
        assert!(decoded.contains("private-sensitive-artifact-marker"));
        terminal(url, &id, "READ_COMPLETED").await;
    }
    let response = router
        .clone()
        .oneshot(request(Method::GET, &path, Some(manager), None))
        .await
        .unwrap();
    let id = reads(url).last().unwrap().0["id"].clone();
    let mut stream = response.into_body().into_data_stream();
    assert!(!stream.next().await.unwrap().unwrap().is_empty());
    drop(stream);
    terminal(url, &id, "READ_INTERRUPTED").await;

    // Exercise an actual HTTP/1 connection closing mid-download, with a small
    // receive window and a body exceeding the kernel send buffer. This uses
    // the ordinary production router and the same bounded Artifact reader.
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let served = router.clone();
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                served.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(4096).unwrap();
        let mut connection = socket.connect(address).await.unwrap();
        let wire = format!(
            "GET {path} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {manager}\r\nOrigin: http://127.0.0.1:29528\r\nSec-Fetch-Site: same-origin\r\nX-Cyder-Auth: 1\r\nAccept-Encoding: gzip\r\nConnection: close\r\n\r\n"
        );
        connection.write_all(wire.as_bytes()).await.unwrap();
        let mut first = [0u8; 1024];
        let length = tokio::time::timeout(Duration::from_secs(10), connection.read(&mut first))
            .await
            .unwrap()
            .unwrap();
        assert!(String::from_utf8_lossy(&first[..length]).starts_with("HTTP/1.1 200"));
        let id = reads(url).last().unwrap().0["id"].clone();
        drop(connection);
        terminal(url, &id, "READ_INTERRUPTED").await;
        server.abort();
    }

    // An already-PRESENT verification is read-only. A restored MISSING object
    // must commit its actual state transition before releasing the verified tail.
    execute(
        url,
        &format!(
            "UPDATE request_artifact SET object_state='MISSING',object_state_updated_at={} WHERE request_record_id=(SELECT record_id FROM request_record WHERE request_id='{request_id}') AND artifact_kind='DOWNSTREAM_RESPONSE'",
            chrono::Utc::now().timestamp_millis()
        ),
    );
    execute(
        url,
        "CREATE TRIGGER sensitive_artifact_write_fault BEFORE UPDATE ON request_artifact BEGIN SELECT RAISE(ABORT,'controlled artifact read writeback failure'); END;",
    );
    let response = router
        .clone()
        .oneshot(request(Method::GET, &path, Some(manager), None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let id = reads(url).last().unwrap().0["id"].clone();
    assert!(to_bytes(response.into_body(), 20_000_000).await.is_err());
    terminal(url, &id, "READ_INTERRUPTED").await;
    execute(url, "DROP TRIGGER sensitive_artifact_write_fault;");
    let recovered = router
        .clone()
        .oneshot(request(Method::GET, &path, Some(manager), None))
        .await
        .unwrap();
    assert_eq!(recovered.status(), StatusCode::OK);
    let recovered_id = reads(url).last().unwrap().0["id"].clone();
    assert!(
        !to_bytes(recovered.into_body(), 20_000_000)
            .await
            .unwrap()
            .is_empty()
    );
    terminal(url, &recovered_id, "READ_COMPLETED").await;

    // Missing object uses the same persisted manifest, with no source/evidence rewrite.
    let kind = cyder_domain::request_evidence::ArtifactKindV4::DownstreamRequest;
    let manifest =
        cyder_database::request_artifact::v22::RequestArtifactRepositoryV22::get_record_context(
            database,
            &request_id,
        )
        .await
        .unwrap()
        .artifacts
        .into_iter()
        .find(|a| a.metadata.artifact_kind == kind)
        .unwrap();
    let object_key = cyder_domain::request_evidence::ArtifactObjectKeyV1::for_request(
        &manifest.request_id,
        kind,
    );
    fs::remove_file(artifacts.join(object_key.as_str())).unwrap();
    let missing_path =
        format!("/api/admin/request-records/{request_id}/artifacts/downstream-request/content");
    assert_eq!(
        send(
            router,
            request(Method::GET, &missing_path, Some(manager), None)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let id = reads(url).last().unwrap().0["id"].clone();
    terminal(url, &id, "READ_INTERRUPTED").await;
    for (root, _) in reads(url) {
        let encoded = root.to_string();
        for forbidden in [
            "private-sensitive",
            "synthetic-sensitive-upstream-secret",
            secret,
            expected_content.as_str(),
        ] {
            assert!(!encoded.contains(forbidden));
        }
        if root["kind"] == "ARTIFACT_READ" {
            assert_eq!(root["links"]["request_id"], request_id);
            assert_eq!(root["target"]["request_id"], request_id);
        }
    }
    upstream_task.abort();
    // The parent's stale-session assertions observe only subsequent requests.
    state.take_operation_actors_for_test();
}
