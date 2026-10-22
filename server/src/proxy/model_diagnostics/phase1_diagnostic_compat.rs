use super::*;
use crate::service::model_diagnostics::{
    DiagnosticCredentialError, DiagnosticExecutionAuthority, DiagnosticExecutionCredential,
};
use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use cyder_database::api_key::ApiKeyIssuance;
use cyder_domain::{model_diagnostics::DiagnosticIntent, user::UserRole};
use serde_json::Value;
use tower::ServiceExt;

fn manager(id: i64) -> crate::utils::auth::ManagerAuthContext {
    crate::utils::auth::ManagerAuthContext {
        manager_id: id,
        role: UserRole::Admin,
        manager_subject: "operator".into(),
        login_instance_id: 1,
        access_jti: uuid::Uuid::new_v4().to_string(),
        historical_session_version: None,
        issued_at: chrono::Utc::now().timestamp(),
        expires_at: chrono::Utc::now().timestamp() + 3600,
        credential_epoch: uuid::Uuid::new_v4(),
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
    target: DiagnosticTargetIds,
    intent: DiagnosticIntent,
    fingerprint: Option<String>,
) -> DiagnosticPlanInput {
    DiagnosticPlanInput {
        manager_id: 1,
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
    let preview = build_plan(
        fixture.app_state(),
        plan(target, DiagnosticIntent::Preview, None),
    )
    .await
    .unwrap();
    let prepared = build_plan(
        fixture.app_state(),
        plan(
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
        .verify(&token, 1, chrono::Utc::now().timestamp())
        .unwrap();
    (preview.fingerprint, token, claims)
}
async fn fixture(name: &str) -> (MockUpstream, ImageRouterFixture, DiagnosticTargetIds) {
    let upstream=MockUpstream::spawn(json!({"id":"phase1-diagnostic","object":"response","created_at":1,"status":"completed","model":"upstream-image-model","output":[{"type":"message","id":"m1","role":"assistant","content":[{"type":"output_text","text":"DIAGNOSTIC_OK"}]}],"usage":{"input_tokens":2,"output_tokens":1,"total_tokens":3}})).await;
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
async fn native_diagnostic_http_receipt_and_retained_context_share_the_committed_request() {
    use cyder_database::model_diagnostics::RequestDiagnosticContextRepository;
    let (upstream, fixture, target) = fixture("native-diagnostic-http.sqlite").await;
    let before = crate::persistence_fixture::sqlite_phase1_diagnostic_shape(
        fixture.test_database().database_url(),
        None,
    );
    let (_, token, claims) = prepare(&fixture, target).await;
    let (status, body) = http_execute(&fixture, target.provider_id, &token, 1).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["result"]["status"], "SUCCEEDED");
    assert_eq!(
        body["data"]["result"]["persistence_statuses"][0],
        "INSERTED"
    );
    let request = body["data"]["result"]["request_ids"][0].as_str().unwrap();
    let terminal = fixture.committed_terminal(request).await;
    let record = &terminal.input().record;
    assert_eq!(terminal.input().data.record_format_version, 22);
    assert_eq!(record.api_key_id.get(), claims.consumer_api_key_id);
    assert_eq!(record.provider_id.unwrap().get(), target.provider_id);
    assert_eq!(record.model_id.unwrap().get(), target.model_id);
    assert_eq!(
        record.provider_credential_id.unwrap().get(),
        target.credential_id
    );
    let context = RequestDiagnosticContextRepository::load_by_request_id(
        fixture.database(),
        request.to_owned(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(context.request_id().as_str(), request);
    let identity = context.selection().identity();
    assert_eq!(identity.provider_id(), record.provider_id.unwrap().get());
    assert_eq!(
        identity.provider_version_id(),
        record.provider_version_id.unwrap().get()
    );
    assert_eq!(identity.model_id(), record.model_id.unwrap().get());
    assert_eq!(
        identity.model_version_id(),
        record.model_version_id.unwrap().get()
    );
    assert_eq!(context.selection().credential_id(), target.credential_id);
    let after = crate::persistence_fixture::sqlite_phase1_diagnostic_shape(
        fixture.test_database().database_url(),
        Some(request),
    );
    assert_eq!(before.0, after.0);
    assert_eq!(after.0.iter().map(|v| v.1).sum::<i64>(), 36);
    assert_eq!(
        after.1, 0,
        "formal execution cannot resume transform projection writes"
    );
    assert_eq!(after.2.unwrap(), context.canonical_payload().unwrap());
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn phase1_diagnostic_compat_current_http_context_and_signature_stay_bounded() {
    let (upstream, fixture, target) = fixture("phase1-diagnostic-http.sqlite").await;
    let before = crate::persistence_fixture::sqlite_phase1_diagnostic_shape(
        fixture.test_database().database_url(),
        None,
    );
    assert_eq!(before.0.iter().map(|v| v.1).sum::<i64>(), 36);
    assert_eq!(before.1, 0);
    let (_, token, claims) = prepare(&fixture, target).await;
    assert_eq!(claims.consumer_api_key_id, fixture.downstream_key_id());
    let actual = cyder_database::api_key::ApiKeyRepository::get_by_id(
        fixture.database(),
        fixture.downstream_key_id(),
    )
    .await
    .unwrap();
    assert_eq!(claims.consumer_api_key_revision, actual.revision);
    let value = serde_json::to_value(&claims).unwrap();
    assert!(value.get("consumer_api_key_revision").is_some());
    assert!(value.get("consumer_api_key_version_id").is_none());
    assert!(value.get("consumer_api_key_credential_id").is_none());
    assert_eq!(claims.expires_at - claims.issued_at, 900);
    let authority = fixture.app_state().model_diagnostics().authority();
    assert_eq!(
        authority.verify(&token, 2, claims.issued_at),
        Err(DiagnosticCredentialError::ManagerMismatch)
    );
    assert_eq!(
        authority.verify(&token, 1, claims.expires_at),
        Err(DiagnosticCredentialError::Expired)
    );
    assert!(
        DiagnosticExecutionAuthority::new()
            .verify(&token, 1, claims.issued_at)
            .is_err()
    );
    let mut tampered = token.clone().into_bytes();
    tampered[4] = if tampered[4] == b'A' { b'B' } else { b'A' };
    let (status, _) = http_execute(
        &fixture,
        target.provider_id,
        std::str::from_utf8(&tampered).unwrap(),
        1,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = http_execute(&fixture, target.provider_id, &token, 2).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(upstream.requests().await.is_empty());
    let (status, body) = tokio::time::timeout(
        Duration::from_secs(15),
        http_execute(&fixture, target.provider_id, &token, 1),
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
    let after = crate::persistence_fixture::sqlite_phase1_diagnostic_shape(
        fixture.test_database().database_url(),
        Some(request),
    );
    assert_eq!(before.0, after.0);
    assert_eq!(after.1, 0);
    let payload: Value = serde_json::from_str(after.2.as_ref().unwrap()).unwrap();
    assert_eq!(payload["schema_version"], 1);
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
    let record = cyder_database::query_v2::v22::RequestQueryRepositoryV22::get_request(
        fixture.database(),
        request.to_owned(),
    )
    .await
    .unwrap();
    assert_eq!(record.record.api_key_credential_id, actual.credential_id);
    assert_eq!(record.display.api_key_name, actual.name);
    assert_eq!(record.display.api_key_mask, actual.key_mask);
    upstream.stop().await;
    fixture.close().await;
}
#[tokio::test]
async fn phase1_diagnostic_compat_root_changes_and_other_user_selection_reject_old_tokens() {
    for change in [
        "rename",
        "rotate",
        "disable",
        "expire",
        "revoke",
        "other_user",
    ] {
        let (upstream, fixture, target) =
            fixture(&format!("phase1-diagnostic-{change}.sqlite")).await;
        let (fingerprint, token, claims) = prepare(&fixture, target).await;
        let key = cyder_database::user::UserKeyRepository::get_by_id(
            fixture.database(),
            fixture.downstream_key_id(),
        )
        .await
        .unwrap();
        match change {
            "rename" => fixture
                .update_user_key_metadata(UpdateApiKeyMetadataPayload {
                    name: Some("Renamed diagnostic consumer".into()),
                    ..Default::default()
                })
                .await
                .unwrap(),
            "disable" => fixture
                .update_user_key_metadata(UpdateApiKeyMetadataPayload {
                    is_enabled: Some(false),
                    ..Default::default()
                })
                .await
                .unwrap(),
            "expire" => fixture
                .update_user_key_metadata(UpdateApiKeyMetadataPayload {
                    expires_at: Some(Some(chrono::Utc::now().timestamp_millis() - 1)),
                    ..Default::default()
                })
                .await
                .unwrap(),
            "rotate" => {
                let issuance = ApiKeyIssuance::new(
                    fixture.database().id_generator().generate_id(),
                    "phase1-new-synthetic-diagnostic-credential",
                    None,
                );
                let changed = fixture
                    .app_state()
                    .user_keys()
                    .replace_credential(
                        key.user_id,
                        key.id,
                        key.revision,
                        &issuance,
                        chrono::Utc::now().timestamp_millis(),
                    )
                    .await
                    .unwrap();
                assert_ne!(changed.credential_id, key.credential_id);
                assert_eq!(changed.revision, key.revision + 1);
            }
            "revoke" => fixture
                .app_state()
                .user_keys()
                .revoke(
                    key.user_id,
                    key.id,
                    key.revision,
                    chrono::Utc::now().timestamp_millis(),
                )
                .await
                .unwrap(),
            "other_user" => {
                let owner = fixture
                    .app_state()
                    .auth()
                    .create_user(crate::service::auth::CreateLoginUser {
                        username: "other_diagnostic_owner".into(),
                        nickname: "Other owner".into(),
                        currency: Some(cyder_domain::credit::AccountCurrency::Usd),
                        opening_balance_micros: 0,
                    })
                    .await
                    .unwrap();
                assert_ne!(owner.user_id, key.user_id);
                let other = fixture
                    .app_state()
                    .admin()
                    .user
                    .issue_key(
                        owner.user_id,
                        crate::service::admin::user::CreateUserKeyRequest {
                            name: "Other consumer".into(),
                            description: None,
                            is_enabled: true,
                            expires_at: None,
                        },
                    )
                    .await
                    .unwrap();
                let settings = DiagnosticSettingsRepository::get(fixture.database())
                    .await
                    .unwrap();
                DiagnosticSettingsRepository::update(
                    fixture.database(),
                    settings.revision,
                    Some(other.key.id),
                    chrono::Utc::now().timestamp_millis(),
                )
                .await
                .unwrap();
            }
            _ => unreachable!(),
        }
        let (status, body) = http_execute(&fixture, target.provider_id, &token, 1).await;
        let (expected_status, expected_code) = if matches!(change, "disable" | "expire" | "revoke")
        {
            (StatusCode::UNPROCESSABLE_ENTITY, 1224)
        } else {
            (StatusCode::CONFLICT, 1225)
        };
        assert_eq!(status, expected_status, "{change}: {body}");
        assert_eq!(body["code"], expected_code, "{change}");
        if matches!(change, "rename" | "rotate" | "other_user") {
            assert!(
                matches!(
                    build_plan(
                        fixture.app_state(),
                        plan(target, DiagnosticIntent::Prepare, Some(fingerprint))
                    )
                    .await,
                    Err(DiagnosticPlanBuildError::PreviewStale)
                ),
                "{change}"
            );
        }
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            crate::proxy::model_diagnostics::runner::execute_prepared_case(
                fixture.app_state().clone(),
                claims,
                DiagnosticRequestCancellation::new(),
            ),
        )
        .await
        .unwrap();
        assert_eq!(
            result.status,
            cyder_domain::model_diagnostics::DiagnosticExecutionStatus::Failed,
            "{change}"
        );
        assert!(result.request_ids.is_empty(), "{change}");
        assert!(upstream.requests().await.is_empty(), "{change}");
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn phase1_diagnostic_compat_upstream_still_binds_id_and_updated_at() {
    let (upstream, fixture, target) = fixture("phase1-diagnostic-upstream-stale.sqlite").await;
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
    let (status, body) = http_execute(&fixture, target.provider_id, &token, 1).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], 1225);
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}
