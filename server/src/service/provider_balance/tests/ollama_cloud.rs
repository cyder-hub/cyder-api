use super::*;
use cyder_database::{
    provider::AllowanceQueryScope,
    query::{RequestFilters, RequestQueryRepository},
    user::{UserRepository, self_credit::UserSelfCreditRepository},
};
use cyder_domain::provider::balance::*;

const URL: &str = "https://ollama.com/api/balance";
const BOTH: &str =
    r#"{"included":{"balance_usd":72.500000000000000001},"purchased":{"balance_usd":0}}"#;

async fn query(fixture: &Fixture, provider: i64) -> AllowanceItemResult {
    fixture
        .service
        .query_allowances(&fixture.state, AllowanceQueryScope::Provider(provider))
        .await
        .unwrap()
        .items
        .remove(0)
}

#[tokio::test]
async fn ollama_cloud_balance_is_fixed_read_only_and_deduplicates_only_same_secret() {
    let fixture = Fixture::new(
        replies(&[
            ("cloud-secret-a|/api/balance", Reply::json(BOTH)),
            ("cloud-secret-b|/api/balance", Reply::json(BOTH)),
        ]),
        None,
        16,
        Duration::from_secs(5),
    )
    .await;
    let (provider, ids) = fixture
        .seed(
            ChannelType::OllamaCloud,
            &["cloud-secret-a", "cloud-secret-a", "cloud-secret-b"],
            false,
        )
        .await;
    let user = fixture
        .state
        .auth()
        .create_user(crate::service::auth::CreateLoginUser {
            username: "ollama_reader".into(),
            nickname: "Ollama reader".into(),
            currency: None,
            opening_balance_micros: 1_000_000,
        })
        .await
        .unwrap();
    let wallet = async || {
        UserRepository::get(fixture.state.database(), user.user_id)
            .await
            .unwrap()
            .wallet
            .amounts()
    };
    let ledger = async || {
        UserSelfCreditRepository::transactions(
            fixture.state.database(),
            user.user_id,
            i64::MAX,
            None,
            100,
        )
        .await
        .unwrap()
        .items
    };
    let before = wallet().await;
    let entries = ledger().await;
    let submissions = fixture.state.evidence_writer().snapshot().enqueued;
    let result = query(&fixture, provider).await;
    assert_eq!(result.status, AllowanceStatus::Success);
    assert_eq!(result.success_count, 3);
    assert_eq!(result.groups.len(), 4);
    for (pool, value) in [
        ("ollama_cloud.included.USD", "72.500000000000000001"),
        ("ollama_cloud.purchased.USD", "0"),
    ] {
        let selected = result
            .groups
            .iter()
            .filter(|group| group.metric.metric_id == pool)
            .collect::<Vec<_>>();
        assert_eq!(selected.len(), 2);
        assert_eq!(selected[0].credential_ids, ids[..2]);
        assert_eq!(selected[0].aggregation, AllowanceAggregation::Deduplicated);
        assert_eq!(selected[1].credential_ids, ids[2..]);
        assert_eq!(selected[1].aggregation, AllowanceAggregation::Single);
        for group in selected {
            let AllowanceData::Money(Some(balance)) = group.metric.data() else {
                panic!("USD balance")
            };
            assert_eq!(balance.currency.to_string(), "USD");
            assert_eq!(balance.remaining.normalized_string(), value);
        }
    }
    assert_eq!(fixture.call_count(), 2);
    assert!(
        fixture
            .transport
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|url| url.as_str() == URL)
    );
    let serialized = serde_json::to_string(&result).unwrap();
    assert!(!serialized.contains("cloud-secret"));
    assert!(!serialized.contains("untrusted-override"));
    let (proxied, _) = fixture
        .seed(ChannelType::OllamaCloud, &["cloud-secret-a"], true)
        .await;
    let proxy = query(&fixture, proxied).await;
    assert_eq!(
        proxy.keys[0].error.as_ref().unwrap().code,
        AllowanceErrorCode::ProxyNotConfigured
    );
    assert_eq!(fixture.call_count(), 2);
    assert_eq!(wallet().await, before);
    assert_eq!(ledger().await, entries);
    assert_eq!(
        fixture.state.evidence_writer().snapshot().enqueued,
        submissions
    );
    assert_eq!(
        RequestQueryRepository::list_numbered(
            fixture.state.database(),
            RequestFilters::default(),
            i64::MAX,
            1,
            1,
        )
        .await
        .unwrap()
        .total,
        0
    );
    fixture.close().await;
}

