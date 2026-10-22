use super::{
    ApiKeyCheckResult, ApiKeyPosition, ProxyErrorCode, api_key_governance_error_to_proxy_error,
    authentication_error, check_system_api_key, classify_inactive_api_key_row,
    extract_proxy_api_key, governance_diagnostic_detail, governance_error,
    log_auth_request_accepted, log_auth_request_rejected,
};
use axum::http::{HeaderMap, HeaderValue, header::AUTHORIZATION};
use chrono::Utc;
use cyder_domain::request_evidence::{
    DiagnosticCollectorV5, DiagnosticDetailV5, GovernanceDimensionV1, RequestRecordId,
};
use std::{sync::Arc, time::Duration};

use crate::config::SecretEncryptionConfig;
use crate::proxy::request_query::ProxyQuery;
use crate::service::admin::AdminServices;
use crate::service::app_state::create_test_app_state;
use crate::service::cache::types::CacheApiKey;
use crate::service::secret_encryption::SecretEncryptionService;
use cyder_database::TestDatabase;
use cyder_database::api_key::CreateApiKeyPayload;
use cyder_domain::api_key::{ApiKey, ApiKeyGovernanceAdmissionError};
use cyder_domain::enums::{Action, DownstreamProtocol, ExecutionStage};

#[path = "../../../../crates/database/tests/fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod user_transition;

#[tokio::test]
async fn user_foundation_auth_freezes_owner_and_rejects_disabled_user_with_warm_key_cache() {
    use cyder_database::{
        api_key::ApiKeyIssuance,
        user::{CreateUserInput, CreateUserKeyInput, UserKeyRepository, UserRepository},
    };
    use cyder_domain::{
        credit::{AccountCurrency, ManagerAmountMicros},
        user::UserUpdateDraft,
    };

    let database =
        TestDatabase::new_sqlite_source16_default("user-foundation-auth-owner.sqlite").await;
    assert!(user_transition::apply(&database, false).unwrap());
    user_transition::upgrade_current_for_key_tests(&database).await;
    user_transition::install_current_key_policy_for_test(&database, 100).await;
    let user = UserRepository::create_with_account(
        database.runtime().as_ref(),
        CreateUserInput {
            username: "auth_owner".into(),
            nickname: "Auth Owner".into(),
            currency: AccountCurrency::Cny,
            opening_balance: ManagerAmountMicros::try_new(1).unwrap(),
            created_at: 1_700_000_000_000,
        },
    )
    .await
    .unwrap();
    let secret = "cyder-user-foundation-auth-owner";
    UserKeyRepository::issue(
        database.runtime().as_ref(),
        CreateUserKeyInput {
            user_id: user.user.id(),
            name: "auth-owner-key".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: 1_700_000_000_001,
        },
        &ApiKeyIssuance::new(
            database.runtime().id_generator().generate_id(),
            secret,
            None,
        ),
    )
    .await
    .unwrap();
    let app_state = create_test_app_state(database.clone()).await;
    let accepted = check_system_api_key(&app_state, secret, ApiKeyPosition::AuthorizationHeader)
        .await
        .unwrap();
    let identity = accepted
        .user_identity
        .expect("authenticated Key must freeze a User identity");
    assert_eq!(identity.user_id(), user.user.id());
    assert_eq!(identity.username().as_str(), "auth_owner");

    UserRepository::update(
        database.runtime().as_ref(),
        user.user.id(),
        0,
        1_700_000_000_002,
        UserUpdateDraft {
            expected_policy_revision: 1,
            nickname: "Auth Owner".into(),
            is_enabled: false,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
        },
    )
    .await
    .unwrap();
    let rejected = check_system_api_key(&app_state, secret, ApiKeyPosition::AuthorizationHeader)
        .await
        .err()
        .expect("disabled User must fail despite a warm Key cache");
    assert_eq!(rejected.code(), ProxyErrorCode::ApiKeyDisabledError);
    database.runtime().close_and_drain().await;
}

