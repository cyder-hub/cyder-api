use super::*;
use cyder_domain::request_evidence::v24::DiagnosticUnavailableReasonV24;
use cyder_domain::{
    model_diagnostics::{DiagnosticAssertionStatus, DiagnosticExecutionStatus},
    request_evidence::v23::TransformStatusV23,
};

#[tokio::test]
async fn collection_failure_is_observational_but_real_writer_failure_remains_unconfirmed() {
    for (name, collection_failure, writer_failure) in [
        ("normal", false, false),
        ("collection", true, false),
        ("writer", true, true),
    ] {
        let upstream = MockUpstream::spawn(json!({
            "id":"phase3-receipt","object":"chat.completion","created":1,"model":"upstream-image-model",
            "choices":[{"index":0,"message":{"role":"assistant","content":"DIAGNOSTIC_OK"},"finish_reason":"stop"}],
            "usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3,"prompt_tokens_details":{"cached_tokens":0},"completion_tokens_details":{"reasoning_tokens":0}}
        })).await;
        let fixture = ImageRouterFixture::new_for_default_conversation(
            &format!("phase3-diagnostic-{name}.sqlite"),
            ChannelType::Openai,
            &upstream.base_url,
        )
        .await;
        fixture
            .make_scenes_metered(&[(
                cyder_domain::model::BillingScene::Conversation,
                cyder_domain::usage::v2::TOKEN_INPUT_STANDARD,
                3_000_000,
            )])
            .await;
        let before = cyder_database::user::UserRepository::get(
            fixture.database(),
            fixture.downstream_user_id(),
        )
        .await
        .unwrap()
        .wallet
        .amounts()
        .available();
        let target = configure_diagnostic_target(&fixture).await;
        let credential = prepare_disconnect_case(
            &fixture,
            target,
            ChannelApiId::ChatCompletions,
            DiagnosticCaseId::ConversationTextNonStreaming,
        )
        .await;
        fixture
            .app_state()
            .evidence_writer()
            .inject_transform_collection_failure_for_test(collection_failure);
        if writer_failure {
            fixture.test_database().execute_batch("CREATE TRIGGER phase3_actual_writer_fault BEFORE INSERT ON request_record BEGIN SELECT RAISE(ABORT,'synthetic terminal transaction failure'); END;").await.unwrap();
        }
        let result = crate::proxy::model_diagnostics::runner::execute_prepared_case(
            Arc::clone(fixture.app_state()),
            credential,
            DiagnosticRequestCancellation::new(),
        )
        .await;
        assert_eq!(result.request_ids.len(), 1, "{result:?}");
        assert_eq!(
            result.assertion_status,
            DiagnosticAssertionStatus::Passed,
            "upstream assertion stays independent: {result:?}"
        );
        assert_eq!(result.request_statuses, [RequestRecordStatus::Success]);
        assert_eq!(upstream.requests().await.len(), 1);
        if writer_failure {
            assert_eq!(result.status, DiagnosticExecutionStatus::Failed);
            assert_eq!(
                result.persistence_statuses,
                [crate::proxy::model_diagnostics::runner::DiagnosticPersistenceStatus::Failed]
            );
            assert!(!result.billing_confirmed);
            let page = RequestQueryRepositoryV24::list_numbered(
                fixture.database(),
                RequestFiltersV24::default(),
                i64::MAX,
                1,
                10,
            )
            .await
            .unwrap();
            assert_eq!(
                page.total, 0,
                "failed atomic graph must not partially persist"
            );
            assert_eq!(
                fixture.app_state().evidence_writer().snapshot().gap_total,
                1
            );
            fixture
                .test_database()
                .execute_batch("DROP TRIGGER phase3_actual_writer_fault;")
                .await
                .unwrap();
        } else {
            assert_eq!(
                result.status,
                DiagnosticExecutionStatus::Succeeded,
                "{result:?}"
            );
            assert!(result.billing_confirmed);
            assert_eq!(
                result.persistence_statuses,
                [crate::proxy::model_diagnostics::runner::DiagnosticPersistenceStatus::Inserted]
            );
            assert_disconnect_facts(&fixture, 1).await;
            let saved = fixture.committed_terminal(&result.request_ids[0]).await;
            let data = &saved.input().data;
            assert_eq!(
                data.request_transform_status,
                TransformStatusV23::Passthrough
            );
            assert_eq!(
                data.response_transform_status,
                TransformStatusV23::Passthrough
            );
            assert_eq!(data.primary_wallet_amount_picos.get(), 6_000_000);
            let diagnostic = data.diagnostic_json.as_ref().unwrap();
            for side in [&diagnostic.request, &diagnostic.response] {
                assert_eq!(
                    side.unavailable_reason,
                    collection_failure.then_some(DiagnosticUnavailableReasonV24::CollectionFailed)
                );
            }
        }
        let ledger = cyder_database::user::self_credit::UserSelfCreditRepository::transactions(
            fixture.database(),
            fixture.downstream_user_id(),
            i64::MAX,
            None,
            100,
        )
        .await
        .unwrap();
        let debits: Vec<_> = ledger
            .items
            .iter()
            .filter(|row| row.request_id.as_deref() == Some(result.request_ids[0].as_str()))
            .map(|row| row.amount_picos)
            .collect();
        assert_eq!(
            debits,
            if writer_failure {
                vec![]
            } else {
                vec![-6_000_000]
            }
        );
        assert_eq!(
            cyder_database::user::UserRepository::get(
                fixture.database(),
                fixture.downstream_user_id()
            )
            .await
            .unwrap()
            .wallet
            .amounts()
            .available(),
            before - if writer_failure { 0 } else { 6_000_000 }
        );
        assert_eq!(
            fixture
                .app_state()
                .credit_runtime()
                .in_flight_count(fixture.downstream_user_id())
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            fixture
                .app_state()
                .lifecycle_snapshot()
                .proxy_requests
                .active,
            0
        );
        upstream.stop().await;
        fixture.close().await;
    }
}
