use super::*;
use crate::provider::balance::parse_ollama_cloud_allowance;
use serde_json::json;

fn amount(value: &str) -> ProviderBalanceAmount {
    // Exercise the string-decimal boundary rather than constructing Decimal facts.
    serde_json::from_value(json!(value)).unwrap()
}

fn money(currency: &str, remaining: &str, categories: &[(&str, &str)]) -> AllowanceMetric {
    let money: AllowanceMoney = serde_json::from_value(json!({
        "currency": currency, "remaining": remaining,
        "categories": categories.iter().map(|(category_id, amount)| json!({"category_id":category_id,"amount":amount})).collect::<Vec<_>>()
    })).unwrap();
    AllowanceMetric::available(
        &format!("wallet.{currency}"),
        AllowanceScope::Account,
        AllowanceData::Money(Some(money)),
    )
    .unwrap()
}

fn points(unit: AllowancePointUnit, pool: &str, remaining: &str) -> AllowanceMetric {
    AllowanceMetric::available(
        "credits",
        AllowanceScope::Account,
        AllowanceData::Points(Some(AllowancePoints {
            unit_code: unit,
            pool_code: pool.into(),
            remaining: amount(remaining),
        })),
    )
    .unwrap()
}

fn window(code: &str, used: &str, reset: AllowanceReset) -> AllowanceMetric {
    AllowanceMetric::available(
        &format!("pass.{code}"),
        AllowanceScope::Subscription,
        AllowanceData::Window(Some(AllowanceWindow {
            window_code: code.into(),
            remaining_percent: allowance_remaining_from_used_percent(amount(used)).unwrap(),
            resets_at: reset.resets_at,
            reset_state: reset.reset_state,
            upstream_limited: Some(true),
        })),
    )
    .unwrap()
}

fn key(
    id: i64,
    owner: Option<&str>,
    secret: Option<&str>,
    metrics: Vec<AllowanceMetric>,
) -> AllowanceKeyInput {
    AllowanceKeyInput {
        provider_id: 7,
        credential_id: id,
        description: Some(format!("Key {id}")),
        key_mask: "fake****mask".into(),
        attempted_at: 100,
        completed_at: 200,
        duration_ms: 100,
        observations: metrics
            .into_iter()
            .map(|metric| AllowanceObservation {
                identity: AllowanceIdentity {
                    origin: "synthetic-upstream".into(),
                    owner_id: owner.map(String::from),
                    pool: "personal".into(),
                    secret_hmac: secret.map(String::from),
                },
                metric,
            })
            .collect(),
        error: None,
    }
}

fn summarize(keys: Vec<AllowanceKeyInput>) -> AllowanceItemResult {
    summarize_allowances(7, 4, keys).unwrap()
}

#[test]
fn ollama_cloud_same_secret_aliases_deduplicate_each_pool_and_unknown_owners_never_sum() {
    let metrics = parse_ollama_cloud_allowance(
        r#"{"included":{"balance_usd":25},"purchased":{"balance_usd":25},"account_id":"unproven"}"#,
    )
    .unwrap();
    let input = |id, secret| {
        let mut input = key(id, None, Some(secret), metrics.clone());
        for observation in &mut input.observations {
            observation.identity.origin = "https://ollama.com".into();
            observation.identity.pool = observation.metric.metric_id.clone();
        }
        input
    };
    let result = summarize(vec![
        input(1, "first"),
        input(2, "first"),
        input(3, "different"),
    ]);
    assert_eq!(result.status, AllowanceStatus::Success);
    assert_eq!(result.keys.len(), 3);
    assert_eq!(result.groups.len(), 4);
    for pool in ["ollama_cloud.included.USD", "ollama_cloud.purchased.USD"] {
        let groups = result
            .groups
            .iter()
            .filter(|group| group.metric.metric_id == pool)
            .collect::<Vec<_>>();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].credential_ids, [1, 2]);
        assert_eq!(groups[0].aggregation, AllowanceAggregation::Deduplicated);
        assert_eq!(groups[1].credential_ids, [3]);
        assert_eq!(groups[1].aggregation, AllowanceAggregation::Single);
        assert!(groups.iter().all(|group| remaining(&group.metric) == "25"));
    }
}

