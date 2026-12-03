use super::*;
use crate::service::model_diagnostics::{
    DiagnosticCredentialError, DiagnosticExecutionAuthority, DiagnosticExecutionCredential,
};
use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use cyder_domain::{model_diagnostics::DiagnosticIntent, user::UserRole};
use serde_json::Value;
use tower::ServiceExt;

fn manager(id: i64) -> crate::utils::auth::ManagementAuthContext {
    crate::utils::auth::ManagementAuthContext {
        user_id: id,
        role: UserRole::Admin,

        token: String::new(),
        secret_governance_approved: true,
    }
}
async fn http_execute(
    fixture: &ImageRouterFixture,
    provider_id: i64,
    token: &str,
    manager_id: i64,
) -> (StatusCode, Value) {
    let response = crate::controller::router_for_current_compat_test(
        fixture.app_state().clone(),
        manager(manager_id),
    )
    .oneshot(
        Request::builder()
            .method(Method::POST)
            .uri(format!("/provider/{provider_id}/diagnostics/execute"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"execution_credential":token}).to_string(),
            ))
            .unwrap(),
    )
    .await
    .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}
fn plan(
    manager_id: i64,
    target: DiagnosticTargetIds,
    intent: DiagnosticIntent,
    fingerprint: Option<String>,
) -> DiagnosticPlanInput {
    DiagnosticPlanInput {
        manager_id,
        provider_id: target.provider_id,
        intent,
        entry_kind: DiagnosticEntryKind::ModelQuick,
        model_id: Some(target.model_id),
        provider_credential_id: Some(target.credential_id),
        reference_model_id: None,
        host_model_id: None,
        api_ids: vec![],
        case_ids: vec![],
        api_case_selections: vec![],
        preview_fingerprint: fingerprint,
    }
}
async fn prepare(
    fixture: &ImageRouterFixture,
    target: DiagnosticTargetIds,
) -> (String, String, DiagnosticExecutionCredential) {
    let manager_id = fixture.downstream_user_id();
    let preview = build_plan(
        fixture.app_state(),
        plan(manager_id, target, DiagnosticIntent::Preview, None),
    )
    .await
    .unwrap();
    let prepared = build_plan(
        fixture.app_state(),
        plan(
            manager_id,
            target,
            DiagnosticIntent::Prepare,
            Some(preview.fingerprint.clone()),
        ),
    )
    .await
    .unwrap();
    let token = prepared.items[0].execution_credential.clone().unwrap();
    let claims = fixture
        .app_state()
        .model_diagnostics()
        .authority()
        .verify(&token, manager_id, chrono::Utc::now().timestamp())
        .unwrap();
    (preview.fingerprint, token, claims)
}
async fn fixture(name: &str) -> (MockUpstream, ImageRouterFixture, DiagnosticTargetIds) {
    let upstream=MockUpstream::spawn(json!({"id":"diagnostic","object":"response","created_at":1,"status":"completed","model":"upstream-image-model","output":[{"type":"message","id":"m1","role":"assistant","content":[{"type":"output_text","text":"DIAGNOSTIC_OK"}]}],"usage":{"input_tokens":2,"output_tokens":1,"total_tokens":3}})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        name,
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let target = configure_diagnostic_target(&fixture).await;
    (upstream, fixture, target)
}
#[tokio::test]
async fn native_diagnostic_http_receipt_retains_request_facts_without_runtime_context() {
    let (upstream, fixture, target) = fixture("native-diagnostic-http.sqlite").await;
    let before = crate::diagnostic_fixture::sqlite_diagnostic_facts(
        fixture.test_database().database_url(),
        None,
    );
    let (_, token, claims) = prepare(&fixture, target).await;
    {
        let authority = fixture.app_state().model_diagnostics().authority();
        let _first = authority.try_acquire().unwrap();
        let _second = authority.try_acquire().unwrap();
        let _third = authority.try_acquire().unwrap();
        let (status, body) =
            http_execute(&fixture, target.provider_id, &token, claims.manager_id).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
        assert_eq!(body["symbol"], "MODEL_DIAGNOSTIC_BUSY");
        assert!(upstream.requests().await.is_empty());
    }
    let (status, body) =
        http_execute(&fixture, target.provider_id, &token, claims.manager_id).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["result"]["status"], "SUCCEEDED");
    assert_eq!(
        body["data"]["result"]["persistence_statuses"][0],
        "INSERTED"
    );
    let request = body["data"]["result"]["request_ids"][0].as_str().unwrap();
    let terminal = fixture.committed_terminal(request).await;
    let record = &terminal.input().record;
    assert_eq!(record.user_id.get(), claims.manager_id);
    assert!(record.api_key_id.is_none());
    assert!(record.api_key_credential_id.is_none());
    assert_eq!(record.provider_id.unwrap().get(), target.provider_id);
    assert_eq!(record.model_id.unwrap().get(), target.model_id);
    assert_eq!(
        record.provider_credential_id.unwrap().get(),
        target.credential_id
    );
    assert_eq!(
        record.request_source,
        cyder_domain::request_evidence::facts::RequestSource::AdminDiagnostic
    );
    assert_eq!(
        record.provider_version_id.unwrap().get(),
        target.provider_version_id
    );
    assert_eq!(
        record.model_version_id.unwrap().get(),
        target.model_version_id
    );
    let after = crate::diagnostic_fixture::sqlite_diagnostic_facts(
        fixture.test_database().database_url(),
        Some(request),
    );
    assert_eq!(before.operation_count, after.operation_count);
    assert_eq!(
        after.operation_count, 0,
        "formal execution does not create operation records"
    );
    assert!(
        after.detail_json.is_some(),
        "ordinary request details remain available"
    );
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn diagnostic_compat_current_http_context_and_signature_stay_bounded() {
    let (upstream, fixture, target) = fixture("diagnostic-http.sqlite").await;
    let before = crate::diagnostic_fixture::sqlite_diagnostic_facts(
        fixture.test_database().database_url(),
        None,
    );
    assert_eq!(before.operation_count, 0);
    let (_, token, claims) = prepare(&fixture, target).await;
    let value = serde_json::to_value(&claims).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 14);
    assert!(value.get("consumer_api_key_id").is_none());
    assert!(value.get("consumer_api_key_revision").is_none());
    assert!(value.get("consumer_api_key_version_id").is_none());
    assert!(value.get("consumer_api_key_credential_id").is_none());
    assert_eq!(claims.expires_at - claims.issued_at, 900);
    let authority = fixture.app_state().model_diagnostics().authority();
    assert_eq!(
        authority.verify(&token, claims.manager_id + 1, claims.issued_at),
        Err(DiagnosticCredentialError::ManagerMismatch)
    );
    assert_eq!(
        authority.verify(&token, claims.manager_id, claims.expires_at),
        Err(DiagnosticCredentialError::Expired)
    );
    assert!(
        DiagnosticExecutionAuthority::new()
            .verify(&token, claims.manager_id, claims.issued_at)
            .is_err()
    );
    let mut tampered = token.clone().into_bytes();
    tampered[4] = if tampered[4] == b'A' { b'B' } else { b'A' };
    let (status, _) = http_execute(
        &fixture,
        target.provider_id,
        std::str::from_utf8(&tampered).unwrap(),
        claims.manager_id,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) =
        http_execute(&fixture, target.provider_id, &token, claims.manager_id + 1).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(upstream.requests().await.is_empty());
    let (status, body) = tokio::time::timeout(
        Duration::from_secs(15),
        http_execute(&fixture, target.provider_id, &token, claims.manager_id),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["result"]["status"], "SUCCEEDED", "{body}");
    assert_eq!(
        body["data"]["result"]["persistence_statuses"][0],
        "INSERTED"
    );
    assert_eq!(upstream.requests().await.len(), 1);
    fixture.app_state().flush_request_records().await;
    let request = body["data"]["result"]["request_ids"][0].as_str().unwrap();
    let after = crate::diagnostic_fixture::sqlite_diagnostic_facts(
        fixture.test_database().database_url(),
        Some(request),
    );
    assert_eq!(before.operation_count, after.operation_count);
    assert_eq!(after.operation_count, 0);
    let payload: Value = serde_json::from_str(after.detail_json.as_ref().unwrap()).unwrap();
    let text = payload.to_string();
    for field in [
        "consumer_api_key_version_id",
        "consumer_api_key_revision",
        "consumer_api_key_credential_id",
        "key_mask",
        "key_prefix",
        "key_last4",
    ] {
        assert!(
            !text.contains(field),
            "temporary/credential field persisted: {field}"
        );
    }
    let record = cyder_database::query::RequestQueryRepository::get_request(
        fixture.database(),
        request.to_owned(),
    )
    .await
    .unwrap();
    assert!(record.record.api_key_credential_id.is_none());
    assert!(record.display.api_key_name.is_none());
    assert!(record.display.api_key_mask.is_none());
    upstream.stop().await;
    fixture.close().await;
}
#[tokio::test]
async fn diagnostic_compat_upstream_still_binds_id_and_updated_at() {
    let (upstream, fixture, target) = fixture("diagnostic-upstream-stale.sqlite").await;
    let (_, token, claims) = prepare(&fixture, target).await;
    let old = cyder_database::provider::ProviderApiKeyRepository::get_summary_by_id(
        fixture.database(),
        target.provider_id,
        target.credential_id,
    )
    .await
    .unwrap();
    assert_eq!(claims.credential_id, old.id);
    assert_eq!(claims.credential_updated_at, old.updated_at);
    let value = serde_json::to_value(&claims).unwrap();
    assert!(value.get("credential_revision").is_none());
    tokio::time::timeout(Duration::from_secs(2), async {
        while chrono::Utc::now().timestamp_millis() <= old.updated_at {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    fixture
        .app_state()
        .admin()
        .provider
        .update_provider_credential(
            target.provider_id,
            target.credential_id,
            crate::service::admin::provider::UpdateProviderCredentialInput {
                expected_revision: old.revision,
                description: Some("Updated diagnostic credential metadata".into()),
                is_enabled: old.is_enabled,
            },
        )
        .await
        .unwrap();
    let current = cyder_database::provider::ProviderApiKeyRepository::get_summary_by_id(
        fixture.database(),
        target.provider_id,
        target.credential_id,
    )
    .await
    .unwrap();
    assert_eq!(current.id, old.id);
    assert!(current.updated_at > claims.credential_updated_at);
    let (status, body) =
        http_execute(&fixture, target.provider_id, &token, claims.manager_id).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], 1225);
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test database"]
async fn postgres_formal_http_commits_actor_cost_and_preserves_personal_wallet_isolation() {
    use axum::{Router, extract::ConnectInfo};
    use cyder_database::{
        TestDatabase, credit_account::WalletRepository, test_support::fresh::OwnedPostgres,
        user::self_credit::UserSelfCreditRepository,
    };
    use cyder_domain::{
        credit::CreditTransactionKind, model::BillingScene,
        usage::observation::TOKEN_INPUT_STANDARD,
    };

    async fn send(
        router: &Router,
        method: Method,
        path: &str,
        token: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(std::net::SocketAddr::from((
                [127, 0, 0, 1],
                31_000,
            ))));
        let response = router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    let owned = OwnedPostgres::new();
    let database = TestDatabase::new_postgres(owned.url()).await;
    let upstream = MockUpstream::spawn(json!({
        "id":"formal-postgres","object":"chat.completion","created":1,"model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":"DIAGNOSTIC_OK"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3,
            "prompt_tokens_details":{"cached_tokens":0},"completion_tokens_details":{"reasoning_tokens":0}}
    })).await;
    let fixture = ImageRouterFixture::new_with_database_for_conversation_api(
        database,
        ChannelType::OpenaiCompatible,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    fixture
        .make_scenes_metered(&[(BillingScene::Conversation, TOKEN_INPUT_STANDARD, 3)])
        .await;
    let state = fixture.app_state();
    let tokens = state
        .auth()
        .bootstrap_admin("PostgreSQL native diagnostic test password")
        .await
        .unwrap();
    let access = tokens.access_token.as_str();
    let router = crate::controller::create_application_router(
        state.clone(),
        Arc::new(
            crate::ingress::client_identity::ClientIdentityResolver::new(
                &crate::config::ClientIdentityConfig::default(),
            ),
        ),
    )
    .with_state(state.clone());

    let (status, me) = send(&router, Method::GET, "/api/me", access, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    let actor = me["data"]["user_id"].as_i64().unwrap();
    let (status, keys) = send(&router, Method::GET, "/api/me/keys", access, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{keys}");
    assert_eq!(keys["data"]["items"], json!([]));
    let db = fixture.database();
    let consumer = fixture.downstream_user_id();
    let actor_before = WalletRepository::get(db, actor).await.unwrap();
    let consumer_before = WalletRepository::get(db, consumer).await.unwrap();
    assert_eq!(actor_before.amounts().available(), 0);

    let target = configure_diagnostic_target(&fixture).await;
    let plan = format!(
        "/api/admin/provider/{}/diagnostics/plan",
        target.provider_id
    );
    let mut selection =
        json!({"intent":"PREVIEW","entry_kind":"MODEL_QUICK","model_id":target.model_id});
    let (status, preview) = send(&router, Method::POST, &plan, access, selection.clone()).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert!(preview["data"].get("consumer").is_none());
    assert!(
        preview["data"]["items"][0]
            .get("execution_credential")
            .is_none()
    );
    selection["intent"] = json!("PREPARE");
    selection["preview_fingerprint"] = preview["data"]["fingerprint"].clone();
    let (status, prepared) = send(&router, Method::POST, &plan, access, selection).await;
    assert_eq!(status, StatusCode::OK, "{prepared}");
    assert!(upstream.requests().await.is_empty());

    let path = format!(
        "/api/admin/provider/{}/diagnostics/execute",
        target.provider_id
    );
    let (status, body) = send(
        &router,
        Method::POST,
        &path,
        access,
        json!({
            "execution_credential":prepared["data"]["items"][0]["execution_credential"]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let result = &body["data"]["result"];
    assert_eq!(result["status"], "SUCCEEDED", "{body}");
    assert_eq!(result["assertion_status"], "PASSED");
    assert_eq!(result["request_statuses"], json!(["SUCCESS"]));
    assert_eq!(result["persistence_statuses"], json!(["INSERTED"]));
    assert_eq!(result["billing_confirmed"], true);
    assert_eq!(result["cost_status"], "COMPLETE");
    assert_eq!(
        result["known_costs"],
        json!([{"currency":"USD","amount_picos":"6"}])
    );
    assert_eq!(result["input_tokens"], 2);
    assert_eq!(result["output_tokens"], 1);
    assert_eq!(result["request_ids"].as_array().unwrap().len(), 1);
    let diagnostic_id = result["request_ids"][0].as_str().unwrap();
    assert_eq!(upstream.requests().await.len(), 1);
    assert_eq!(
        WalletRepository::get(db, actor).await.unwrap(),
        actor_before
    );
    assert_eq!(
        WalletRepository::get(db, consumer).await.unwrap(),
        consumer_before
    );
    let saved = fixture.committed_terminal(diagnostic_id).await;
    let row = saved.input();
    assert_eq!(row.record.user_id.get(), actor);
    assert!(row.record.api_key_id.is_none());
    assert!(row.record.api_key_credential_id.is_none());
    assert_eq!(
        row.record.provider_credential_id.unwrap().get(),
        target.credential_id
    );
    assert_eq!(row.data.primary_amount_picos.get(), 6);
    assert_eq!(row.data.primary_usd_amount_picos.get(), 6);
    assert_eq!(row.data.primary_wallet_amount_picos.get(), 0);
    assert!(row.data.wallet_currency_code.is_none());
    assert!(saved.cost_debit_picos().is_none());

    let (ordinary, ordinary_id) = fixture.post_json("/openai/chat/completions", json!({
        "model":fixture.requested_model(),"messages":[{"role":"user","content":"ordinary sample"}]
    })).await;
    let (status, ordinary) =
        crate::proxy::direct_execution_regression::images::consume(ordinary).await;
    assert_eq!(status, StatusCode::OK, "{ordinary}");
    state.flush_request_records().await;
    assert_eq!(upstream.requests().await.len(), 2);
    for request in upstream.requests().await {
        assert_eq!(
            request.headers[header::AUTHORIZATION],
            "Bearer image-provider-secret"
        );
    }
    let ledger = UserSelfCreditRepository::transactions(db, consumer, i64::MAX, None, 10)
        .await
        .unwrap();
    let debits = ledger
        .items
        .iter()
        .filter(|entry| entry.kind == CreditTransactionKind::CostDebit)
        .collect::<Vec<_>>();
    assert_eq!(debits.len(), 1);
    assert_eq!(debits[0].request_id.as_deref(), Some(ordinary_id.as_str()));
    assert_eq!(debits[0].amount_picos, -6);
    let after = WalletRepository::get(db, consumer).await.unwrap();
    assert_eq!(
        after.amounts().available(),
        consumer_before.amounts().available() - 6
    );
    assert_eq!(
        after.amounts().consumed(),
        consumer_before.amounts().consumed() + 6
    );

    let (status, records) = send(
        &router,
        Method::GET,
        "/api/admin/request-records?page=1&page_size=10",
        access,
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{records}");
    assert_eq!(records["data"]["total"], 2);
    let item = records["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["request_id"] == diagnostic_id)
        .unwrap();
    assert_eq!(item["diagnostic_actor"]["user_id"], actor.to_string());
    assert_eq!(item["request_source"], "ADMIN_DIAGNOSTIC");
    let path = format!("/api/me/request-records/{diagnostic_id}");
    assert_eq!(
        send(&router, Method::GET, &path, access, Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert!(
        RequestQueryRepository::get_user_detail(db, consumer, diagnostic_id.into())
            .await
            .unwrap()
            .is_none()
    );
    let own = RequestQueryRepository::get_user_detail(db, consumer, ordinary_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(own.summary.record.request_source, "STANDARD");
    assert_eq!(
        own.summary.record.api_key_id,
        Some(fixture.downstream_key_id())
    );

    upstream.stop().await;
    fixture.close().await;
}