fn governance_cache_api_key() -> CacheApiKey {
    CacheApiKey {
        id: 42,
        user_id: 1,
        credential_id: 421,
        revision: 0,
        api_key_hash: "hash".to_string(),
        key_mask: "prefix****last4".to_string(),
        name: "governed".to_string(),
        description: None,
        is_enabled: true,
        expires_at: None,
    }
}

#[tokio::test]
async fn auth_events_attach_identity_and_emit_only_the_strict_typed_fields() {
    let accepted_observer = crate::logging::TestEventObserver::default();
    let accepted_context = crate::proxy::ProxyRequestContext::from_headers_with_test_observer(
        &HeaderMap::new(),
        accepted_observer.clone(),
    );
    let accepted_observation = accepted_context.observation();
    let expected_request_id = accepted_observation.request_id().to_string();
    crate::logging::with_request_observation_scope(accepted_observation.clone(), async {
        log_auth_request_accepted(
            DownstreamProtocol::Openai,
            &ApiKeyCheckResult {
                api_key: Arc::new(governance_cache_api_key()),
                position: ApiKeyPosition::AuthorizationHeader,
                user_identity: None,
            },
            &accepted_observation,
        );
    })
    .await;

    let accepted = accepted_observer.events_for("auth.request_accepted");
    assert_eq!(accepted.len(), 1);
    assert_eq!(
        accepted[0].field("request_id"),
        Some(expected_request_id.as_str())
    );
    assert_eq!(accepted[0].field("api_key_id"), Some("42"));
    assert_eq!(accepted[0].field("downstream_protocol"), Some("openai"));
    assert_eq!(
        accepted[0].field("credential_position"),
        Some("authorization_header")
    );
    for forbidden in [
        "api_key_name",
        "key_prefix",
        "key_last4",
        "message",
        "error",
    ] {
        assert_eq!(accepted[0].field(forbidden), None);
    }
    assert!(
        accepted_observer
            .events_for("logging.structured_event_rejected")
            .is_empty()
    );

    let rejected_observer = crate::logging::TestEventObserver::default();
    let rejected_context = crate::proxy::ProxyRequestContext::from_headers_with_test_observer(
        &HeaderMap::new(),
        rejected_observer.clone(),
    );
    let rejected_observation = rejected_context.observation();
    crate::logging::with_request_observation_scope(rejected_observation, async {
        log_auth_request_rejected(
            DownstreamProtocol::Gemini,
            None,
            &authentication_error(ProxyErrorCode::AuthenticationError, "secret-bearing input"),
        );
    })
    .await;

    let rejected = rejected_observer.events_for("auth.request_rejected");
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0].field("api_key_id"), None);
    assert_eq!(rejected[0].field("downstream_protocol"), Some("gemini"));
    assert_eq!(rejected[0].field("credential_position"), None);
    assert_eq!(
        rejected[0].field("error_code"),
        Some("authentication_error")
    );
    assert_eq!(rejected[0].field("stage"), Some("authentication"));
    assert_eq!(
        rejected[0].field("response_visibility"),
        Some("not_visible")
    );
    assert!(
        rejected[0]
            .fields
            .iter()
            .all(|(_, value)| !value.contains("secret-bearing input"))
    );
    assert!(
        rejected_observer
            .events_for("logging.structured_event_rejected")
            .is_empty()
    );
}

fn persisted_api_key_payload(
    name: &str,
    is_enabled: bool,
    expires_at: Option<i64>,
) -> CreateApiKeyPayload {
    CreateApiKeyPayload {
        name: name.to_string(),
        description: None,
        default_action: Some(Action::Allow),
        is_enabled: Some(is_enabled),
        expires_at,
        acl_rules: None,
        rate_limit_rpm: None,
        max_concurrent_requests: None,
        quota_daily_requests: None,
        quota_daily_tokens: None,
        quota_monthly_tokens: None,
        credit_account:
            cyder_database::api_key::CreateApiKeyCreditAccountPayload::zero_balance_for_test(
                cyder_domain::credit::AccountCurrency::Cny,
            ),
    }
}

