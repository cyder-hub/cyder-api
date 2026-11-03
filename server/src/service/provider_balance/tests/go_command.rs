use super::*;
use cyder_database::provider::AllowanceQueryScope;
use cyder_domain::provider::balance::*;

// Synthetic/redacted values, checked against primary source shapes on 2026-11-02.
// Go: https://github.com/anomalyco/opencode/blob/dev/packages/core/src/usage-limits.ts
// Entitlement tag: packages/console/app/src/routes/zen/go/v1/usage.ts, also issue #49020.
// Command alpha: https://github.com/CommandCodeAI/command-code/issues/1081.
// These fixtures do not prove permissions or remote behavior for a real account.
const GO: &str = r#"{"usage":{"rolling":{"status":"ok","percent":5,"resetsAt":"2026-09-19T19:10:07.880Z"},"weekly":{"status":"rate-limited","percent":46,"resetsAt":"2026-09-21T00:00:00.880Z"},"monthly":{"status":"ok","percent":41,"resetsAt":"2026-10-08T05:27:23.880Z"}}}"#;
const COMMAND: &str = r#"{"credits":{"monthlyCredits":0.0840296077,"purchasedCredits":2,"freeCredits":0,"belowThreshold":false},"windowLimits":{"limited":true,"fiveHour":{"used":3,"cap":10,"exceeded":false,"resetAt":1790100955323},"weekly":{"used":12,"cap":40,"exceeded":false,"resetAt":0}}}"#;

#[tokio::test]
async fn allowance_go_identical_distinct_keys_do_not_merge_or_send_generation_session_or_org() {
    let fixture = Fixture::new(
        replies(&[("go-a", Reply::json(GO)), ("go-b", Reply::json(GO))]),
        None,
        16,
        Duration::from_secs(5),
    )
    .await;
    let (id, _) = fixture
        .seed(ChannelType::OpencodeGo, &["go-a", "go-b"], false)
        .await;
    let result = fixture
        .service
        .query_allowances(&fixture.state, AllowanceQueryScope::Provider(id))
        .await
        .unwrap();
    let item = &result.items[0];
    assert_eq!(item.success_count, 2);
    assert_eq!(item.groups.len(), 6);
    assert!(
        item.groups
            .iter()
            .all(|group| group.aggregation == AllowanceAggregation::Single)
    );
    let value = serde_json::to_value(item).unwrap();
    for (i, expected) in ["95", "54", "59"].into_iter().enumerate() {
        assert_eq!(
            value["keys"][0]["metrics"][i]["data"]["remaining_percent"],
            expected
        );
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
        vec!["https://opencode.ai/zen/go/v1/usage"; 2]
    );
    assert!(
        ProviderRepository::list_summary(fixture.state.database())
            .await
            .unwrap()
            .into_iter()
            .find(|item| item.id == id)
            .unwrap()
            .balance_query_available
    );
    fixture.close().await;
}

#[tokio::test]
async fn allowance_go_exact_entitlement_permission_business_redirect_and_bounded_403_remain_distinct()
 {
    let entitlement = r#"{"type":"error","error":{"type":"EntitlementError","message":"private"}}"#;
    let cases = [
        ("auth", 401, "private", Some(AllowanceErrorCode::AuthFailed)),
        (
            "permission",
            403,
            "private",
            Some(AllowanceErrorCode::QueryPermissionDenied),
        ),
        ("entitlement", 403, entitlement, None),
        (
            "business",
            200,
            entitlement,
            Some(AllowanceErrorCode::UpstreamBusinessError),
        ),
        (
            "html",
            403,
            "<html>private</html>",
            Some(AllowanceErrorCode::QueryPermissionDenied),
        ),
        (
            "redirect",
            307,
            "private",
            Some(AllowanceErrorCode::UpstreamHttpError),
        ),
        (
            "rate",
            429,
            "private",
            Some(AllowanceErrorCode::RateLimited),
        ),
    ];
    let mut values: HashMap<_, _> = cases
        .iter()
        .map(|(key, status, body, _)| {
            (
                (*key).into(),
                Reply {
                    status: StatusCode::from_u16(*status).unwrap(),
                    body: body.as_bytes().to_vec(),
                    encoding: None,
                },
            )
        })
        .collect();
    values.insert(
        "large".into(),
        Reply {
            status: StatusCode::FORBIDDEN,
            body: vec![b'x'; PROVIDER_BALANCE_BODY_LIMIT_BYTES + 1],
            encoding: None,
        },
    );
    let fixture = Fixture::new(values, None, 16, Duration::from_secs(5)).await;
    let mut secrets = cases.iter().map(|(key, _, _, _)| *key).collect::<Vec<_>>();
    secrets.push("large");
    let (id, _) = fixture.seed(ChannelType::OpencodeGo, &secrets, false).await;
    let result = fixture
        .service
        .query_allowances(&fixture.state, AllowanceQueryScope::Provider(id))
        .await
        .unwrap();
    let item = &result.items[0];
    assert_eq!(item.success_count, 1);
    assert_eq!(item.failure_count, 7);
    for (key, (_, _, _, code)) in item.keys.iter().zip(cases) {
        if let Some(code) = code {
            assert_eq!(key.error.as_ref().unwrap().code, code);
        } else {
            assert!(
                key.metrics
                    .iter()
                    .all(|metric| metric.state() == AllowanceState::NotSubscribed)
            );
        }
    }
    assert_eq!(
        item.keys.last().unwrap().error.as_ref().unwrap().code,
        AllowanceErrorCode::ResponseTooLarge
    );
    assert_eq!(fixture.transport.calls.lock().unwrap().len(), 8);
    assert!(!serde_json::to_string(&result).unwrap().contains("private"));
    fixture.close().await;
}

