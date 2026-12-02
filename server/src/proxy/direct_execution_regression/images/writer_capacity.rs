use super::*;
use cyder_database::{
    credit_account::WalletRepository, test_support::terminal_read::load_terminal,
};
use std::sync::atomic::{AtomicBool, Ordering};

fn finite_body() -> Value {
    json!({"id":"capacity","object":"chat.completion","created":1,"model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":"answer"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":2,"completion_tokens":3,"total_tokens":5}})
}

const STREAM: &str = concat!(
    "data: {\"id\":\"capacity\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"answer\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"capacity\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":2,\"completion_tokens\":3,\"total_tokens\":5}}\n\n",
    "data: [DONE]\n\n"
);

async fn fixture(name: &str, upstream: &MockUpstream) -> Arc<ImageRouterFixture> {
    let fixture = ImageRouterFixture::new(
        name,
        ChannelType::OpenaiCompatible,
        &upstream.base_url,
        ModelCapabilitySet::from_array([ModelCapability::Conversation]),
    )
    .await;
    let effective_from = chrono::Utc::now().timestamp_millis() + 100;
    let card = fixture
        .app_state
        .admin()
        .rate_card
        .create(CreateRateCardInput {
            name: "capacity per-request charge".into(),
            description: None,
            scene: BillingScene::Conversation,
            currency_code: "USD".into(),
            effective_from,
            schedule_id: None,
            pricing: PricingPayload {
                standard: Some(PriceProfile {
                    tier_mode: TierMode::None,
                    tiers: vec![],
                    base: PriceBand {
                        min_basis_quantity: 0,
                        items: vec![PriceItem {
                            selector: PriceSelector::RequestCount,
                            unit_price: UnitPrice::Flat { amount_picos: 700 },
                            charge_trigger: Some(
                                cyder_domain::cost::rate_card::ChargeTrigger::UpstreamDispatched,
                            ),
                        }],
                    },
                }),
                scheduled: None,
            },
        })
        .await
        .unwrap();
    fixture
        .app_state
        .admin()
        .model
        .update_billing_profile(
            fixture.physical_model_id,
            BillingScene::Conversation,
            UpdateBillingProfileInput {
                expected_revision: 0,
                draft: ModelAccountingProfileDraft {
                    accounting_mode: AccountingMode::WalletAndCost,
                    rate_card_id: Some(card.id),
                },
            },
        )
        .await
        .unwrap();
    let wait_ms = (effective_from - chrono::Utc::now().timestamp_millis()).max(0) as u64;
    tokio::time::sleep(Duration::from_millis(wait_ms + 1)).await;
    fixture.app_state.catalog().clear_cache().await;
    fixture.app_state.catalog().reload().await;
    Arc::new(fixture)
}

async fn wait_for_persistence(fixture: &ImageRouterFixture) {
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture.app_state.evidence_writer().snapshot().in_flight == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("request should reach the held persistence worker");
}

async fn assert_debit(fixture: &ImageRouterFixture, request_id: &str, before: i64) {
    let terminal = load_terminal(fixture.app_state.database(), request_id)
        .await
        .unwrap();
    let debit = terminal
        .cost_debit_picos()
        .expect("metered request has a debit");
    assert!(debit < 0);
    let wallet = WalletRepository::get(fixture.app_state.database(), fixture.downstream_user_id)
        .await
        .unwrap();
    assert_eq!(wallet.amounts().available(), before + debit);
    assert_eq!(fixture.app_state.evidence_writer().snapshot().gap_total, 0);
}

async fn close(fixture: Arc<ImageRouterFixture>, upstream: MockUpstream) {
    upstream.stop().await;
    Arc::try_unwrap(fixture)
        .ok()
        .expect("request owners should be released")
        .close()
        .await;
}

#[tokio::test]
async fn writer_overload_rejects_before_upstream_and_released_capacity_accepts_again() {
    let upstream = MockUpstream::spawn(finite_body()).await;
    let fixture = fixture("writer-pre-dispatch.sqlite", &upstream).await;
    let before = WalletRepository::get(fixture.app_state.database(), fixture.downstream_user_id)
        .await
        .unwrap();
    let mut reservations = Vec::new();
    for _ in 0..fixture
        .app_state
        .evidence_writer()
        .snapshot()
        .queue_capacity
    {
        reservations.push(
            fixture
                .app_state
                .evidence_finalizer()
                .reserve_request()
                .await
                .unwrap(),
        );
    }
    let (response, _) = fixture
        .post_json(
            "/openai/chat/completions",
            json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"hi"}]}),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        upstream.requests().await.is_empty(),
        "overload must not consume upstream"
    );
    assert_eq!(
        WalletRepository::get(fixture.app_state.database(), fixture.downstream_user_id)
            .await
            .unwrap(),
        before
    );
    drop(reservations);
    let (response, id) = fixture
        .post_json(
            "/openai/chat/completions",
            json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"hi"}]}),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    assert!(
        load_terminal(fixture.app_state.database(), &id)
            .await
            .is_ok()
    );
    assert_eq!(upstream.requests().await.len(), 1);
    close(fixture, upstream).await;
}