#[test]
fn governance_reset_facts_map_to_proxy_hints_without_guessing_unknown_times() {
    let api_key = governance_cache_api_key();
    let rate_error = api_key_governance_error_to_proxy_error(
        &api_key,
        ApiKeyGovernanceAdmissionError::RateLimited {
            limit: 1,
            current: 1,
            retry_after: Duration::from_millis(1),
        },
    );
    assert_eq!(rate_error.code(), ProxyErrorCode::RateLimitError);
    assert_eq!(
        rate_error
            .response_hints()
            .retry_after()
            .map(|value| value.get()),
        Some(1)
    );

    let concurrency_error = api_key_governance_error_to_proxy_error(
        &api_key,
        ApiKeyGovernanceAdmissionError::ConcurrencyLimited {
            limit: 1,
            current: 1,
        },
    );
    assert_eq!(
        concurrency_error.response_hints().retry_after(),
        None,
        "concurrency recovery depends on another request completing"
    );

    let acl_error = governance_error(ProxyErrorCode::PermissionError, "denied by ACL");
    assert_eq!(
        acl_error.response_hints().retry_after(),
        None,
        "ACL rejection is a configuration fact, not a recovery timer"
    );
}

#[test]
fn governance_diagnostic_mapping_covers_all_dimensions_without_message_parsing() {
    let retry = Duration::from_millis(1_500);
    let cases = [
        (
            ApiKeyGovernanceAdmissionError::RateLimited {
                limit: 10,
                current: 11,
                retry_after: retry,
            },
            GovernanceDimensionV1::Rpm,
            10,
            11,
            Some(1_500),
        ),
        (
            ApiKeyGovernanceAdmissionError::ConcurrencyLimited {
                limit: 2,
                current: 2,
            },
            GovernanceDimensionV1::Concurrency,
            2,
            2,
            None,
        ),
        (
            ApiKeyGovernanceAdmissionError::DailyRequestQuotaExceeded {
                limit: 100,
                current: 100,
                retry_after: retry,
            },
            GovernanceDimensionV1::DailyRequests,
            100,
            100,
            Some(1_500),
        ),
        (
            ApiKeyGovernanceAdmissionError::DailyTokenQuotaExceeded {
                limit: 200,
                current: 201,
                retry_after: retry,
            },
            GovernanceDimensionV1::DailyTokens,
            200,
            201,
            Some(1_500),
        ),
        (
            ApiKeyGovernanceAdmissionError::MonthlyTokenQuotaExceeded {
                limit: 300,
                current: 301,
                retry_after: retry,
            },
            GovernanceDimensionV1::MonthlyTokens,
            300,
            301,
            Some(1_500),
        ),
    ];

    for (error, dimension, limit, observed, retry_after_ms) in cases {
        let mapped = governance_diagnostic_detail(&error);
        let mut collector = DiagnosticCollectorV5::new(
            RequestRecordId::parse("a01cc9e5-12f7-45eb-a020-71a0b742fef0")
                .expect("test request ID should be valid"),
        );
        assert!(
            collector
                .try_record(ExecutionStage::Governance, 0, mapped.clone())
                .expect("mapped governance detail should satisfy the sealed contract")
        );
        let DiagnosticDetailV5::GovernanceRejected(detail) = mapped else {
            panic!("admission rejection must map to GovernanceRejected")
        };
        assert_eq!(detail.dimension, dimension);
        assert_eq!(detail.limit, limit);
        assert_eq!(detail.observed, observed);
        assert_eq!(detail.retry_after_ms, retry_after_ms);
    }
}