fn remaining(metric: &AllowanceMetric) -> String {
    match metric.data() {
        AllowanceData::Money(Some(value)) => value.remaining.normalized_string(),
        AllowanceData::Points(Some(value)) => value.remaining.normalized_string(),
        AllowanceData::Window(Some(value)) => value.remaining_percent.normalized_string(),
        _ => panic!("expected an available metric"),
    }
}

#[test]
fn allowance_exact_units_currency_categories_and_json_shape() {
    let result = summarize(vec![key(
        1,
        None,
        None,
        vec![
            money("CNY", "110", &[("granted", "10"), ("topped_up", "100")]),
            money("USD", "2.5000", &[]),
            points(
                AllowancePointUnit::NewApiQuota,
                "key",
                "9007199254740993.123456789012",
            ),
        ],
    )]);
    assert_eq!(result.groups.len(), 3);
    let value = serde_json::to_value(&result).unwrap();
    assert_eq!(
        value["keys"][0]["metrics"][0],
        json!({
            "metric_id":"wallet.CNY", "kind":"MONEY", "scope":"ACCOUNT", "state":"AVAILABLE", "error":null,
            "data":{"currency":"CNY","remaining":"110","categories":[{"category_id":"granted","amount":"10"},{"category_id":"topped_up","amount":"100"}]}
        })
    );
    assert_eq!(value["keys"][0]["metrics"][1]["data"]["remaining"], "2.5");
    assert_eq!(
        value["keys"][0]["metrics"][2]["data"]["remaining"],
        "9007199254740993.123456789012"
    );
    assert!(value.get("balance").is_none());
    assert_eq!(
        scale_allowance_units(amount("12345"), 4)
            .unwrap()
            .normalized_string(),
        "1.2345"
    );
    for value in [
        "0",
        "-1.2",
        "0.1234567890123456789012345678",
        "79228162514264337593543950335",
        "1e-28",
    ] {
        assert_eq!(
            serde_json::from_str::<ProviderBalanceAmount>(&serde_json::to_string(value).unwrap())
                .unwrap(),
            amount(value)
        );
    }
    for value in [
        "1e-29",
        "79228162514264337593543950336",
        "NaN",
        "0.12345678901234567890123456789",
    ] {
        assert!(serde_json::from_value::<ProviderBalanceAmount>(json!(value)).is_err());
    }
    assert!(serde_json::from_str::<ProviderBalanceAmount>("9007199254740993").is_err());
    assert!(scale_allowance_units(amount("1e-28"), 4).is_err());
    let negative = summarize(vec![key(1, None, None, vec![money("CNY", "-1.2000", &[])])]);
    assert_eq!(remaining(&negative.groups[0].metric), "-1.2");
    assert_eq!(negative.status, AllowanceStatus::Success);
}

#[test]
fn allowance_unknown_owners_do_not_merge_equal_values() {
    let result = summarize(vec![
        key(1, None, Some("secret-a"), vec![money("CNY", "110", &[])]),
        key(2, None, Some("secret-b"), vec![money("CNY", "110", &[])]),
    ]);
    assert_eq!(result.groups.len(), 2);
    assert!(
        result
            .groups
            .iter()
            .all(|group| group.aggregation == AllowanceAggregation::Single
                && remaining(&group.metric) == "110")
    );
    let same_secret = summarize(vec![
        key(1, None, Some("identical"), vec![money("CNY", "110", &[])]),
        key(2, None, Some("identical"), vec![money("CNY", "110", &[])]),
    ]);
    assert_eq!(same_secret.keys.len(), 2);
    assert_eq!(same_secret.groups.len(), 1);
    assert_eq!(
        same_secret.groups[0].aggregation,
        AllowanceAggregation::Deduplicated
    );
    assert_eq!(same_secret.groups[0].credential_ids, [1, 2]);
    assert_eq!(remaining(&same_secret.groups[0].metric), "110");
}

