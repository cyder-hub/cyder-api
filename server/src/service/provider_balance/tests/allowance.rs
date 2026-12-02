use super::*;
use cyder_database::provider::{
    AllowanceQueryScope, UpdateProviderCredentialMetadata, UpdateProviderData,
};
use cyder_domain::provider::balance::*;

const PASS: &str = r#"{"success":true,"data":{"limits":[{"type":"five_hour","percentUsed":82,"resetsAt":"2026-10-11T15:37:19.56967282Z"},{"type":"weekly","percentUsed":41},{"type":"monthly","percentUsed":23}]}}"#;
const WALLET: &str = r#"{"userId":"u_a","balance":12345}"#;

async fn query(fixture: &Fixture, id: i64) -> AllowanceItemResult {
    fixture
        .service
        .query_allowances(&fixture.state, AllowanceQueryScope::Provider(id))
        .await
        .unwrap()
        .items
        .remove(0)
}

#[tokio::test]
async fn allowance_existing_channels_capture_fixed_urls_aliases_identity_and_no_business_writes() {
    let fixture = Fixture::new(replies(&[
        ("same", Reply::json(r#"{"is_available":true,"balance_infos":[{"currency":"CNY","total_balance":"110","granted_balance":"10","topped_up_balance":"100"},{"currency":"USD","total_balance":2.5}]}"#)),
        ("different", deepseek("110")),
        ("router|/api/v1/key", Reply::json(r#"{"data":{"limit":100,"limit_remaining":25,"usage":75,"effective_budget":{"remaining_usd":0}}}"#)),
        ("router|/api/v1/credits", Reply::json(r#"{"data":{"total_credits":20,"total_usage":0.286026672}}"#)),
        ("new", Reply::json(r#"{"code":true,"data":{"total_available":9007199254740993,"unlimited_quota":false,"user_quota":{"total_available":1200}}}"#)),
        ("cline-a|/api/v1/users/me", Reply::json(r#"{"id":"u_a"}"#)),
        ("cline-b|/api/v1/users/me", Reply::json(r#"{"success":true,"data":{"id":"u_a"}}"#)),
        ("cline-a|/api/v1/users/u_a/balance", Reply::json(WALLET)),
        ("cline-b|/api/v1/users/u_a/balance", Reply::json(WALLET)),
        ("cline-a|/api/v1/users/me/plan/usage-limits", Reply::json(PASS)),
        ("cline-b|/api/v1/users/me/plan/usage-limits", Reply::json(PASS)),
    ]),None,16,Duration::from_secs(5)).await;
    let (deep, _) = fixture
        .seed(ChannelType::Deepseek, &["same", "same", "different"], false)
        .await;
    let (other, _) = fixture.seed(ChannelType::Deepseek, &["same"], false).await;
    let (router, _) = fixture
        .seed(ChannelType::Openrouter, &["router"], false)
        .await;
    let (new, _) = fixture.seed(ChannelType::NewApi, &["new"], false).await;
    let (cline, _) = fixture
        .seed(ChannelType::Clinepass, &["cline-a", "cline-b"], false)
        .await;
    for table in ["request_record", "credit_transaction", "credit_account"] {
        for operation in ["INSERT", "UPDATE", "DELETE"] {
            fixture.db.execute_batch(format!("CREATE TRIGGER allowance_readonly_{table}_{operation} BEFORE {operation} ON {table} BEGIN SELECT RAISE(ABORT,'allowance attempted business write'); END;")).await.unwrap();
        }
    }
    let result = fixture
        .service
        .query_allowances(&fixture.state, AllowanceQueryScope::All)
        .await
        .unwrap();
    assert_eq!(result.items.len(), 5);
    assert!(
        result
            .items
            .iter()
            .all(|item| item.status == AllowanceStatus::Success),
        "{result:?}"
    );
    let item = result
        .items
        .iter()
        .find(|item| item.provider_id == deep)
        .unwrap();
    assert_eq!(item.keys.len(), 3);
    assert_eq!(item.groups.len(), 4);
    assert_eq!(
        item.groups
            .iter()
            .filter(|group| group.aggregation == AllowanceAggregation::Deduplicated)
            .count(),
        2
    );
    assert!(
        result
            .items
            .iter()
            .find(|item| item.provider_id == other)
            .unwrap()
            .groups
            .iter()
            .all(|group| group.credential_ids.len() == 1)
    );
    let item = result
        .items
        .iter()
        .find(|item| item.provider_id == cline)
        .unwrap();
    assert_eq!(item.groups.len(), 4);
    assert!(
        item.groups
            .iter()
            .all(|group| group.aggregation == AllowanceAggregation::Deduplicated)
    );
    let value = serde_json::to_value(
        result
            .items
            .iter()
            .find(|item| item.provider_id == new)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        value["keys"][0]["metrics"][0]["data"]["remaining"],
        "9007199254740993"
    );
    let value = serde_json::to_value(
        result
            .items
            .iter()
            .find(|item| item.provider_id == router)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(value["keys"][0]["metrics"][0]["data"]["remaining"], "25");
    assert_eq!(value["keys"][0]["metrics"][1]["scope"], "ACCOUNT");
    assert_eq!(
        value["keys"][0]["metrics"][1]["data"]["remaining"],
        "19.713973328"
    );
    let urls = fixture.transport.calls.lock().unwrap().clone();
    assert_eq!(urls.len(), 12);
    assert_eq!(
        urls.iter()
            .filter(|url| url.as_str() == "https://api.deepseek.com/user/balance")
            .count(),
        3
    );
    assert_eq!(
        urls.iter()
            .filter(|url| url.as_str() == "https://openrouter.ai/api/v1/key")
            .count(),
        1
    );
    assert_eq!(
        urls.iter()
            .filter(|url| url.as_str() == "https://openrouter.ai/api/v1/credits")
            .count(),
        1
    );
    assert_eq!(
        urls.iter()
            .filter(|url| url.as_str() == "https://deployment.invalid/prefix/api/usage/token/")
            .count(),
        1
    );
    assert_eq!(
        urls.iter()
            .filter(|url| url.host_str() == Some("api.cline.bot"))
            .count(),
        6
    );
    let public = serde_json::to_string(&result).unwrap();
    for forbidden in [
        "u_a",
        "Bearer",
        "secret_hmac",
        "same",
        "cline-a",
        "untrusted-override",
    ] {
        assert!(!public.contains(forbidden), "{forbidden}");
    }
    let available =
        ProviderBalanceQueryRepository::list_available_provider_ids(fixture.state.database())
            .await
            .unwrap();
    assert_eq!(available, vec![deep, other, router, new, cline]);
    fixture.close().await;
}

#[tokio::test]
async fn allowance_openrouter_queries_credits_with_existing_keys_and_keeps_independent_results() {
    const BUDGET: &str =
        r#"{"data":{"is_management_key":false,"limit":null,"limit_remaining":null}}"#;
    const CREDITS: &str = r#"{"data":{"total_credits":20,"total_usage":0.286026672}}"#;
    let denied = Reply {
        status: StatusCode::FORBIDDEN,
        body: b"private upstream denial".to_vec(),
        encoding: None,
    };
    let fixture = Fixture::new(
        replies(&[
            ("both|/api/v1/key", Reply::json(BUDGET)),
            ("both|/api/v1/credits", Reply::json(CREDITS)),
            ("balance-only|/api/v1/key", denied.clone()),
            ("balance-only|/api/v1/credits", Reply::json(CREDITS)),
            ("budget-only|/api/v1/key", Reply::json(BUDGET)),
            ("budget-only|/api/v1/credits", denied.clone()),
            ("malformed|/api/v1/key", Reply::json(BUDGET)),
            (
                "malformed|/api/v1/credits",
                Reply::json(r#"{"data":{"total_credits":20}}"#),
            ),
            ("neither|/api/v1/key", denied.clone()),
            ("neither|/api/v1/credits", denied),
        ]),
        None,
        16,
        Duration::from_secs(5),
    )
    .await;
    for (key, status, budget_state, balance_state) in [
        ("both", AllowanceStatus::Success, "UNLIMITED", "AVAILABLE"),
        (
            "balance-only",
            AllowanceStatus::Partial,
            "FAILED",
            "AVAILABLE",
        ),
        (
            "budget-only",
            AllowanceStatus::Partial,
            "UNLIMITED",
            "FAILED",
        ),
        ("malformed", AllowanceStatus::Partial, "UNLIMITED", "FAILED"),
        ("neither", AllowanceStatus::Failed, "FAILED", "FAILED"),
    ] {
        let (id, _) = fixture.seed(ChannelType::Openrouter, &[key], false).await;
        let item = query(&fixture, id).await;
        assert_eq!(item.status, status, "{key}: {item:?}");
        let value = serde_json::to_value(&item).unwrap();
        let metrics = &value["keys"][0]["metrics"];
        assert_eq!(metrics[0]["scope"], "KEY");
        assert_eq!(metrics[0]["state"], budget_state);
        assert_eq!(metrics[1]["scope"], "ACCOUNT");
        assert_eq!(metrics[1]["state"], balance_state);
        if balance_state == "AVAILABLE" {
            assert_eq!(metrics[1]["data"]["remaining"], "19.713973328");
        } else {
            assert!(metrics[1]["data"].is_null());
        }
        if key == "budget-only" {
            assert_eq!(metrics[1]["error"]["code"], "QUERY_PERMISSION_DENIED");
        }
        assert!(!value.to_string().contains("private upstream"));
        assert!(!value.to_string().contains("total_usage"));
    }
    assert_eq!(fixture.call_count(), 10);
    fixture.close().await;
}

#[tokio::test]
async fn allowance_openrouter_account_balances_deduplicate_aliases_without_summing_unknown_owners()
{
    let mut responses = Vec::new();
    for key in ["first", "other"] {
        responses.push((
            format!("{key}|/api/v1/key"),
            Reply::json(r#"{"data":{"limit":null}}"#),
        ));
        responses.push((
            format!("{key}|/api/v1/credits"),
            Reply::json(r#"{"data":{"total_credits":20,"total_usage":0.286026672}}"#),
        ));
    }
    let fixture = Fixture::new(
        responses.into_iter().collect(),
        None,
        16,
        Duration::from_secs(5),
    )
    .await;
    let (id, _) = fixture
        .seed(ChannelType::Openrouter, &["first", "first", "other"], false)
        .await;
    let item = query(&fixture, id).await;
    assert_eq!(item.status, AllowanceStatus::Success);
    assert_eq!(item.keys.len(), 3);
    assert_eq!(fixture.call_count(), 4);
    let value = serde_json::to_value(item).unwrap();
    let accounts: Vec<_> = value["groups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|group| group["metric"]["scope"] == "ACCOUNT")
        .collect();
    assert_eq!(accounts.len(), 2);
    assert!(accounts.iter().all(
        |group| group["metric"]["data"]["remaining"] == "19.713973328"
            && group["aggregation"] != "SUMMED"
    ));
    assert!(accounts.iter().any(
        |group| group["credential_ids"].as_array().unwrap().len() == 2
            && group["aggregation"] == "DEDUPLICATED"
    ));
    fixture.close().await;
}

#[tokio::test]
async fn allowance_cline_partial_components_envelopes_owner_mismatch_and_profile_path_encoding() {
    let fixture = Fixture::new(
        replies(&[
            (
                "wallet-fail|/api/v1/users/me",
                Reply::json(r#"{"id":"u_a"}"#),
            ),
            (
                "wallet-fail|/api/v1/users/u_a/balance",
                Reply::json(r#"{"userId":"u_b","balance":12345}"#),
            ),
            (
                "wallet-fail|/api/v1/users/me/plan/usage-limits",
                Reply::json(PASS),
            ),
            ("pass-fail|/api/v1/users/me", Reply::json(r#"{"id":"u_a"}"#)),
            ("pass-fail|/api/v1/users/u_a/balance", Reply::json(WALLET)),
            (
                "pass-fail|/api/v1/users/me/plan/usage-limits",
                Reply::json(r#"{"success":false,"data":{"limits":[]}}"#),
            ),
            (
                "profile-fail|/api/v1/users/me",
                Reply::json(r#"{"success":false,"data":{"id":"must-not-use"}}"#),
            ),
            (
                "profile-fail|/api/v1/users/me/plan/usage-limits",
                Reply::json(PASS),
            ),
            ("encoded|/api/v1/users/me", Reply::json(r#"{"id":"u/a?#"}"#)),
            (
                "encoded|/api/v1/users/u%2Fa%3F%23/balance",
                Reply::json(r#"{"userId":"u/a?#","balance":0}"#),
            ),
            (
                "encoded|/api/v1/users/me/plan/usage-limits",
                Reply::json(PASS),
            ),
        ]),
        None,
        16,
        Duration::from_secs(5),
    )
    .await;
    let (id, _) = fixture
        .seed(
            ChannelType::Clinepass,
            &["wallet-fail", "pass-fail", "profile-fail", "encoded"],
            false,
        )
        .await;
    let result = query(&fixture, id).await;
    assert_eq!(result.partial_count, 3);
    assert_eq!(result.success_count, 1);
    assert_eq!(result.keys[0].metrics[0].state(), AllowanceState::Failed);
    assert_eq!(result.keys[0].metrics[1].state(), AllowanceState::Available);
    assert_eq!(result.keys[1].metrics[0].state(), AllowanceState::Available);
    assert_eq!(
        result.keys[1].metrics[1].error.as_ref().unwrap().code,
        AllowanceErrorCode::UpstreamBusinessError
    );
    assert!(
        result
            .groups
            .iter()
            .all(|group| group.aggregation == AllowanceAggregation::Single)
    );
    assert_eq!(fixture.transport.calls.lock().unwrap().len(), 11);
    fixture.close().await;
}

#[tokio::test]
async fn allowance_transport_safe_status_body_encoding_and_redirect_errors() {
    use std::io::Write;
    let large = "x".repeat(PROVIDER_BALANCE_BODY_LIMIT_BYTES + 1);
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(large.as_bytes()).unwrap();
    let mut cases = vec![
        (
            "raw",
            Reply::json(&large),
            AllowanceErrorCode::ResponseTooLarge,
        ),
        (
            "compressed",
            Reply {
                status: StatusCode::OK,
                body: encoder.finish().unwrap(),
                encoding: Some("gzip"),
            },
            AllowanceErrorCode::ResponseTooLarge,
        ),
        (
            "gzip",
            Reply {
                status: StatusCode::OK,
                body: b"private invalid gzip".to_vec(),
                encoding: Some("gzip"),
            },
            AllowanceErrorCode::UnsupportedEncoding,
        ),
        (
            "html",
            Reply::json("<html>private</html>"),
            AllowanceErrorCode::InvalidJson,
        ),
        (
            "schema",
            Reply::json(r#"{"code":200,"data":{"total_available":1,"unlimited_quota":false}}"#),
            AllowanceErrorCode::InvalidResponse,
        ),
        (
            "business",
            Reply::json(r#"{"code":false,"data":{"total_available":1,"unlimited_quota":false}}"#),
            AllowanceErrorCode::UpstreamBusinessError,
        ),
    ];
    for (secret, status, code) in [
        ("auth", 401, AllowanceErrorCode::AuthFailed),
        ("permission", 403, AllowanceErrorCode::QueryPermissionDenied),
        ("rate", 429, AllowanceErrorCode::RateLimited),
        ("redirect", 307, AllowanceErrorCode::UpstreamHttpError),
    ] {
        cases.push((
            secret,
            Reply {
                status: StatusCode::from_u16(status).unwrap(),
                body: b"private credential/email body".to_vec(),
                encoding: None,
            },
            code,
        ));
    }
    let fixture = Fixture::new(
        cases
            .iter()
            .map(|(key, reply, _)| ((*key).into(), reply.clone()))
            .collect(),
        None,
        16,
        Duration::from_secs(5),
    )
    .await;
    let (id, _) = fixture
        .seed(
            ChannelType::NewApi,
            &cases.iter().map(|(key, _, _)| *key).collect::<Vec<_>>(),
            false,
        )
        .await;
    let item = query(&fixture, id).await;
    for (key, (_, _, expected)) in item.keys.iter().zip(&cases) {
        assert_eq!(key.error.as_ref().unwrap().code, *expected, "{key:?}");
    }
    assert_eq!(item.failure_count, cases.len());
    assert_eq!(fixture.transport.calls.lock().unwrap().len(), cases.len());
    assert!(!serde_json::to_string(&item).unwrap().contains("private"));
    fixture.close().await;
}

#[tokio::test]
async fn allowance_scope_disabled_missing_unsupported_and_missing_proxy_send_nothing() {
    let fixture = Fixture::new(HashMap::new(), None, 16, Duration::from_secs(5)).await;
    assert_eq!(
        fixture
            .service
            .query_allowances(&fixture.state, AllowanceQueryScope::Provider(123))
            .await
            .unwrap_err(),
        ProviderBalanceServiceError::ProviderNotFound
    );
    let (unsupported, _) = fixture
        .seed(ChannelType::Siliconflow, &["none"], false)
        .await;
    let (empty, _) = fixture.seed(ChannelType::Deepseek, &[], false).await;
    let (disabled, _) = fixture
        .seed(ChannelType::Deepseek, &["disabled"], false)
        .await;
    ProviderRepository::update(
        fixture.state.database(),
        disabled,
        &UpdateProviderData {
            name: None,
            is_enabled: Some(false),
            credential_selection_mode: None,
            channel_config: None,
        },
    )
    .await
    .unwrap();
    let (proxy, _) = fixture.seed(ChannelType::Deepseek, &["proxy"], true).await;
    for (id, code) in [
        (unsupported, AllowanceErrorCode::UnsupportedChannel),
        (empty, AllowanceErrorCode::NoEnabledCredentials),
        (disabled, AllowanceErrorCode::ProviderDisabled),
    ] {
        assert_eq!(query(&fixture, id).await.error.unwrap().code, code);
    }
    assert_eq!(
        query(&fixture, proxy).await.keys[0]
            .error
            .as_ref()
            .unwrap()
            .code,
        AllowanceErrorCode::ProxyNotConfigured
    );
    assert!(fixture.transport.calls.lock().unwrap().is_empty());
    fixture.close().await;
}

#[tokio::test]
async fn allowance_disabled_alias_cannot_borrow_shared_result() {
    let gate = Arc::new(Notify::new());
    let fixture = Fixture::new(
        replies(&[("same", deepseek("110"))]),
        Some(gate.clone()),
        16,
        Duration::from_secs(5),
    )
    .await;
    let (id, keys) = fixture
        .seed(ChannelType::Deepseek, &["same", "same"], false)
        .await;
    let service = fixture.service.clone();
    let state = fixture.state.clone();
    let pending = tokio::spawn(async move {
        service
            .query_allowances(&state, AllowanceQueryScope::Provider(id))
            .await
            .unwrap()
    });
    fixture.wait_calls(1).await;
    ProviderCredentialRepository::update(
        fixture.state.database(),
        id,
        keys[1],
        &UpdateProviderCredentialMetadata {
            expected_revision: 1,
            description: None,
            is_enabled: false,
        },
    )
    .await
    .unwrap();
    gate.notify_one();
    let result = pending.await.unwrap();
    assert_eq!(result.items[0].success_count, 1);
    assert_eq!(result.items[0].failure_count, 1);
    assert!(result.items[0].keys[1].metrics.is_empty());
    assert_eq!(
        result.items[0].keys[1].error.as_ref().unwrap().code,
        AllowanceErrorCode::CredentialUnavailable
    );
    assert_eq!(fixture.transport.calls.lock().unwrap().len(), 1);
    fixture.close().await;
}

#[tokio::test]
async fn allowance_queued_deleted_credential_and_changed_provider_never_dispatch_stale_secret() {
    for change_provider in [false, true] {
        let gate = Arc::new(Notify::new());
        let fixture = Fixture::new(
            replies(&[("first", deepseek("1"))]),
            Some(gate.clone()),
            1,
            Duration::from_secs(5),
        )
        .await;
        let (id, keys) = fixture
            .seed(ChannelType::Deepseek, &["first", "queued"], false)
            .await;
        let service = fixture.service.clone();
        let state = fixture.state.clone();
        let pending = tokio::spawn(async move {
            service
                .query_allowances(&state, AllowanceQueryScope::Provider(id))
                .await
                .unwrap()
        });
        fixture.wait_calls(1).await;
        if change_provider {
            ProviderRepository::update(
                fixture.state.database(),
                id,
                &UpdateProviderData {
                    name: Some("changed".into()),
                    is_enabled: None,
                    credential_selection_mode: None,
                    channel_config: None,
                },
            )
            .await
            .unwrap();
        } else {
            ProviderCredentialRepository::delete(fixture.state.database(), id, keys[1], 1)
                .await
                .unwrap();
        }
        gate.notify_one();
        let result = pending.await.unwrap();
        assert_eq!(fixture.transport.calls.lock().unwrap().len(), 1);
        if change_provider {
            assert_eq!(
                result.items[0].error.as_ref().unwrap().code,
                AllowanceErrorCode::ContextChanged
            );
            assert!(result.items[0].groups.is_empty());
        } else {
            assert_eq!(result.items[0].failure_count, 1);
        }
        fixture.close().await;
    }
}

#[tokio::test]
async fn allowance_multi_step_credential_replacement_and_revision_changes_stop_remaining_steps() {
    for channel in [ChannelType::Clinepass, ChannelType::Openrouter] {
        for replace in [false, true] {
            let gate = Arc::new(Notify::new());
            let fixture = Fixture::new(
                replies(&[(
                    "old",
                    Reply::json(if channel == ChannelType::Clinepass {
                        r#"{"id":"u_a"}"#
                    } else {
                        r#"{"data":{"limit":100,"limit_remaining":25}}"#
                    }),
                )]),
                Some(gate.clone()),
                16,
                Duration::from_secs(5),
            )
            .await;
            let (id, keys) = fixture.seed(channel, &["old"], false).await;
            let service = fixture.service.clone();
            let state = fixture.state.clone();
            let pending = tokio::spawn(async move {
                service
                    .query_allowances(&state, AllowanceQueryScope::Provider(id))
                    .await
                    .unwrap()
            });
            fixture.wait_calls(1).await;
            let expected = if replace {
                // Secrets are immutable: rotation revokes the old row and creates a new identity.
                ProviderCredentialRepository::delete(fixture.state.database(), id, keys[0], 1)
                    .await
                    .unwrap();
                let replacement = fixture.state.database().id_generator().generate_id();
                let secret = SensitiveSecret::new("replacement-synthetic-key".into());
                ProviderCredentialRepository::create(
                    fixture.state.database(),
                    &NewProviderCredential {
                        id: replacement,
                        provider_id: id,
                        credential_form: ChannelCredentialForm::ApiKey,
                        description: None,
                        key_mask: "new****mask".into(),
                        encrypted_secret: fixture
                            .state
                            .secret_encryption()
                            .encrypt_current(SecretDomain::ProviderApiKey(replacement), &secret)
                            .unwrap()
                            .to_stored_envelope(),
                        secret_hmac: fixture
                            .state
                            .secret_encryption()
                            .provider_secret_fingerprint(id, &secret)
                            .unwrap()
                            .as_str()
                            .into(),
                        is_enabled: true,
                        created_at: NOW + 1,
                        updated_at: NOW + 1,
                    },
                )
                .await
                .unwrap();
                AllowanceErrorCode::CredentialUnavailable
            } else {
                ProviderCredentialRepository::update(
                    fixture.state.database(),
                    id,
                    keys[0],
                    &UpdateProviderCredentialMetadata {
                        expected_revision: 1,
                        description: Some("changed".into()),
                        is_enabled: true,
                    },
                )
                .await
                .unwrap();
                AllowanceErrorCode::ContextChanged
            };
            gate.notify_one();
            let result = pending.await.unwrap();
            assert_eq!(result.items[0].keys[0].credential_id, keys[0]);
            assert_eq!(
                result.items[0].keys[0].error.as_ref().unwrap().code,
                expected
            );
            assert!(result.items[0].keys[0].metrics.is_empty());
            assert_eq!(fixture.transport.calls.lock().unwrap().len(), 1);
            fixture.close().await;
        }
    }
}

#[tokio::test]
async fn allowance_shared_global_permits_cancel_multiple_batches_and_release_resources() {
    let fixture = Fixture::new(
        HashMap::new(),
        Some(Arc::new(Notify::new())),
        16,
        Duration::from_secs(5),
    )
    .await;
    let secrets = (0..20)
        .map(|i| format!("synthetic-{i}"))
        .collect::<Vec<_>>();
    let (id, _) = fixture
        .seed(
            ChannelType::Deepseek,
            &secrets[..8].iter().map(String::as_str).collect::<Vec<_>>(),
            false,
        )
        .await;
    fixture
        .seed(
            ChannelType::Deepseek,
            &secrets[8..].iter().map(String::as_str).collect::<Vec<_>>(),
            false,
        )
        .await;
    let service = fixture.service.clone();
    let state = fixture.state.clone();
    let single = tokio::spawn(async move {
        service
            .query_allowances(&state, AllowanceQueryScope::Provider(id))
            .await
            .unwrap()
    });
    fixture.wait_calls(8).await;
    let service = fixture.service.clone();
    let state = fixture.state.clone();
    let all = tokio::spawn(async move {
        service
            .query_allowances(&state, AllowanceQueryScope::All)
            .await
            .unwrap()
    });
    fixture.wait_calls(16).await;
    fixture.state.notify_external_shutdown();
    for (pending, expected) in [(single, 8), (all, 20)] {
        let result = tokio::time::timeout(Duration::from_secs(3), pending)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            result
                .items
                .iter()
                .map(|item| item.failure_count)
                .sum::<usize>(),
            expected
        );
    }
    assert_eq!(fixture.transport.peak.load(Ordering::SeqCst), 16);
    assert_eq!(fixture.transport.calls.lock().unwrap().len(), 16);
    assert_eq!(fixture.service.available_permits(), 16);
    assert_eq!(fixture.transport.active.load(Ordering::SeqCst), 0);
    assert_eq!(
        fixture
            .service
            .query_allowances(&fixture.state, AllowanceQueryScope::All)
            .await
            .unwrap_err(),
        ProviderBalanceServiceError::ShuttingDown
    );
    fixture.close().await;
}

#[tokio::test]
async fn allowance_deadline_starts_after_permit_and_caller_drop_cancels_active_and_queued() {
    let fixture = Fixture::new(
        HashMap::new(),
        Some(Arc::new(Notify::new())),
        1,
        Duration::from_millis(150),
    )
    .await;
    let (id, _) = fixture
        .seed(ChannelType::Deepseek, &["one", "two"], false)
        .await;
    let start = tokio::time::Instant::now();
    let result = query(&fixture, id).await;
    assert!(start.elapsed() >= Duration::from_millis(290));
    assert!(
        result
            .keys
            .iter()
            .all(|key| key.error.as_ref().unwrap().code == AllowanceErrorCode::Timeout)
    );
    assert_eq!(fixture.transport.calls.lock().unwrap().len(), 2);
    let service = fixture.service.clone();
    let state = fixture.state.clone();
    let pending = tokio::spawn(async move {
        service
            .query_allowances(&state, AllowanceQueryScope::Provider(id))
            .await
    });
    fixture.wait_calls(3).await;
    pending.abort();
    assert!(pending.await.unwrap_err().is_cancelled());
    assert_eq!(fixture.transport.active.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.service.available_permits(), 1);
    fixture.close().await;
}

#[tokio::test]
async fn allowance_multi_step_queries_share_one_deadline_and_keep_completed_metrics() {
    for channel in [ChannelType::Clinepass, ChannelType::Openrouter] {
        let gate = Arc::new(Notify::new());
        let fixture = Fixture::new(
            replies(&[
                ("timed|/api/v1/users/me", Reply::json(r#"{"id":"u_a"}"#)),
                (
                    "timed|/api/v1/key",
                    Reply::json(r#"{"data":{"limit":100,"limit_remaining":25}}"#),
                ),
                ("timed|/api/v1/users/u_a/balance", Reply::json(WALLET)),
            ]),
            Some(gate.clone()),
            1,
            Duration::from_millis(600),
        )
        .await;
        let (id, _) = fixture.seed(channel, &["timed"], false).await;
        let service = fixture.service.clone();
        let state = fixture.state.clone();
        let start = tokio::time::Instant::now();
        let pending = tokio::spawn(async move {
            service
                .query_allowances(&state, AllowanceQueryScope::Provider(id))
                .await
                .unwrap()
        });
        fixture.wait_calls(1).await;
        tokio::time::sleep(Duration::from_millis(
            if channel == ChannelType::Clinepass {
                210
            } else {
                420
            },
        ))
        .await;
        gate.notify_one();
        fixture.wait_calls(2).await;
        if channel == ChannelType::Clinepass {
            tokio::time::sleep(Duration::from_millis(210)).await;
            gate.notify_one();
            fixture.wait_calls(3).await;
        }
        let result = tokio::time::timeout(Duration::from_millis(400), pending)
            .await
            .unwrap()
            .unwrap();
        assert!(start.elapsed() < Duration::from_millis(950));
        assert_eq!(result.items[0].status, AllowanceStatus::Partial);
        assert_eq!(
            result.items[0].keys[0].metrics[0].state(),
            AllowanceState::Available
        );
        assert_eq!(
            result.items[0].keys[0].error.as_ref().unwrap().code,
            AllowanceErrorCode::Timeout
        );
        assert_eq!(
            fixture.transport.calls.lock().unwrap().len(),
            if channel == ChannelType::Clinepass {
                3
            } else {
                2
            }
        );
        fixture.close().await;
    }
}

#[tokio::test]
async fn allowance_new_api_preserves_prefix_with_and_without_trailing_slash() {
    let fixture = Fixture::new(replies(&[("native",Reply::json(r#"{"code":true,"data":{"total_available":0,"unlimited_quota":true,"user_quota":{"total_available":1200}}}"#))]),None,16,Duration::from_secs(5)).await;
    let (id, _) = fixture.seed(ChannelType::NewApi, &["native"], false).await;
    for root in [
        "https://deployment.invalid/tenant/prefix",
        "https://deployment.invalid/tenant/prefix/",
    ] {
        let mut config = ProviderRepository::get_detail_by_id(fixture.state.database(), id)
            .await
            .unwrap()
            .provider
            .channel_config
            .clone();
        let ChannelConfig::NewApi(deployment) = &mut config else {
            panic!("New API config");
        };
        deployment.base_url = root.into();
        ProviderRepository::update(
            fixture.state.database(),
            id,
            &UpdateProviderData {
                name: None,
                is_enabled: None,
                credential_selection_mode: None,
                channel_config: Some(config),
            },
        )
        .await
        .unwrap();
        let result = query(&fixture, id).await;
        assert_eq!(result.keys[0].metrics[0].state(), AllowanceState::Unlimited);
        assert_eq!(result.keys[0].metrics[1].state(), AllowanceState::Available);
    }
    assert_eq!(
        fixture
            .transport
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(reqwest::Url::as_str)
            .collect::<Vec<_>>(),
        vec!["https://deployment.invalid/tenant/prefix/api/usage/token/"; 2]
    );
    fixture.close().await;
}