#[test]
fn governance_internal_failure_maps_to_stable_kind_without_raw_message() {
    const PRIVATE_MESSAGE: &str = "redis://secret@example.invalid/private";
    let detail = governance_diagnostic_detail(&ApiKeyGovernanceAdmissionError::Internal(
        PRIVATE_MESSAGE.to_string(),
    ));
    let mut collector = DiagnosticCollectorV5::new(
        RequestRecordId::parse("a01cc9e5-12f7-45eb-a020-71a0b742fef0")
            .expect("test request ID should be valid"),
    );
    assert!(
        collector
            .try_record(ExecutionStage::Governance, 0, detail.clone())
            .expect("mapped governance failure should satisfy the sealed contract")
    );

    assert!(matches!(detail, DiagnosticDetailV5::GovernanceFailed(_)));
    let serialized = serde_json::to_string(&detail).expect("diagnostic detail should serialize");
    assert!(!serialized.contains(PRIVATE_MESSAGE));
    assert!(serialized.contains("RUNTIME_STATE_UNAVAILABLE"));
}

#[test]
fn downstream_api_auth_anthropic_accepts_matching_headers_and_rejects_conflict() {
    let mut headers = HeaderMap::new();
    headers.insert("x-api-key", HeaderValue::from_static("cyder-same-key"));
    headers.insert(
        AUTHORIZATION,
        HeaderValue::from_static("Bearer cyder-same-key"),
    );
    let empty = ProxyQuery::parse("").unwrap();
    let (key, position) =
        extract_proxy_api_key(DownstreamProtocol::Anthropic, &headers, &empty).unwrap();
    assert_eq!(key, "cyder-same-key");
    assert_eq!(position, ApiKeyPosition::AuthorizationHeader);
    headers.append("x-api-key", HeaderValue::from_static("cyder-other-key"));
    let error = extract_proxy_api_key(DownstreamProtocol::Anthropic, &headers, &empty).unwrap_err();
    assert_eq!(error.code(), ProxyErrorCode::InvalidRequestError);
    assert_eq!(error.stage(), ExecutionStage::Authentication);
}

#[test]
fn downstream_api_auth_anthropic_accepts_bearer_alone() {
    let mut headers = HeaderMap::new();
    headers.insert(
        AUTHORIZATION,
        HeaderValue::from_static("Bearer cyder-from-authorization"),
    );
    let (key, position) = extract_proxy_api_key(
        DownstreamProtocol::Anthropic,
        &headers,
        &ProxyQuery::parse("").unwrap(),
    )
    .unwrap();
    assert_eq!(key, "cyder-from-authorization");
    assert_eq!(position, ApiKeyPosition::AuthorizationHeader);
}

#[test]
fn downstream_api_auth_anthropic_rejects_invalid_authorization_scheme() {
    let mut headers = HeaderMap::new();
    headers.insert(AUTHORIZATION, HeaderValue::from_static("Basic abc"));
    let err = extract_proxy_api_key(
        DownstreamProtocol::Anthropic,
        &headers,
        &ProxyQuery::parse("").unwrap(),
    )
    .unwrap_err();
    assert_eq!(err.code(), ProxyErrorCode::InvalidRequestError);
}

#[test]
fn downstream_api_auth_anthropic_requires_header_when_none_present() {
    let headers = HeaderMap::new();
    let err = extract_proxy_api_key(
        DownstreamProtocol::Anthropic,
        &headers,
        &ProxyQuery::parse("key=not-anthropic").unwrap(),
    )
    .unwrap_err();
    assert_eq!(err.code(), ProxyErrorCode::AuthenticationError);
}

