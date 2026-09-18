use super::*;

async fn send_full_manager_artifact(
    app_state: &Arc<AppState>,
    uri: &str,
    access_token: Option<&str>,
) -> axum::response::Response {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(access_token) = access_token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {access_token}"));
    }
    let mut request = builder.body(Body::empty()).expect("request should build");
    request
        .extensions_mut()
        .insert(axum::extract::ConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            31_213,
        ))));
    crate::controller::create_manager_router(
        Arc::clone(app_state),
        Arc::new(
            crate::ingress::client_identity::ClientIdentityResolver::new(
                &crate::config::ClientIdentityConfig::default(),
            ),
        ),
    )
    .with_state(Arc::clone(app_state))
    .oneshot(request)
    .await
    .expect("full Manager Artifact router should respond")
}

#[test]
fn artifact_accept_encoding_negotiation_is_explicit_and_bounded() {
    fn negotiate(value: Option<&str>) -> Result<ArtifactReadEncoding, RequestArtifactApiError> {
        let mut headers = HeaderMap::new();
        if let Some(value) = value {
            headers.insert(ACCEPT_ENCODING, HeaderValue::from_str(value).unwrap());
        }
        negotiate_artifact_encoding(&headers)
    }

    for value in [
        None,
        Some("gzip"),
        Some("gzip;q=0.2, identity;q=1"),
        Some("br, *;q=0.5"),
    ] {
        assert_eq!(negotiate(value), Ok(ArtifactReadEncoding::Gzip));
    }
    for value in [
        "br",
        "identity",
        "gzip;q=0",
        "gzip;q=0, identity;q=1",
        "*;q=0, identity;q=0.5",
        "gzip;q=0, identity;q=0",
        "*;q=0",
        "gzip;q=invalid, identity;q=0",
    ] {
        assert_eq!(
            negotiate(Some(value)),
            Err(RequestArtifactApiError::EncodingNotAcceptable)
        );
    }

    assert_eq!(
        [
            "downstream-request",
            "upstream-request",
            "upstream-response",
            "downstream-response",
        ]
        .map(parse_artifact_kind),
        ArtifactKindV4::ALL.map(Ok)
    );
    assert_eq!(
        parse_artifact_kind("response"),
        Err(RequestArtifactApiError::InvalidKind)
    );
}
#[test]
fn artifact_metadata_backend_enum_accepts_local_s3_and_null_but_rejects_unknown() {
    assert_eq!(
        serde_json::to_value(Some(ArtifactStorageBackendV4::Local)).unwrap(),
        json!("LOCAL")
    );
    assert_eq!(
        serde_json::to_value(Some(ArtifactStorageBackendV4::S3)).unwrap(),
        json!("S3")
    );
    assert_eq!(
        serde_json::to_value(Option::<ArtifactStorageBackendV4>::None).unwrap(),
        Value::Null
    );
    assert!(serde_json::from_value::<ArtifactStorageBackendV4>(json!("UNKNOWN_BACKEND")).is_err());
}
#[tokio::test]
async fn artifact_metadata_is_canonical_bounded_and_never_exposes_locator_or_body() {
    let database =
        TestDatabase::new_sqlite_default("request-record-controller-artifact-metadata.sqlite")
            .await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let request_id = "0a1cc9e5-12f7-45eb-a020-71a0b742fef0";
    let downstream = Bytes::from_static(br#"{"model":"safe"}"#);
    let upstream = Bytes::from_static(b"opaque-upstream");
    let upstream_response = Bytes::from_static(br#"{"id":"upstream-safe"}"#);
    let downstream_response = Bytes::from_static(br#"{"id":"downstream-safe"}"#);
    let manifests = persist_artifact_record(
        &app_state,
        request_id,
        vec![
            (
                ArtifactKindV4::UpstreamRequest,
                ArtifactContentTypeV4::Binary,
                ArtifactContentEncodingV4::Other,
                upstream,
            ),
            (
                ArtifactKindV4::DownstreamRequest,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Identity,
                downstream,
            ),
            (
                ArtifactKindV4::DownstreamResponse,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Identity,
                downstream_response,
            ),
            (
                ArtifactKindV4::UpstreamResponse,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Identity,
                upstream_response,
            ),
        ],
    )
    .await;

    let response = send(
        &app_state,
        &format!("/request-records/{request_id}/artifacts"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["code"], 0);
    assert_eq!(body["data"]["artifact_schema_version"], 4);
    assert_eq!(body["data"]["request_id"], request_id);
    assert_eq!(body["data"]["actual_response_mode"], "NON_STREAMING");
    assert_eq!(body["data"]["downstream_http_status"], 200);
    let artifacts = body["data"]["artifacts"].as_array().unwrap();
    assert_eq!(artifacts.len(), 4);
    assert_eq!(artifacts[0]["artifact_kind"], "DOWNSTREAM_REQUEST");
    assert_eq!(artifacts[1]["artifact_kind"], "UPSTREAM_REQUEST");
    assert_eq!(artifacts[2]["artifact_kind"], "UPSTREAM_RESPONSE");
    assert_eq!(artifacts[3]["artifact_kind"], "DOWNSTREAM_RESPONSE");
    assert_eq!(artifacts[0]["capture_outcome"], "COMPLETE");
    assert_eq!(artifacts[0]["partial_reason"], Value::Null);
    assert_eq!(artifacts[0]["object_state"], "PRESENT");
    assert_eq!(artifacts[0]["content_type"], "JSON");
    assert_eq!(artifacts[1]["content_encoding"], "OTHER");
    assert_eq!(artifacts[0]["last_verified_at"], Value::Null);
    let serialized = serde_json::to_string(&body).unwrap();
    for forbidden in [
        "object_key",
        "request_record_id",
        "record_id",
        "absolute_path",
        manifests[0].object_key().unwrap().as_str(),
        app_state
            .request_artifact_config()
            .local_backend()
            .and_then(|local| local.root.as_ref())
            .unwrap()
            .to_str()
            .unwrap(),
        "safe",
        "opaque-upstream",
        "upstream-safe",
        "downstream-safe",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "metadata leaked forbidden value {forbidden}"
        );
    }

    assert_artifact_error(
        send(
            &app_state,
            "/request-records/1a1cc9e5-12f7-45eb-a020-71a0b742fef1/artifacts",
        )
        .await,
        StatusCode::NOT_FOUND,
        1302,
    )
    .await;
    assert_artifact_error(
        send(
            &app_state,
            &format!("/request-records/{request_id}/artifacts?include=body"),
        )
        .await,
        StatusCode::BAD_REQUEST,
        1001,
    )
    .await;
}
#[tokio::test]
async fn artifact_runtime_projection_is_frozen_low_cardinality_and_rejects_queries() {
    let database =
        TestDatabase::new_sqlite_default("request-artifact-runtime-projection.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;

    let response = send(&app_state, "/request-artifacts/runtime").await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["code"], 0);
    let data = body["data"].as_object().unwrap();
    let mut fields = data.keys().map(String::as_str).collect::<Vec<_>>();
    fields.sort_unstable();
    assert_eq!(
        fields,
        [
            "accepting",
            "artifact_schema_version",
            "backend",
            "backend_errors_by_class",
            "last_backend_error_class",
            "last_error_at",
            "last_recovery_at",
            "lifecycle",
        ]
    );
    assert_eq!(data["artifact_schema_version"], 4);
    assert_eq!(data["backend"], "LOCAL");
    assert_eq!(data["lifecycle"], "OPEN");
    assert_eq!(data["accepting"], true);
    let counts = data["backend_errors_by_class"].as_object().unwrap();
    assert_eq!(counts.len(), 14);
    assert!(counts.values().all(|count| count == 0));
    assert_eq!(data["last_backend_error_class"], Value::Null);

    let serialized = serde_json::to_string(&body).unwrap();
    for forbidden in [
        "endpoint_url",
        "bucket",
        "key_prefix",
        "object_key",
        "request_id",
        "content_sha256",
        "credential",
        "secret_access_key",
    ] {
        assert!(!serialized.contains(forbidden));
    }

    assert_artifact_error(
        send(&app_state, "/request-artifacts/runtime?include=details").await,
        StatusCode::BAD_REQUEST,
        1001,
    )
    .await;
}
#[tokio::test]
async fn evidence_runtime_projection_is_bounded_low_cardinality_and_rejects_queries() {
    let database =
        TestDatabase::new_sqlite_default("request-evidence-runtime-projection.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let sequence = app_state.evidence_writer().allocate_submission_sequence();
    let request_id = RequestRecordId::parse("3a1cc9e5-12f7-45eb-a020-71a0b742fef3")
        .expect("runtime gap fixture request ID should be valid");
    app_state.evidence_writer().complete_freeze_gap(
        sequence,
        &request_id,
        EvidenceGapReason::WriterNotAccepting,
        EvidenceErrorCategory::Shutdown,
    );

    let response = send(&app_state, "/request-evidence/runtime").await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["code"], 0);
    let data = body["data"].as_object().unwrap();
    let mut fields = data.keys().map(String::as_str).collect::<Vec<_>>();
    fields.sort_unstable();
    assert_eq!(
        fields,
        [
            "accepting",
            "admission_waiters",
            "admission_waiters_high_water",
            "already_persisted",
            "buffered_bytes",
            "buffered_bytes_high_water",
            "conflicts",
            "degraded",
            "enqueued",
            "evidence_schema_version",
            "finalizations_active",
            "finalizations_high_water",
            "gap_total",
            "gaps_by_reason",
            "in_flight",
            "in_flight_high_water",
            "inserted",
            "last_error_at",
            "last_recovery_at",
            "last_success_at",
            "lifecycle",
            "max_buffered_bytes",
            "notification_completed",
            "notification_deferred",
            "notification_failed",
            "notification_pending",
            "permanent_failures",
            "queue_capacity",
            "queue_depth",
            "queue_high_water",
            "retry_attempts",
            "retry_exhausted",
            "worker_panics",
        ]
    );
    assert_eq!(data["evidence_schema_version"], 15);
    assert_eq!(data["lifecycle"], "OPEN");
    assert_eq!(data["accepting"], true);
    assert_eq!(data["degraded"], true);
    assert_eq!(data["gap_total"], 1);
    let gaps = data["gaps_by_reason"].as_object().unwrap();
    assert_eq!(gaps.len(), EvidenceGapReason::ALL.len());
    assert_eq!(gaps["writer_not_accepting"], 1);
    assert_eq!(gaps["permanent_persistence_error"], 0);
    assert!(data["last_error_at"].as_i64().is_some());
    assert_eq!(data["last_recovery_at"], Value::Null);

    let serialized = serde_json::to_string(&body).unwrap();
    for forbidden in [
        request_id.as_str(),
        "request_id",
        "model_name",
        "endpoint_url",
        "base_url",
        "raw_cost",
        "amount_picos",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "runtime response leaked forbidden value {forbidden}"
        );
    }

    let invalid = send(&app_state, "/request-evidence/runtime?include=recent_gaps").await;
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    let invalid = json_body(invalid).await;
    assert_eq!(invalid["code"], 1001);
}
#[tokio::test]
async fn artifact_content_always_streams_stored_gzip_with_safe_headers() {
    let database =
        TestDatabase::new_sqlite_default("request-record-controller-artifact-content.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let request_id = "2a1cc9e5-12f7-45eb-a020-71a0b742fef2";
    let body = Bytes::from(
        serde_json::to_vec(&serde_json::json!({
            "model": "artifact-test",
            "input": "x".repeat(160_000)
        }))
        .unwrap(),
    );
    let response_body = Bytes::from_static(br#"{"id":"response-artifact"}"#);
    let manifests = persist_artifact_record(
        &app_state,
        request_id,
        vec![
            (
                ArtifactKindV4::DownstreamRequest,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Identity,
                body.clone(),
            ),
            (
                ArtifactKindV4::DownstreamResponse,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Identity,
                response_body.clone(),
            ),
        ],
    )
    .await;
    let content_uri = format!("/request-records/{request_id}/artifacts/downstream-request/content");

    let absent = send_with_headers(&app_state, &content_uri, &[]).await;
    assert_eq!(absent.status(), StatusCode::OK);
    assert_eq!(
        absent.headers().get(CONTENT_TYPE).unwrap(),
        "application/json"
    );
    assert_eq!(absent.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
    assert_eq!(
        absent.headers().get(CONTENT_LENGTH).unwrap(),
        manifests[0]
            .stored_size_bytes()
            .unwrap()
            .to_string()
            .as_str()
    );
    assert!(absent.headers().get("vary").is_none());
    assert!(absent.headers().get("accept-ranges").is_none());
    assert_eq!(absent.headers().get(CACHE_CONTROL).unwrap(), "no-store");
    assert_eq!(
        absent.headers().get(CONTENT_DISPOSITION).unwrap(),
        format!("attachment; filename=\"cyder-{request_id}-downstream-request.json\"").as_str()
    );
    let absent_body = to_bytes(absent.into_body(), usize::MAX).await.unwrap();
    assert_eq!(
        absent_body.len() as i64,
        manifests[0].stored_size_bytes().unwrap()
    );
    assert_eq!(decode_gzip(&absent_body), body);

    let gzip = send_with_headers(&app_state, &content_uri, &[("accept-encoding", "gzip")]).await;
    assert_eq!(gzip.status(), StatusCode::OK);
    assert_eq!(gzip.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
    assert_eq!(
        gzip.headers().get(CONTENT_LENGTH).unwrap(),
        manifests[0]
            .stored_size_bytes()
            .unwrap()
            .to_string()
            .as_str()
    );
    let stored_body = to_bytes(gzip.into_body(), usize::MAX).await.unwrap();
    assert_eq!(stored_body, absent_body);
    assert_eq!(decode_gzip(&stored_body), body);

    let response_content = send_with_headers(
        &app_state,
        &format!("/request-records/{request_id}/artifacts/downstream-response/content"),
        &[],
    )
    .await;
    assert_eq!(response_content.status(), StatusCode::OK);
    assert_eq!(
        response_content.headers().get(CONTENT_ENCODING).unwrap(),
        "gzip"
    );
    assert_eq!(
        response_content.headers().get(CONTENT_DISPOSITION).unwrap(),
        format!("attachment; filename=\"cyder-{request_id}-downstream-response.json\"").as_str()
    );
    let response_content = to_bytes(response_content.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(decode_gzip(&response_content), response_body);

    let artifact = RequestRecordRepository::get_artifact_by_request_and_kind(
        &app_state.database(),
        &RequestRecordId::parse(request_id).unwrap(),
        ArtifactKindV4::DownstreamRequest,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(artifact.object_state, ArtifactObjectStateV4::Present);
    assert!(artifact.last_verified_at.is_some());
    let refreshed_metadata = json_body(
        send(
            &app_state,
            &format!("/request-records/{request_id}/artifacts"),
        )
        .await,
    )
    .await;
    assert_eq!(
        refreshed_metadata["data"]["artifacts"][0]["last_verified_at"],
        artifact.last_verified_at.unwrap()
    );
}

#[tokio::test]
async fn r97_artifact_content_requires_only_current_session_across_totp_and_grant_states() {
    use std::sync::atomic::{AtomicI64, Ordering};

    use crate::{
        config::SecretEncryptionConfig,
        service::{
            admin::{AdminServices, auth::ManagerAuthService},
            secret_encryption::{SecretEncryptionService, SensitiveSecret},
        },
        utils::auth::{decode_access_token, get_current_timestamp},
    };
    use cyder_domain::auth::SECRET_GOVERNANCE_REAUTH_TTL_SEC;

    const PASSWORD: &str = "R9.7 Artifact session authorization password";
    const ENCRYPTION_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    let database = TestDatabase::new_sqlite_default("r97-artifact-session-auth.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let mut state = AppState::new_for_test(database.clone()).await;
    let now = Arc::new(AtomicI64::new(get_current_timestamp()));
    let config: SecretEncryptionConfig = serde_yaml::from_str(&format!(
        "downstream_mode: recoverable\nencryption_key: '{ENCRYPTION_KEY}'\n"
    ))
    .expect("test Secret config should parse");
    let secret_encryption = Arc::new(SecretEncryptionService::from_config(&config));
    *state.admin_mut_for_test() = Arc::new(
        AdminServices::new(
            Arc::clone(&state.catalog()),
            Arc::clone(&secret_encryption),
            Arc::clone(&state.fx_rate()),
            state.cost_analysis_timezone(),
        )
        .await,
    );
    let service_now = Arc::clone(&now);
    Arc::get_mut(state.admin_mut_for_test())
        .expect("fresh AdminServices should be uniquely owned")
        .auth = Arc::new(
        ManagerAuthService::new_for_test_with_secret_encryption(
            Arc::clone(&state.database()),
            Arc::new(move || service_now.load(Ordering::SeqCst)),
            Arc::clone(&secret_encryption),
        )
        .await,
    );
    *state.secret_encryption_mut_for_test() = secret_encryption;
    let app_state = Arc::new(state);
    app_state.catalog().clear_cache().await;
    app_state.catalog().reload().await;

    let request_id = "2c1cc9e5-12f7-45eb-a020-71a0b742fef2";
    let plaintext = Bytes::from_static(b"r97-artifact-session-only-content");
    persist_artifact_record(
        &app_state,
        request_id,
        vec![(
            ArtifactKindV4::DownstreamRequest,
            ArtifactContentTypeV4::Json,
            ArtifactContentEncodingV4::Identity,
            plaintext.clone(),
        )],
    )
    .await;
    let uri =
        format!("/manager/api/request-records/{request_id}/artifacts/downstream-request/content");

    let anonymous = send_full_manager_artifact(&app_state, &uri, None).await;
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(anonymous.headers().get(CACHE_CONTROL).unwrap(), "no-store");

    let disabled = app_state
        .admin()
        .auth
        .bootstrap(PASSWORD)
        .await
        .expect("Manager bootstrap should succeed");
    let disabled_context =
        decode_access_token(&disabled.access_token).expect("bootstrap access should decode");
    now.fetch_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC, Ordering::SeqCst);
    assert_eq!(
        app_state
            .admin()
            .auth
            .authorize_secret_governance(&disabled_context),
        Err(crate::service::admin::auth::ManagerTotpVerificationError::ReauthRequired)
    );
    let disabled_read =
        send_full_manager_artifact(&app_state, &uri, Some(&disabled.access_token)).await;
    assert_eq!(disabled_read.status(), StatusCode::OK);
    assert_eq!(
        disabled_read.headers().get(CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(
        decode_gzip(
            &to_bytes(disabled_read.into_body(), usize::MAX)
                .await
                .unwrap()
        ),
        plaintext
    );

    let source = "127.0.0.1".parse().unwrap();
    let setup = app_state
        .admin()
        .auth
        .start_totp_enrollment(&disabled_context, source, PASSWORD)
        .await
        .expect("TOTP enrollment should start");
    let code = crate::service::admin::auth::totp::generate_manager_totp_code(
        &SensitiveSecret::new(setup.manual_secret.expose().to_string()),
        now.load(Ordering::SeqCst),
    )
    .expect("TOTP code should generate");
    let enabled = app_state
        .admin()
        .auth
        .confirm_totp_enrollment(&disabled_context, source, setup.challenge, code.as_str())
        .await
        .expect("TOTP enrollment should confirm");
    let enabled_access = enabled.tokens.access_token;
    let enabled_context =
        decode_access_token(&enabled_access).expect("enabled access should decode");

    let enabled_read = send_full_manager_artifact(&app_state, &uri, Some(&enabled_access)).await;
    assert_eq!(enabled_read.status(), StatusCode::OK);
    assert_eq!(
        decode_gzip(
            &to_bytes(enabled_read.into_body(), usize::MAX)
                .await
                .unwrap()
        ),
        plaintext
    );

    now.fetch_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC, Ordering::SeqCst);
    assert_eq!(
        app_state
            .admin()
            .auth
            .authorize_secret_governance(&enabled_context),
        Err(crate::service::admin::auth::ManagerTotpVerificationError::ReauthRequired),
        "the Artifact positive control must run after the TOTP grant expires"
    );
    let expired_grant_read =
        send_full_manager_artifact(&app_state, &uri, Some(&enabled_access)).await;
    assert_eq!(expired_grant_read.status(), StatusCode::OK);
    assert_eq!(
        decode_gzip(
            &to_bytes(expired_grant_read.into_body(), usize::MAX)
                .await
                .unwrap()
        ),
        plaintext
    );

    app_state
        .admin()
        .auth
        .logout_session(
            enabled_context.login_instance_id,
            enabled_context.credential_epoch,
        )
        .await
        .expect("enabled Manager session should revoke");
    let revoked = send_full_manager_artifact(&app_state, &uri, Some(&enabled_access)).await;
    assert_eq!(revoked.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(revoked.headers().get(CACHE_CONTROL).unwrap(), "no-store");
}
#[tokio::test]
async fn artifact_content_keeps_source_encoding_opaque_and_never_replays_it() {
    let database =
        TestDatabase::new_sqlite_default("request-record-controller-artifact-opaque.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let request_id = "3a1cc9e5-12f7-45eb-a020-71a0b742fef3";
    let opaque = Bytes::from_static(b"already-content-encoded-by-client");
    persist_artifact_record(
        &app_state,
        request_id,
        vec![(
            ArtifactKindV4::DownstreamRequest,
            ArtifactContentTypeV4::Json,
            ArtifactContentEncodingV4::Gzip,
            opaque.clone(),
        )],
    )
    .await;
    let response = send_with_headers(
        &app_state,
        &format!("/request-records/{request_id}/artifacts/downstream-request/content"),
        &[],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(CONTENT_TYPE).unwrap(),
        "application/octet-stream"
    );
    assert_eq!(response.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
    assert_eq!(
        decode_gzip(&to_bytes(response.into_body(), usize::MAX).await.unwrap()),
        opaque
    );
}
#[tokio::test]
async fn partial_response_metadata_and_content_expose_complete_atomic_prefix() {
    let database =
        TestDatabase::new_sqlite_default("request-record-controller-artifact-partial.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let request_id = "3b1cc9e5-12f7-45eb-a020-71a0b742fef3";
    let upstream = Bytes::from_static(b"data: upstream-prefix\n\n");
    let downstream = Bytes::from_static(b"data: downstream-prefix\n\n");
    let manifests = persist_partial_response_artifacts(
        &app_state,
        request_id,
        vec![
            (
                ArtifactKindV4::UpstreamResponse,
                ArtifactPartialReasonV4::Timeout,
                upstream,
            ),
            (
                ArtifactKindV4::DownstreamResponse,
                ArtifactPartialReasonV4::ClientCancelled,
                downstream.clone(),
            ),
        ],
    )
    .await;

    let metadata = json_body(
        send(
            &app_state,
            &format!("/request-records/{request_id}/artifacts"),
        )
        .await,
    )
    .await;
    assert_eq!(metadata["data"]["artifact_schema_version"], 4);
    let artifacts = metadata["data"]["artifacts"].as_array().unwrap();
    assert_eq!(artifacts.len(), 2);
    assert_eq!(artifacts[0]["capture_outcome"], "PARTIAL");
    assert_eq!(artifacts[0]["partial_reason"], "TIMEOUT");
    assert_eq!(artifacts[0]["failure_code"], Value::Null);
    assert_eq!(artifacts[1]["capture_outcome"], "PARTIAL");
    assert_eq!(artifacts[1]["partial_reason"], "CLIENT_CANCELLED");

    let uri = format!("/request-records/{request_id}/artifacts/downstream-response/content");
    let response = send(&app_state, &uri).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
    assert_eq!(
        response.headers().get(CONTENT_LENGTH).unwrap(),
        manifests[1]
            .stored_size_bytes()
            .unwrap()
            .to_string()
            .as_str()
    );
    let stored = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(decode_gzip(&stored), downstream);

    assert_artifact_error(
        send_with_headers(&app_state, &uri, &[("accept-encoding", "identity")]).await,
        StatusCode::NOT_ACCEPTABLE,
        1307,
    )
    .await;
}
#[tokio::test]
async fn artifact_content_maps_all_preflight_failures_to_numeric_safe_errors() {
    let database =
        TestDatabase::new_sqlite_default("request-record-controller-artifact-errors.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let stage_request_id = "4a1cc9e5-12f7-45eb-a020-71a0b742fef4";
    RequestRecordRepository::insert(
        &app_state.database(),
        &models_list_record_fixture(stage_request_id, 1_700_000_020_000),
    )
    .await
    .unwrap();
    let stage_uri =
        format!("/request-records/{stage_request_id}/artifacts/downstream-request/content");

    assert_artifact_error(
        send(
            &app_state,
            "/request-records/invalid/artifacts/downstream-request/content",
        )
        .await,
        StatusCode::BAD_REQUEST,
        1001,
    )
    .await;

    for kind in ["upstream-response", "downstream-response"] {
        assert_artifact_error(
            send(
                &app_state,
                &format!("/request-records/{stage_request_id}/artifacts/{kind}/content"),
            )
            .await,
            StatusCode::NOT_FOUND,
            1303,
        )
        .await;
    }
    assert_artifact_error(
        send(
            &app_state,
            &format!("/request-records/{stage_request_id}/artifacts/response/content"),
        )
        .await,
        StatusCode::BAD_REQUEST,
        1301,
    )
    .await;

    let streaming_request_id = "5b1cc9e5-12f7-45eb-a020-71a0b742fef5";
    let mut streaming_input =
        success_record_fixture(streaming_request_id, 1_700_000_020_050).into_input_for_test();
    streaming_input.stream_mode = RequestStreamMode::Streaming;
    streaming_input.actual_response_mode = ActualResponseMode::Streaming;
    streaming_input.outcome.visibility = ResponseVisibility::BodyStarted;
    let streaming_record = cyder_domain::request_evidence::RequestRecord::try_new(streaming_input)
        .expect("streaming Artifact availability fixture should be valid");
    RequestRecordRepository::insert(&app_state.database(), &streaming_record)
        .await
        .unwrap();
    for (kind, headers) in [
        ("upstream-response", vec![("range", "bytes=0-1")]),
        (
            "downstream-response",
            vec![("accept-encoding", "gzip;q=0, identity;q=0")],
        ),
    ] {
        assert_artifact_error(
            send_with_headers(
                &app_state,
                &format!("/request-records/{streaming_request_id}/artifacts/{kind}/content"),
                &headers,
            )
            .await,
            StatusCode::SERVICE_UNAVAILABLE,
            1311,
        )
        .await;
    }
    assert_artifact_error(
        send(
            &app_state,
            &format!(
                "/request-records/{streaming_request_id}/artifacts/downstream-request/content"
            ),
        )
        .await,
        StatusCode::NOT_FOUND,
        1303,
    )
    .await;

    let inconsistent_request_id = "5c1cc9e5-12f7-45eb-a020-71a0b742fef5";
    RequestRecordRepository::insert(
        &app_state.database(),
        &success_record_fixture(inconsistent_request_id, 1_700_000_020_075),
    )
    .await
    .unwrap();
    assert_artifact_error(
        send(
            &app_state,
            &format!(
                "/request-records/{inconsistent_request_id}/artifacts/downstream-response/content"
            ),
        )
        .await,
        StatusCode::SERVICE_UNAVAILABLE,
        1311,
    )
    .await;
    assert_artifact_error(
        send(
            &app_state,
            &format!(
                "/request-records/{inconsistent_request_id}/artifacts/upstream-response/content"
            ),
        )
        .await,
        StatusCode::NOT_FOUND,
        1303,
    )
    .await;
    assert_artifact_error(
            send(
                &app_state,
                "/request-records/5a1cc9e5-12f7-45eb-a020-71a0b742fef5/artifacts/downstream-request/content",
            )
            .await,
            StatusCode::NOT_FOUND,
            1302,
        )
        .await;
    assert_artifact_error(
        send(&app_state, &stage_uri).await,
        StatusCode::NOT_FOUND,
        1303,
    )
    .await;
    assert_artifact_error(
        send_with_headers(&app_state, &stage_uri, &[("range", "bytes=0-1")]).await,
        StatusCode::NOT_FOUND,
        1303,
    )
    .await;
    assert_artifact_error(
        send_with_headers(
            &app_state,
            &stage_uri,
            &[("accept-encoding", "gzip;q=0, identity;q=0")],
        )
        .await,
        StatusCode::NOT_FOUND,
        1303,
    )
    .await;

    let failed_request_id = "6a1cc9e5-12f7-45eb-a020-71a0b742fef6";
    let failed_record = success_record_fixture(failed_request_id, 1_700_000_020_100);
    let failed_manifest = ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
        request_id: failed_record.request_id().clone(),
        artifact_kind: ArtifactKindV4::DownstreamResponse,
        failure_code: ArtifactFailureCodeV4::WriterUnavailable,
        content_type: ArtifactContentTypeV4::Json,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: Some(12),
        captured_at: 1_700_000_020_101,
    })
    .unwrap();
    let failed_envelope = current_envelope(failed_record, Vec::new(), vec![failed_manifest], None);
    RequestRecordRepository::persist_envelope(&app_state.database(), &failed_envelope)
        .await
        .unwrap();
    let failed_metadata = json_body(
        send(
            &app_state,
            &format!("/request-records/{failed_request_id}/artifacts"),
        )
        .await,
    )
    .await;
    let failed_metadata = &failed_metadata["data"]["artifacts"][0];
    assert_eq!(failed_metadata["capture_outcome"], "FAILED");
    assert_eq!(failed_metadata["failure_code"], "WRITER_UNAVAILABLE");
    assert_eq!(failed_metadata["object_state"], "NOT_CREATED");
    assert_eq!(failed_metadata["storage_format"], Value::Null);
    assert_eq!(failed_metadata["content_sha256"], Value::Null);
    assert_artifact_error(
        send_with_headers(
            &app_state,
            &format!("/request-records/{failed_request_id}/artifacts/downstream-response/content"),
            &[("range", "bytes=0-1")],
        )
        .await,
        StatusCode::CONFLICT,
        1304,
    )
    .await;

    let missing_request_id = "7a1cc9e5-12f7-45eb-a020-71a0b742fef7";
    let missing_manifests = persist_artifact_record(
        &app_state,
        missing_request_id,
        vec![(
            ArtifactKindV4::DownstreamRequest,
            ArtifactContentTypeV4::Json,
            ArtifactContentEncodingV4::Identity,
            Bytes::from_static(b"missing-object"),
        )],
    )
    .await;
    fs::remove_file(artifact_object_path(&app_state, &missing_manifests[0])).unwrap();
    let missing_uri =
        format!("/request-records/{missing_request_id}/artifacts/downstream-request/content");
    assert_artifact_error(
        send_with_headers(&app_state, &missing_uri, &[("range", "bytes=0-1")]).await,
        StatusCode::RANGE_NOT_SATISFIABLE,
        1308,
    )
    .await;
    assert_artifact_error(
        send_with_headers(&app_state, &missing_uri, &[("accept-encoding", "identity")]).await,
        StatusCode::NOT_ACCEPTABLE,
        1307,
    )
    .await;
    assert_artifact_error(
        send(&app_state, &missing_uri).await,
        StatusCode::CONFLICT,
        1305,
    )
    .await;
    let missing = RequestRecordRepository::get_artifact_by_request_and_kind(
        &app_state.database(),
        &RequestRecordId::parse(missing_request_id).unwrap(),
        ArtifactKindV4::DownstreamRequest,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(missing.object_state, ArtifactObjectStateV4::Missing);
    let missing_metadata = json_body(
        send(
            &app_state,
            &format!("/request-records/{missing_request_id}/artifacts"),
        )
        .await,
    )
    .await;
    assert_eq!(
        missing_metadata["data"]["artifacts"][0]["object_state"],
        "MISSING"
    );

    let storage_request_id = "8a1cc9e5-12f7-45eb-a020-71a0b742fef8";
    persist_artifact_record(
        &app_state,
        storage_request_id,
        vec![(
            ArtifactKindV4::DownstreamRequest,
            ArtifactContentTypeV4::Json,
            ArtifactContentEncodingV4::Identity,
            Bytes::from_static(b"storage-unavailable"),
        )],
    )
    .await;
    app_state.artifact_writer().close_and_drain().await;
    assert_artifact_error(
        send(
            &app_state,
            &format!("/request-records/{storage_request_id}/artifacts/downstream-request/content"),
        )
        .await,
        StatusCode::SERVICE_UNAVAILABLE,
        1309,
    )
    .await;
}
#[tokio::test]
async fn first_corrupt_artifact_read_is_an_incomplete_200_and_future_reads_are_1306() {
    let database =
        TestDatabase::new_sqlite_default("request-record-controller-artifact-corrupt.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let request_id = "9a1cc9e5-12f7-45eb-a020-71a0b742fef9";
    let manifests = persist_artifact_record(
        &app_state,
        request_id,
        vec![(
            ArtifactKindV4::DownstreamRequest,
            ArtifactContentTypeV4::Json,
            ArtifactContentEncodingV4::Identity,
            Bytes::from(vec![b'x'; 180_000]),
        )],
    )
    .await;
    let object_path = artifact_object_path(&app_state, &manifests[0]);
    let mut stored = fs::read(&object_path).unwrap();
    let corrupt_index = stored.len() / 2;
    stored[corrupt_index] ^= 0x5a;
    fs::write(&object_path, stored).unwrap();
    let uri = format!("/request-records/{request_id}/artifacts/downstream-request/content");

    let first = send_with_headers(&app_state, &uri, &[("accept-encoding", "gzip")]).await;
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(first.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
    assert!(to_bytes(first.into_body(), usize::MAX).await.is_err());
    let corrupt = RequestRecordRepository::get_artifact_by_request_and_kind(
        &app_state.database(),
        &RequestRecordId::parse(request_id).unwrap(),
        ArtifactKindV4::DownstreamRequest,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(corrupt.object_state, ArtifactObjectStateV4::Corrupt);

    assert_artifact_error(
        send_with_headers(&app_state, &uri, &[("accept-encoding", "gzip")]).await,
        StatusCode::CONFLICT,
        1306,
    )
    .await;
}
