use super::*;
use crate::proxy::error::ProxyErrorCodeExt;
use cyder_database::TestDatabase;
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    sensitive_content::{ExactRuleDraft, PolicyDraft, Replacement, RuleAction},
};
use serde_json::json;
use std::{sync::Condvar, time::Duration};
use tokio::time::Instant;

struct Fixture {
    db: TestDatabase,
    service: Arc<SensitiveContentService>,
    user: i64,
}
impl Fixture {
    async fn new(name: &str) -> Self {
        let db = TestDatabase::new_sqlite_default(name).await;
        drop(cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(
            db.database_url(),Duration::from_secs(5),db.runtime().id_generator().as_ref(),AccountCurrency::Usd).unwrap());
        let now = chrono::Utc::now();
        let user=cyder_database::user_auth::UserAuthRepository::create_user(&db.runtime(),cyder_database::user_auth::CreateAuthenticatedUserInput {
            username:"sensitive_runtime_user".into(),nickname:"Synthetic".into(),currency:AccountCurrency::Usd,
            opening_balance:ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier:"$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),
            credential_epoch:uuid::Uuid::new_v4().to_string(),now_ms:now.timestamp_millis(),
        }).await.unwrap().user_id;
        let config = serde_yaml::from_str(
            "encryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
        )
        .unwrap();
        let service = Arc::new(SensitiveContentService::new(
            db.runtime(),
            Arc::new(
                crate::service::secret_encryption::SecretEncryptionService::from_config(&config),
            ),
        ));
        Self { db, service, user }
    }
    fn context(&self, provider: i64) -> Arc<RequestSensitiveContent> {
        RequestSensitiveContent::new(
            RequestRecordId::parse(uuid::Uuid::new_v4().to_string()).unwrap(),
            self.user,
            provider,
        )
    }
    async fn finish(self) {
        assert!(
            self.service
                .close_and_drain_until(Instant::now() + Duration::from_secs(5))
                .await
        );
        self.db.runtime().close_and_drain().await;
    }
}
fn rule(original: &str, target: &str, action: RuleAction) -> ExactRuleDraft {
    ExactRuleDraft {
        id: None,
        enabled: true,
        action,
        original: original.into(),
        replacement: Replacement::Custom {
            text: target.into(),
        },
    }
}
fn draft(rules: Vec<ExactRuleDraft>) -> PolicyDraft {
    PolicyDraft {
        exact_rules: rules,
        ..PolicyDraft::default()
    }
}
fn openai_request_contract() -> ChannelApiIdentity {
    ChannelApiIdentity {
        channel_type: cyder_domain::channel::ChannelType::OpenaiCompatible,
        api_id: cyder_domain::channel::ChannelApiId::ChatCompletions,
    }
}
fn body(text: &str) -> Value {
    json!({"model":"synthetic-model","messages":[{"role":"user","content":text}]})
}

#[tokio::test]
async fn sensitive_content_request_freezes_revision_and_only_retains_used_mappings() {
    let f = Fixture::new("sensitive-request-freeze.sqlite").await;
    f.service
        .save(
            f.user,
            0,
            draft(vec![
                rule("old-synthetic-secret", "OLD_TARGET", RuleAction::Replace),
                rule(
                    "unused-synthetic-secret",
                    "UNUSED_TARGET",
                    RuleAction::Replace,
                ),
            ]),
        )
        .await
        .unwrap();
    let ctx = f.context(17);
    let cancel = ProxyCancellationContext::new();
    ctx.freeze(&f.service, &cancel).await.unwrap();
    f.service
        .save(
            f.user,
            1,
            draft(vec![rule(
                "new-synthetic-secret",
                "NEW_TARGET",
                RuleAction::Replace,
            )]),
        )
        .await
        .unwrap();
    let bytes = ctx
        .protect_body(
            &f.service,
            body("old-synthetic-secret new-synthetic-secret"),
            openai_request_contract(),
            DownstreamProtocol::Openai,
            4096,
            &cancel,
        )
        .await
        .unwrap();
    let actual: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        actual["messages"][0]["content"],
        "OLD_TARGET new-synthetic-secret"
    );
    let (map, mode) = ctx.restoration().unwrap().unwrap();
    assert_eq!(mode, JsonOutputMode::Plain);
    assert_eq!(map.len(), 1);
    assert_eq!(
        map.restore("OLD_TARGET UNUSED_TARGET NEW_TARGET", 4096, || false)
            .unwrap()
            .text
            .unwrap()
            .expose(),
        "old-synthetic-secret UNUSED_TARGET NEW_TARGET"
    );
    let evaluation = ctx.evaluation.snapshot().unwrap().clone();
    assert_eq!(evaluation.policy_revision, Some(1));
    assert_eq!(evaluation.status, EvaluationStatus::Evaluated);
    assert_eq!((evaluation.replacements, evaluation.mappings), (1, 1));
    assert!(!format!("{ctx:?}").contains("synthetic-secret"));
    ctx.release();
    assert!(ctx.restoration().unwrap().is_none());
    f.finish().await;
}

