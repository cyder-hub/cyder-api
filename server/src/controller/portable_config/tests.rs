use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
};

use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Method, Request, StatusCode, header},
};
use serde_json::Value;
use tower::ServiceExt;

use crate::{
    config::{ClientIdentityConfig, SecretEncryptionConfig},
    controller::create_manager_router,
    ingress::client_identity::ClientIdentityResolver,
    service::{
        admin::{
            AdminServices,
            auth::ManagerAuthService,
            portable_config::{PortableConfigCrypto, inspect_outer},
        },
        app_state::{AppState, create_test_app_state},
        secret_encryption::SecretEncryptionService,
    },
    utils::auth::get_current_timestamp,
};
use cyder_database::api_key::{CreateApiKeyCreditAccountPayload, CreateApiKeyPayload};
use cyder_database::{
    TestDatabase,
    provider::{NewProvider, NewUpstreamSource, ProviderRepository},
};
use cyder_domain::{
    auth::SECRET_GOVERNANCE_REAUTH_TTL_SEC,
    credit::AccountCurrency,
    enums::{Action, ProviderApiKeyMode, UpstreamProfileType},
    portable_config::MAX_PACKAGE_BYTES,
};
use sha2::{Digest, Sha256};

use super::{
    EXPORTED_KEYS_HEADER, SKIPPED_DELETED_KEYS_HEADER, SKIPPED_DISABLED_KEYS_HEADER,
    SKIPPED_EXPIRED_KEYS_HEADER, SKIPPED_INVALID_CREDENTIAL_KEYS_HEADER,
};

const BOUNDARY: &str = "cyder-portable-config-test-boundary";
const TEST_SECRET_ENCRYPTION_KEY: &str =
    "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

async fn create_reauth_expiry_test_app_state(
    database: TestDatabase,
) -> (Arc<AppState>, Arc<AtomicI64>) {
    let mut app_state = AppState::new_for_test(database).await;
    let now = Arc::new(AtomicI64::new(get_current_timestamp()));
    let config: SecretEncryptionConfig = serde_yaml::from_str(&format!(
        "downstream_mode: recoverable\nencryption_key: '{TEST_SECRET_ENCRYPTION_KEY}'\n"
    ))
    .expect("test secret encryption config should parse");
    let secret_encryption = Arc::new(SecretEncryptionService::from_config(&config));
    *app_state.admin_mut_for_test() = Arc::new(
        AdminServices::new(
            Arc::clone(&app_state.catalog()),
            Arc::clone(&secret_encryption),
            Arc::clone(&app_state.fx_rate()),
            app_state.cost_analysis_timezone(),
        )
        .await,
    );
    let service_now = Arc::clone(&now);
    Arc::get_mut(app_state.admin_mut_for_test())
        .expect("fresh test AdminServices should be uniquely owned")
        .auth = Arc::new(
        ManagerAuthService::new_for_test_with_secret_encryption(
            Arc::clone(&app_state.database()),
            Arc::new(move || service_now.load(Ordering::SeqCst)),
            Arc::clone(&secret_encryption),
        )
        .await,
    );
    *app_state.secret_encryption_mut_for_test() = secret_encryption;
    let app_state = Arc::new(app_state);
    app_state.catalog().clear_cache().await;
    app_state.catalog().reload().await;
    (app_state, now)
}

fn fixture_package() -> Vec<u8> {
    include_str!("../../service/admin/portable_config/fixtures/r9_9_v2_package.hex")
        .trim()
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            u8::from_str_radix(
                std::str::from_utf8(pair).expect("fixture hex should be UTF-8"),
                16,
            )
            .expect("fixture hex should be valid")
        })
        .collect()
}

fn legacy_v1_package() -> Vec<u8> {
    include_str!("../../service/admin/portable_config/fixtures/r9_4_v1_package.hex")
        .trim()
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            u8::from_str_radix(
                std::str::from_utf8(pair).expect("fixture hex should be UTF-8"),
                16,
            )
            .expect("fixture hex should be valid")
        })
        .collect()
}

fn multipart_body(parts: &[(&str, Option<&str>, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, filename, value) in parts {
        body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
        match filename {
            Some(filename) => body.extend_from_slice(
                format!(
                    "Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\n"
                )
                .as_bytes(),
            ),
            None => body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{name}\"\r\n").as_bytes(),
            ),
        }
        body.extend_from_slice(b"Content-Type: application/octet-stream\r\n\r\n");
        body.extend_from_slice(value);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    body
}