#[test]
fn downstream_api_auth_all_supported_positions_and_priority() {
    for (protocol, native_name, native_position) in [
        (
            DownstreamProtocol::Anthropic,
            "x-api-key",
            ApiKeyPosition::XApiKeyHeader,
        ),
        (
            DownstreamProtocol::Gemini,
            "x-goog-api-key",
            ApiKeyPosition::XGoogApiKeyHeader,
        ),
    ] {
        let mut headers = HeaderMap::new();
        headers.insert(native_name, HeaderValue::from_static("same-key"));
        assert_eq!(
            extract_proxy_api_key(protocol, &headers, &ProxyQuery::parse("").unwrap()).unwrap(),
            ("same-key".to_owned(), native_position)
        );
        if protocol == DownstreamProtocol::Gemini {
            assert_eq!(
                extract_proxy_api_key(
                    protocol,
                    &headers,
                    &ProxyQuery::parse("key=same-key").unwrap(),
                )
                .unwrap(),
                ("same-key".to_owned(), native_position)
            );
        }
        headers.insert(AUTHORIZATION, HeaderValue::from_static("bEaReR   same-key"));
        let query = if protocol == DownstreamProtocol::Gemini {
            "key=same-key&key=same-key"
        } else {
            "key=ignored-anthropic-query"
        };
        assert_eq!(
            extract_proxy_api_key(protocol, &headers, &ProxyQuery::parse(query).unwrap()).unwrap(),
            ("same-key".to_owned(), ApiKeyPosition::AuthorizationHeader)
        );
        if protocol == DownstreamProtocol::Gemini {
            headers.remove(native_name);
            assert_eq!(
                extract_proxy_api_key(
                    protocol,
                    &headers,
                    &ProxyQuery::parse("key=same-key").unwrap()
                )
                .unwrap(),
                ("same-key".to_owned(), ApiKeyPosition::AuthorizationHeader)
            );
        }
    }
    for protocol in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Gemini,
    ] {
        assert_eq!(
            extract_proxy_api_key(
                protocol,
                &HeaderMap::new(),
                &ProxyQuery::parse("key=query-key&key=query-key").unwrap()
            )
            .unwrap(),
            ("query-key".to_owned(), ApiKeyPosition::KeyQuery)
        );
    }
}

#[test]
fn downstream_api_auth_rejects_every_malformed_or_conflicting_supported_value() {
    let query = ProxyQuery::parse("key=good-key").unwrap();
    for bad in [
        "Basic good-key",
        "Bearer",
        "Bearer good-key extra",
        "Bearer good,key",
        "Bearer bad-key",
    ] {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, HeaderValue::from_str(bad).unwrap());
        let error =
            extract_proxy_api_key(DownstreamProtocol::Openai, &headers, &query).unwrap_err();
        assert_eq!(error.code(), ProxyErrorCode::InvalidRequestError, "{bad}");
        assert!(!format!("{error:?}").contains("good-key"));
    }
    for raw in [
        "key=",
        "key=good-key&key=other",
        "key=good%20key",
        "key=good%2Ckey",
        "key=good%1Fkey",
    ] {
        let error = extract_proxy_api_key(
            DownstreamProtocol::Gemini,
            &HeaderMap::new(),
            &ProxyQuery::parse(raw).unwrap(),
        )
        .unwrap_err();
        assert_eq!(error.code(), ProxyErrorCode::InvalidRequestError, "{raw}");
    }
    let mut headers = HeaderMap::new();
    headers.append(AUTHORIZATION, HeaderValue::from_static("Bearer good-key"));
    headers.append(AUTHORIZATION, HeaderValue::from_static("Bearer other-key"));
    assert_eq!(
        extract_proxy_api_key(
            DownstreamProtocol::Responses,
            &headers,
            &ProxyQuery::parse("").unwrap()
        )
        .unwrap_err()
        .code(),
        ProxyErrorCode::InvalidRequestError
    );
}

#[test]
fn inactive_api_key_row_classifies_disabled_key() {
    let row = ApiKey {
        name: "disabled".to_string(),
        is_enabled: false,
        ..ApiKey::default()
    };

    let err = classify_inactive_api_key_row(&row).expect_err("disabled key should fail");

    assert_eq!(err.code(), ProxyErrorCode::ApiKeyDisabledError);
}

#[test]
fn inactive_api_key_row_classifies_expired_key() {
    let row = ApiKey {
        name: "expired".to_string(),
        is_enabled: true,
        expires_at: Some(Utc::now().timestamp_millis() - 1),
        ..ApiKey::default()
    };

    let err = classify_inactive_api_key_row(&row).expect_err("expired key should fail");

    assert_eq!(err.code(), ProxyErrorCode::ApiKeyExpiredError);
}