#[test]
fn allowance_proven_owner_deduplicates_points_but_never_key_budgets() {
    let mut a = key(
        1,
        Some("u_a"),
        Some("key-a"),
        vec![
            points(AllowancePointUnit::ClineCredits, "wallet", "5"),
            money("USD", "10", &[]),
        ],
    );
    let mut b = key(
        2,
        Some("u_a"),
        Some("key-b"),
        vec![
            points(AllowancePointUnit::ClineCredits, "wallet", "5"),
            money("USD", "10", &[]),
        ],
    );
    a.observations[1].metric.scope = AllowanceScope::Key;
    b.observations[1].metric.scope = AllowanceScope::Key;
    let result = summarize(vec![a, b]);
    assert_eq!(result.keys.len(), 2);
    assert_eq!(result.groups.len(), 3);
    let group = result
        .groups
        .iter()
        .find(|group| group.aggregation == AllowanceAggregation::Deduplicated)
        .unwrap();
    assert_eq!(remaining(&group.metric), "5");
    assert_eq!(group.credential_ids, [1, 2]);
    assert_eq!(
        result
            .groups
            .iter()
            .filter(|group| group.metric.scope == AllowanceScope::Key)
            .count(),
        2
    );
}

#[test]
fn allowance_pool_unit_origin_scope_and_provider_boundaries() {
    let mut b = key(
        2,
        Some("u_a"),
        Some("same"),
        vec![
            points(AllowancePointUnit::CommandCredits, "wallet", "5"),
            points(AllowancePointUnit::ClineCredits, "gift", "5"),
        ],
    );
    let a = key(
        1,
        Some("u_a"),
        Some("same"),
        vec![points(AllowancePointUnit::ClineCredits, "wallet", "5")],
    );
    assert_eq!(summarize(vec![a.clone(), b.clone()]).groups.len(), 3);
    b.observations = a.observations.clone();
    b.observations[0].identity.origin = "different-deployment".into();
    assert_eq!(summarize(vec![a.clone(), b.clone()]).groups.len(), 2);
    b.provider_id = 8;
    assert_eq!(
        summarize_allowances(7, 4, vec![a, b]).unwrap_err().code,
        AllowanceErrorCode::ContextChanged
    );
}

#[test]
fn allowance_dedup_selects_one_latest_complete_snapshot_and_stable_tie() {
    let mut a = key(
        1,
        Some("u_a"),
        None,
        vec![money("CNY", "10", &[("granted", "2")])],
    );
    let mut b = key(
        2,
        Some("u_a"),
        None,
        vec![money("CNY", "20", &[("topped_up", "20")])],
    );
    b.completed_at = 300;
    let result = summarize(vec![a.clone(), b.clone()]);
    assert_eq!(remaining(&result.groups[0].metric), "20");
    assert_eq!(
        serde_json::to_value(&result.groups[0]).unwrap()["metric"]["data"]["categories"],
        json!([{"category_id":"topped_up","amount":"20"}])
    );
    a.completed_at = 300;
    assert_eq!(
        remaining(&summarize(vec![b.clone(), a.clone()]).groups[0].metric),
        "10"
    );
    b.completed_at = 400;
    b.observations[0].metric.error = Some(AllowanceError::new(AllowanceErrorCode::InvalidResponse));
    let result = summarize(vec![a, b]);
    assert_eq!(remaining(&result.groups[0].metric), "10");
    assert_eq!(result.status, AllowanceStatus::Partial);
}

#[test]
fn allowance_only_proven_independent_wallets_sum_by_currency() {
    let result = summarize(vec![
        key(
            1,
            Some("owner-a"),
            None,
            vec![money("CNY", "10", &[("gift", "2")])],
        ),
        key(
            2,
            Some("owner-b"),
            None,
            vec![money("CNY", "20", &[("gift", "3")])],
        ),
        key(3, Some("owner-c"), None, vec![money("USD", "2", &[])]),
        key(4, None, None, vec![money("CNY", "10", &[])]),
    ]);
    assert_eq!(result.groups.len(), 3);
    let total = result
        .groups
        .iter()
        .find(|group| group.aggregation == AllowanceAggregation::Summed)
        .unwrap();
    assert_eq!(remaining(&total.metric), "30");
    assert_eq!(total.credential_ids, [1, 2]);
    assert_eq!(
        serde_json::to_value(total).unwrap()["metric"]["data"]["categories"],
        json!([{"category_id":"gift","amount":"5"}])
    );
    let mixed_categories = summarize(vec![
        key(
            1,
            Some("a"),
            None,
            vec![money("CNY", "10", &[("gift", "2")])],
        ),
        key(2, Some("b"), None, vec![money("CNY", "20", &[])]),
    ]);
    assert_eq!(
        serde_json::to_value(&mixed_categories.groups[0]).unwrap()["metric"]["data"]["categories"],
        json!([])
    );
    assert_eq!(
        serde_json::to_value(&mixed_categories.keys[0]).unwrap()["metrics"][0]["data"]["categories"]
            [0]["amount"],
        "2"
    );
    let points = summarize(vec![
        key(
            1,
            Some("a"),
            None,
            vec![points(AllowancePointUnit::ClineCredits, "wallet", "5")],
        ),
        key(
            2,
            Some("b"),
            None,
            vec![points(AllowancePointUnit::ClineCredits, "wallet", "5")],
        ),
    ]);
    assert_eq!(points.groups.len(), 2);
}