fn inspect_request(token: Option<&str>, body: Vec<u8>, content_type: &str) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/manager/api/portable-config/inspect")
        .header(header::CONTENT_TYPE, content_type);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    builder
        .body(Body::from(body))
        .expect("inspect request should build")
}

fn export_request(token: Option<&str>, body: &[u8], content_type: &str) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/manager/api/portable-config/export")
        .header(header::CONTENT_TYPE, content_type);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    builder
        .body(Body::from(body.to_vec()))
        .expect("export request should build")
}

fn preview_request(token: Option<&str>, body: Vec<u8>, content_type: &str) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/manager/api/portable-config/import/preview")
        .header(header::CONTENT_TYPE, content_type);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    builder
        .body(Body::from(body))
        .expect("preview request should build")
}

fn status_request(token: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::GET)
        .uri("/manager/api/portable-config/status");
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    builder
        .body(Body::empty())
        .expect("status request should build")
}

fn apply_request(token: Option<&str>, body: Vec<u8>, content_type: &str) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/manager/api/portable-config/import/apply")
        .header(header::CONTENT_TYPE, content_type);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    builder
        .body(Body::from(body))
        .expect("apply request should build")
}

fn apply_body(
    package: &[u8],
    passphrase: &[u8],
    preview_contract_version: &str,
    manifest_id: &str,
    package_digest: &str,
    plan_fingerprint: &str,
) -> Vec<u8> {
    multipart_body(&[
        ("file", Some("operator-input.cyderpc"), package),
        ("passphrase", None, passphrase),
        (
            "preview_contract_version",
            None,
            preview_contract_version.as_bytes(),
        ),
        ("manifest_id", None, manifest_id.as_bytes()),
        ("package_digest", None, package_digest.as_bytes()),
        ("plan_fingerprint", None, plan_fingerprint.as_bytes()),
    ])
}

async fn send_manager(
    app_state: &Arc<AppState>,
    mut request: Request<Body>,
) -> axum::response::Response {
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_240))));
    create_manager_router(
        Arc::clone(app_state),
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
    )
    .with_state(Arc::clone(app_state))
    .oneshot(request)
    .await
    .expect("manager request should respond")
}

async fn response_json(response: axum::response::Response) -> Value {
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    serde_json::from_slice(&body).expect("response should be JSON")
}

