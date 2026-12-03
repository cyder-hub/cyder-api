use super::images::{ImageRouterFixture, MockUpstream, consume};
use axum::{body::Bytes, http::StatusCode};
use cyder_database::sensitive_content::SensitiveSummaryRepository;
use cyder_domain::{channel::ChannelType, sensitive_content::*};
use futures::StreamExt;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
fn reply() -> Value {
    json!({"id":"sensitive-fixture", "object":"chat.completion", "model":"upstream-image-model", "choices":[{"index":0,"message":{"role":"assistant","content":"plain output"},"finish_reason":"stop"}], "usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}})
}
fn policy(enabled: bool, action: RuleAction) -> PolicyDraft {
    PolicyDraft {
        exact_rules: vec![ExactRuleDraft {
            id: None,
            enabled,
            action,
            original: "synthetic-sensitive-hit-27".into(),
            replacement: Replacement::Custom {
                text: "MASKED_HIT".into(),
            },
        }],
        ..PolicyDraft::default()
    }
}
#[tokio::test]
async fn sensitive_hit_only_real_proxy_none_disabled_zero_excluded_block_and_failure() {
    for case in [
        "none", "disabled", "zero", "excluded", "replace", "block", "failure",
    ] {
        let upstream = if case == "failure" {
            MockUpstream::spawn_raw_status(
                StatusCode::BAD_GATEWAY,
                "application/json",
                Bytes::from_static(b"{\"error\":{\"message\":\"synthetic upstream failure\"}}"),
            )
            .await
        } else {
            MockUpstream::spawn(reply()).await
        };
        let fixture = ImageRouterFixture::new_for_default_conversation(
            &format!("sensitive-{case}.sqlite"),
            ChannelType::OpenaiCompatible,
            &upstream.base_url,
        )
        .await;
        if case != "none" {
            let mut draft = policy(
                case != "disabled",
                if case == "block" {
                    RuleAction::Block
                } else {
                    RuleAction::Replace
                },
            );
            if case == "excluded" {
                draft.excluded_provider_ids = vec![fixture.provider_id()];
            }
            fixture
                .app_state()
                .sensitive_content()
                .save(fixture.downstream_user_id(), 0, draft)
                .await
                .unwrap();
        }
        let text = if case == "zero" {
            "ordinary public text"
        } else {
            "synthetic-sensitive-hit-27"
        };
        let (response,request)=fixture.post_json("/openai/chat/completions",json!({"model":fixture.requested_model(),"messages":[{"role":"user","content":text}]})).await;
        let (status, body) = consume(response).await;
        if case == "block" {
            assert!(status.is_client_error(), "{body}");
            assert!(upstream.requests().await.is_empty());
        } else if case == "failure" {
            assert!(status.is_server_error(), "{body}");
        } else {
            assert_eq!(status, StatusCode::OK, "{case}: {body}");
        }
        fixture.app_state().flush_request_records().await;
        let terminal = fixture.committed_terminal(&request).await;
        let record = &terminal.input().record;
        assert_eq!(record.user_id.get(), fixture.downstream_user_id());
        assert_eq!(
            record.api_key_id.unwrap().get(),
            fixture.downstream_key_id()
        );
        assert_eq!(
            serde_json::to_value(record.status).unwrap(),
            if matches!(case, "block" | "failure") {
                "ERROR"
            } else {
                "SUCCESS"
            },
            "{case}"
        );
        let summary = SensitiveSummaryRepository::load_by_request_id(fixture.database(), request)
            .await
            .unwrap();
        if matches!(case, "none" | "disabled" | "zero" | "excluded") {
            assert!(summary.is_none(), "{case}");
        } else {
            let summary = summary.unwrap();
            let facts = summary.input();
            assert!(summary.has_rule_hits());
            assert_eq!(facts.candidates, 1);
            assert_eq!(facts.restorations, 0);
            if case == "block" {
                assert_eq!(facts.status, EvaluationStatus::Blocked);
                assert_eq!(facts.replacements, 0);
            } else {
                assert_eq!(facts.replacements, 1);
                let sent = upstream.requests().await;
                assert_eq!(sent.len(), 1);
                let body: Value = serde_json::from_slice(&sent[0].body).unwrap();
                assert_eq!(body["messages"][0]["content"], "MASKED_HIT");
            }
        }
        upstream.stop().await;
        fixture.close().await;
    }
}
#[tokio::test]
async fn sensitive_hit_only_client_cancellation_keeps_hit_with_zero_restorations() {
    let started = Arc::new(tokio::sync::Notify::new());
    let upstream=MockUpstream::spawn_pending_stream("text/event-stream",Bytes::from_static(b"data: {\"id\":\"cancel\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"plain output\"},\"finish_reason\":null}]}\n\n"),started).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "sensitive-cancel.sqlite",
        ChannelType::OpenaiCompatible,
        &upstream.base_url,
    )
    .await;
    fixture
        .app_state()
        .sensitive_content()
        .save(
            fixture.downstream_user_id(),
            0,
            policy(true, RuleAction::Replace),
        )
        .await
        .unwrap();
    let (response,request)=fixture.post_json("/openai/chat/completions",json!({"model":fixture.requested_model(),"stream":true,"messages":[{"role":"user","content":"synthetic-sensitive-hit-27"}]})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    assert!(
        tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await
            .unwrap()
            .unwrap()
            .is_ok()
    );
    drop(stream);
    let terminal = fixture.committed_terminal(&request).await;
    assert_eq!(
        terminal.input().record.status,
        cyder_domain::enums::RequestRecordStatus::Cancelled
    );
    let summary = SensitiveSummaryRepository::load_by_request_id(fixture.database(), request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(summary.input().candidates, 1);
    assert_eq!(summary.input().replacements, 1);
    assert_eq!(summary.input().restorations, 0);
    assert_eq!(summary.input().status, EvaluationStatus::Cancelled);
    upstream.stop().await;
    fixture.close().await;
}