#[test]
fn allowance_sum_overflow_keeps_original_values_and_counts() {
    let result = summarize(vec![
        key(
            1,
            Some("a"),
            None,
            vec![money("CNY", "79228162514264337593543950335", &[])],
        ),
        key(2, Some("b"), None, vec![money("CNY", "1", &[])]),
    ]);
    assert_eq!(result.status, AllowanceStatus::Partial);
    assert_eq!(result.error.unwrap().code, AllowanceErrorCode::SumOverflow);
    assert_eq!(
        (
            result.success_count,
            result.partial_count,
            result.failure_count
        ),
        (2, 0, 0)
    );
    assert_eq!(result.groups.len(), 2);
    assert!(
        result
            .groups
            .iter()
            .all(|group| group.aggregation != AllowanceAggregation::Summed)
    );
    assert_eq!(
        remaining(&result.keys[0].metrics[0]),
        "79228162514264337593543950335"
    );
}

#[test]
fn allowance_percent_half_up_unknown_denominator_and_overage() {
    for (used, cap, expected) in [
        ("4", "3", "0"),
        ("2", "3", "33.333"),
        ("1", "3", "66.667"),
        ("0", "1e-28", "100"),
        ("1e-28", "79228162514264337593543950335", "100"),
        ("0.000005", "1", "100"),
        ("0.0000050000000000000000000001", "1", "99.999"),
        (
            "79228162514264337593543950334",
            "79228162514264337593543950335",
            "0",
        ),
    ] {
        assert_eq!(
            allowance_remaining_percent(amount(used), amount(cap))
                .unwrap()
                .unwrap()
                .normalized_string(),
            expected,
            "used={used},cap={cap}"
        );
    }
    assert_eq!(
        allowance_remaining_percent(amount("2"), amount("0")).unwrap(),
        None
    );
    assert!(allowance_remaining_percent(amount("-1"), amount("3")).is_err());
    assert!(allowance_remaining_percent(amount("1"), amount("-3")).is_err());
    for (used, expected) in [
        ("82", "18"),
        ("41", "59"),
        ("23", "77"),
        ("101", "0"),
        ("0.0005", "100"),
        ("0.0005000000000000000000000001", "99.999"),
    ] {
        assert_eq!(
            allowance_remaining_from_used_percent(amount(used))
                .unwrap()
                .normalized_string(),
            expected
        );
    }
}

#[test]
fn allowance_window_reset_precision_unknown_invalid_and_past() {
    let reset = AllowanceReset::from_rfc3339(Some("2026-11-02T00:00:00.123456789Z"));
    assert_eq!(reset.resets_at, Some(1_793_577_600_123));
    assert_eq!(reset.reset_state, AllowanceResetState::Known);
    for value in [None, Some(0)] {
        assert_eq!(
            AllowanceReset::from_epoch_millis(value),
            AllowanceReset::NOT_PROVIDED
        );
    }
    assert_eq!(
        AllowanceReset::from_rfc3339(None),
        AllowanceReset::NOT_PROVIDED
    );
    assert_eq!(
        AllowanceReset::from_rfc3339(Some("not-a-time")),
        AllowanceReset::INVALID
    );
    assert_eq!(
        AllowanceReset::from_epoch_millis(Some(-1)),
        AllowanceReset::INVALID
    );
    assert_eq!(
        AllowanceReset::from_epoch_millis(Some(i64::MAX)),
        AllowanceReset::INVALID
    );
    let metric = window("five_hour", "82", reset);
    let AllowanceData::Window(Some(data)) = metric.data() else {
        panic!()
    };
    assert!(data.reset_has_passed(1_793_577_600_124));
    assert_eq!(remaining(&metric), "18");
    assert_eq!(data.upstream_limited, Some(true));
    let unknown_time = window("weekly", "41", AllowanceReset::NOT_PROVIDED);
    assert_eq!(
        allowance_key_status(&[unknown_time], None),
        AllowanceStatus::Success
    );
    let invalid_time = window("monthly", "23", AllowanceReset::INVALID);
    assert_eq!(remaining(&invalid_time), "77");
    assert_eq!(
        allowance_key_status(&[invalid_time], None),
        AllowanceStatus::Partial
    );
}