#[tokio::test]
async fn sensitive_content_request_failures_are_closed_and_release_secret_state() {
    let f = Fixture::new("sensitive-request-failure.sqlite").await;
    let cases = [
        (
            vec![rule(
                "synthetic-block-secret",
                "BLOCK_TARGET",
                RuleAction::Block,
            )],
            "synthetic-block-secret".into(),
            4096,
            ProxyErrorCode::SensitiveContentBlocked,
        ),
        (
            vec![
                rule("crossing-secret-abc", "LEFT_TARGET", RuleAction::Replace),
                rule("secret-abc-tail", "RIGHT_TARGET", RuleAction::Replace),
            ],
            "crossing-secret-abc-tail".into(),
            4096,
            ProxyErrorCode::SensitiveContentRuleConflict,
        ),
        (
            vec![
                rule("first-synthetic-secret", "SAME_TARGET", RuleAction::Replace),
                rule(
                    "second-synthetic-secret",
                    "SAME_TARGET",
                    RuleAction::Replace,
                ),
            ],
            "first-synthetic-secret second-synthetic-secret".into(),
            4096,
            ProxyErrorCode::SensitiveContentReplacementCollision,
        ),
        (
            vec![rule(
                "expansion-secret",
                &"X".repeat(256),
                RuleAction::Replace,
            )],
            "expansion-secret".repeat(10),
            512,
            ProxyErrorCode::SensitiveContentLimitExceeded,
        ),
        (
            vec![rule(
                "synthetic-count-secret",
                "TARGET_VALUE",
                RuleAction::Replace,
            )],
            "synthetic-count-secret ".repeat(65_537),
            2_000_000,
            ProxyErrorCode::SensitiveContentLimitExceeded,
        ),
    ];
    for (i, (rules, text, limit, code)) in cases.into_iter().enumerate() {
        f.service
            .save(f.user, i as i64, draft(rules))
            .await
            .unwrap();
        let ctx = f.context(17);
        let cancel = ProxyCancellationContext::new();
        ctx.freeze(&f.service, &cancel).await.unwrap();
        let error = ctx
            .protect_body(
                &f.service,
                body(&text),
                openai_request_contract(),
                DownstreamProtocol::Openai,
                limit,
                &cancel,
            )
            .await
            .unwrap_err();
        assert_eq!(error.code(), code);
        assert_eq!(code.status_code(), axum::http::StatusCode::BAD_REQUEST);
        assert!(ctx.restoration().unwrap().is_none());
        assert!(ctx.state.lock().unwrap().snapshot.is_none());
        let evaluation = ctx.evaluation.snapshot().unwrap();
        assert!(matches!(
            evaluation.status,
            EvaluationStatus::Blocked | EvaluationStatus::Failed
        ));
        assert!(evaluation.failure_reason.is_some());
        cyder_domain::sensitive_content::SensitiveContentSummaryV1::try_new(evaluation.clone())
            .unwrap();
    }
    f.finish().await;
}