#[tokio::test]
async fn ollama_cloud_balance_maps_safe_http_errors_and_preserves_readable_pool() {
    let errors = [
        (StatusCode::UNAUTHORIZED, AllowanceErrorCode::AuthFailed),
        (
            StatusCode::FORBIDDEN,
            AllowanceErrorCode::QueryPermissionDenied,
        ),
        (
            StatusCode::TOO_MANY_REQUESTS,
            AllowanceErrorCode::RateLimited,
        ),
        (
            StatusCode::TEMPORARY_REDIRECT,
            AllowanceErrorCode::UpstreamHttpError,
        ),
        (StatusCode::OK, AllowanceErrorCode::InvalidJson),
    ];
    let mut values: HashMap<_, _> = errors
        .iter()
        .map(|(status, _)| {
            (
                format!("synthetic-{}", status.as_u16()),
                Reply {
                    status: *status,
                    body: b"private balance upstream text".to_vec(),
                    encoding: None,
                },
            )
        })
        .collect();
    values.insert(
        "partial".into(),
        Reply::json(r#"{"included":{"balance_usd":false},"purchased":{"balance_usd":0}}"#),
    );
    values.insert(
        "large".into(),
        Reply {
            status: StatusCode::OK,
            body: vec![b'x'; PROVIDER_BALANCE_BODY_LIMIT_BYTES + 1],
            encoding: None,
        },
    );
    let fixture = Fixture::new(values, None, 16, Duration::from_secs(5)).await;
    let names = errors.map(|(status, _)| format!("synthetic-{}", status.as_u16()));
    let (id, keys) = fixture
        .seed(
            ChannelType::OllamaCloud,
            &names
                .iter()
                .map(String::as_str)
                .chain(["partial", "large"])
                .collect::<Vec<_>>(),
            false,
        )
        .await;
    let item = query(&fixture, id).await;
    assert_eq!(item.status, AllowanceStatus::Partial);
    for ((status, code), key) in errors.into_iter().zip(keys.iter().copied()) {
        let result = item
            .keys
            .iter()
            .find(|result| result.credential_id == key)
            .unwrap();
        assert_eq!(result.status, AllowanceStatus::Failed);
        let error = result.error.as_ref().unwrap();
        assert_eq!(error.code, code);
        assert_eq!(
            error.http_status,
            (!status.is_success()).then_some(status.as_u16())
        );
        assert!(result.metrics.is_empty());
    }
    let partial = item
        .keys
        .iter()
        .find(|key| key.credential_id == keys[errors.len()])
        .unwrap();
    assert_eq!(partial.status, AllowanceStatus::Partial);
    assert_eq!(partial.metrics[0].state(), AllowanceState::Failed);
    assert_eq!(partial.metrics[1].state(), AllowanceState::Available);
    let large = item
        .keys
        .iter()
        .find(|key| key.credential_id == keys[errors.len() + 1])
        .unwrap();
    assert_eq!(
        large.error.as_ref().unwrap().code,
        AllowanceErrorCode::ResponseTooLarge
    );
    assert_eq!(fixture.call_count(), 7);
    let serialized = serde_json::to_string(&item).unwrap();
    assert!(!serialized.contains("private balance upstream text"));
    assert!(!serialized.contains("synthetic-429"));
    fixture.close().await;
}

#[tokio::test]
async fn ollama_cloud_balance_timeout_and_revocation_discard_results() {
    let gate = Arc::new(Notify::new());
    let fixture = Fixture::new(
        replies(&[("revoked", Reply::json(BOTH))]),
        Some(gate.clone()),
        1,
        Duration::from_secs(1),
    )
    .await;
    let (id, keys) = fixture
        .seed(ChannelType::OllamaCloud, &["revoked"], false)
        .await;
    let timed_out = query(&fixture, id).await;
    assert_eq!(
        timed_out.keys[0].error.as_ref().unwrap().code,
        AllowanceErrorCode::Timeout
    );
    assert!(timed_out.groups.is_empty());
    let (app, service) = (fixture.state.clone(), fixture.service.clone());
    let pending = tokio::spawn(async move {
        service
            .query_allowances(&app, AllowanceQueryScope::Provider(id))
            .await
            .unwrap()
    });
    fixture.wait_calls(2).await;
    ProviderCredentialRepository::delete(fixture.state.database(), id, keys[0], 1)
        .await
        .unwrap();
    gate.notify_one();
    let item = pending.await.unwrap().items.remove(0);
    assert_eq!(item.status, AllowanceStatus::Failed);
    assert_eq!(
        item.keys[0].error.as_ref().unwrap().code,
        AllowanceErrorCode::CredentialUnavailable
    );
    assert!(item.groups.is_empty());
    assert_eq!(fixture.service.available_permits(), 1);
    assert_eq!(fixture.call_count(), 2);
    fixture.close().await;
}