#[tokio::test]
async fn async_auth_cache_and_database_failure_contracts_are_stable() {
    let database =
        TestDatabase::new_sqlite_source16_default("proxy-auth-async-database-contract.sqlite")
            .await;
    (async {
        let active = cyder_database::api_key::ApiKeyRepository::create_test_aggregate(
            &database,
            &persisted_api_key_payload("active", true, None),
        )
        .await
        .expect("active api key should create");
        let disabled = cyder_database::api_key::ApiKeyRepository::create_test_aggregate(
            &database,
            &persisted_api_key_payload("disabled", false, None),
        )
        .await
        .expect("disabled api key should create");
        let expired = cyder_database::api_key::ApiKeyRepository::create_test_aggregate(
            &database,
            &persisted_api_key_payload("expired", true, Some(Utc::now().timestamp_millis() + 100)),
        )
        .await
        .expect("expired api key should create");
        let deleted = cyder_database::api_key::ApiKeyRepository::create_test_aggregate(
            &database,
            &persisted_api_key_payload("deleted", true, None),
        )
        .await
        .expect("deleted api key should create");
        cyder_database::api_key::ApiKeyRepository::delete(&database, deleted.detail.id)
            .await
            .expect("api key should soft delete");

        tokio::time::sleep(Duration::from_millis(120)).await;

        let app_state = create_test_app_state(database.clone()).await;
        app_state.catalog().clear_cache().await;

        check_system_api_key(
            &app_state,
            &active.reveal.api_key,
            ApiKeyPosition::AuthorizationHeader,
        )
        .await
        .expect("cold active key should load through DatabaseRuntime");

        let disabled_error = check_system_api_key(
            &app_state,
            &disabled.reveal.api_key,
            ApiKeyPosition::AuthorizationHeader,
        )
        .await
        .err()
        .expect("disabled key should fail closed");
        assert_eq!(disabled_error.code(), ProxyErrorCode::ApiKeyDisabledError);

        let expired_error = check_system_api_key(
            &app_state,
            &expired.reveal.api_key,
            ApiKeyPosition::AuthorizationHeader,
        )
        .await
        .err()
        .expect("expired key should fail closed");
        assert_eq!(expired_error.code(), ProxyErrorCode::ApiKeyExpiredError);

        let deleted_error = check_system_api_key(
            &app_state,
            &deleted.reveal.api_key,
            ApiKeyPosition::AuthorizationHeader,
        )
        .await
        .err()
        .expect("deleted key should remain invalid");
        assert_eq!(deleted_error.code(), ProxyErrorCode::AuthenticationError);

        database
            .execute_sqlite_batch("ALTER TABLE api_key RENAME TO api_key_unavailable")
            .await
            .expect("api key table should become unavailable");

        let warm_error = check_system_api_key(
            &app_state,
            &active.reveal.api_key,
            ApiKeyPosition::AuthorizationHeader,
        )
        .await
        .err()
        .expect("User ownership must fail closed when the Key table is unavailable");
        assert_eq!(warm_error.code(), ProxyErrorCode::ServerError);

        let unavailable_error = check_system_api_key(
            &app_state,
            "cyder-database-unavailable",
            ApiKeyPosition::AuthorizationHeader,
        )
        .await
        .err()
        .expect("cold lookup should fail closed while database is unavailable");
        assert_eq!(unavailable_error.code(), ProxyErrorCode::ServerError);

        database
            .execute_sqlite_batch("ALTER TABLE api_key_unavailable RENAME TO api_key")
            .await
            .expect("api key table should recover");

        let recovered_error = check_system_api_key(
            &app_state,
            "cyder-database-unavailable",
            ApiKeyPosition::AuthorizationHeader,
        )
        .await
        .err()
        .expect("unknown key should be classified after recovery");
        assert_eq!(recovered_error.code(), ProxyErrorCode::AuthenticationError);
    })
    .await;
}