#[tokio::test]
async fn sensitive_content_request_cancellation_releases_snapshot_and_maps() {
    let f = Fixture::new("sensitive-request-cancel.sqlite").await;
    f.service
        .save(
            f.user,
            0,
            draft(vec![rule(
                "synthetic-cancel-secret",
                "TARGET_VALUE",
                RuleAction::Replace,
            )]),
        )
        .await
        .unwrap();
    let ctx = f.context(17);
    let cancel = ProxyCancellationContext::new();
    ctx.freeze(&f.service, &cancel).await.unwrap();
    cancel.cancel_now("synthetic disconnect");
    assert_eq!(
        ctx.protect_body(
            &f.service,
            body("synthetic-cancel-secret"),
            openai_request_contract(),
            DownstreamProtocol::Openai,
            4096,
            &cancel
        )
        .await
        .unwrap_err()
        .code(),
        ProxyErrorCode::ClientCancelledError
    );
    assert_eq!(
        ctx.evaluation.snapshot().unwrap().status,
        EvaluationStatus::Cancelled
    );
    assert!(ctx.state.lock().unwrap().snapshot.is_none());
    assert!(ctx.restoration().unwrap().is_none());
    f.finish().await;
}

#[tokio::test]
async fn sensitive_content_request_bad_ciphertext_is_unavailable_instead_of_empty() {
    let f = Fixture::new("sensitive-request-unavailable.sqlite").await;
    f.service
        .save(
            f.user,
            0,
            draft(vec![rule(
                "synthetic-corruption-secret",
                "TARGET_VALUE",
                RuleAction::Replace,
            )]),
        )
        .await
        .unwrap();
    f.db.execute_batch("UPDATE user_sensitive_content_policy SET ciphertext=zeroblob(32);")
        .await
        .unwrap();
    let config = serde_yaml::from_str(
        "encryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
    )
    .unwrap();
    let uncached = SensitiveContentService::new(
        f.db.runtime(),
        Arc::new(crate::service::secret_encryption::SecretEncryptionService::from_config(&config)),
    );
    let ctx = f.context(17);
    assert_eq!(
        ctx.freeze(&uncached, &ProxyCancellationContext::new())
            .await
            .unwrap_err()
            .code(),
        ProxyErrorCode::SensitiveContentPolicyUnavailable
    );
    let evaluation = ctx.evaluation.snapshot().unwrap();
    assert_eq!(evaluation.status, EvaluationStatus::Failed);
    assert_eq!(
        evaluation.failure_reason,
        Some(FailureReason::PolicyUnavailable)
    );
    assert_eq!(evaluation.policy_revision, None);
    drop(evaluation);
    assert!(
        uncached
            .close_and_drain_until(Instant::now() + Duration::from_secs(5))
            .await
    );
    f.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sensitive_content_request_disabled_and_excluded_bypass_busy_cpu_pool() {
    let f = Fixture::new("sensitive-request-busy.sqlite").await;
    let mut policy = draft(vec![rule(
        "synthetic-busy-secret",
        "TARGET_VALUE",
        RuleAction::Replace,
    )]);
    policy.excluded_provider_ids = vec![17];
    f.service.save(f.user, 0, policy).await.unwrap();
    let cancel = ProxyCancellationContext::new();
    let excluded = f.context(17);
    excluded.freeze(&f.service, &cancel).await.unwrap();
    let active = f.context(18);
    active.freeze(&f.service, &cancel).await.unwrap();
    let mut disabled_policy = f
        .service
        .get_snapshot(f.user)
        .await
        .unwrap()
        .compiled
        .policy()
        .draft();
    disabled_policy.exact_rules[0].enabled = false;
    f.service.save(f.user, 1, disabled_policy).await.unwrap();
    let disabled = f.context(18);
    disabled.freeze(&f.service, &cancel).await.unwrap();
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (entered_tx, mut entered_rx) = tokio::sync::mpsc::unbounded_channel();
    let mut jobs = Vec::new();
    for _ in 0..4 {
        let service = Arc::clone(&f.service);
        let gate = Arc::clone(&gate);
        let tx = entered_tx.clone();
        jobs.push(tokio::spawn(async move {
            service
                .run_cpu(move |_| {
                    tx.send(()).unwrap();
                    let (lock, ready) = &*gate;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = ready.wait(released).unwrap();
                    }
                    Ok(())
                })
                .await
        }));
    }
    for _ in 0..4 {
        tokio::time::timeout(Duration::from_secs(5), entered_rx.recv())
            .await
            .unwrap()
            .unwrap();
    }
    let result = active
        .protect_body(
            &f.service,
            body("synthetic-busy-secret"),
            openai_request_contract(),
            DownstreamProtocol::Openai,
            4096,
            &cancel,
        )
        .await;
    // Release blocking jobs even if a later contract assertion fails.
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    for job in jobs {
        job.await.unwrap().unwrap();
    }
    assert_eq!(
        result.unwrap_err().code(),
        ProxyErrorCode::SensitiveContentBusy
    );
    // Occupy the pool again while testing bypass, to prove no job is admitted.
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut jobs = Vec::new();
    for _ in 0..4 {
        let svc = Arc::clone(&f.service);
        let gate = Arc::clone(&gate);
        let tx = tx.clone();
        jobs.push(tokio::spawn(async move {
            svc.run_cpu(move |_| {
                tx.send(()).unwrap();
                let mut released = gate.0.lock().unwrap();
                while !*released {
                    released = gate.1.wait(released).unwrap();
                }
                Ok(())
            })
            .await
        }));
    }
    for _ in 0..4 {
        tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
    }
    let expected = serde_json::to_vec(&body("synthetic-busy-secret")).unwrap();
    let excluded_result = excluded
        .protect_body(
            &f.service,
            body("synthetic-busy-secret"),
            openai_request_contract(),
            DownstreamProtocol::Openai,
            1,
            &cancel,
        )
        .await;
    let disabled_result = disabled
        .protect_body(
            &f.service,
            body("synthetic-busy-secret"),
            openai_request_contract(),
            DownstreamProtocol::Openai,
            1,
            &cancel,
        )
        .await;
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    for job in jobs {
        job.await.unwrap().unwrap();
    }
    assert_eq!(excluded_result.unwrap().as_ref(), expected);
    assert_eq!(disabled_result.unwrap().as_ref(), expected);
    assert_eq!(
        excluded.evaluation.snapshot().unwrap().status,
        EvaluationStatus::ProviderExcluded
    );
    assert_eq!(
        disabled.evaluation.snapshot().unwrap().status,
        EvaluationStatus::Disabled
    );
    assert!(active.restoration().unwrap().is_none());
    f.finish().await;
}