#[test]
fn allowance_status_null_data_and_safe_failure_contract() {
    let unlimited = AllowanceMetric::unavailable(
        "key.budget",
        AllowanceScope::Key,
        AllowanceKind::Money,
        AllowanceState::Unlimited,
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(&unlimited).unwrap(),
        json!({"metric_id":"key.budget","scope":"KEY","kind":"MONEY","state":"UNLIMITED","data":null,"error":null})
    );
    let unknown = AllowanceMetric::unavailable(
        "window",
        AllowanceScope::Subscription,
        AllowanceKind::Window,
        AllowanceState::Unknown,
    )
    .unwrap();
    assert_eq!(
        allowance_key_status(&[unknown.clone()], None),
        AllowanceStatus::Failed
    );
    assert_eq!(
        allowance_key_status(&[unlimited.clone(), unknown], None),
        AllowanceStatus::Partial
    );
    let not_subscribed = AllowanceMetric::unavailable(
        "pass",
        AllowanceScope::Subscription,
        AllowanceKind::Window,
        AllowanceState::NotSubscribed,
    )
    .unwrap();
    assert_eq!(
        allowance_key_status(&[not_subscribed], None),
        AllowanceStatus::Success
    );
    assert!(
        AllowanceMetric::unavailable(
            "wallet",
            AllowanceScope::Account,
            AllowanceKind::Money,
            AllowanceState::Unlimited
        )
        .is_err()
    );
    assert!(
        AllowanceMetric::unavailable(
            "pass",
            AllowanceScope::Subscription,
            AllowanceKind::Window,
            AllowanceState::Unlimited
        )
        .is_err()
    );
    assert!(
        AllowanceMetric::unavailable(
            "pass",
            AllowanceScope::Account,
            AllowanceKind::Window,
            AllowanceState::Unknown
        )
        .is_err()
    );
    assert!(
        AllowanceMetric::unavailable(
            "wallet",
            AllowanceScope::Subscription,
            AllowanceKind::Money,
            AllowanceState::NotSubscribed
        )
        .is_err()
    );
    let mut failed = key(2, None, None, vec![]);
    failed.error = Some(AllowanceError::upstream_status(403));
    let result = summarize(vec![key(1, None, None, vec![unlimited]), failed]);
    assert_eq!(
        (
            result.success_count,
            result.partial_count,
            result.failure_count
        ),
        (1, 0, 1)
    );
    assert_eq!(result.status, AllowanceStatus::Partial);
    assert_eq!(
        result.keys[1].error.as_ref().unwrap().code,
        AllowanceErrorCode::QueryPermissionDenied
    );
    for (status, code) in [
        (401, AllowanceErrorCode::AuthFailed),
        (429, AllowanceErrorCode::RateLimited),
        (500, AllowanceErrorCode::UpstreamHttpError),
    ] {
        assert_eq!(AllowanceError::upstream_status(status).code, code);
    }
}