#[tokio::test]
async fn proxy_auth_api_key_rotation_and_explicit_replacement_update_authentication() {
    let database = TestDatabase::new_sqlite_default("proxy-api-key-rotation.sqlite").await;
    (async {
            let base = create_test_app_state(database.clone()).await;
            let config: SecretEncryptionConfig = serde_yaml::from_str(
                "downstream_mode: one_time\nencryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
            )
            .expect("one-time config should parse");
            let encryption = Arc::new(SecretEncryptionService::from_config(&config));
let admin = Arc::new(AdminServices::new(
    Arc::clone(&base.catalog()),
    Arc::clone(&encryption),
    Arc::clone(&base.fx_rate()),
    base.cost_analysis_timezone(),
).await);
            let mut configured = (*base).clone();
            *configured.admin_mut_for_test() = admin;
            *configured.secret_encryption_mut_for_test() = encryption;
            let app_state = Arc::new(configured);

            use crate::service::admin::user::{CreateUserRequest,CreateUserKeyRequest};
            let owner=app_state.admin().user.create_user(CreateUserRequest {
                username:"rotation_owner".into(),nickname:"Rotation Owner".into(),currency_code:cyder_domain::credit::AccountCurrency::Cny,opening_balance_micros:0,
            }).await.unwrap();
            let created=app_state.admin().user.issue_key(owner.id,CreateUserKeyRequest {
                name:"proxy-rotation".into(),description:None,is_enabled:true,expires_at:None,
            }).await.expect("owned proxy key should create");
            let old_secret = created.api_key;
            assert!(
                check_system_api_key(
                    &app_state,
                    &old_secret,
                    ApiKeyPosition::AuthorizationHeader,
                )
                .await
                .is_ok()
            );

            let rotated = app_state
                .admin()
                .user
                .rotate_key(owner.id,created.key.id,created.key.revision)
                .await
                .expect("proxy key should rotate");
            let error = match check_system_api_key(
                &app_state,
                &old_secret,
                ApiKeyPosition::AuthorizationHeader,
            )
            .await
            {
                Err(error) => error,
                Ok(_) => panic!("rotated API key must stop authenticating"),
            };
            assert_eq!(error.code(), ProxyErrorCode::AuthenticationError);
            assert!(
                check_system_api_key(
                    &app_state,
                    &rotated.api_key,
                    ApiKeyPosition::AuthorizationHeader,
                )
                .await
                .is_ok()
            );

            let explicit_secret = "existing-production-api-key".to_string();
            let replaced = app_state
                .admin()
                .user
                .replace_key_secret(owner.id,created.key.id,rotated.key.revision, explicit_secret.clone())
                .await
                .expect("proxy key should accept an explicit replacement secret");
            assert_eq!(replaced.api_key, explicit_secret);
            let error = match check_system_api_key(
                &app_state,
                &rotated.api_key,
                ApiKeyPosition::AuthorizationHeader,
            )
            .await
            {
                Err(error) => error,
                Ok(_) => panic!("the credential replaced by an explicit secret must stop authenticating"),
            };
            assert_eq!(error.code(), ProxyErrorCode::AuthenticationError);
            assert!(
                check_system_api_key(
                    &app_state,
                    &explicit_secret,
                    ApiKeyPosition::AuthorizationHeader,
                )
                .await
                .is_ok()
            );
        })
        .await;
}