#[test]
fn sensitive_content_request_serialization_counts_json_escapes_before_allocation() {
    let value = json!({"text":"\"".repeat(128)});
    assert!(matches!(
        serialize_bounded(&value, 200, &|| false),
        Err(ProcessingError::LimitExceeded(_))
    ));
    assert_eq!(
        serialize_bounded(&value, 512, &|| false).unwrap().len(),
        267
    );
    assert_eq!(
        serialize_bounded(&value, 512, &|| true).unwrap_err(),
        ProcessingError::Cancelled
    );
}

#[tokio::test]
async fn sensitive_content_request_final_json_mode_and_invalid_tool_arguments() {
    let f = Fixture::new("sensitive-request-final-json.sqlite").await;
    f.service
        .save(
            f.user,
            0,
            draft(vec![rule(
                "synthetic-json-secret",
                "JSON_TARGET",
                RuleAction::Replace,
            )]),
        )
        .await
        .unwrap();
    let cancel = ProxyCancellationContext::new();
    let ctx = f.context(17);
    ctx.freeze(&f.service, &cancel).await.unwrap();
    let mut value = body("synthetic-json-secret");
    value["response_format"] = json!({"type":"json_object"});
    ctx.protect_body(
        &f.service,
        value,
        openai_request_contract(),
        DownstreamProtocol::Openai,
        4096,
        &cancel,
    )
    .await
    .unwrap();
    assert_eq!(
        ctx.restoration().unwrap().unwrap().1,
        JsonOutputMode::DeclaredJson
    );
    let ctx = f.context(17);
    ctx.freeze(&f.service, &cancel).await.unwrap();
    let value = json!({"model":"synthetic-model","messages":[{"role":"assistant","tool_calls":[{"id":"synthetic-tool-id","type":"function","function":{"name":"synthetic_tool","arguments":"{invalid-json"}}]}]});
    assert_eq!(
        ctx.protect_body(
            &f.service,
            value,
            openai_request_contract(),
            DownstreamProtocol::Openai,
            4096,
            &cancel
        )
        .await
        .unwrap_err()
        .code(),
        ProxyErrorCode::InvalidRequestError
    );
    assert!(ctx.restoration().unwrap().is_none());
    assert!(ctx.state.lock().unwrap().snapshot.is_none());
    cyder_domain::sensitive_content::SensitiveContentSummaryV1::try_new(
        ctx.evaluation.snapshot().unwrap().clone(),
    )
    .unwrap();
    // Local CPU/service failures use a fixed 500 contract and closed summary.
    assert_eq!(
        ctx.service_failure(SensitiveContentError::ProcessingFailed, &cancel)
            .code(),
        ProxyErrorCode::SensitiveContentProcessingFailed
    );
    assert_eq!(
        ctx.evaluation.snapshot().unwrap().failure_reason,
        Some(FailureReason::ProcessingFailed)
    );
    f.finish().await;
}