#[tokio::test]
async fn nonstream_success_waits_for_commit_and_posts_exactly_one_debit() {
    let upstream = MockUpstream::spawn(finite_body()).await;
    let fixture = fixture("writer-finite-commit.sqlite", &upstream).await;
    let before = WalletRepository::get(fixture.app_state.database(), fixture.downstream_user_id)
        .await
        .unwrap()
        .amounts()
        .available();
    let gate = fixture
        .app_state
        .evidence_writer()
        .hold_persistence_for_test();
    let owner = fixture.clone();
    let request = tokio::spawn(async move {
        owner
            .post_json(
                "/openai/chat/completions",
                json!({"model":owner.requested_model,"messages":[{"role":"user","content":"hi"}]}),
            )
            .await
    });
    wait_for_persistence(&fixture).await;
    assert!(
        !request.is_finished(),
        "HTTP success must wait for the database"
    );
    assert_eq!(
        WalletRepository::get(fixture.app_state.database(), fixture.downstream_user_id)
            .await
            .unwrap()
            .amounts()
            .available(),
        before
    );
    gate.add_permits(1);
    let (response, id) = request.await.unwrap();
    assert_eq!(consume(response).await.0, StatusCode::OK);
    assert_debit(&fixture, &id, before).await;
    close(fixture, upstream).await;
}

#[tokio::test]
async fn failed_nonstream_commit_returns_unavailable_and_closes_future_dispatch() {
    use crate::proxy::cancellation::{DispatchPermissionTestHook, ProxyCancellationContext};
    let upstream = MockUpstream::spawn(finite_body()).await;
    let fixture = fixture("writer-finite-failed.sqlite", &upstream).await;
    let gate = fixture
        .app_state
        .evidence_writer()
        .hold_persistence_for_test();
    let hook = DispatchPermissionTestHook::default();
    let mut reserved_request = Request::builder()
        .method(Method::POST)
        .uri("/openai/chat/completions")
        .header(CONTENT_TYPE, "application/json")
        .header(
            "authorization",
            format!("Bearer {}", fixture.downstream_key),
        )
        .body(Body::from(
            json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"hi"}]})
                .to_string(),
        ))
        .unwrap();
    reserved_request
        .extensions_mut()
        .insert(ProxyCancellationContext::new().with_dispatch_permission_test_hook(hook.clone()));
    reserved_request.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:31003".parse::<SocketAddr>().unwrap(),
    ));
    let router = create_proxy_router_for_app_state(
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        &fixture.app_state,
    )
    .with_state(fixture.app_state.clone());
    let reserved = tokio::spawn(async move { router.oneshot(reserved_request).await.unwrap() });
    hook.wait_until_reached().await;
    let owner = fixture.clone();
    let request = tokio::spawn(async move {
        owner
            .post_json(
                "/openai/chat/completions",
                json!({"model":owner.requested_model,"messages":[{"role":"user","content":"hi"}]}),
            )
            .await
    });
    wait_for_persistence(&fixture).await;
    fixture.database.execute_transactional_fixture_batch("CREATE TRIGGER capacity_commit_failure BEFORE INSERT ON request_record_data BEGIN SELECT RAISE(ABORT,'synthetic terminal failure'); END;").await.unwrap();
    gate.add_permits(1);
    let (response, _) = request.await.unwrap();
    assert_eq!(consume(response).await.0, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!fixture.app_state.evidence_writer().can_dispatch());
    fixture
        .database
        .execute_transactional_fixture_batch("DROP TRIGGER capacity_commit_failure")
        .await
        .unwrap();
    hook.release();
    assert_eq!(
        consume(reserved.await.unwrap()).await.0,
        StatusCode::SERVICE_UNAVAILABLE,
        "an earlier reservation must recheck Writer health before consuming upstream"
    );
    let (response, _) = fixture
        .post_json(
            "/openai/chat/completions",
            json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"hi"}]}),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(upstream.requests().await.len(), 1);
    close(fixture, upstream).await;
}