#[tokio::test]
async fn inspect_is_decrypt_free_and_returns_only_untrusted_metadata() {
    let database =
        TestDatabase::new_sqlite_default("controller-portable-config-inspect.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let tokens = app_state
        .admin()
        .auth
        .bootstrap("portable config inspect test password")
        .await
        .expect("manager bootstrap should succeed");
    let package = fixture_package();
    let body = multipart_body(&[("file", Some("operator-supplied.anything"), &package)]);

    let response = send_manager(
        &app_state,
        inspect_request(
            Some(&tokens.access_token),
            body,
            &format!("multipart/form-data; boundary={BOUNDARY}"),
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL),
        Some(&"no-store".parse().unwrap())
    );
    let body = response_json(response).await;
    assert_eq!(body["code"], 0);
    assert_eq!(body["data"]["structure"], "UNTRUSTED_METADATA");
    assert_eq!(body["data"]["versions"]["container"], 1);
    assert_eq!(body["data"]["versions"]["resource_schema"], 2);
    assert_eq!(body["data"]["modules"].as_array().unwrap().len(), 6);
    assert_eq!(body["data"]["checks"]["structure"], "VALID");
    assert_eq!(body["data"]["checks"]["digest"], "VALID");
    assert_eq!(body["data"]["checks"]["compatibility"], "SUPPORTED");
    assert_eq!(body["data"]["digest"].as_str().unwrap().len(), 64);
    let serialized = body.to_string();
    assert!(!serialized.contains("secret_ciphertext"));
    assert!(!serialized.contains("key_fingerprint"));
    assert!(!serialized.contains("nonce_b64url"));
    assert!(!serialized.contains("salt_b64url"));
}

#[tokio::test]
async fn r97_resource_v1_is_rejected_after_authentication_at_all_import_entries() {
    let database = TestDatabase::new_sqlite_default("controller-r97-v1-rejection.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let package = legacy_v1_package();
    let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
    let inspect_body = || multipart_body(&[("file", Some("legacy.cyderpc"), &package)]);
    let preview_body = || {
        multipart_body(&[
            ("file", Some("legacy.cyderpc"), package.as_slice()),
            ("passphrase", None, b"correct horse battery staple"),
        ])
    };
    let legacy_apply_body = || {
        apply_body(
            &package,
            b"correct horse battery staple",
            "2",
            "123e4567-e89b-42d3-a456-426614174001",
            &"1".repeat(64),
            &"2".repeat(64),
        )
    };

    for request in [
        inspect_request(None, inspect_body(), &content_type),
        preview_request(None, preview_body(), &content_type),
        apply_request(None, legacy_apply_body(), &content_type),
    ] {
        let response = send_manager(&app_state, request).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    let tokens = app_state
        .admin()
        .auth
        .bootstrap("r97 resource v1 rejection password")
        .await
        .expect("manager bootstrap should succeed");
    for request in [
        inspect_request(Some(&tokens.access_token), inspect_body(), &content_type),
        preview_request(Some(&tokens.access_token), preview_body(), &content_type),
        apply_request(
            Some(&tokens.access_token),
            legacy_apply_body(),
            &content_type,
        ),
    ] {
        let response = send_manager(&app_state, request).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(response_json(response).await["code"], 1544);
    }

    let status = send_manager(&app_state, status_request(Some(&tokens.access_token))).await;
    let status = response_json(status).await;
    assert_eq!(status["data"]["activation_state"], "NO_IMPORT");
    assert!(status["data"]["last_import"].is_null());
}

#[tokio::test]
async fn inspect_rejects_wrong_content_type_and_non_unique_or_unknown_fields() {
    let database =
        TestDatabase::new_sqlite_default("controller-portable-config-multipart.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let tokens = app_state
        .admin()
        .auth
        .bootstrap("portable config multipart test password")
        .await
        .expect("manager bootstrap should succeed");
    let package = fixture_package();
    let content_type = format!("multipart/form-data; boundary={BOUNDARY}");

    let cases = [
        (
            inspect_request(
                Some(&tokens.access_token),
                package.clone(),
                "application/octet-stream",
            ),
            1561,
        ),
        (
            inspect_request(
                Some(&tokens.access_token),
                multipart_body(&[
                    ("file", Some("one.cyderpc"), &package),
                    ("file", Some("two.cyderpc"), &package),
                ]),
                &content_type,
            ),
            1561,
        ),
        (
            inspect_request(
                Some(&tokens.access_token),
                multipart_body(&[("unexpected", None, b"ignored")]),
                &content_type,
            ),
            1561,
        ),
        (
            inspect_request(
                Some(&tokens.access_token),
                multipart_body(&[]),
                &content_type,
            ),
            1561,
        ),
    ];

    for (request, expected_code) in cases {
        let response = send_manager(&app_state, request).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL),
            Some(&"no-store".parse().unwrap())
        );
        let body = response_json(response).await;
        assert_eq!(body["code"].as_u64(), Some(expected_code));
        assert!(!body.to_string().contains("passphrase"));
    }

    let oversized = vec![b'x'; MAX_PACKAGE_BYTES + 1];
    let response = send_manager(
        &app_state,
        inspect_request(
            Some(&tokens.access_token),
            multipart_body(&[("file", Some("oversized.cyderpc"), &oversized)]),
            &content_type,
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(response_json(response).await["code"], 1541);
}

#[tokio::test]
async fn export_requires_manager_access_and_secret_governance_without_echoing_passphrase() {
    let database =
        TestDatabase::new_sqlite_default("controller-portable-config-export-auth.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let response = send_manager(
        &app_state,
        export_request(
            None,
            br#"{"passphrase":"correct horse battery staple"}"#,
            "application/json",
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL),
        Some(&"no-store".parse().unwrap())
    );
    let body = response_json(response).await;
    assert_eq!(body["code"], 1431);
    assert!(!body.to_string().contains("correct horse battery staple"));

    let tokens = app_state
        .admin()
        .auth
        .bootstrap("portable config export auth test password")
        .await
        .expect("manager bootstrap should succeed");
    let invalid_json_cases = [
        br#"{"passphrase":"correct horse battery staple","unexpected":true}"#.as_slice(),
        br#"{"passphrase":"correct horse battery staple","passphrase":"second value"}"#.as_slice(),
        br#"{}"#.as_slice(),
    ];
    for body in invalid_json_cases {
        let response = send_manager(
            &app_state,
            export_request(Some(&tokens.access_token), body, "application/json"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = response_json(response).await;
        assert_eq!(body["code"], 1561);
    }
    let response = send_manager(
        &app_state,
        export_request(
            Some(&tokens.access_token),
            br#"{"passphrase":"correct horse battery staple"}"#,
            "text/plain",
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(response_json(response).await["code"], 1561);

    let response = send_manager(
        &app_state,
        export_request(
            Some(&tokens.access_token),
            br#"{"passphrase":"correct horse battery staple"}"#,
            "application/json",
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = response_json(response).await;
    assert_eq!(body["code"], 1549);
}

#[tokio::test]
async fn export_returns_exact_binary_contract_and_low_sensitivity_key_counts() {
    let database =
        TestDatabase::new_sqlite_default("controller-portable-config-export.sqlite").await;
    let app_state = create_test_app_state(database).await;
    app_state
        .admin()
        .api_key
        .create_api_key(CreateApiKeyPayload {
            name: "portable-config-export-key".to_string(),
            description: Some("not returned in export headers".to_string()),
            default_action: Some(Action::Allow),
            is_enabled: Some(true),
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            acl_rules: None,
            credit_account: CreateApiKeyCreditAccountPayload::zero_balance_for_test(
                AccountCurrency::Cny,
            ),
        })
        .await
        .expect("test API key should be created");
    let tokens = app_state
        .admin()
        .auth
        .bootstrap("portable config export test password")
        .await
        .expect("manager bootstrap should succeed");

    let response = send_manager(
        &app_state,
        export_request(
            Some(&tokens.access_token),
            br#"{"passphrase":"correct horse battery staple"}"#,
            "application/json",
        ),
    )
    .await;
    if response.status() != StatusCode::OK {
        panic!(
            "portable config export failed: {}",
            response_json(response).await
        );
    }
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL),
        Some(&"no-store".parse().unwrap())
    );
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE),
        Some(&"application/vnd.cyder.portable-config".parse().unwrap())
    );
    let content_disposition = response
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .and_then(|value| value.to_str().ok())
        .expect("export should have a content disposition");
    assert!(content_disposition.starts_with("attachment; filename=\"cyder-portable-config-"));
    assert!(content_disposition.ends_with(".cyderpc\""));
    assert!(content_disposition.is_ascii());
    assert_eq!(
        response.headers().get(EXPORTED_KEYS_HEADER),
        Some(&"1".parse().unwrap())
    );
    for header_name in [
        SKIPPED_DISABLED_KEYS_HEADER,
        SKIPPED_DELETED_KEYS_HEADER,
        SKIPPED_EXPIRED_KEYS_HEADER,
        SKIPPED_INVALID_CREDENTIAL_KEYS_HEADER,
    ] {
        assert_eq!(
            response.headers().get(header_name),
            Some(&"0".parse().unwrap())
        );
    }
    let content_length = response
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .expect("export should have a content length")
        .parse::<usize>()
        .expect("content length should be numeric");
    let package = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("export body should read");
    assert_eq!(content_length, package.len());
    assert_eq!(package.get(..8), Some(b"CYDERPC1".as_slice()));
    crate::service::admin::portable_config::parse_outer(&package)
        .expect("export response should be a valid portable config package");
}

#[tokio::test]
async fn export_without_current_secret_governance_reauth_returns_existing_1491() {
    let database =
        TestDatabase::new_sqlite_default("controller-portable-config-export-reauth.sqlite").await;
    let (app_state, now) = create_reauth_expiry_test_app_state(database).await;
    let tokens = app_state
        .admin()
        .auth
        .bootstrap("portable config reauth test password")
        .await
        .expect("manager bootstrap should succeed");
    now.fetch_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC, Ordering::SeqCst);

    let response = send_manager(
        &app_state,
        export_request(
            Some(&tokens.access_token),
            br#"{"passphrase":"correct horse battery staple"}"#,
            "application/json",
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL),
        Some(&"no-store".parse().unwrap())
    );
    let body = response_json(response).await;
    assert_eq!(body["code"], 1491);
    assert!(!body.to_string().contains("correct horse battery staple"));
}

#[tokio::test]
async fn preview_is_replayable_and_returns_only_safe_plan_fields() {
    let database =
        TestDatabase::new_sqlite_default("controller-portable-config-preview.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let tokens = app_state
        .admin()
        .auth
        .bootstrap("portable config preview test password")
        .await
        .expect("manager bootstrap should succeed");
    let package = fixture_package();
    let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
    let body = multipart_body(&[
        ("file", Some("operator-input.cyderpc"), &package),
        ("passphrase", None, b"correct horse battery staple"),
    ]);

    let first = send_manager(
        &app_state,
        preview_request(Some(&tokens.access_token), body.clone(), &content_type),
    )
    .await;
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(
        first.headers().get(header::CACHE_CONTROL),
        Some(&"no-store".parse().unwrap())
    );
    let first_body = response_json(first).await;
    assert_eq!(first_body["code"], 0);
    assert_eq!(first_body["data"]["state"], "READY_TO_APPLY");
    assert_eq!(
        first_body["data"]["configuration_target_eligibility"],
        "CLEAN"
    );
    assert_eq!(first_body["data"]["key_plan"]["will_import"], 1);
    assert_eq!(first_body["data"]["key_plan"]["skipped_expired"], 0);
    assert_eq!(first_body["data"]["key_plan"]["skipped_existing"], 0);
    assert_eq!(first_body["data"]["key_plan"]["plaintext_credentials"], 0);
    assert_eq!(
        first_body["data"]["key_plan"]["verifier_only_credentials"],
        1
    );
    assert_eq!(first_body["data"]["modules"]["providers"], 1);
    assert_eq!(first_body["data"]["modules"]["api_keys"], 1);

    let second = send_manager(
        &app_state,
        preview_request(Some(&tokens.access_token), body, &content_type),
    )
    .await;
    assert_eq!(second.status(), StatusCode::OK);
    let second_body = response_json(second).await;
    assert_eq!(first_body["data"], second_body["data"]);

    let serialized = first_body.to_string();
    assert!(!serialized.contains("https://example.test"));
    assert!(!serialized.contains("temperature"));
    assert!(!serialized.contains("provider-secret"));
    assert!(!serialized.contains("fixture-provider-secret"));
    assert!(!serialized.contains("cyder-plain-fixture"));
    assert!(
        !serialized.contains("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
}

#[tokio::test]
async fn preview_rejects_nonempty_configuration_and_strict_multipart_inputs() {
    let database =
        TestDatabase::new_sqlite_default("controller-portable-config-preview-boundary.sqlite")
            .await;
    let app_state = create_test_app_state(database).await;
    let tokens = app_state
        .admin()
        .auth
        .bootstrap("portable config preview boundary password")
        .await
        .expect("manager bootstrap should succeed");
    let package = fixture_package();
    let content_type = format!("multipart/form-data; boundary={BOUNDARY}");

    let provider_id = 9_500_001;
    let source_id = 9_500_002;
    let source = NewUpstreamSource {
        id: source_id,
        provider_id,
        is_default: true,
        ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
    };
    ProviderRepository::create(
        app_state.database(),
        &NewProvider {
            id: provider_id,
            provider_key: "preview-nonempty".to_string(),
            name: "preview-nonempty".to_string(),
            is_enabled: false,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &source,
    )
    .await
    .expect("provider fixture should be inserted");

    let response = send_manager(
        &app_state,
        preview_request(
            Some(&tokens.access_token),
            multipart_body(&[
                ("file", Some("input.cyderpc"), &package),
                ("passphrase", None, b"correct horse battery staple"),
            ]),
            &content_type,
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = response_json(response).await;
    assert_eq!(body["code"], 1554);
    assert!(body["details"]["provider_connectivity"].as_u64().unwrap() >= 2);
    assert!(!body.to_string().contains("preview-nonempty"));

    let strict_cases = [
        multipart_body(&[("file", Some("input.cyderpc"), &package)]),
        multipart_body(&[
            ("file", Some("input.cyderpc"), &package),
            ("passphrase", None, b"correct horse battery staple"),
            ("passphrase", None, b"second value"),
        ]),
        multipart_body(&[
            ("file", Some("input.cyderpc"), &package),
            ("passphrase", None, b"correct horse battery staple"),
            ("unexpected", None, b"ignored"),
        ]),
    ];
    for body in strict_cases {
        let response = send_manager(
            &app_state,
            preview_request(Some(&tokens.access_token), body, &content_type),
        )
        .await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(response_json(response).await["code"], 1561);
    }

    let response = send_manager(
        &app_state,
        preview_request(
            Some(&tokens.access_token),
            package,
            "application/octet-stream",
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(response_json(response).await["code"], 1561);
}

#[tokio::test]
async fn preview_reauth_expiry_returns_existing_1491_before_parsing_file() {
    let database =
        TestDatabase::new_sqlite_default("controller-portable-config-preview-reauth.sqlite").await;
    let (app_state, now) = create_reauth_expiry_test_app_state(database).await;
    let tokens = app_state
        .admin()
        .auth
        .bootstrap("portable config preview reauth password")
        .await
        .expect("manager bootstrap should succeed");
    now.fetch_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC, Ordering::SeqCst);

    let response = send_manager(
        &app_state,
        preview_request(
            Some(&tokens.access_token),
            multipart_body(&[
                ("file", Some("input.cyderpc"), &fixture_package()),
                ("passphrase", None, b"correct horse battery staple"),
            ]),
            &format!("multipart/form-data; boundary={BOUNDARY}"),
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(response_json(response).await["code"], 1491);
}

#[tokio::test]
async fn r99_portable_recovery_status_and_apply_preserve_receipt_on_response_loss_and_set_restart_state()
 {
    let database =
        TestDatabase::new_sqlite_default("controller-portable-config-apply.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let tokens = app_state
        .admin()
        .auth
        .bootstrap("portable config apply test password")
        .await
        .expect("manager bootstrap should succeed");
    let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
    let package = fixture_package();

    let response = send_manager(&app_state, status_request(Some(&tokens.access_token))).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL),
        Some(&"no-store".parse().unwrap())
    );
    let body = response_json(response).await;
    assert_eq!(body["code"], 0);
    assert_eq!(body["data"]["activation_state"], "NO_IMPORT");
    assert_eq!(body["data"]["configuration_target_eligibility"], "CLEAN");
    assert!(body["data"]["last_import"].is_null());

    let preview = send_manager(
        &app_state,
        preview_request(
            Some(&tokens.access_token),
            multipart_body(&[
                ("file", Some("operator-input.cyderpc"), &package),
                ("passphrase", None, b"correct horse battery staple"),
            ]),
            &content_type,
        ),
    )
    .await;
    assert_eq!(preview.status(), StatusCode::OK);
    let preview = response_json(preview).await;
    let preview = &preview["data"];
    let version = preview["preview_contract_version"]
        .as_u64()
        .expect("preview version should be numeric")
        .to_string();
    let manifest_id = preview["manifest_id"]
        .as_str()
        .expect("preview manifest id should be a string")
        .to_string();
    let package_digest = preview["package_digest"]
        .as_str()
        .expect("preview package digest should be a string")
        .to_string();
    let plan_fingerprint = preview["plan_fingerprint"]
        .as_str()
        .expect("preview fingerprint should be a string")
        .to_string();

    let first = send_manager(
        &app_state,
        apply_request(
            Some(&tokens.access_token),
            apply_body(
                &package,
                b"correct horse battery staple",
                &version,
                &manifest_id,
                &package_digest,
                &plan_fingerprint,
            ),
            &content_type,
        ),
    )
    .await;
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(
        first.headers().get(header::CACHE_CONTROL),
        Some(&"no-store".parse().unwrap())
    );
    let first = response_json(first).await;
    assert_eq!(first["code"], 0);
    assert_eq!(first["data"]["outcome"], "APPLIED_RESTART_REQUIRED");
    assert_eq!(first["data"]["last_import"]["inserted"]["api_keys"], 1);
    assert_eq!(
        first["data"]["last_import"]["inserted"]["skipped_expired"],
        0
    );
    assert!(!first.to_string().contains("provider-secret"));
    assert!(!first.to_string().contains("correct horse battery staple"));

    let retry = send_manager(
        &app_state,
        apply_request(
            Some(&tokens.access_token),
            apply_body(
                &package,
                b"correct horse battery staple",
                &version,
                &manifest_id,
                &package_digest,
                &plan_fingerprint,
            ),
            &content_type,
        ),
    )
    .await;
    assert_eq!(retry.status(), StatusCode::OK);
    let retry = response_json(retry).await;
    assert_eq!(retry["code"], 0);
    assert_eq!(retry["data"]["outcome"], "ALREADY_APPLIED_RESTART_REQUIRED");
    assert_eq!(retry["data"]["last_import"], first["data"]["last_import"]);

    let mut different_manifest: cyder_domain::portable_config::V2Manifest =
        serde_json::from_str(include_str!(
            "../../../../crates/domain/src/portable_config/v2/fixtures/r9_9_v2_manifest.json"
        ))
        .expect("fixture manifest should parse");
    different_manifest.manifest_id = "123e4567-e89b-42d3-a456-426614174001".to_string();
    let different_package = PortableConfigCrypto::new()
        .encrypt("correct horse battery staple", different_manifest)
        .await
        .expect("different package should encrypt");
    let blocked = send_manager(
        &app_state,
        apply_request(
            Some(&tokens.access_token),
            apply_body(
                &different_package,
                b"correct horse battery staple",
                &version,
                &manifest_id,
                &package_digest,
                &plan_fingerprint,
            ),
            &content_type,
        ),
    )
    .await;
    assert_eq!(blocked.status(), StatusCode::SERVICE_UNAVAILABLE);
    let blocked = response_json(blocked).await;
    assert_eq!(blocked["code"], 1559);
    assert_eq!(blocked["symbol"], "PORTABLE_CONFIG_RESTART_REQUIRED");

    let response = send_manager(&app_state, status_request(Some(&tokens.access_token))).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["data"]["activation_state"], "RESTART_REQUIRED");
    assert_eq!(
        body["data"]["configuration_target_eligibility"],
        "NON_EMPTY"
    );
    assert_eq!(body["data"]["last_import"], first["data"]["last_import"]);
}

#[tokio::test]
async fn r99_portable_recovery_apply_rejects_expected_mismatches_and_strict_multipart_without_writes()
 {
    let database =
        TestDatabase::new_sqlite_default("controller-portable-config-apply-boundary.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let tokens = app_state
        .admin()
        .auth
        .bootstrap("portable config apply boundary password")
        .await
        .expect("manager bootstrap should succeed");
    let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
    let package = fixture_package();
    let preview = send_manager(
        &app_state,
        preview_request(
            Some(&tokens.access_token),
            multipart_body(&[
                ("file", Some("operator-input.cyderpc"), &package),
                ("passphrase", None, b"correct horse battery staple"),
            ]),
            &content_type,
        ),
    )
    .await;
    let preview = response_json(preview).await["data"].clone();
    let version = preview["preview_contract_version"]
        .as_u64()
        .unwrap()
        .to_string();
    let manifest_id = preview["manifest_id"].as_str().unwrap().to_string();
    let package_digest = preview["package_digest"].as_str().unwrap().to_string();
    let plan_fingerprint = preview["plan_fingerprint"].as_str().unwrap().to_string();
    let zero_digest = "0000000000000000000000000000000000000000000000000000000000000000";
    let zero_manifest = "00000000-0000-4000-8000-000000000000";

    let mismatches = [
        (
            "3",
            manifest_id.as_str(),
            package_digest.as_str(),
            plan_fingerprint.as_str(),
        ),
        (
            version.as_str(),
            zero_manifest,
            package_digest.as_str(),
            plan_fingerprint.as_str(),
        ),
        (
            version.as_str(),
            manifest_id.as_str(),
            zero_digest,
            plan_fingerprint.as_str(),
        ),
        (
            version.as_str(),
            manifest_id.as_str(),
            package_digest.as_str(),
            zero_digest,
        ),
    ];
    for (version, manifest_id, package_digest, plan_fingerprint) in mismatches {
        let response = send_manager(
            &app_state,
            apply_request(
                Some(&tokens.access_token),
                apply_body(
                    &package,
                    b"correct horse battery staple",
                    version,
                    manifest_id,
                    package_digest,
                    plan_fingerprint,
                ),
                &content_type,
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(response_json(response).await["code"], 1555);
    }

    let response = send_manager(
        &app_state,
        apply_request(
            Some(&tokens.access_token),
            apply_body(
                &package,
                b"wrong horse battery staple",
                &version,
                &manifest_id,
                &package_digest,
                &plan_fingerprint,
            ),
            &content_type,
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response_json(response).await["code"], 1550);

    let mut tampered = package.clone();
    let metadata_len = u32::from_be_bytes(tampered[8..12].try_into().unwrap()) as usize;
    let ciphertext_start = 8 + 4 + metadata_len;
    tampered[ciphertext_start] ^= 1;
    let digest_start = tampered.len() - 32;
    let transport_digest = Sha256::digest(&tampered[..digest_start]);
    tampered[digest_start..].copy_from_slice(&transport_digest);
    let tampered_digest = inspect_outer(&tampered)
        .expect("tampered package should retain a valid transport digest")
        .package_digest;
    let response = send_manager(
        &app_state,
        apply_request(
            Some(&tokens.access_token),
            apply_body(
                &tampered,
                b"correct horse battery staple",
                &version,
                &manifest_id,
                &tampered_digest,
                &plan_fingerprint,
            ),
            &content_type,
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response_json(response).await["code"], 1550);

    let strict_cases = [
        multipart_body(&[
            ("file", Some("input.cyderpc"), &package),
            ("passphrase", None, b"correct horse battery staple"),
        ]),
        multipart_body(&[
            ("file", Some("input.cyderpc"), &package),
            ("passphrase", None, b"correct horse battery staple"),
            ("preview_contract_version", None, version.as_bytes()),
            ("manifest_id", None, manifest_id.as_bytes()),
            ("package_digest", None, package_digest.as_bytes()),
            ("plan_fingerprint", None, plan_fingerprint.as_bytes()),
            ("plan_fingerprint", None, plan_fingerprint.as_bytes()),
        ]),
        multipart_body(&[
            ("file", Some("input.cyderpc"), &package),
            ("passphrase", None, b"correct horse battery staple"),
            ("preview_contract_version", None, version.as_bytes()),
            ("manifest_id", None, manifest_id.as_bytes()),
            ("package_digest", None, package_digest.as_bytes()),
            ("plan_fingerprint", None, plan_fingerprint.as_bytes()),
            ("unexpected", None, b"ignored"),
        ]),
    ];
    for body in strict_cases {
        let response = send_manager(
            &app_state,
            apply_request(Some(&tokens.access_token), body, &content_type),
        )
        .await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(response_json(response).await["code"], 1561);
    }

    let response = send_manager(
        &app_state,
        apply_request(
            Some(&tokens.access_token),
            apply_body(
                &package,
                b"correct horse battery staple",
                &version,
                &manifest_id,
                &package_digest,
                &plan_fingerprint,
            ),
            "application/octet-stream",
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(response_json(response).await["code"], 1561);

    let response = send_manager(&app_state, status_request(Some(&tokens.access_token))).await;
    let body = response_json(response).await;
    assert_eq!(body["data"]["activation_state"], "NO_IMPORT");
    assert!(body["data"]["last_import"].is_null());
}

#[tokio::test]
async fn apply_requires_secret_governance_reauth_before_parsing_input() {
    let database =
        TestDatabase::new_sqlite_default("controller-portable-config-apply-reauth.sqlite").await;
    let (app_state, now) = create_reauth_expiry_test_app_state(database).await;
    let tokens = app_state
        .admin()
        .auth
        .bootstrap("portable config apply reauth password")
        .await
        .expect("manager bootstrap should succeed");
    now.fetch_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC, Ordering::SeqCst);

    let response = send_manager(
        &app_state,
        apply_request(
            Some(&tokens.access_token),
            b"not multipart".to_vec(),
            "text/plain",
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(response_json(response).await["code"], 1491);
}

#[test]
fn portable_config_openapi_is_independent_and_registers_all_http_contracts() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../docs/openapi/manager-portable-config.openapi.yaml"
    ))
    .expect("portable config OpenAPI should parse");
    assert_eq!(document["openapi"], "3.1.0");
    assert_eq!(document["info"]["version"], "1.0.0-pre.3");
    assert_eq!(
        document["components"]["schemas"]["PortableConfigSafeLastImport"]["properties"]["resource_schema_version"]
            ["const"],
        2
    );
    assert_eq!(
        document["components"]["schemas"]["PortableConfigInspect"]["properties"]["versions"]["properties"]
            ["resource_schema"]["const"],
        2
    );
    assert!(document["paths"]["/ai/manager/api/portable-config/inspect"]["post"].is_mapping());
    assert!(document["paths"]["/ai/manager/api/portable-config/export"]["post"].is_mapping());
    assert!(
        document["paths"]["/ai/manager/api/portable-config/import/preview"]["post"].is_mapping()
    );
    assert!(document["paths"]["/ai/manager/api/portable-config/status"]["get"].is_mapping());
    assert!(document["paths"]["/ai/manager/api/portable-config/import/apply"]["post"].is_mapping());
    assert_eq!(
        document["paths"]["/ai/manager/api/portable-config/import/preview"]["post"]["operationId"],
        "previewPortableConfigImport"
    );
    for code in [
        1541_u64, 1542, 1543, 1544, 1545, 1546, 1547, 1548, 1549, 1550, 1551, 1552, 1553, 1554,
        1555, 1556, 1557, 1558, 1559, 1560, 1561, 1562,
    ] {
        assert!(
            document["x-cyder-portable-config-error-codes"]
                .as_sequence()
                .unwrap()
                .iter()
                .any(|value| value.as_u64() == Some(code)),
            "OpenAPI must register portable config error code {code}"
        );
    }
    for operation_id in ["previewPortableConfigImport", "applyPortableConfigImport"] {
        assert_eq!(
            document["x-cyder-secret-governance-operation-ids"]
                .as_sequence()
                .unwrap()
                .iter()
                .filter(|value| value.as_str() == Some(operation_id))
                .count(),
            1,
            "secret governance must cover {operation_id}"
        );
    }
    assert_eq!(
        document["paths"]["/ai/manager/api/portable-config/import/apply"]["post"]["requestBody"]["content"]["multipart/form-data"]["schema"]["required"]
            .as_sequence()
            .unwrap()
            .len(),
        6
    );
}