#[tokio::test]
async fn sensitive_content_response_non_stream_uses_frozen_map_once_and_releases_retired_policy() {
    use cyder_domain::enums::DownstreamProtocol;
    let f = Fixture::new("sensitive-response-frozen.sqlite").await;
    f.service
        .save(
            f.user,
            0,
            draft(vec![rule(
                "synthetic-response-secret",
                "TARGET_VALUE",
                RuleAction::Replace,
            )]),
        )
        .await
        .unwrap();
    let ctx = f.context(17);
    let cancel = ProxyCancellationContext::new();
    ctx.freeze(&f.service, &cancel).await.unwrap();
    let snapshot = Arc::downgrade(ctx.state.lock().unwrap().snapshot.as_ref().unwrap());
    ctx.protect_body(
        &f.service,
        body("synthetic-response-secret"),
        openai_request_contract(),
        DownstreamProtocol::Openai,
        4096,
        &cancel,
    )
    .await
    .unwrap();
    let map = Arc::downgrade(&ctx.restoration().unwrap().unwrap().0);
    f.service
        .save(
            f.user,
            1,
            draft(vec![rule(
                "new-response-secret",
                "NEW_TARGET",
                RuleAction::Replace,
            )]),
        )
        .await
        .unwrap();
    let raw = Bytes::from_static(
        br#" {"id":"TARGET_VALUE","choices":[{"message":{"content":"TARGET_VALUE"}}]} "#,
    );
    let restored = ctx
        .restore_body(
            &f.service,
            raw.clone(),
            DownstreamProtocol::Openai,
            4096,
            &cancel,
            ResponseVisibility::NotVisible,
        )
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&restored).unwrap()["choices"][0]["message"]["content"],
        "synthetic-response-secret"
    );
    assert_eq!(ctx.evaluation.snapshot().unwrap().restorations, 1);
    assert_eq!(ctx.evaluation.snapshot().unwrap().policy_revision, Some(1));
    assert!(snapshot.upgrade().is_none());
    assert!(map.upgrade().is_none());
    assert_eq!(
        ctx.restore_body(
            &f.service,
            raw,
            DownstreamProtocol::Openai,
            4096,
            &cancel,
            ResponseVisibility::NotVisible
        )
        .await
        .unwrap_err()
        .code(),
        ProxyErrorCode::SensitiveContentProcessingFailed
    );
    f.finish().await;
}

fn openai_delta(text: &str, finish: bool) -> cyder_transform::SseEvent {
    cyder_transform::SseEvent { data:json!({"id":"synthetic-stream-id","model":"synthetic-model","choices":[{"index":0,"delta":{"content":text},"finish_reason":if finish {Some("stop")} else {None}}]}).to_string(),..Default::default() }
}