#[tokio::test]
async fn allowance_command_exact_pools_windows_payg_missing_fields_and_small_positive_value() {
    let fixture=Fixture::new(replies(&[
        ("full",Reply::json(COMMAND)),
        ("payg",Reply::json(r#"{"credits":{"monthlyCredits":0,"purchasedCredits":2,"freeCredits":0},"windowLimits":{"limited":false,"fiveHour":{"used":1,"cap":2}}}"#)),
        ("partial",Reply::json(r#"{"credits":{"monthlyCredits":0.0840296077,"purchasedCredits":2},"windowLimits":{"limited":"true"}}"#)),
        ("empty",Reply::json("{}")),
    ]),None,16,Duration::from_secs(5)).await;
    let (id, _) = fixture
        .seed(
            ChannelType::CommandCode,
            &["full", "payg", "partial", "empty"],
            false,
        )
        .await;
    let result = fixture
        .service
        .query_allowances(&fixture.state, AllowanceQueryScope::Provider(id))
        .await
        .unwrap();
    let item = &result.items[0];
    assert_eq!(
        (item.success_count, item.partial_count, item.failure_count),
        (2, 1, 1)
    );
    let value = serde_json::to_value(item).unwrap();
    assert_eq!(
        value["keys"][0]["metrics"][0]["data"]["remaining"],
        "0.0840296077"
    );
    assert_eq!(
        value["keys"][0]["metrics"][3]["data"]["remaining_percent"],
        "70"
    );
    assert_eq!(
        value["keys"][0]["metrics"][3]["data"]["resets_at"],
        1790100955323_i64
    );
    assert!(value["keys"][0]["metrics"][4]["data"]["resets_at"].is_null());
    assert_eq!(item.keys[1].metrics.len(), 3);
    assert_eq!(
        item.keys[2]
            .metrics
            .iter()
            .filter(|metric| metric.data().kind() == AllowanceKind::Points)
            .count(),
        2
    );
    assert_eq!(item.keys[2].metrics[2].state(), AllowanceState::Unknown);
    assert!(
        item.groups
            .iter()
            .all(|group| group.aggregation == AllowanceAggregation::Single)
    );
    let public = serde_json::to_string(&result).unwrap();
    for forbidden in [
        "can_request",
        "is_callable",
        "belowThreshold",
        "2.0840296077",
    ] {
        assert!(!public.contains(forbidden));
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
        vec!["https://api.commandcode.ai/alpha/billing/credits"; 4]
    );
    assert!(
        ProviderRepository::list_summary(fixture.state.database())
            .await
            .unwrap()
            .into_iter()
            .find(|item| item.id == id)
            .unwrap()
            .balance_query_available
    );
    fixture.close().await;
}

#[tokio::test]
async fn allowance_command_failed_fields_and_http_errors_preserve_other_provider_and_key_results() {
    let fixture=Fixture::new(replies(&[
        ("deep",deepseek("1")),
        ("business",Reply::json(r#"{"error":{"message":"private billing error"}}"#)),
        ("forbidden",Reply {status:StatusCode::FORBIDDEN,body:b"private".to_vec(),encoding:None}),
        ("redirect",Reply {status:StatusCode::TEMPORARY_REDIRECT,body:b"private".to_vec(),encoding:None}),
        ("partial",Reply::json(r#"{"credits":{"monthlyCredits":1,"freeCredits":false},"windowLimits":{"limited":true,"fiveHour":{"used":-1,"cap":3},"weekly":{"used":2,"cap":3,"resetAt":0}}}"#)),
    ]),None,16,Duration::from_secs(5)).await;
    let (deep, _) = fixture.seed(ChannelType::Deepseek, &["deep"], false).await;
    let (id, _) = fixture
        .seed(
            ChannelType::CommandCode,
            &["business", "forbidden", "redirect", "partial"],
            false,
        )
        .await;
    let result = fixture
        .service
        .query_allowances(&fixture.state, AllowanceQueryScope::All)
        .await
        .unwrap();
    assert_eq!(
        result
            .items
            .iter()
            .find(|item| item.provider_id == deep)
            .unwrap()
            .status,
        AllowanceStatus::Success
    );
    let item = result
        .items
        .iter()
        .find(|item| item.provider_id == id)
        .unwrap();
    assert_eq!((item.partial_count, item.failure_count), (1, 3));
    assert_eq!(
        item.keys[0].error.as_ref().unwrap().code,
        AllowanceErrorCode::UpstreamBusinessError
    );
    assert_eq!(
        item.keys[1].error.as_ref().unwrap().code,
        AllowanceErrorCode::QueryPermissionDenied
    );
    assert_eq!(item.keys[2].error.as_ref().unwrap().http_status, Some(307));
    assert_eq!(item.keys[3].metrics[0].state(), AllowanceState::Available);
    assert_eq!(item.keys[3].metrics[1].state(), AllowanceState::Failed);
    assert_eq!(item.keys[3].metrics[2].state(), AllowanceState::Failed);
    assert_eq!(
        serde_json::to_value(item).unwrap()["keys"][3]["metrics"][3]["data"]["remaining_percent"],
        "33.333"
    );
    assert_eq!(fixture.transport.calls.lock().unwrap().len(), 5);
    assert!(!serde_json::to_string(&result).unwrap().contains("private"));
    fixture.close().await;
}