#[tokio::test]
async fn cancelled_commit_waiter_leaves_owned_terminal_and_one_debit() {
    let upstream = MockUpstream::spawn(finite_body()).await;
    let fixture = fixture("writer-cancelled-waiter.sqlite", &upstream).await;
    let before = WalletRepository::get(fixture.app_state.database(), fixture.downstream_user_id)
        .await
        .unwrap()
        .amounts()
        .available();
    let gate = fixture
        .app_state
        .evidence_writer()
        .hold_persistence_for_test();
    let owner = fixture.clone();
    let request = tokio::spawn(async move {
        owner
            .post_json(
                "/openai/chat/completions",
                json!({"model":owner.requested_model,"messages":[{"role":"user","content":"hi"}]}),
            )
            .await
    });
    wait_for_persistence(&fixture).await;
    request.abort();
    let _ = request.await;
    gate.add_permits(1);
    fixture.app_state.flush_request_records().await;
    let ids = cyder_database::test_support::fresh::rows(
        &fixture.database,
        "SELECT request_id AS value FROM request_record",
    );
    assert_eq!(ids.len(), 1);
    assert_debit(&fixture, &ids[0], before).await;
    close(fixture, upstream).await;
}

async fn stream_commit(protocol: &str, fail: bool) {
    let upstream =
        MockUpstream::spawn_raw("text/event-stream", Bytes::from_static(STREAM.as_bytes())).await;
    let fixture = fixture(
        &format!("writer-stream-{protocol}-{fail}.sqlite"),
        &upstream,
    )
    .await;
    let before = WalletRepository::get(fixture.app_state.database(), fixture.downstream_user_id)
        .await
        .unwrap()
        .amounts()
        .available();
    let gate = fixture
        .app_state
        .evidence_writer()
        .hold_persistence_for_test();
    let (response, id) = match protocol {
        "openai" => fixture.post_json("/openai/chat/completions", json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"hi"}],"stream":true})).await,
        "responses" => fixture.post_json("/openai/responses", json!({"model":fixture.requested_model,"input":"hi","stream":true})).await,
        "anthropic" => fixture.post_json("/anthropic/messages", json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"hi"}],"max_tokens":32,"stream":true})).await,
        "gemini" => fixture.post_gemini_json(&format!("/gemini/models/{}:streamGenerateContent?alt=sse", fixture.requested_model), json!({"contents":[{"role":"user","parts":[{"text":"hi"}]}]})).await,
        _ => unreachable!(),
    };
    assert_eq!(response.status(), StatusCode::OK);
    let first_chunk = Arc::new(AtomicBool::new(false));
    let observed = first_chunk.clone();
    let reader = tokio::spawn(async move {
        let mut stream = response.into_body().into_data_stream();
        let mut bytes = Vec::new();
        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(chunk) => {
                    observed.store(true, Ordering::Release);
                    bytes.extend_from_slice(&chunk);
                }
                Err(_) => return (bytes, false),
            }
        }
        (bytes, true)
    });
    wait_for_persistence(&fixture).await;
    assert!(
        first_chunk.load(Ordering::Acquire),
        "content should stream before the terminal commit"
    );
    assert!(
        !reader.is_finished(),
        "final success/EOF must wait for commit"
    );
    if fail {
        fixture.database.execute_transactional_fixture_batch("CREATE TRIGGER capacity_commit_failure BEFORE INSERT ON request_record_data BEGIN SELECT RAISE(ABORT,'synthetic terminal failure'); END;").await.unwrap();
    }
    gate.add_permits(1);
    let (body, success) = reader.await.unwrap();
    assert_eq!(success, !fail);
    let body = String::from_utf8(body).unwrap();
    let marker = match protocol {
        "openai" => "[DONE]",
        "responses" => "response.completed",
        "anthropic" => "message_stop",
        "gemini" => "finishReason",
        _ => unreachable!(),
    };
    assert_eq!(body.contains(marker), !fail, "{body}");
    if !fail {
        assert_debit(&fixture, &id, before).await;
    }
    close(fixture, upstream).await;
}

#[tokio::test]
async fn four_protocol_stream_success_waits_for_committed_terminal_and_debit() {
    for protocol in ["openai", "responses", "anthropic", "gemini"] {
        stream_commit(protocol, false).await;
    }
}

#[tokio::test]
async fn failed_stream_commit_withholds_success_marker_and_returns_body_error() {
    stream_commit("openai", true).await;
}