#[tokio::test]
async fn sensitive_content_response_busy_and_gateway_cancel_release_owned_state() {
    use cyder_domain::enums::DownstreamProtocol;
    let f = Fixture::new("sensitive-response-busy-shutdown.sqlite").await;
    f.service
        .save(
            f.user,
            0,
            draft(vec![rule(
                "synthetic-response-secret",
                "TARGET_VALUE",
                RuleAction::Replace,
            )]),
        )
        .await
        .unwrap();
    for busy in [true, false] {
        let request_cancel = crate::service::lifecycle::RequestCancellation::new();
        let cancel = ProxyCancellationContext::from_request_cancellation(request_cancel.clone());
        let ctx = f.context(17);
        ctx.freeze(&f.service, &cancel).await.unwrap();
        ctx.protect_body(
            &f.service,
            body("synthetic-response-secret"),
            openai_request_contract(),
            DownstreamProtocol::Openai,
            4096,
            &cancel,
        )
        .await
        .unwrap();
        let map = Arc::downgrade(&ctx.restoration().unwrap().unwrap().0);
        let mut stream = SensitiveContentStreamRestoration::new(
            Arc::clone(&ctx),
            DownstreamProtocol::Openai,
            &crate::config::SseResponseConfig::default(),
        )
        .unwrap();
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut jobs = Vec::new();
        if busy {
            for _ in 0..4 {
                let service = Arc::clone(&f.service);
                let gate = Arc::clone(&gate);
                let tx = tx.clone();
                jobs.push(tokio::spawn(async move {
                    service
                        .run_cpu(move |_| {
                            tx.send(()).unwrap();
                            let mut done = gate.0.lock().unwrap();
                            while !*done {
                                done = gate.1.wait(done).unwrap();
                            }
                            Ok(())
                        })
                        .await
                }));
            }
            for _ in 0..4 {
                tokio::time::timeout(Duration::from_secs(5), rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
            }
        } else {
            assert!(request_cancel.cancel_gateway());
        }
        let result = stream
            .process(
                &f.service,
                vec![openai_delta("TARGET_VALUE", false)],
                false,
                &cancel,
                ResponseVisibility::BodyStarted,
            )
            .await;
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        for job in jobs {
            job.await.unwrap().unwrap();
        }
        assert_eq!(
            result.unwrap_err().code(),
            if busy {
                ProxyErrorCode::SensitiveContentBusy
            } else {
                ProxyErrorCode::GatewayShutdownError
            }
        );
        assert!(map.upgrade().is_none());
        assert!(ctx.state.lock().unwrap().snapshot.is_none());
        assert!(
            stream
                .process(
                    &f.service,
                    vec![openai_delta("TARGET_VALUE", false)],
                    false,
                    &ProxyCancellationContext::new(),
                    ResponseVisibility::BodyStarted
                )
                .await
                .is_err()
        );
        cyder_domain::sensitive_content::SensitiveContentSummaryV1::try_new(
            ctx.evaluation.snapshot().unwrap().clone(),
        )
        .unwrap();
    }
    f.finish().await;
}
#[tokio::test]
async fn sensitive_content_response_stream_cross_events_freezes_map_and_closed_state_never_bypasses()
 {
    use cyder_domain::enums::DownstreamProtocol;
    let f = Fixture::new("sensitive-response-stream.sqlite").await;
    f.service
        .save(
            f.user,
            0,
            draft(vec![rule(
                "synthetic-stream-secret",
                "TARGET_VALUE",
                RuleAction::Replace,
            )]),
        )
        .await
        .unwrap();
    let ctx = f.context(17);
    let cancel = ProxyCancellationContext::new();
    ctx.freeze(&f.service, &cancel).await.unwrap();
    ctx.protect_body(
        &f.service,
        body("synthetic-stream-secret"),
        openai_request_contract(),
        DownstreamProtocol::Openai,
        4096,
        &cancel,
    )
    .await
    .unwrap();
    let map = Arc::downgrade(&ctx.restoration().unwrap().unwrap().0);
    let mut stream = SensitiveContentStreamRestoration::new(
        Arc::clone(&ctx),
        DownstreamProtocol::Openai,
        &crate::config::SseResponseConfig::default(),
    )
    .unwrap();
    let first = stream
        .process(
            &f.service,
            vec![openai_delta("TARGET_", false)],
            false,
            &cancel,
            ResponseVisibility::HeadersCommitted,
        )
        .await
        .unwrap();
    assert!(!first.0.iter().any(|event| event.data.contains("TARGET_")));
    f.service
        .save(
            f.user,
            1,
            draft(vec![rule(
                "new-stream-secret",
                "NEW_TARGET",
                RuleAction::Replace,
            )]),
        )
        .await
        .unwrap();
    let second = stream
        .process(
            &f.service,
            vec![openai_delta("VALUE", true)],
            false,
            &cancel,
            ResponseVisibility::BodyStarted,
        )
        .await
        .unwrap();
    let mut text = String::new();
    for event in second {
        let value: Value = serde_json::from_str(&event.data).unwrap();
        text.push_str(
            value["choices"][0]["delta"]["content"]
                .as_str()
                .unwrap_or(""),
        );
    }
    assert_eq!(text, "synthetic-stream-secret");
    assert_eq!(ctx.evaluation.snapshot().unwrap().restorations, 1);
    assert!(map.upgrade().is_some());
    stream.close();
    assert!(map.upgrade().is_none());
    assert!(
        stream
            .process(
                &f.service,
                vec![openai_delta("TARGET_VALUE", false)],
                false,
                &cancel,
                ResponseVisibility::BodyStarted
            )
            .await
            .is_err()
    );
    cyder_domain::sensitive_content::SensitiveContentSummaryV1::try_new(
        ctx.evaluation.snapshot().unwrap().clone(),
    )
    .unwrap();
    f.finish().await;
}

#[tokio::test]
async fn sensitive_content_response_failure_preserves_input_counts_and_cancellation_releases_stream_map()
 {
    use cyder_domain::enums::DownstreamProtocol;
    let f = Fixture::new("sensitive-response-failure.sqlite").await;
    f.service
        .save(
            f.user,
            0,
            draft(vec![rule(
                &"\"".repeat(128),
                "TARGET_VALUE",
                RuleAction::Replace,
            )]),
        )
        .await
        .unwrap();
    let ctx = f.context(17);
    let cancel = ProxyCancellationContext::new();
    ctx.freeze(&f.service, &cancel).await.unwrap();
    ctx.protect_body(
        &f.service,
        body(&"\"".repeat(128)),
        openai_request_contract(),
        DownstreamProtocol::Openai,
        4096,
        &cancel,
    )
    .await
    .unwrap();
    let raw = Bytes::from(
        serde_json::to_vec(&json!({"choices":[{"message":{"content":"TARGET_VALUE".repeat(4)}}]}))
            .unwrap(),
    );
    assert_eq!(
        ctx.restore_body(
            &f.service,
            raw,
            DownstreamProtocol::Openai,
            256,
            &cancel,
            ResponseVisibility::NotVisible
        )
        .await
        .unwrap_err()
        .code(),
        ProxyErrorCode::SensitiveContentLimitExceeded
    );
    let evaluation = ctx.evaluation.snapshot().unwrap().clone();
    assert_eq!(
        (
            evaluation.candidates,
            evaluation.replacements,
            evaluation.mappings
        ),
        (1, 1, 1)
    );
    assert_eq!(evaluation.status, EvaluationStatus::Failed);
    assert_eq!(
        evaluation.failure_reason,
        Some(FailureReason::LimitExceeded)
    );
    cyder_domain::sensitive_content::SensitiveContentSummaryV1::try_new(evaluation).unwrap();
    let ctx = f.context(17);
    let cancel = ProxyCancellationContext::new();
    ctx.freeze(&f.service, &cancel).await.unwrap();
    ctx.protect_body(
        &f.service,
        body(&"\"".repeat(128)),
        openai_request_contract(),
        DownstreamProtocol::Openai,
        4096,
        &cancel,
    )
    .await
    .unwrap();
    let map = Arc::downgrade(&ctx.restoration().unwrap().unwrap().0);
    let mut stream = SensitiveContentStreamRestoration::new(
        Arc::clone(&ctx),
        DownstreamProtocol::Openai,
        &crate::config::SseResponseConfig::default(),
    )
    .unwrap();
    stream
        .process(
            &f.service,
            vec![openai_delta("TARGET_", false)],
            false,
            &cancel,
            ResponseVisibility::HeadersCommitted,
        )
        .await
        .unwrap();
    cancel.cancel_now("synthetic downstream disconnect");
    assert_eq!(
        stream
            .process(
                &f.service,
                vec![openai_delta("VALUE", false)],
                false,
                &cancel,
                ResponseVisibility::BodyStarted
            )
            .await
            .unwrap_err()
            .code(),
        ProxyErrorCode::ClientCancelledError
    );
    assert!(map.upgrade().is_none());
    assert_eq!(
        ctx.evaluation.snapshot().unwrap().status,
        EvaluationStatus::Cancelled
    );
    assert!(
        stream
            .process(
                &f.service,
                vec![openai_delta("TARGET_VALUE", false)],
                false,
                &ProxyCancellationContext::new(),
                ResponseVisibility::BodyStarted
            )
            .await
            .is_err()
    );
    f.finish().await;
}

#[tokio::test]
async fn sensitive_content_final_request_shape_is_checked_before_serialization_and_map_publication()
{
    let f = Fixture::new("sensitive-final-shape.sqlite").await;
    f.service
        .save(
            f.user,
            0,
            draft(vec![rule(
                "synthetic-shape-secret",
                "synthetic-shape-target",
                RuleAction::Replace,
            )]),
        )
        .await
        .unwrap();
    let cancel = ProxyCancellationContext::new();
    let valid = f.context(17);
    valid.freeze(&f.service, &cancel).await.unwrap();
    let bytes = valid
        .protect_body(
            &f.service,
            body("synthetic-shape-secret"),
            openai_request_contract(),
            DownstreamProtocol::Openai,
            4096,
            &cancel,
        )
        .await
        .unwrap();
    let projected: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        projected["messages"][0]["content"],
        "synthetic-shape-target"
    );
    cyder_transform::validate_final_generation_request_for_downstream(
        &projected,
        DownstreamProtocol::Openai,
        cyder_domain::enums::UpstreamProtocol::Openai,
        &openai_request_contract(),
    )
    .unwrap();
    valid.release();

    let invalid = f.context(17);
    invalid.freeze(&f.service, &cancel).await.unwrap();
    let mut value = body("synthetic-shape-secret");
    value["model"] = json!(false);
    let error = invalid
        .protect_body(
            &f.service,
            value,
            openai_request_contract(),
            DownstreamProtocol::Openai,
            4096,
            &cancel,
        )
        .await
        .unwrap_err();
    assert_eq!(
        error.code(),
        ProxyErrorCode::SensitiveContentProcessingFailed
    );
    assert_eq!(
        error.code().status_code(),
        axum::http::StatusCode::INTERNAL_SERVER_ERROR
    );
    assert!(invalid.restoration().unwrap().is_none());
    assert!(invalid.state.lock().unwrap().snapshot.is_none());
    let facts = invalid.evaluation.snapshot().unwrap();
    assert_eq!(facts.status, EvaluationStatus::Failed);
    assert_eq!(facts.failure_reason, Some(FailureReason::ProcessingFailed));
    assert_eq!(facts.replacements, 1);
    cyder_domain::sensitive_content::SensitiveContentSummaryV1::try_new(facts.clone()).unwrap();
    f.finish().await;
}