#[test]
fn allowance_identity_evidence_is_absent_from_whole_result_json() {
    let a = key(
        1,
        Some("private-owner-marker"),
        Some("private-hmac-marker"),
        vec![points(AllowancePointUnit::ClineCredits, "wallet", "5")],
    );
    let mut b = a.clone();
    b.credential_id = 2;
    let result = summarize(vec![a, b]);
    let json = serde_json::to_string(&AllowanceBatchResult {
        started_at: 100,
        completed_at: 200,
        items: vec![result],
    })
    .unwrap();
    for secret in [
        "private-owner-marker",
        "private-hmac-marker",
        "owner_id",
        "secret_hmac",
        "synthetic-upstream",
    ] {
        assert!(!json.contains(secret), "{secret}");
    }
    assert!(json.contains("group-1"));
    assert!(json.contains("DEDUPLICATED"));
}

#[test]
fn allowance_owner_proof_and_identical_secret_form_one_group() {
    let a = key(
        1,
        Some("proven-owner"),
        Some("same-secret"),
        vec![money("CNY", "10", &[])],
    );
    let b = key(2, None, Some("same-secret"), vec![money("CNY", "10", &[])]);
    let result = summarize(vec![a.clone(), b.clone()]);
    assert_eq!(result.groups.len(), 1);
    assert_eq!(
        result.groups[0].aggregation,
        AllowanceAggregation::Deduplicated
    );
    assert_eq!(result.groups[0].credential_ids, [1, 2]);
    assert_eq!(result.groups, summarize(vec![b, a]).groups);
    let conflicting = summarize(vec![
        key(
            1,
            Some("a"),
            Some("same-secret"),
            vec![money("CNY", "10", &[])],
        ),
        key(
            2,
            Some("b"),
            Some("same-secret"),
            vec![money("CNY", "20", &[])],
        ),
    ]);
    assert_eq!(conflicting.status, AllowanceStatus::Partial);
    assert!(
        conflicting
            .groups
            .iter()
            .all(|group| group.aggregation != AllowanceAggregation::Summed)
    );
}

#[test]
fn allowance_invalid_components_preserve_independent_facts() {
    let mut duplicate_window = window("weekly", "41", AllowanceReset::NOT_PROVIDED);
    duplicate_window.metric_id = "pass.another_weekly".into();
    let result = summarize(vec![key(
        1,
        None,
        None,
        vec![
            points(AllowancePointUnit::ClineCredits, "wallet", "1.2345"),
            window("weekly", "23", AllowanceReset::NOT_PROVIDED),
            duplicate_window,
        ],
    )]);
    assert_eq!(result.status, AllowanceStatus::Partial);
    assert_eq!(
        (
            result.success_count,
            result.partial_count,
            result.failure_count
        ),
        (0, 1, 0)
    );
    assert_eq!(remaining(&result.keys[0].metrics[0]), "1.2345");
    for metric in &result.keys[0].metrics[1..] {
        assert_eq!(metric.state(), AllowanceState::Failed);
        assert_eq!(serde_json::to_value(metric).unwrap()["data"], json!(null));
        assert_eq!(
            metric.error.as_ref().unwrap().code,
            AllowanceErrorCode::InvalidResponse
        );
    }
    for code in [
        AllowanceErrorCode::AuthFailed,
        AllowanceErrorCode::ContextChanged,
    ] {
        assert_eq!(
            allowance_key_status(&[money("USD", "5", &[])], Some(&AllowanceError::new(code))),
            AllowanceStatus::Failed
        );
    }
    let mut money_data = AllowanceMoney {
        currency: CurrencyCode::parse("CNY").unwrap(),
        remaining: amount("10"),
        categories: vec![
            AllowanceCategory {
                category_id: "gift".into(),
                amount: amount("2")
            };
            2
        ],
    };
    assert!(
        AllowanceMetric::available(
            "wallet",
            AllowanceScope::Account,
            AllowanceData::Money(Some(money_data.clone()))
        )
        .is_err()
    );
    money_data.categories.clear();
    assert!(
        AllowanceMetric::available(
            "wallet",
            AllowanceScope::Account,
            AllowanceData::Money(Some(money_data))
        )
        .is_ok()
    );
    let invalid_reset = AllowanceWindow {
        window_code: "weekly".into(),
        remaining_percent: amount("50"),
        resets_at: Some(-1),
        reset_state: AllowanceResetState::Known,
        upstream_limited: None,
    };
    assert!(
        AllowanceMetric::available(
            "weekly",
            AllowanceScope::Subscription,
            AllowanceData::Window(Some(invalid_reset))
        )
        .is_err()
    );
}
