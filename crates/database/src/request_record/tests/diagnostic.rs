use super::*;

#[tokio::test]
async fn sqlite_diagnostics_query_reconstructs_the_bounded_ordered_typed_union() {
    let database = TestDatabase::new_sqlite_default("diagnostics-query-reconstruct.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let request_id = "0b1cc9e5-12f7-45eb-a020-71a0b742fef0";
    let full_envelope = full_diagnostic_envelope(success_record(request_id, 1_700_000_000_900));
    RequestRecordRepository::persist_envelope(database.runtime().as_ref(), &full_envelope)
        .await
        .expect("typed diagnostics fixture should persist");

    let timeline = RequestRecordRepository::get_diagnostics_by_request_id(
        database.runtime().as_ref(),
        request_id,
    )
    .await
    .expect("typed diagnostics should reconstruct");
    assert_eq!(timeline.request_id, request_id);
    assert_eq!(
        timeline.record_context,
        RequestDiagnosticRecordContext {
            downstream_protocol: DownstreamProtocol::Openai,
            actual_response_mode: ActualResponseMode::NonStreaming,
            upstream_protocol: Some(UpstreamProtocol::Openai),
            upstream_http_status: Some(200),
            terminal_stage: ExecutionStage::DownstreamSend,
        }
    );
    assert_eq!(
        timeline.events.len(),
        full_envelope.diagnostic_events().len()
    );
    assert!(timeline.has_truncation);
    for (index, (event, domain_event)) in timeline
        .events
        .iter()
        .zip(full_envelope.diagnostic_events())
        .enumerate()
    {
        assert_eq!(usize::from(event.sequence), index + 1);
        assert_eq!(event.event_schema_version, 4);
        assert_eq!(event.scope, event.detail.scope());
        assert_eq!(event.sequence, domain_event.sequence());
        assert_eq!(event.scope, domain_event.scope());
        assert_eq!(event.stage, domain_event.stage());
        assert_eq!(event.occurred_after_ms, domain_event.occurred_after_ms());
        assert_eq!(event.summary, domain_event.summary().value());
        assert_eq!(event.detail, *domain_event.detail());
    }
    assert_eq!(
        timeline.events.last().unwrap().detail.kind().as_str(),
        "COLLECTION_TRUNCATED"
    );

    let empty_request_id = "0c1cc9e5-12f7-45eb-a020-71a0b742fef0";
    RequestRecordRepository::persist_envelope(
        database.runtime().as_ref(),
        &envelope(models_list_record_fixture(
            empty_request_id,
            1_700_000_000_901,
        )),
    )
    .await
    .expect("empty diagnostics fixture should persist");
    let empty = RequestRecordRepository::get_diagnostics_by_request_id(
        database.runtime().as_ref(),
        empty_request_id,
    )
    .await
    .expect("empty diagnostics should reconstruct");
    assert!(empty.events.is_empty());
    assert_eq!(
        empty.record_context.actual_response_mode,
        ActualResponseMode::NonStreaming
    );
    assert_eq!(empty.record_context.upstream_protocol, None);
    assert_eq!(empty.record_context.upstream_http_status, None);
    assert!(!empty.has_truncation);
}