#[tokio::test]
async fn phase1_sensitive_hit_only_service_failure_preserves_actual_matches_without_inventing_hits()
{
    use cyder_domain::enums::RequestRecordStatus;
    let f = Fixture::new("phase1-sensitive-failure-observations.sqlite").await;
    let cancel = ProxyCancellationContext::new();
    let no_hit = f.context(17);
    no_hit.freeze(&f.service, &cancel).await.unwrap();
    let _ = no_hit.service_failure(SensitiveContentError::Busy, &cancel);
    assert!(
        no_hit
            .evaluation
            .seal(RequestRecordStatus::Error, Some(17))
            .unwrap()
            .is_none()
    );
    f.service
        .save(
            f.user,
            0,
            draft(vec![rule(
                "observed-synthetic-secret",
                "SAFE_TARGET",
                RuleAction::Replace,
            )]),
        )
        .await
        .unwrap();
    let hit = f.context(17);
    hit.freeze(&f.service, &cancel).await.unwrap();
    hit.protect_body(
        &f.service,
        body("observed-synthetic-secret"),
        openai_request_contract(),
        DownstreamProtocol::Openai,
        4096,
        &cancel,
    )
    .await
    .unwrap();
    let _ = hit.service_failure(SensitiveContentError::Busy, &cancel);
    let summary = hit
        .evaluation
        .seal(RequestRecordStatus::Error, Some(17))
        .unwrap()
        .unwrap();
    assert_eq!(summary.input().status, EvaluationStatus::Failed);
    assert_eq!(summary.input().failure_reason, Some(FailureReason::Busy));
    assert_eq!(summary.input().candidates, 1);
    assert_eq!(summary.input().replacements, 1);
    assert_eq!(summary.input().restorations, 0);
    f.finish().await;
}