#[tokio::test]
async fn phase1_key_root_authentication_rechecks_live_state_after_warm_cache_and_rotation() {
    use cyder_database::api_key::ApiKeyIssuance;
    use cyder_database::user::{
        CreateUserInput, CreateUserKeyInput, UpdateUserKeyInput, UserKeyRepository, UserRepository,
    };
    use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};
    let now = chrono::Utc::now().timestamp_millis();
    let database =
        TestDatabase::new_sqlite_phase1_for_test("phase1-auth-key-root.sqlite", now).await;
    database.upgrade_to_current_boundary_for_test().unwrap();
    let runtime = database.runtime();
    let owner = UserRepository::create_with_account(
        &runtime,
        CreateUserInput {
            username: "current_key_owner".into(),
            nickname: "Current Key Owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(3).unwrap(),
            created_at: now,
        },
    )
    .await
    .unwrap();
    let secret = "synthetic-current-root-auth";
    let key = UserKeyRepository::issue(
        &runtime,
        CreateUserKeyInput {
            user_id: owner.user.id(),
            name: "Same name".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: now,
        },
        &ApiKeyIssuance::new(runtime.id_generator().generate_id(), secret, None),
    )
    .await
    .unwrap();
    let state = create_test_app_state(database.clone()).await;
    let warm = check_system_api_key(&state, secret, ApiKeyPosition::AuthorizationHeader)
        .await
        .unwrap();
    assert_eq!(warm.api_key.user_id, owner.user.id());
    assert_eq!(warm.api_key.credential_id, key.credential_id);
    assert_eq!(warm.api_key.key_mask, key.key_mask);
    let change = |revision, enabled, expiry| UpdateUserKeyInput {
        expected_revision: revision,
        name: "Same name".into(),
        description: None,
        is_enabled: enabled,
        expires_at: expiry,
        updated_at: now + revision + 1,
    };
    // Direct durable writes deliberately retain a warm cache: authentication
    // must still consult the current credential and owner state.
    UserKeyRepository::update_metadata_for_user(
        &runtime,
        owner.user.id(),
        key.id,
        change(0, false, None),
    )
    .await
    .unwrap();
    let disabled = check_system_api_key(&state, secret, ApiKeyPosition::AuthorizationHeader)
        .await
        .err()
        .unwrap();
    assert_eq!(disabled.code(), ProxyErrorCode::ApiKeyDisabledError);
    UserKeyRepository::update_metadata_for_user(
        &runtime,
        owner.user.id(),
        key.id,
        change(1, true, Some(now - 1)),
    )
    .await
    .unwrap();
    let expired = check_system_api_key(&state, secret, ApiKeyPosition::AuthorizationHeader)
        .await
        .err()
        .unwrap();
    assert_eq!(expired.code(), ProxyErrorCode::ApiKeyExpiredError);
    UserKeyRepository::update_metadata_for_user(
        &runtime,
        owner.user.id(),
        key.id,
        change(2, true, None),
    )
    .await
    .unwrap();
    check_system_api_key(&state, secret, ApiKeyPosition::AuthorizationHeader)
        .await
        .unwrap();
    let new_secret = "synthetic-current-root-rotated";
    let rotated = state
        .user_keys()
        .replace_credential(
            owner.user.id(),
            key.id,
            3,
            &ApiKeyIssuance::new(runtime.id_generator().generate_id(), new_secret, None),
            now + 4,
        )
        .await
        .unwrap();
    assert_eq!(rotated.id, key.id);
    assert_ne!(rotated.credential_id, key.credential_id);
    let old = check_system_api_key(&state, secret, ApiKeyPosition::AuthorizationHeader)
        .await
        .err()
        .unwrap();
    assert_eq!(old.code(), ProxyErrorCode::AuthenticationError);
    let accepted = check_system_api_key(&state, new_secret, ApiKeyPosition::AuthorizationHeader)
        .await
        .unwrap();
    assert_eq!(accepted.api_key.id, key.id);
    assert_eq!(accepted.api_key.credential_id, rotated.credential_id);
    assert_eq!(accepted.user_identity.unwrap().user_id(), owner.user.id());
    let balance = state
        .account_balance()
        .query(&state, new_secret)
        .await
        .unwrap();
    assert_eq!(balance.balance_picos, "3000000");
    state
        .user_keys()
        .revoke(owner.user.id(), key.id, 4, now + 5)
        .await
        .unwrap();
    let revoked = check_system_api_key(&state, new_secret, ApiKeyPosition::AuthorizationHeader)
        .await
        .err()
        .unwrap();
    assert_eq!(revoked.code(), ProxyErrorCode::AuthenticationError);
    assert_eq!(
        state
            .account_balance()
            .query(&state, new_secret)
            .await
            .unwrap_err(),
        crate::service::account_balance::AccountBalanceError::InvalidApiKey
    );
    state.evidence_writer().close_and_drain().await;
    runtime.close_and_drain().await;
}
