use super::*;
use cyder_domain::request_evidence::TransformOutcomeKind;

#[test]
fn cursor_round_trip_is_unpadded_and_bound_to_canonical_filters() {
    let filters = RequestRecordListFilters {
        api_key_id: Some(42),
        status: Some(RequestRecordStatus::Error),
        ..Default::default()
    };
    let fingerprint = filters_fingerprint(&filters).expect("fingerprint should build");
    let cursor = KeysetCursor {
        received_at: 1_700_000_000_000,
        record_id: 99,
    };
    let encoded = encode_cursor(cursor, &fingerprint).expect("cursor should encode");

    assert!(!encoded.contains('='));
    assert_eq!(
        decode_cursor(&encoded, &fingerprint).expect("cursor should decode"),
        cursor
    );
}

#[test]
fn cursor_rejects_filter_mismatch_unknown_version_range_and_malformed_payloads() {
    let fingerprint = filters_fingerprint(&RequestRecordListFilters::default())
        .expect("fingerprint should build");
    let mismatch = encode_cursor(
        KeysetCursor {
            received_at: 1,
            record_id: 1,
        },
        "different",
    )
    .expect("cursor should encode");
    assert_eq!(
        decode_cursor(&mismatch, &fingerprint),
        Err(CursorCodecError::FilterMismatch)
    );

    for payload in [
        serde_json::json!({
            "version": 1,
            "received_at": 1,
            "record_id": 1,
            "filters_fingerprint": fingerprint,
        }),
        serde_json::json!({
            "version": 3,
            "received_at": 1,
            "record_id": 1,
            "filters_fingerprint": fingerprint,
        }),
        serde_json::json!({
            "version": 2,
            "received_at": -1,
            "record_id": 1,
            "filters_fingerprint": fingerprint,
        }),
        serde_json::json!({
            "version": 2,
            "received_at": 1,
            "record_id": 1,
            "filters_fingerprint": fingerprint,
            "unknown": true,
        }),
    ] {
        let encoded = URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&payload).expect("test cursor payload should serialize"));
        assert!(decode_cursor(&encoded, &fingerprint).is_err());
    }
    assert_eq!(
        decode_cursor("%%%", &fingerprint),
        Err(CursorCodecError::InvalidEncoding)
    );
}

#[test]
fn filter_fingerprint_is_stable_and_excludes_paging() {
    let filters = RequestRecordListFilters {
        request_id: Some("2f1cc9e5-12f7-45eb-a020-71a0b742fef2".to_string()),
        ..Default::default()
    };

    assert_eq!(
        filters_fingerprint(&filters).expect("first fingerprint should build"),
        filters_fingerprint(&filters).expect("second fingerprint should build")
    );
    for scoped in [
        RequestRecordListFilters {
            logical_model_id: Some(54),
            ..Default::default()
        },
        RequestRecordListFilters {
            requested_model_namespace: Some(RequestedModelNamespace::Logical),
            ..Default::default()
        },
        RequestRecordListFilters {
            requested_model_variant: Some(RequestedModelVariant::Suffix),
            ..Default::default()
        },
    ] {
        assert_ne!(
            filters_fingerprint(&filters).unwrap(),
            filters_fingerprint(&scoped).unwrap()
        );
    }
}

#[tokio::test]
async fn sqlite_repository_inserts_once_reads_by_request_id_and_rejects_update() {
    let database = crate::TestDatabase::new_sqlite_default("request-record-immutable.sqlite").await;
    let runtime = database.runtime();
    let record = success_record("2f1cc9e5-12f7-45eb-a020-71a0b742fef2", 1_700_000_000_000);

    let inserted = RequestRecordRepository::insert(runtime.as_ref(), &record)
        .await
        .expect("record should insert without mutable configuration rows");
    assert_eq!(inserted.request_id, record.request_id.as_str());
    assert_eq!(inserted.status, RequestRecordStatus::Success);
    assert_eq!(inserted.terminal_stage, ExecutionStage::DownstreamSend);
    assert_eq!(inserted.visibility, ResponseVisibility::HeadersCommitted);
    assert_eq!(
        inserted.actual_response_mode,
        ActualResponseMode::NonStreaming
    );
    assert_eq!(inserted.downstream_http_status, Some(200));
    assert_eq!(
        inserted.provider_name.as_deref(),
        Some("deleted-later-provider")
    );
    assert_eq!(inserted.completed_at - inserted.received_at, 50);
    assert!(inserted.persisted_at > 0);

    let fetched =
        RequestRecordRepository::get_by_request_id(runtime.as_ref(), record.request_id.as_str())
            .await
            .expect("record should read by public request id");
    assert_eq!(fetched.request_id, inserted.request_id);
    assert_eq!(fetched.provider_id, Some(201));
    assert_eq!(fetched.model_id, Some(301));
    assert_eq!(fetched.source_id, Some(401));
    assert_eq!(
        fetched.actual_response_mode,
        ActualResponseMode::NonStreaming
    );
    assert_eq!(fetched.downstream_http_status, Some(200));

    assert!(
        matches!(
            RequestRecordRepository::insert(runtime.as_ref(), &record).await,
            Err(PersistenceError::DatabaseDup(_))
        ),
        "duplicate request id must be rejected"
    );
    assert!(
        database
            .execute_sqlite_batch(format!(
                "UPDATE request_record SET api_key_name = 'mutated' WHERE request_id = '{}';",
                record.request_id.as_str()
            ))
            .await
            .is_err(),
        "physical updates must be rejected by the immutable trigger"
    );
}

#[tokio::test]
async fn r54_request_record_url_aggregate_preserves_empty_and_truncated_triplets() {
    let database = crate::TestDatabase::new_sqlite_default("r54-request-url-shapes.sqlite").await;
    let runtime = database.runtime();

    let mut empty =
        models_list_record_fixture("54000000-0000-4000-8000-000000000101", 1_700_540_000_000);
    empty.downstream_request_url = None;
    let empty = RequestRecordRepository::insert(runtime.as_ref(), &empty)
        .await
        .expect("all-empty URL aggregate should persist");
    assert_eq!(empty.downstream_request_url, None);
    assert_eq!(empty.downstream_request_url_truncated, None);
    assert_eq!(empty.downstream_request_url_original_bytes, None);
    assert_eq!(empty.source_base_url, None);
    assert_eq!(empty.source_base_url_truncated, None);
    assert_eq!(empty.source_base_url_original_bytes, None);
    assert_eq!(empty.upstream_request_url, None);
    assert_eq!(empty.upstream_request_url_truncated, None);
    assert_eq!(empty.upstream_request_url_original_bytes, None);

    let long_url = format!("https://upstream.example/v1/{}", "a".repeat(5_000));
    let truncated_url = cyder_domain::request_evidence::normalize_url(&long_url)
        .expect("long URL should normalize");
    assert!(truncated_url.truncated());
    let mut truncated = success_record("54000000-0000-4000-8000-000000000102", 1_700_540_000_100);
    truncated.downstream_request_url = Some(truncated_url.clone());
    truncated
        .target
        .as_mut()
        .and_then(|target| target.source.as_mut())
        .expect("success fixture should have source")
        .base_url = Some(truncated_url.clone());
    truncated
        .upstream
        .as_mut()
        .expect("success fixture should have upstream")
        .request_url = Some(truncated_url);

    let truncated = RequestRecordRepository::insert(runtime.as_ref(), &truncated)
        .await
        .expect("truncated URL aggregate should persist");
    for (value, truncated_flag, original_bytes) in [
        (
            truncated.downstream_request_url.as_deref(),
            truncated.downstream_request_url_truncated,
            truncated.downstream_request_url_original_bytes,
        ),
        (
            truncated.source_base_url.as_deref(),
            truncated.source_base_url_truncated,
            truncated.source_base_url_original_bytes,
        ),
        (
            truncated.upstream_request_url.as_deref(),
            truncated.upstream_request_url_truncated,
            truncated.upstream_request_url_original_bytes,
        ),
    ] {
        let value = value.expect("truncated URL value should be present");
        assert_eq!(truncated_flag, Some(true));
        assert!(value.len() <= 4_096);
        assert!(original_bytes.is_some_and(|bytes| bytes > value.len() as i64));
    }
}

#[tokio::test]
async fn r54_request_record_hot_paths_skip_url_child_but_detail_fails_closed_when_missing() {
    let database =
        crate::TestDatabase::new_sqlite_default("r54-request-url-integrity.sqlite").await;
    let runtime = database.runtime();
    let received_at = 1_700_540_001_000;
    let request_id = "54000000-0000-4000-8000-000000000103";
    let inserted =
        RequestRecordRepository::insert(runtime.as_ref(), &success_record(request_id, received_at))
            .await
            .expect("RequestRecord aggregate should persist");

    database
        .execute_sqlite_batch(format!(
            "DELETE FROM request_record_url_snapshot WHERE request_record_id = {};",
            inserted.record_id()
        ))
        .await
        .expect("test should inject a missing URL child");

    let page = RequestRecordRepository::list(runtime.as_ref(), RequestRecordListQuery::default())
        .await
        .expect("list hot path must not join URL child");
    assert_eq!(page.items.len(), 1);
    let runtime_rows = crate::provider_runtime::get_provider_runtime_aggregates_in_range(
        runtime.as_ref(),
        received_at,
        received_at + 100,
        None,
    )
    .await
    .expect("Provider Runtime hot path must not join URL child");
    assert_eq!(runtime_rows.len(), 1);

    assert!(matches!(
        RequestRecordRepository::get_by_request_id(runtime.as_ref(), request_id).await,
        Err(PersistenceError::DatabaseFatal(Some(message)))
            if message.contains("URL snapshot integrity failure")
    ));
}

#[tokio::test]
async fn sqlite_keyset_list_has_no_duplicates_or_gaps_for_equal_timestamps() {
    let database = crate::TestDatabase::new_sqlite_default("request-record-keyset.sqlite").await;
    let runtime = database.runtime();
    let received_at = 1_700_000_000_100;
    for request_id in [
        "2f1cc9e5-12f7-45eb-a020-71a0b742fef2",
        "3f1cc9e5-12f7-45eb-a020-71a0b742fef3",
        "4f1cc9e5-12f7-45eb-a020-71a0b742fef4",
    ] {
        RequestRecordRepository::insert(runtime.as_ref(), &success_record(request_id, received_at))
            .await
            .expect("record should insert");
    }

    let first = RequestRecordRepository::list(
        runtime.as_ref(),
        RequestRecordListQuery {
            limit: Some(2),
            ..Default::default()
        },
    )
    .await
    .expect("first page should query");
    assert_eq!(first.items.len(), 2);
    let cursor = first.next_cursor.expect("first page should continue");

    let second = RequestRecordRepository::list(
        runtime.as_ref(),
        RequestRecordListQuery {
            cursor: Some(cursor),
            limit: Some(2),
            ..Default::default()
        },
    )
    .await
    .expect("second page should query");
    assert_eq!(second.items.len(), 1);
    assert!(second.next_cursor.is_none());

    let request_ids = first
        .items
        .iter()
        .chain(second.items.iter())
        .map(|item| item.request_id.as_str())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(request_ids.len(), 3);
}

#[tokio::test]
async fn r54_sqlite_record_logical_filters_and_live_id_projection_are_exact() {
    let database =
        crate::TestDatabase::new_sqlite_default("r54-request-record-logical-query.sqlite").await;
    database
        .execute_unbounded_fixture_batch(
            "INSERT INTO provider (
                id, provider_key, name, provider_api_key_mode,
                is_enabled, deleted_at, created_at, updated_at
             ) VALUES (54100, 'r54-query-provider', 'R5.4 Query Provider',
                'QUEUE', TRUE, NULL, 1, 1);
             INSERT INTO model (
                id, provider_id, model_name, real_model_name, model_kind,
                source_selection_mode, billing_mode, is_enabled, deleted_at,
                created_at, updated_at
             ) VALUES (54101, 54100, 'r54-query-target', 'r54-upstream', 'CHAT',
                'INHERIT_ALL', 'METERED', TRUE, NULL, 1, 1);
             INSERT INTO logical_model (
                id, name, description, model_kind, target_model_id,
                is_enabled, revision, deleted_at, created_at, updated_at
             ) VALUES
                (54102, 'r54-current-live', NULL, 'CHAT', 54101,
                 TRUE, 8, NULL, 1, 1),
                (54103, 'r54-current-deleted', NULL, 'CHAT', 54101,
                 TRUE, 6, 2, 1, 2);",
        )
        .await;
    let runtime = database.runtime();

    let mut live = success_record("54000000-0000-4000-8000-000000000301", 1_700_540_000_301);
    live.requested_model_name = Some("snapshot-live-fast".to_string());
    live.base_requested_model_name = Some("snapshot-live".to_string());
    live.resolved_patch_suffix = Some("fast".to_string());
    live.logical_model =
        Some(LogicalModelSnapshot::try_new(54102, "snapshot-live".to_string(), 3).unwrap());
    RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope_v12(live))
        .await
        .unwrap();

    let mut deleted = success_record("54000000-0000-4000-8000-000000000302", 1_700_540_000_302);
    deleted.requested_model_name = Some("snapshot-deleted".to_string());
    deleted.base_requested_model_name = Some("snapshot-deleted".to_string());
    deleted.logical_model =
        Some(LogicalModelSnapshot::try_new(54103, "snapshot-deleted".to_string(), 1).unwrap());
    RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope_v12(deleted))
        .await
        .unwrap();

    let mut direct = success_record("54000000-0000-4000-8000-000000000303", 1_700_540_000_303);
    direct.requested_model_name = Some("provider/model".to_string());
    direct.base_requested_model_name = Some("provider/model".to_string());
    RequestRecordRepository::insert(runtime.as_ref(), &direct)
        .await
        .unwrap();

    let mut inconsistent =
        success_record("54000000-0000-4000-8000-000000000304", 1_700_540_000_304);
    inconsistent.requested_model_name = Some("inconsistent-logical".to_string());
    inconsistent.base_requested_model_name = None;
    inconsistent.resolved_patch_suffix = Some("fast".to_string());
    RequestRecordRepository::insert(runtime.as_ref(), &inconsistent)
        .await
        .unwrap();

    let unknown_id = "54000000-0000-4000-8000-000000000305";
    RequestRecordRepository::insert(
        runtime.as_ref(),
        &models_list_record_fixture(unknown_id, 1_700_540_000_305),
    )
    .await
    .unwrap();

    for (filters, expected_request_ids) in [
        (
            RequestRecordListFilters {
                logical_model_id: Some(54102),
                ..Default::default()
            },
            vec!["54000000-0000-4000-8000-000000000301"],
        ),
        (
            RequestRecordListFilters {
                requested_model_namespace: Some(RequestedModelNamespace::Direct),
                ..Default::default()
            },
            vec!["54000000-0000-4000-8000-000000000303"],
        ),
        (
            RequestRecordListFilters {
                requested_model_namespace: Some(RequestedModelNamespace::Unknown),
                requested_model_variant: Some(RequestedModelVariant::Unknown),
                ..Default::default()
            },
            vec![unknown_id],
        ),
        (
            RequestRecordListFilters {
                requested_model_variant: Some(RequestedModelVariant::Suffix),
                ..Default::default()
            },
            vec!["54000000-0000-4000-8000-000000000301"],
        ),
        (
            RequestRecordListFilters {
                requested_model_variant: Some(RequestedModelVariant::Unknown),
                ..Default::default()
            },
            vec!["54000000-0000-4000-8000-000000000304", unknown_id],
        ),
    ] {
        let page = RequestRecordRepository::list(
            runtime.as_ref(),
            RequestRecordListQuery {
                filters,
                ..Default::default()
            },
        )
        .await
        .expect("R5.4 exact Logical filter should query");
        let actual = page
            .items
            .iter()
            .map(|item| item.request_id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            actual,
            expected_request_ids.into_iter().collect(),
            "R5.4 exact filter returned an unexpected scope"
        );
    }

    let all = RequestRecordRepository::list(runtime.as_ref(), RequestRecordListQuery::default())
        .await
        .unwrap();
    assert_eq!(
        all.existing_logical_model_ids,
        std::collections::BTreeSet::from([54102])
    );
    let live_row = all
        .items
        .iter()
        .find(|item| item.logical_model_id == Some(54102))
        .unwrap();
    assert_eq!(
        live_row.logical_model_name_snapshot.as_deref(),
        Some("snapshot-live")
    );
    assert_eq!(live_row.logical_model_revision, Some(3));

    for filters in [
        RequestRecordListFilters {
            logical_model_id: Some(0),
            ..Default::default()
        },
        RequestRecordListFilters {
            logical_model_id: Some(54102),
            requested_model_namespace: Some(RequestedModelNamespace::Direct),
            ..Default::default()
        },
        RequestRecordListFilters {
            requested_model_namespace: Some(RequestedModelNamespace::Unknown),
            requested_model_variant: Some(RequestedModelVariant::Base),
            ..Default::default()
        },
    ] {
        assert!(matches!(
            RequestRecordRepository::list(
                runtime.as_ref(),
                RequestRecordListQuery {
                    filters,
                    ..Default::default()
                }
            )
            .await,
            Err(PersistenceError::ParamInvalid(_))
        ));
    }
}

#[tokio::test]
async fn sqlite_list_applies_every_typed_filter_and_range() {
    let database = crate::TestDatabase::new_sqlite_default("request-record-filters.sqlite").await;
    let runtime = database.runtime();
    let request_id = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";
    let received_at = 1_700_000_000_500;
    RequestRecordRepository::insert(runtime.as_ref(), &success_record(request_id, received_at))
        .await
        .expect("filter fixture should insert");

    let matching_filters = [
        RequestRecordListFilters {
            request_id: Some(request_id.to_string()),
            ..Default::default()
        },
        RequestRecordListFilters {
            client_request_id: Some(format!("client-{request_id}")),
            ..Default::default()
        },
        RequestRecordListFilters {
            api_key_id: Some(101),
            ..Default::default()
        },
        RequestRecordListFilters {
            provider_id: Some(201),
            ..Default::default()
        },
        RequestRecordListFilters {
            model_id: Some(301),
            ..Default::default()
        },
        RequestRecordListFilters {
            source_id: Some(401),
            ..Default::default()
        },
        RequestRecordListFilters {
            provider_key_id: Some(501),
            ..Default::default()
        },
        RequestRecordListFilters {
            operation: Some(RequestOperation::Generation),
            ..Default::default()
        },
        RequestRecordListFilters {
            status: Some(RequestRecordStatus::Success),
            ..Default::default()
        },
        RequestRecordListFilters {
            stream_mode: Some(RequestStreamMode::NonStreaming),
            ..Default::default()
        },
        RequestRecordListFilters {
            downstream_protocol: Some(DownstreamProtocol::Openai),
            ..Default::default()
        },
        RequestRecordListFilters {
            upstream_protocol: Some(UpstreamProtocol::Openai),
            ..Default::default()
        },
        RequestRecordListFilters {
            terminal_stage: Some(ExecutionStage::DownstreamSend),
            ..Default::default()
        },
        RequestRecordListFilters {
            visibility: Some(ResponseVisibility::HeadersCommitted),
            ..Default::default()
        },
        RequestRecordListFilters {
            received_at_from: Some(received_at),
            received_at_to: Some(received_at + 1),
            ..Default::default()
        },
        RequestRecordListFilters {
            total_duration_ms_min: Some(50),
            total_duration_ms_max: Some(50),
            ..Default::default()
        },
    ];
    for filters in matching_filters {
        let page = RequestRecordRepository::list(
            runtime.as_ref(),
            RequestRecordListQuery {
                filters,
                ..Default::default()
            },
        )
        .await
        .expect("typed filter should query");
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].request_id, request_id);
    }

    let error_request_id = "6f1cc9e5-12f7-45eb-a020-71a0b742fef6";
    RequestRecordRepository::insert(
        runtime.as_ref(),
        &parse_error_record_fixture(error_request_id, received_at + 1),
    )
    .await
    .expect("error filter fixture should insert");
    let error_page = RequestRecordRepository::list(
        runtime.as_ref(),
        RequestRecordListQuery {
            filters: RequestRecordListFilters {
                error_code: Some(ProxyErrorCode::InvalidRequestError),
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .await
    .expect("error code filter should query");
    assert_eq!(error_page.items.len(), 1);
    assert_eq!(error_page.items[0].request_id, error_request_id);

    for limit in [0, 201] {
        assert!(matches!(
            RequestRecordRepository::list(
                runtime.as_ref(),
                RequestRecordListQuery {
                    limit: Some(limit),
                    ..Default::default()
                },
            )
            .await,
            Err(PersistenceError::ParamInvalid(_))
        ));
    }
}

#[tokio::test]
async fn sqlite_constraints_reject_invalid_timing_and_partial_snapshots() {
    let database =
        crate::TestDatabase::new_sqlite_default("request-record-constraints.sqlite").await;
    let common = "
            client_request_id, api_key_id, api_key_name, api_key_prefix, api_key_last4,
            operation, downstream_protocol, stream_mode, downstream_method,
            status, terminal_stage, visibility, error_code, error_http_status,
            error_summary, error_summary_truncated, error_summary_original_bytes,
            received_at, completed_at, total_duration_ms";

    let invalid_timing = format!(
        "INSERT INTO request_record (request_id, {common}) VALUES (
                '5f1cc9e5-12f7-45eb-a020-71a0b742fef5',
                'client-5', 1, 'key', 'cyde', 'last',
                'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                'ERROR', 'parse', 'not_visible', 'invalid_request_error', 400,
                'invalid', 0, 7, 100, 109, 10
            );"
    );
    assert!(database.execute_sqlite_batch(invalid_timing).await.is_err());

    let partial_target = format!(
        "INSERT INTO request_record (request_id, {common}, provider_id) VALUES (
                '6f1cc9e5-12f7-45eb-a020-71a0b742fef6',
                'client-6', 1, 'key', 'cyde', 'last',
                'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                'ERROR', 'parse', 'not_visible', 'invalid_request_error', 400,
                'invalid', 0, 7, 100, 110, 10, 2
            );"
    );
    assert!(database.execute_sqlite_batch(partial_target).await.is_err());

    let invalid_status = format!(
        "INSERT INTO request_record (request_id, {common}) VALUES (
                '7f1cc9e5-12f7-45eb-a020-71a0b742fef7',
                'client-7', 1, 'key', 'cyde', 'last',
                'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                'PENDING', 'parse', 'not_visible', 'invalid_request_error', 400,
                'invalid', 0, 7, 100, 110, 10
            );"
    );
    assert!(database.execute_sqlite_batch(invalid_status).await.is_err());

    let success_without_target = "
            INSERT INTO request_record (
                request_id, api_key_id, api_key_name, api_key_prefix, api_key_last4,
                operation, downstream_protocol, stream_mode, downstream_method,
                status, terminal_stage, visibility,
                received_at, completed_at, total_duration_ms
            ) VALUES (
                '9f1cc9e5-12f7-45eb-a020-71a0b742fef9',
                1, 'key', 'cyde', 'last',
                'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                'SUCCESS', 'downstream_send', 'headers_committed',
                100, 110, 10
            );";
    assert!(
        database
            .execute_sqlite_batch(success_without_target)
            .await
            .is_err()
    );
}

fn r84_serialized_enum<T: serde::Serialize>(value: T) -> String {
    serde_json::to_value(value)
        .expect("R8.4 fixture enum should serialize")
        .as_str()
        .expect("R8.4 fixture enum should serialize as a string")
        .to_string()
}

fn r84_fixture_request_id(index: usize) -> String {
    format!("84040000-0000-4000-8000-{:012x}", index + 1)
}

fn r84_fixture_record_id(index: usize) -> i64 {
    840_400 + i64::try_from(index).expect("R8.4 fixture index should fit i64")
}

fn r84_fixture_source_id(index: usize) -> i64 {
    40_000 + i64::try_from(index % 3).expect("R8.4 fixture source index should fit i64")
}

fn r84_issue_action(outcome: TransformOutcomeKind) -> TransformAction {
    match outcome {
        TransformOutcomeKind::ExplicitReject => TransformAction::Reject,
        TransformOutcomeKind::FatalError => TransformAction::Terminate,
        TransformOutcomeKind::ControlledLossMinor
        | TransformOutcomeKind::ControlledLossMajor
        | TransformOutcomeKind::ObservationDegraded => TransformAction::Drop,
        TransformOutcomeKind::Passthrough | TransformOutcomeKind::Lossless => {
            panic!("normal Transform outcome cannot form an Issue fixture")
        }
    }
}

fn r84_issue_origin(outcome: TransformOutcomeKind) -> Option<TransformFailureOrigin> {
    match outcome {
        TransformOutcomeKind::ExplicitReject => Some(TransformFailureOrigin::DownstreamInput),
        TransformOutcomeKind::FatalError => Some(TransformFailureOrigin::UpstreamPayload),
        TransformOutcomeKind::ControlledLossMinor
        | TransformOutcomeKind::ControlledLossMajor
        | TransformOutcomeKind::ObservationDegraded => None,
        TransformOutcomeKind::Passthrough | TransformOutcomeKind::Lossless => {
            panic!("normal Transform outcome cannot form an Issue fixture")
        }
    }
}

fn r84_fixture_sql(
    fixture: cyder_domain::transform_diagnostics::test_support::TransformClassificationParityFixture,
    index: usize,
    add_cross_row_issue: bool,
) -> String {
    use std::fmt::Write as _;

    let request_id = r84_fixture_request_id(index);
    let record_id = r84_fixture_record_id(index);
    let downstream_protocol = r84_serialized_enum(fixture.downstream_protocol);
    let actual_response_mode = r84_serialized_enum(fixture.actual_response_mode);
    let terminal_stage = r84_serialized_enum(fixture.terminal_stage);
    let stream_mode = if fixture.actual_response_mode == ActualResponseMode::Streaming {
        "STREAMING"
    } else {
        "NON_STREAMING"
    };
    let downstream_http_status = if fixture.actual_response_mode == ActualResponseMode::NotFormed {
        "NULL".to_string()
    } else {
        "500".to_string()
    };
    let upstream_http_status = fixture
        .upstream_http_status
        .map_or_else(|| "NULL".to_string(), |status| status.to_string());
    let (upstream_outcome, upstream_method, upstream_sent) =
        if let Some(status) = fixture.upstream_http_status {
            (
                if (200..300).contains(&status) {
                    "SUCCEEDED"
                } else {
                    "FAILED"
                },
                "'POST'",
                "1",
            )
        } else {
            ("NOT_DISPATCHED", "NULL", "NULL")
        };
    let (
        provider_id,
        provider_key,
        provider_name,
        model_id,
        model_name,
        real_model_name,
        model_kind,
        source_id,
        source_profile_type,
        upstream_protocol,
        source_selection_reason,
    ) = if let Some(protocol) = fixture.upstream_protocol {
        let protocol = r84_serialized_enum(protocol);
        (
            (20_000 + index % 3).to_string(),
            "'r84-provider'".to_string(),
            "'R8.4 Provider'".to_string(),
            (30_000 + index).to_string(),
            "'r84-model'".to_string(),
            "'r84-real-model'".to_string(),
            "'CHAT'".to_string(),
            r84_fixture_source_id(index).to_string(),
            "'OPENAI'".to_string(),
            format!("'{protocol}'"),
            "'protocol_match'".to_string(),
        )
    } else {
        let null = || "NULL".to_string();
        (
            null(),
            null(),
            null(),
            null(),
            null(),
            null(),
            null(),
            null(),
            null(),
            null(),
            null(),
        )
    };
    let received_at = 1_700_840_000_000_i64 + i64::try_from(index).unwrap();
    let mut sql = format!(
        "INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, provider_id, provider_key, provider_name,
            model_id, model_name, real_model_name, model_kind, source_id,
            source_profile_type, upstream_protocol, source_selection_reason,
            upstream_method, upstream_http_status, upstream_outcome,
            upstream_request_sent_after_ms, actual_response_mode,
            downstream_http_status, status, terminal_stage, visibility,
            error_code, error_http_status, error_summary,
            error_summary_truncated, error_summary_original_bytes,
            received_at, completed_at, persisted_at, total_duration_ms
         ) VALUES (
            {record_id}, '{request_id}', 84, 'R8.4 Key', 'cyder-r84', 'r084',
            'GENERATION', '{downstream_protocol}', '{stream_mode}', 'POST',
            {provider_id}, {provider_key}, {provider_name}, {model_id}, {model_name},
            {real_model_name}, {model_kind}, {source_id}, {source_profile_type},
            {upstream_protocol}, {source_selection_reason}, {upstream_method},
            {upstream_http_status}, '{upstream_outcome}', {upstream_sent},
            '{actual_response_mode}', {downstream_http_status}, 'ERROR',
            '{terminal_stage}', 'not_visible', 'invalid_request_error', 400,
            'invalid', FALSE, 7, {received_at}, {completed_at}, {persisted_at}, 10
         );",
        completed_at = received_at + 10,
        persisted_at = received_at + 11,
    );

    let mut sequence = 0_i64;
    for (segment, evidence) in [
        (TransformSegmentV3::Request, fixture.request),
        (
            TransformSegmentV3::NonStreamResponse,
            fixture.non_stream_response,
        ),
        (TransformSegmentV3::StreamResponse, fixture.stream_response),
    ] {
        let Some(highest_outcome) = evidence.highest_outcome else {
            continue;
        };
        sequence += 1;
        let event_id = record_id * 100 + sequence;
        let segment_value = segment.as_str();
        let outcome_value = r84_serialized_enum(highest_outcome);
        let extra_issue = add_cross_row_issue && segment == TransformSegmentV3::Request;
        let total_fact_count = if extra_issue { 2 } else { 1 };
        let issue_count = i64::from(evidence.has_issue) + i64::from(extra_issue);
        let mut counts = [0_i64; 7];
        let outcome_index = match highest_outcome {
            TransformOutcomeKind::Passthrough => 0,
            TransformOutcomeKind::Lossless => 1,
            TransformOutcomeKind::ControlledLossMinor => 2,
            TransformOutcomeKind::ControlledLossMajor => 3,
            TransformOutcomeKind::ExplicitReject => 4,
            TransformOutcomeKind::FatalError => 5,
            TransformOutcomeKind::ObservationDegraded => 6,
        };
        counts[outcome_index] = 1;
        if extra_issue {
            counts[2] += 1;
        }
        write!(
            sql,
            "INSERT INTO request_diagnostic_event (
                event_id, request_id, request_record_id, sequence, scope, stage,
                kind, event_schema_version, occurred_after_ms, summary,
                summary_truncated, summary_original_bytes
             ) VALUES (
                {event_id}, '{request_id}', {record_id}, {sequence}, 'TRANSFORM',
                'transform', 'TRANSFORM_SEGMENT_SUMMARIZED', 3, {sequence},
                'segment', FALSE, 7
             );
             INSERT INTO request_diagnostic_transform_segment (
                event_id, segment, total_fact_count, internal_retained_count,
                internal_dropped_count, issue_group_retained_count,
                omitted_fatal_issue_fact_count, omitted_reject_issue_fact_count,
                omitted_major_loss_issue_fact_count,
                omitted_observation_degraded_issue_fact_count,
                omitted_minor_loss_issue_fact_count, passthrough_count,
                lossless_count, controlled_loss_minor_count,
                controlled_loss_major_count, explicit_reject_count,
                fatal_error_count, observation_degraded_count, highest_outcome
             ) VALUES (
                {event_id}, '{segment_value}', {total_fact_count}, {total_fact_count},
                0, {issue_count}, 0, 0, 0, 0, 0, {}, {}, {}, {}, {}, {}, {},
                '{outcome_value}'
             );",
            counts[0], counts[1], counts[2], counts[3], counts[4], counts[5], counts[6],
        )
        .expect("R8.4 segment fixture SQL should build");

        if evidence.has_issue {
            sequence += 1;
            let issue_event_id = record_id * 100 + sequence;
            let action = r84_issue_action(highest_outcome);
            let action_value = r84_serialized_enum(action);
            let phase = match segment {
                TransformSegmentV3::Request => "REQUEST_ENCODE",
                TransformSegmentV3::NonStreamResponse => "RESPONSE_ENCODE",
                TransformSegmentV3::StreamResponse => "STREAM_ENCODE",
            };
            let origin = r84_issue_origin(highest_outcome)
                .map(|value| format!("'{}'", r84_serialized_enum(value)))
                .unwrap_or_else(|| "NULL".to_string());
            write!(
                sql,
                "INSERT INTO request_diagnostic_event (
                    event_id, request_id, request_record_id, sequence, scope, stage,
                    kind, event_schema_version, occurred_after_ms, summary,
                    summary_truncated, summary_original_bytes
                 ) VALUES (
                    {issue_event_id}, '{request_id}', {record_id}, {sequence},
                    'TRANSFORM', 'transform', 'TRANSFORM_ISSUE_GROUPED', 3,
                    {sequence}, 'issue', FALSE, 5
                 );
                 INSERT INTO request_diagnostic_transform_issue (
                    event_id, segment, phase, semantic_unit, outcome, action,
                    reason_code, occurrence_count, first_internal_sequence,
                    failure_origin
                 ) VALUES (
                    {issue_event_id}, '{segment_value}', '{phase}', 'TEXT',
                    '{outcome_value}', '{action_value}', 'UNSUPPORTED_CONTENT',
                    2, 0, {origin}
                 );"
            )
            .expect("R8.4 issue fixture SQL should build");
        }

        if extra_issue {
            sequence += 1;
            let issue_event_id = record_id * 100 + sequence;
            write!(
                sql,
                "INSERT INTO request_diagnostic_event (
                    event_id, request_id, request_record_id, sequence, scope, stage,
                    kind, event_schema_version, occurred_after_ms, summary,
                    summary_truncated, summary_original_bytes
                 ) VALUES (
                    {issue_event_id}, '{request_id}', {record_id}, {sequence},
                    'TRANSFORM', 'transform', 'TRANSFORM_ISSUE_GROUPED', 3,
                    {sequence}, 'issue', FALSE, 5
                 );
                 INSERT INTO request_diagnostic_transform_issue (
                    event_id, segment, phase, semantic_unit, outcome, action,
                    reason_code, occurrence_count, first_internal_sequence,
                    failure_origin
                 ) VALUES (
                    {issue_event_id}, 'REQUEST', 'REQUEST_ENCODE', 'TOP_K_PARAMETER',
                    'CONTROLLED_LOSS_MINOR', 'DROP', 'UNSUPPORTED_TOP_K',
                    3, 1, NULL
                 );"
            )
            .expect("R8.4 cross-row issue fixture SQL should build");
        }
    }
    sql
}

async fn r84_seed_parity_fixtures(database: &crate::TestDatabase) {
    use cyder_domain::transform_diagnostics::test_support::TRANSFORM_CLASSIFICATION_PARITY_FIXTURES;

    let sql = TRANSFORM_CLASSIFICATION_PARITY_FIXTURES
        .into_iter()
        .enumerate()
        .map(|(index, fixture)| r84_fixture_sql(fixture, index, false))
        .collect::<Vec<_>>()
        .join("\n");
    database.execute_unbounded_fixture_batch(sql).await;
}

fn r84_fixture_segment_outcome(
    fixture: cyder_domain::transform_diagnostics::test_support::TransformClassificationParityFixture,
    segment: TransformSegmentV3,
) -> Option<TransformDiagnosticOutcome> {
    use cyder_domain::transform_diagnostics::{
        TransformSegmentStatus, test_support::TransformParityEvidence,
    };

    let (status, evidence) = match segment {
        TransformSegmentV3::Request => (fixture.expected_request_status, fixture.request),
        TransformSegmentV3::NonStreamResponse | TransformSegmentV3::StreamResponse
            if fixture.expected_response_segment == Some(segment) =>
        {
            let evidence = if segment == TransformSegmentV3::NonStreamResponse {
                fixture.non_stream_response
            } else {
                fixture.stream_response
            };
            (fixture.expected_response_status, evidence)
        }
        TransformSegmentV3::NonStreamResponse | TransformSegmentV3::StreamResponse => (
            TransformSegmentStatus::NotReached,
            TransformParityEvidence::NONE,
        ),
    };
    match status {
        TransformSegmentStatus::NotReached => None,
        TransformSegmentStatus::NotRequired => Some(TransformDiagnosticOutcome::NotRequired),
        TransformSegmentStatus::EvidenceIncomplete => {
            Some(TransformDiagnosticOutcome::EvidenceIncomplete)
        }
        TransformSegmentStatus::Observed => Some(
            evidence
                .highest_outcome
                .expect("observed parity fixture should have a summary")
                .into(),
        ),
    }
}

async fn r84_list_ids(
    database: &crate::TestDatabase,
    filters: RequestRecordListFilters,
) -> std::collections::BTreeSet<String> {
    RequestRecordRepository::list(
        database.runtime().as_ref(),
        RequestRecordListQuery {
            filters,
            limit: Some(200),
            ..Default::default()
        },
    )
    .await
    .expect("R8.4 filter should query")
    .items
    .into_iter()
    .map(|item| item.request_id)
    .collect()
}

async fn r84_assert_transform_filter_contract(database: &crate::TestDatabase) {
    use cyder_domain::transform_diagnostics::test_support::TRANSFORM_CLASSIFICATION_PARITY_FIXTURES;

    r84_seed_parity_fixtures(database).await;

    for outcome in TransformDiagnosticOutcome::ALL {
        let expected = TRANSFORM_CLASSIFICATION_PARITY_FIXTURES
            .iter()
            .enumerate()
            .filter(|(_, fixture)| fixture.expected_request_outcome == Some(outcome))
            .map(|(index, _)| r84_fixture_request_id(index))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            r84_list_ids(
                database,
                RequestRecordListFilters {
                    transform_outcome: Some(outcome),
                    ..Default::default()
                }
            )
            .await,
            expected,
            "request outcome {}",
            outcome.as_str()
        );
    }

    for segment in TransformSegmentV3::ALL {
        let expected_reached = TRANSFORM_CLASSIFICATION_PARITY_FIXTURES
            .iter()
            .enumerate()
            .filter(|(_, fixture)| r84_fixture_segment_outcome(**fixture, segment).is_some())
            .map(|(index, _)| r84_fixture_request_id(index))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            r84_list_ids(
                database,
                RequestRecordListFilters {
                    transform_segment: Some(segment),
                    ..Default::default()
                }
            )
            .await,
            expected_reached,
            "reached segment {}",
            segment.as_str()
        );
        for outcome in TransformDiagnosticOutcome::ALL {
            let expected = TRANSFORM_CLASSIFICATION_PARITY_FIXTURES
                .iter()
                .enumerate()
                .filter(|(_, fixture)| {
                    r84_fixture_segment_outcome(**fixture, segment) == Some(outcome)
                })
                .map(|(index, _)| r84_fixture_request_id(index))
                .collect::<std::collections::BTreeSet<_>>();
            assert_eq!(
                r84_list_ids(
                    database,
                    RequestRecordListFilters {
                        transform_outcome: Some(outcome),
                        transform_segment: Some(segment),
                        ..Default::default()
                    }
                )
                .await,
                expected,
                "segment {} outcome {}",
                segment.as_str(),
                outcome.as_str()
            );
        }
    }

    let issue_rows = TRANSFORM_CLASSIFICATION_PARITY_FIXTURES
        .iter()
        .enumerate()
        .flat_map(|(index, fixture)| {
            [
                (TransformSegmentV3::Request, fixture.request),
                (
                    TransformSegmentV3::NonStreamResponse,
                    fixture.non_stream_response,
                ),
                (TransformSegmentV3::StreamResponse, fixture.stream_response),
            ]
            .into_iter()
            .filter(|(_, evidence)| evidence.has_issue)
            .map(move |(segment, evidence)| {
                (
                    index,
                    segment,
                    TransformIssueOutcome::try_from(
                        evidence.highest_outcome.expect("Issue fixture outcome"),
                    )
                    .expect("Issue fixture must use an Issue outcome"),
                    r84_issue_action(evidence.highest_outcome.unwrap()),
                    r84_issue_origin(evidence.highest_outcome.unwrap()),
                )
            })
        })
        .collect::<Vec<_>>();
    for issue_outcome in TransformIssueOutcome::ALL {
        let expected = issue_rows
            .iter()
            .filter(|(_, _, outcome, _, _)| *outcome == issue_outcome)
            .map(|(index, _, _, _, _)| r84_fixture_request_id(*index))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            r84_list_ids(
                database,
                RequestRecordListFilters {
                    transform_issue_outcome: Some(issue_outcome),
                    ..Default::default()
                }
            )
            .await,
            expected
        );
    }
    for action in [
        TransformAction::Drop,
        TransformAction::Reject,
        TransformAction::Terminate,
    ] {
        let expected = issue_rows
            .iter()
            .filter(|(_, _, _, row_action, _)| *row_action == action)
            .map(|(index, _, _, _, _)| r84_fixture_request_id(*index))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            r84_list_ids(
                database,
                RequestRecordListFilters {
                    transform_action: Some(action),
                    ..Default::default()
                }
            )
            .await,
            expected
        );
    }
    let all_issue_ids = issue_rows
        .iter()
        .map(|(index, _, _, _, _)| r84_fixture_request_id(*index))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        r84_list_ids(
            database,
            RequestRecordListFilters {
                transform_reason_code: Some(TransformReasonCode::UnsupportedContent),
                ..Default::default()
            }
        )
        .await,
        all_issue_ids
    );
    assert!(
        r84_list_ids(
            database,
            RequestRecordListFilters {
                transform_reason_code: Some(TransformReasonCode::UnsupportedTopK),
                ..Default::default()
            }
        )
        .await
        .is_empty()
    );
    for failure_origin in [
        TransformFailureOrigin::DownstreamInput,
        TransformFailureOrigin::UpstreamPayload,
        TransformFailureOrigin::TargetCapability,
    ] {
        let expected = issue_rows
            .iter()
            .filter(|(_, _, _, _, origin)| *origin == Some(failure_origin))
            .map(|(index, _, _, _, _)| r84_fixture_request_id(*index))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            r84_list_ids(
                database,
                RequestRecordListFilters {
                    transform_failure_origin: Some(failure_origin),
                    ..Default::default()
                }
            )
            .await,
            expected
        );
    }

    for is_null in [true, false] {
        let expected = issue_rows
            .iter()
            .filter(|(_, _, _, _, origin)| origin.is_none() == is_null)
            .map(|(index, _, _, _, _)| r84_fixture_request_id(*index))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            r84_list_ids(
                database,
                RequestRecordListFilters {
                    transform_failure_origin_is_null: Some(is_null),
                    ..Default::default()
                }
            )
            .await,
            expected,
            "explicit failure-origin null predicate {is_null}"
        );
    }

    for is_null in [true, false] {
        let expected = TRANSFORM_CLASSIFICATION_PARITY_FIXTURES
            .iter()
            .enumerate()
            .filter(|(_, fixture)| fixture.upstream_protocol.is_none() == is_null)
            .map(|(index, _)| r84_fixture_request_id(index))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            r84_list_ids(
                database,
                RequestRecordListFilters {
                    upstream_protocol_is_null: Some(is_null),
                    ..Default::default()
                }
            )
            .await,
            expected,
            "explicit upstream-protocol null predicate {is_null}"
        );
    }

    let reject_index = TRANSFORM_CLASSIFICATION_PARITY_FIXTURES
        .iter()
        .position(|fixture| fixture.id == "request_terminal_issue_reject")
        .unwrap();
    assert_eq!(
        r84_list_ids(
            database,
            RequestRecordListFilters {
                transform_segment: Some(TransformSegmentV3::Request),
                transform_issue_outcome: Some(TransformIssueOutcome::ExplicitReject),
                transform_action: Some(TransformAction::Reject),
                transform_reason_code: Some(TransformReasonCode::UnsupportedContent),
                transform_failure_origin: Some(TransformFailureOrigin::DownstreamInput),
                ..Default::default()
            }
        )
        .await,
        std::collections::BTreeSet::from([r84_fixture_request_id(reject_index)])
    );

    let passthrough_index = TRANSFORM_CLASSIFICATION_PARITY_FIXTURES
        .iter()
        .position(|fixture| fixture.id == "cross_wire_passthrough")
        .unwrap();
    assert_eq!(
        r84_list_ids(
            database,
            RequestRecordListFilters {
                downstream_protocol: Some(DownstreamProtocol::Gemini),
                upstream_protocol: Some(UpstreamProtocol::Openai),
                transform_outcome: Some(TransformDiagnosticOutcome::Passthrough),
                ..Default::default()
            }
        )
        .await,
        std::collections::BTreeSet::from([r84_fixture_request_id(passthrough_index)])
    );

    let base_filters = RequestRecordListFilters {
        transform_outcome: Some(TransformDiagnosticOutcome::NotRequired),
        ..Default::default()
    };
    let first = RequestRecordRepository::list(
        database.runtime().as_ref(),
        RequestRecordListQuery {
            filters: base_filters.clone(),
            limit: Some(1),
            ..Default::default()
        },
    )
    .await
    .expect("R8.4 first keyset page should query");
    assert_eq!(first.items.len(), 1);
    let cursor = first.next_cursor.expect("R8.4 first page should continue");
    let second = RequestRecordRepository::list(
        database.runtime().as_ref(),
        RequestRecordListQuery {
            filters: base_filters.clone(),
            cursor: Some(cursor.clone()),
            limit: Some(1),
        },
    )
    .await
    .expect("R8.4 second keyset page should query");
    assert_eq!(second.items.len(), 1);
    assert!(second.next_cursor.is_none());
    assert_ne!(first.items[0].request_id, second.items[0].request_id);

    for mutated in [
        RequestRecordListFilters {
            transform_outcome: Some(TransformDiagnosticOutcome::Lossless),
            ..Default::default()
        },
        RequestRecordListFilters {
            transform_outcome: base_filters.transform_outcome,
            transform_segment: Some(TransformSegmentV3::Request),
            ..Default::default()
        },
        RequestRecordListFilters {
            transform_outcome: base_filters.transform_outcome,
            transform_issue_outcome: Some(TransformIssueOutcome::ControlledLossMinor),
            ..Default::default()
        },
        RequestRecordListFilters {
            transform_outcome: base_filters.transform_outcome,
            transform_action: Some(TransformAction::Drop),
            ..Default::default()
        },
        RequestRecordListFilters {
            transform_outcome: base_filters.transform_outcome,
            transform_reason_code: Some(TransformReasonCode::UnsupportedContent),
            ..Default::default()
        },
        RequestRecordListFilters {
            transform_outcome: base_filters.transform_outcome,
            transform_failure_origin: Some(TransformFailureOrigin::DownstreamInput),
            ..Default::default()
        },
    ] {
        assert!(matches!(
            RequestRecordRepository::list(
                database.runtime().as_ref(),
                RequestRecordListQuery {
                    filters: mutated,
                    cursor: Some(cursor.clone()),
                    limit: Some(1),
                }
            )
            .await,
            Err(PersistenceError::ParamInvalid(_))
        ));
    }

    let default_first = RequestRecordRepository::list(
        database.runtime().as_ref(),
        RequestRecordListQuery {
            limit: Some(1),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    RequestRecordRepository::list(
        database.runtime().as_ref(),
        RequestRecordListQuery {
            cursor: default_first.next_cursor,
            limit: Some(1),
            ..Default::default()
        },
    )
    .await
    .expect("existing version-2 cursor without new filters should remain valid");
    assert_eq!(
        filters_fingerprint(&RequestRecordListFilters::default()).unwrap(),
        "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
    );

    let max_page = RequestRecordRepository::list(
        database.runtime().as_ref(),
        RequestRecordListQuery {
            filters: RequestRecordListFilters {
                transform_segment: Some(TransformSegmentV3::Request),
                ..Default::default()
            },
            limit: Some(200),
            ..Default::default()
        },
    )
    .await
    .expect("R8.4 limit 200 should remain valid");
    assert_eq!(max_page.items.len(), 14);
    assert!(max_page.next_cursor.is_none());
}

#[tokio::test]
async fn r8_4_transform_filters_sqlite_match_shared_parity_and_stable_keyset() {
    let database = crate::TestDatabase::new_sqlite_default("r84-transform-filters.sqlite").await;
    r84_assert_transform_filter_contract(&database).await;
}

#[tokio::test]
async fn r8_4_transform_issue_filters_require_one_matching_row() {
    use cyder_domain::transform_diagnostics::test_support::TRANSFORM_CLASSIFICATION_PARITY_FIXTURES;

    let database = crate::TestDatabase::new_sqlite_default("r84-transform-same-issue.sqlite").await;
    let fixture = TRANSFORM_CLASSIFICATION_PARITY_FIXTURES
        .iter()
        .find(|fixture| fixture.id == "request_terminal_issue_reject")
        .copied()
        .unwrap();
    database
        .execute_unbounded_fixture_batch(r84_fixture_sql(fixture, 0, true))
        .await;

    assert!(
        r84_list_ids(
            &database,
            RequestRecordListFilters {
                transform_segment: Some(TransformSegmentV3::Request),
                transform_issue_outcome: Some(TransformIssueOutcome::ControlledLossMinor),
                transform_action: Some(TransformAction::Reject),
                ..Default::default()
            }
        )
        .await
        .is_empty(),
        "outcome and action must not be satisfied by different Issue rows"
    );
    assert_eq!(
        r84_list_ids(
            &database,
            RequestRecordListFilters {
                transform_segment: Some(TransformSegmentV3::Request),
                transform_issue_outcome: Some(TransformIssueOutcome::ControlledLossMinor),
                transform_action: Some(TransformAction::Drop),
                transform_reason_code: Some(TransformReasonCode::UnsupportedTopK),
                ..Default::default()
            }
        )
        .await,
        std::collections::BTreeSet::from([r84_fixture_request_id(0)])
    );
}

fn r84_extra_issue_sql(
    fixture_index: usize,
    sequence: i64,
    segment: TransformSegmentV3,
    outcome: TransformIssueOutcome,
    action: TransformAction,
    reason_code: TransformReasonCode,
    semantic_unit: &str,
    failure_origin: Option<TransformFailureOrigin>,
    occurrence_count: i64,
) -> String {
    let request_id = r84_fixture_request_id(fixture_index);
    let record_id = r84_fixture_record_id(fixture_index);
    let event_id = record_id * 100 + sequence;
    let failure_origin = failure_origin
        .map(|value| format!("'{}'", r84_serialized_enum(value)))
        .unwrap_or_else(|| "NULL".to_string());
    format!(
        "INSERT INTO request_diagnostic_event (
            event_id, request_id, request_record_id, sequence, scope, stage,
            kind, event_schema_version, occurred_after_ms, summary,
            summary_truncated, summary_original_bytes
         ) VALUES (
            {event_id}, '{request_id}', {record_id}, {sequence}, 'TRANSFORM',
            'transform', 'TRANSFORM_ISSUE_GROUPED', 3, {sequence}, 'issue',
            FALSE, 5
         );
         INSERT INTO request_diagnostic_transform_issue (
            event_id, segment, phase, semantic_unit, outcome, action,
            reason_code, occurrence_count, first_internal_sequence,
            failure_origin
         ) VALUES (
            {event_id}, '{}', 'STREAM_ENCODE', '{semantic_unit}', '{}', '{}', '{}',
            {occurrence_count}, 0, {failure_origin}
         );",
        segment.as_str(),
        r84_serialized_enum(outcome),
        r84_serialized_enum(action),
        r84_serialized_enum(reason_code),
    )
}

fn r84_issue_severity(outcome: TransformIssueOutcome) -> u8 {
    TransformDiagnosticOutcome::from(TransformOutcomeKind::from(outcome)).severity()
}

fn r84_assert_top_issue_order(issues: &[crate::transform_diagnostics::TransformIssueAggregate]) {
    let mut sorted = issues.to_vec();
    sorted.sort_by(|left, right| {
        right
            .affected_request_count
            .cmp(&left.affected_request_count)
            .then_with(|| r84_issue_severity(right.outcome).cmp(&r84_issue_severity(left.outcome)))
            .then_with(|| {
                r84_serialized_enum(left.downstream_protocol)
                    .cmp(&r84_serialized_enum(right.downstream_protocol))
            })
            .then_with(|| {
                let left = left
                    .upstream_protocol
                    .map(r84_serialized_enum)
                    .map(|value| (false, value))
                    .unwrap_or_else(|| (true, String::new()));
                let right = right
                    .upstream_protocol
                    .map(r84_serialized_enum)
                    .map(|value| (false, value))
                    .unwrap_or_else(|| (true, String::new()));
                left.cmp(&right)
            })
            .then_with(|| r84_serialized_enum(left.action).cmp(&r84_serialized_enum(right.action)))
            .then_with(|| {
                r84_serialized_enum(left.reason_code).cmp(&r84_serialized_enum(right.reason_code))
            })
            .then_with(|| {
                let left = left
                    .failure_origin
                    .map(r84_serialized_enum)
                    .map(|value| (false, value))
                    .unwrap_or_else(|| (true, String::new()));
                let right = right
                    .failure_origin
                    .map(r84_serialized_enum)
                    .map(|value| (false, value))
                    .unwrap_or_else(|| (true, String::new()));
                left.cmp(&right)
            })
    });
    assert_eq!(issues, sorted, "Top Issue ordering must be deterministic");
}

async fn r84_assert_transform_aggregation_contract(database: &crate::TestDatabase) {
    use std::collections::{BTreeMap, BTreeSet};

    use crate::transform_diagnostics::TransformDiagnosticsRepository;
    use cyder_domain::transform_diagnostics::test_support::TRANSFORM_CLASSIFICATION_PARITY_FIXTURES;

    const WINDOW_START: i64 = 1_700_840_000_000;
    const WINDOW_END: i64 = WINDOW_START + 15;

    r84_seed_parity_fixtures(database).await;
    let summary = TransformDiagnosticsRepository::global_summary(
        database.runtime().as_ref(),
        WINDOW_START,
        WINDOW_END,
    )
    .await
    .expect("R8.4 global Transform summary should query");
    assert_eq!(summary.scope_request_count, 15);
    assert_eq!(summary.classified_request_count, 14);
    assert_eq!(summary.not_reached_request_count, 1);
    let expected_counts = TransformDiagnosticOutcome::ALL.map(|outcome| {
        TRANSFORM_CLASSIFICATION_PARITY_FIXTURES
            .iter()
            .filter(|fixture| fixture.expected_request_outcome == Some(outcome))
            .count() as i64
    });
    assert_eq!(
        summary
            .outcomes
            .iter()
            .map(|bucket| bucket.outcome)
            .collect::<Vec<_>>(),
        TransformDiagnosticOutcome::ALL
    );
    assert_eq!(
        summary
            .outcomes
            .iter()
            .map(|bucket| bucket.request_count)
            .collect::<Vec<_>>(),
        expected_counts
    );
    assert_eq!(
        summary.attention_request_count,
        TRANSFORM_CLASSIFICATION_PARITY_FIXTURES
            .iter()
            .filter_map(|fixture| fixture.expected_request_outcome)
            .filter(|outcome| outcome.is_attention())
            .count() as i64
    );

    type IssueKey = (
        String,
        Option<String>,
        String,
        String,
        String,
        Option<String>,
    );
    let mut expected_issue_groups = BTreeMap::<IssueKey, (BTreeSet<usize>, i64)>::new();
    for (index, fixture) in TRANSFORM_CLASSIFICATION_PARITY_FIXTURES.iter().enumerate() {
        for evidence in [
            fixture.request,
            fixture.non_stream_response,
            fixture.stream_response,
        ] {
            if !evidence.has_issue {
                continue;
            }
            let persisted = evidence.highest_outcome.expect("Issue fixture outcome");
            let issue_outcome = TransformIssueOutcome::try_from(persisted).unwrap();
            let key = (
                r84_serialized_enum(fixture.downstream_protocol),
                fixture.upstream_protocol.map(r84_serialized_enum),
                r84_serialized_enum(issue_outcome),
                r84_serialized_enum(r84_issue_action(persisted)),
                r84_serialized_enum(TransformReasonCode::UnsupportedContent),
                r84_issue_origin(persisted).map(r84_serialized_enum),
            );
            let group = expected_issue_groups.entry(key).or_default();
            group.0.insert(index);
            group.1 += 2;
        }
    }
    assert_eq!(summary.top_issues.len(), expected_issue_groups.len());
    r84_assert_top_issue_order(&summary.top_issues);
    for issue in &summary.top_issues {
        let key = (
            r84_serialized_enum(issue.downstream_protocol),
            issue.upstream_protocol.map(r84_serialized_enum),
            r84_serialized_enum(issue.outcome),
            r84_serialized_enum(issue.action),
            r84_serialized_enum(issue.reason_code),
            issue.failure_origin.map(r84_serialized_enum),
        );
        let expected = expected_issue_groups
            .get(&key)
            .expect("Top Issue tuple should come from the shared fixture");
        assert_eq!(issue.affected_request_count, expected.0.len() as i64);
        assert_eq!(issue.occurrence_count, expected.1);
    }

    let signals = TransformDiagnosticsRepository::source_signals(
        database.runtime().as_ref(),
        WINDOW_START,
        WINDOW_END,
    )
    .await
    .expect("R8.4 Source Transform signals should query");
    let mut expected_by_source = BTreeMap::<i64, Vec<TransformDiagnosticOutcome>>::new();
    for (index, fixture) in TRANSFORM_CLASSIFICATION_PARITY_FIXTURES.iter().enumerate() {
        if fixture.upstream_protocol.is_some() {
            expected_by_source
                .entry(r84_fixture_source_id(index))
                .or_default()
                .push(
                    fixture
                        .expected_request_outcome
                        .expect("dispatched parity fixture should be classified"),
                );
        }
    }
    assert_eq!(signals.len(), expected_by_source.len());
    for signal in signals {
        let outcomes = expected_by_source.get(&signal.source_id).unwrap();
        assert_eq!(signal.scope_request_count, outcomes.len() as i64);
        assert_eq!(signal.classified_request_count, outcomes.len() as i64);
        assert_eq!(signal.not_reached_request_count, 0);
        assert_eq!(
            signal.attention_request_count,
            outcomes
                .iter()
                .filter(|outcome| outcome.is_attention())
                .count() as i64
        );
        assert_eq!(
            signal.evidence_incomplete_request_count,
            outcomes
                .iter()
                .filter(|outcome| **outcome == TransformDiagnosticOutcome::EvidenceIncomplete)
                .count() as i64
        );
        let highest = outcomes
            .iter()
            .copied()
            .filter(|outcome| outcome.is_attention())
            .max_by_key(|outcome| outcome.severity());
        assert_eq!(signal.highest_attention_outcome, highest);
        assert_eq!(
            signal.highest_attention_request_count,
            highest.map_or(0, |highest| {
                outcomes
                    .iter()
                    .filter(|outcome| **outcome == highest)
                    .count() as i64
            })
        );
    }

    let half_open = TransformDiagnosticsRepository::global_summary(
        database.runtime().as_ref(),
        WINDOW_START,
        WINDOW_END - 1,
    )
    .await
    .unwrap();
    assert_eq!(half_open.scope_request_count, 14);
    let empty = TransformDiagnosticsRepository::global_summary(
        database.runtime().as_ref(),
        WINDOW_END,
        WINDOW_END + 1,
    )
    .await
    .unwrap();
    assert_eq!(empty.scope_request_count, 0);
    assert_eq!(empty.outcomes.len(), 9);
    assert!(
        empty
            .outcomes
            .iter()
            .all(|bucket| bucket.request_count == 0)
    );
    assert!(empty.top_issues.is_empty());
    assert!(
        TransformDiagnosticsRepository::source_signals(
            database.runtime().as_ref(),
            WINDOW_END,
            WINDOW_END + 1,
        )
        .await
        .unwrap()
        .is_empty(),
        "repository must not invent zero-history Source rows"
    );
}

#[tokio::test]
async fn r8_4_transform_diagnostics_aggregation_sqlite_matches_shared_parity() {
    let database = crate::TestDatabase::new_sqlite_default("r84-transform-aggregate.sqlite").await;
    r84_assert_transform_aggregation_contract(&database).await;

    let global_plan = database.sqlite_query_plan(
        &crate::transform_diagnostics::global_summary_sql(1_700_840_000_000, 1_700_840_000_015),
    );
    assert!(
        global_plan
            .iter()
            .any(|line| line.contains("request_record") && line.contains("SEARCH")),
        "global plan should use a bounded RequestRecord search: {global_plan:?}"
    );
    let issue_plan = database.sqlite_query_plan(&crate::transform_diagnostics::top_issues_sql(
        1_700_840_000_000,
        1_700_840_000_015,
    ));
    assert!(
        issue_plan
            .iter()
            .any(|line| line.contains("idx_req_diag_event_record_kind")),
        "Top Issue plan should use the record/kind diagnostic index: {issue_plan:?}"
    );
    let source_plan = database.sqlite_query_plan(
        &crate::transform_diagnostics::source_signals_sql(1_700_840_000_000, 1_700_840_000_015),
    );
    assert!(
        source_plan
            .iter()
            .any(|line| line.contains("request_record") && line.contains("SEARCH")),
        "Source plan should use one bounded RequestRecord search: {source_plan:?}"
    );
}

#[tokio::test]
async fn r8_4_transform_diagnostics_top_ten_is_stable_distinct_and_null_safe() {
    use cyder_domain::{
        enums::{ActualResponseMode, ExecutionStage},
        transform_diagnostics::test_support::{
            TRANSFORM_CLASSIFICATION_PARITY_FIXTURES, TransformParityEvidence,
        },
    };

    let database = crate::TestDatabase::new_sqlite_default("r84-transform-top-ten.sqlite").await;
    r84_seed_parity_fixtures(&database).await;
    let fatal_index = TRANSFORM_CLASSIFICATION_PARITY_FIXTURES
        .iter()
        .position(|fixture| fixture.id == "response_terminal_issue_fatal")
        .unwrap();
    let mut statements = r84_extra_issue_sql(
        fatal_index,
        90,
        TransformSegmentV3::StreamResponse,
        TransformIssueOutcome::FatalError,
        TransformAction::Terminate,
        TransformReasonCode::UnsupportedContent,
        "TOP_K_PARAMETER",
        None,
        5,
    );
    statements.push_str(&r84_extra_issue_sql(
        fatal_index,
        91,
        TransformSegmentV3::StreamResponse,
        TransformIssueOutcome::FatalError,
        TransformAction::Terminate,
        TransformReasonCode::UnsupportedContent,
        "TOOL_CALL",
        None,
        1,
    ));
    for (offset, reason_code) in [
        TransformReasonCode::UnsupportedTopK,
        TransformReasonCode::UnsupportedReasoning,
        TransformReasonCode::UnsupportedBlobDelta,
        TransformReasonCode::UnsupportedRefusal,
    ]
    .into_iter()
    .enumerate()
    {
        statements.push_str(&r84_extra_issue_sql(
            fatal_index,
            92 + offset as i64,
            TransformSegmentV3::StreamResponse,
            TransformIssueOutcome::FatalError,
            TransformAction::Terminate,
            reason_code,
            "TEXT",
            None,
            1,
        ));
    }
    let mut null_upstream = TRANSFORM_CLASSIFICATION_PARITY_FIXTURES[fatal_index];
    null_upstream.upstream_protocol = None;
    null_upstream.actual_response_mode = ActualResponseMode::NotFormed;
    null_upstream.upstream_http_status = None;
    null_upstream.terminal_stage = ExecutionStage::Transform;
    null_upstream.request = TransformParityEvidence::issue(TransformOutcomeKind::FatalError);
    null_upstream.non_stream_response = TransformParityEvidence::NONE;
    null_upstream.stream_response = TransformParityEvidence::NONE;
    statements.push_str(&r84_fixture_sql(null_upstream, 20, false));
    database.execute_unbounded_fixture_batch(statements).await;

    let summary = crate::transform_diagnostics::TransformDiagnosticsRepository::global_summary(
        database.runtime().as_ref(),
        1_700_840_000_000,
        1_700_840_000_100,
    )
    .await
    .unwrap();
    assert_eq!(summary.top_issues.len(), 10);
    r84_assert_top_issue_order(&summary.top_issues);
    assert!(
        summary
            .top_issues
            .iter()
            .any(|issue| issue.upstream_protocol.is_none()),
        "nullable upstream protocol group must not be dropped"
    );
    let duplicated = summary
        .top_issues
        .iter()
        .find(|issue| {
            issue.outcome == TransformIssueOutcome::FatalError
                && issue.reason_code == TransformReasonCode::UnsupportedContent
                && issue.failure_origin.is_none()
                && issue.upstream_protocol == Some(UpstreamProtocol::Anthropic)
        })
        .unwrap();
    assert_eq!(duplicated.affected_request_count, 1);
    assert_eq!(duplicated.occurrence_count, 6);
    let non_null_position = summary
        .top_issues
        .iter()
        .position(|issue| {
            issue.outcome == TransformIssueOutcome::FatalError
                && issue.reason_code == TransformReasonCode::UnsupportedContent
                && issue.failure_origin == Some(TransformFailureOrigin::UpstreamPayload)
                && issue.upstream_protocol == Some(UpstreamProtocol::Anthropic)
        })
        .unwrap();
    let null_position = summary
        .top_issues
        .iter()
        .position(|issue| {
            issue.outcome == TransformIssueOutcome::FatalError
                && issue.reason_code == TransformReasonCode::UnsupportedContent
                && issue.failure_origin.is_none()
                && issue.upstream_protocol == Some(UpstreamProtocol::Anthropic)
        })
        .unwrap();
    assert!(
        non_null_position < null_position,
        "null failure origin sorts last"
    );
}

#[tokio::test]
#[ignore = "requires destructive dedicated PostgreSQL 17.10 CYDER_R84_POSTGRES_URL database"]
async fn r8_4_transform_diagnostics_aggregation_postgres_matches_shared_parity() {
    use diesel::{Connection, PgConnection, RunQueryDsl};

    #[derive(diesel::QueryableByName)]
    struct VersionRow {
        #[diesel(sql_type = diesel::sql_types::Text)]
        value: String,
    }

    const DATABASE_NAME: &str = "cyder_r84_transform_diagnostics_test";
    let database_url =
        std::env::var("CYDER_R84_POSTGRES_URL").expect("CYDER_R84_POSTGRES_URL must be configured");
    let mut connection = PgConnection::establish(&database_url)
        .expect("R8.4 PostgreSQL aggregation database should connect");
    let database_name = diesel::sql_query("SELECT current_database()::text AS value")
        .get_result::<VersionRow>(&mut connection)
        .unwrap()
        .value;
    assert_eq!(database_name, DATABASE_NAME);
    let version = diesel::sql_query("SELECT current_setting('server_version_num')::text AS value")
        .get_result::<VersionRow>(&mut connection)
        .unwrap()
        .value;
    assert_eq!(version, "170010");
    crate::TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        DATABASE_NAME,
        "postgres",
    );
    let database = crate::TestDatabase::new_postgres(&database_url).await;
    r84_assert_transform_aggregation_contract(&database).await;
    let plan = database.postgres_query_plan(&crate::transform_diagnostics::global_summary_sql(
        1_700_840_000_000,
        1_700_840_000_015,
    ));
    assert!(
        plan.iter().any(|line| line.contains("request_record")),
        "PostgreSQL aggregation plan should include one bounded RequestRecord scope: {plan:?}"
    );
}

#[tokio::test]
#[ignore = "requires destructive dedicated PostgreSQL 17.10 CYDER_R84_POSTGRES_URL database"]
async fn r8_4_transform_filters_postgres_match_shared_parity_and_stable_keyset() {
    use diesel::{Connection, PgConnection, RunQueryDsl};

    #[derive(diesel::QueryableByName)]
    struct VersionRow {
        #[diesel(sql_type = diesel::sql_types::Text)]
        value: String,
    }

    const DATABASE_NAME: &str = "cyder_r84_transform_diagnostics_test";
    let database_url =
        std::env::var("CYDER_R84_POSTGRES_URL").expect("CYDER_R84_POSTGRES_URL must be configured");
    let mut connection = PgConnection::establish(&database_url)
        .expect("R8.4 PostgreSQL filter database should connect");
    let database_name = diesel::sql_query("SELECT current_database()::text AS value")
        .get_result::<VersionRow>(&mut connection)
        .unwrap()
        .value;
    assert_eq!(database_name, DATABASE_NAME);
    let version = diesel::sql_query("SELECT current_setting('server_version_num')::text AS value")
        .get_result::<VersionRow>(&mut connection)
        .unwrap()
        .value;
    assert_eq!(version, "170010");
    crate::TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        DATABASE_NAME,
        "postgres",
    );
    let database = crate::TestDatabase::new_postgres(&database_url).await;
    r84_assert_transform_filter_contract(&database).await;
}

#[tokio::test]
#[ignore = "requires the dedicated R4.6 PostgreSQL 17 database"]
async fn postgres_v11_persist_envelope_matches_atomic_idempotent_race_contract() {
    const DATABASE_URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
    const DATABASE_NAME: &str = "cyder_r1_migration_smoke";
    const DATABASE_USER: &str = "postgres";

    let database_url = std::env::var(DATABASE_URL_ENV).unwrap_or_else(|_| {
        panic!("{DATABASE_URL_ENV} must point to the dedicated R4.6 PostgreSQL 17 database")
    });
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, DATABASE_NAME, DATABASE_USER);
    let database = TestDatabase::new_postgres(&database_url).await;
    let runtime = database.runtime();
    assert_eq!(runtime.backend(), DatabaseBackendKind::Postgres);
    assert!(runtime.background_capacity() >= 1);

    for (index, failpoint) in [
        PersistEnvelopeFailpoint::BeforeRequestRecordInsert,
        PersistEnvelopeFailpoint::BeforeRequestRecordUrlSnapshotInsert,
        PersistEnvelopeFailpoint::AfterRequestRecordInsert,
        PersistEnvelopeFailpoint::AfterUsageFactInsert,
        PersistEnvelopeFailpoint::AfterInitialCostFactInsert,
        PersistEnvelopeFailpoint::AfterInitialCostFactLineInsert,
        PersistEnvelopeFailpoint::AfterInitialCostFactIssueInsert,
        PersistEnvelopeFailpoint::AfterReportedCostEvidenceInsert,
        PersistEnvelopeFailpoint::AfterDiagnosticEventInsert,
        PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::Source),
        PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::Acl),
        PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::Governance),
        PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::Usage),
        PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::ProviderKey),
        PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
            DiagnosticDetailTable::PatchEvaluation,
        ),
        PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::PatchLayer),
        PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::PatchRule),
        PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::PatchConflict),
        PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
            DiagnosticDetailTable::TransformSegment,
        ),
        PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
            DiagnosticDetailTable::TransformIssue,
        ),
        PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::Truncation),
        PersistEnvelopeFailpoint::AfterArtifactInsert,
        PersistEnvelopeFailpoint::AfterReceiptInsert,
    ]
    .into_iter()
    .enumerate()
    {
        let request_id = format!("3a1cc9e5-12f7-45eb-a020-{index:012x}");
        let candidate = full_rated_diagnostic_envelope(success_record(
            &request_id,
            1_700_000_004_000 + index as i64,
        ));
        assert_eq!(
            RequestRecordRepository::persist_envelope_with_failpoint(
                runtime.as_ref(),
                &candidate,
                failpoint,
            )
            .await,
            Err(EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Invariant,
            })
        );
        assert_eq!(
            evidence_storage_facts(&database, &request_id).await,
            EvidenceStorageFacts {
                record_count: 0,
                usage_fact_count: 0,
                cost_fact_count: 0,
                cost_fact_line_count: 0,
                cost_fact_issue_count: 0,
                reported_cost_evidence_count: 0,
                receipt_count: 0,
                artifact_count: 0,
                receipt_schema_version: None,
                receipt_artifact_count: None,
                receipt_usage_fact_present: None,
                receipt_cost_fact_present: None,
                receipt_credit_settlement_present: None,
                receipt_credit_transaction_count: None,
                record_persisted_at: None,
                receipt_persisted_at: None,
            }
        );
        assert_eq!(
            diagnostic_storage_facts(&database, &request_id).await,
            empty_diagnostic_storage_facts()
        );
    }

    let request_id = "3a1cc9e5-12f7-45eb-a020-71a0b742fefa";
    let received_at = 1_700_000_004_100;
    let first = full_diagnostic_envelope(success_record(request_id, received_at));
    let request_record_id =
        match RequestRecordRepository::persist_envelope(runtime.as_ref(), &first)
            .await
            .expect("PostgreSQL first Envelope should persist")
        {
            PersistOutcome::Inserted {
                request_record_id, ..
            } => request_record_id,
            other => panic!("PostgreSQL first persistence returned {other:?}"),
        };
    let first_facts = evidence_storage_facts(&database, request_id).await;
    assert_eq!(first_facts.record_count, 1);
    assert_eq!(first_facts.usage_fact_count, 1);
    assert_eq!(first_facts.cost_fact_count, 1);
    assert_eq!(first_facts.reported_cost_evidence_count, 1);
    assert_eq!(first_facts.receipt_count, 1);
    assert_eq!(first_facts.artifact_count, 2);
    assert_eq!(first_facts.receipt_schema_version, Some(11));
    assert_eq!(first_facts.receipt_artifact_count, Some(2));
    assert_eq!(first_facts.receipt_usage_fact_present, Some(true));
    assert_eq!(
        RequestRecordRepository::get_artifacts_by_request_id(runtime.as_ref(), request_id)
            .await
            .expect("PostgreSQL typed Artifact metadata should reconstruct")
            .len(),
        2,
    );
    assert_eq!(
        first_facts.record_persisted_at,
        first_facts.receipt_persisted_at
    );
    let first_diagnostic_facts = diagnostic_storage_facts(&database, request_id).await;
    assert_eq!(first_diagnostic_facts, full_diagnostic_storage_facts());
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &first)
            .await
            .unwrap(),
        PersistOutcome::AlreadyPersisted { request_record_id }
    );
    assert_eq!(
        evidence_storage_facts(&database, request_id).await,
        first_facts
    );
    assert_eq!(
        diagnostic_storage_facts(&database, request_id).await,
        first_diagnostic_facts
    );
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &conflicting_envelope(&first),)
            .await
            .unwrap(),
        PersistOutcome::Conflict {
            existing_request_record_id: request_record_id,
            conflict_kind: EvidenceConflictKind::ConflictingTerminal,
        }
    );
    assert_eq!(
        diagnostic_storage_facts(&database, request_id).await,
        first_diagnostic_facts
    );
    let diagnostic_conflict = conflicting_diagnostic_envelope(&first);
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &diagnostic_conflict)
            .await
            .unwrap(),
        PersistOutcome::Conflict {
            existing_request_record_id: request_record_id,
            conflict_kind: EvidenceConflictKind::ConflictingTerminal,
        }
    );
    assert_eq!(
        diagnostic_storage_facts(&database, request_id).await,
        first_diagnostic_facts
    );

    let ambiguous_id = "3b1cc9e5-12f7-45eb-a020-71a0b742fefb";
    let ambiguous =
        full_diagnostic_envelope(models_list_record_fixture(ambiguous_id, 1_700_000_004_101));
    assert!(matches!(
        RequestRecordRepository::persist_envelope_with_failpoint(
            runtime.as_ref(),
            &ambiguous,
            PersistEnvelopeFailpoint::AfterCommitAmbiguous,
        )
        .await
        .unwrap(),
        PersistOutcome::AlreadyPersisted { .. }
    ));
    assert_eq!(
        diagnostic_storage_facts(&database, ambiguous_id).await,
        full_diagnostic_storage_facts()
    );

    let legacy_id = "3c1cc9e5-12f7-45eb-a020-71a0b742fefc";
    let legacy_record = models_list_record_fixture(legacy_id, 1_700_000_004_102);
    let legacy = RequestRecordRepository::insert_record_without_receipt_for_test(
        runtime.as_ref(),
        &legacy_record,
    )
    .await
    .expect("PostgreSQL Record-without-receipt fixture should insert");
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope(legacy_record),)
            .await
            .unwrap(),
        PersistOutcome::Conflict {
            existing_request_record_id: legacy.record_id,
            conflict_kind: EvidenceConflictKind::RecordWithoutReceipt,
        }
    );

    let same_id = "3d1cc9e5-12f7-45eb-a020-71a0b742fefd";
    let same = Arc::new(full_diagnostic_envelope(models_list_record_fixture(
        same_id,
        1_700_000_004_103,
    )));
    let (left, right) = tokio::join!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), same.as_ref()),
        RequestRecordRepository::persist_envelope(runtime.as_ref(), same.as_ref()),
    );
    let outcomes = [left.unwrap(), right.unwrap()];
    let same_record_id = outcomes
        .iter()
        .find_map(|outcome| match outcome {
            PersistOutcome::Inserted {
                request_record_id, ..
            } => Some(*request_record_id),
            _ => None,
        })
        .expect("one PostgreSQL same-digest contender should insert");
    assert_insert_and_idempotent(&outcomes, same_record_id);
    assert_eq!(
        diagnostic_storage_facts(&database, same_id).await,
        full_diagnostic_storage_facts()
    );

    let conflict_id = "3e1cc9e5-12f7-45eb-a020-71a0b742fefe";
    let left_envelope =
        full_diagnostic_envelope(models_list_record_fixture(conflict_id, 1_700_000_004_104));
    let right_envelope = conflicting_envelope(&left_envelope);
    assert_ne!(
        left_envelope.content_sha256(),
        right_envelope.content_sha256()
    );
    let (left, right) = tokio::join!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &left_envelope),
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &right_envelope),
    );
    let outcomes = [left.unwrap(), right.unwrap()];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, PersistOutcome::Inserted { .. }))
            .count(),
        1,
        "different-digest PostgreSQL outcomes: {outcomes:?}"
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(
                outcome,
                PersistOutcome::Conflict {
                    conflict_kind: EvidenceConflictKind::ConflictingTerminal,
                    ..
                }
            ))
            .count(),
        1,
        "different-digest PostgreSQL outcomes: {outcomes:?}"
    );
    let conflict_facts = evidence_storage_facts(&database, conflict_id).await;
    assert_eq!(conflict_facts.record_count, 1);
    assert_eq!(conflict_facts.usage_fact_count, 0);
    assert_eq!(conflict_facts.receipt_count, 1);
    assert_eq!(conflict_facts.artifact_count, 2);
    assert_eq!(conflict_facts.receipt_schema_version, Some(11));
    assert_eq!(conflict_facts.receipt_artifact_count, Some(2));
    assert_eq!(conflict_facts.receipt_usage_fact_present, Some(false));
    assert_eq!(
        conflict_facts.record_persisted_at,
        conflict_facts.receipt_persisted_at
    );
    assert_eq!(
        diagnostic_storage_facts(&database, conflict_id).await,
        full_diagnostic_storage_facts()
    );
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL 17 database"]
async fn postgres_repository_and_constraints_match_sqlite_contract() {
    use diesel::{Connection, PgConnection, connection::SimpleConnection};

    const POSTGRES_SMOKE_URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
    const POSTGRES_SMOKE_DATABASE: &str = "cyder_r1_migration_smoke";
    let database_url = std::env::var(POSTGRES_SMOKE_URL_ENV).unwrap_or_else(|_| {
        panic!("{POSTGRES_SMOKE_URL_ENV} must point to the dedicated PostgreSQL smoke database")
    });
    crate::TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_SMOKE_DATABASE,
        "postgres",
    );
    let database = crate::TestDatabase::new_postgres(&database_url).await;
    let runtime = database.runtime();
    let received_at = 1_700_000_000_200;
    let request_ids = [
        "af1cc9e5-12f7-45eb-a020-71a0b742fefa",
        "bf1cc9e5-12f7-45eb-a020-71a0b742fefb",
        "cf1cc9e5-12f7-45eb-a020-71a0b742fefc",
    ];
    for request_id in request_ids {
        RequestRecordRepository::insert(runtime.as_ref(), &success_record(request_id, received_at))
            .await
            .expect("PostgreSQL record should insert without mutable configuration rows");
    }

    let fetched = RequestRecordRepository::get_by_request_id(runtime.as_ref(), request_ids[0])
        .await
        .expect("PostgreSQL record should read by public request id");
    assert_eq!(fetched.status, RequestRecordStatus::Success);
    assert_eq!(fetched.terminal_stage, ExecutionStage::DownstreamSend);
    assert_eq!(fetched.visibility, ResponseVisibility::HeadersCommitted);
    assert_eq!(fetched.provider_id, Some(201));
    assert_eq!(fetched.model_id, Some(301));
    assert_eq!(fetched.source_id, Some(401));
    assert!(fetched.persisted_at > 0);

    assert!(matches!(
        RequestRecordRepository::insert(
            runtime.as_ref(),
            &success_record(request_ids[0], received_at),
        )
        .await,
        Err(PersistenceError::DatabaseDup(_))
    ));

    let first = RequestRecordRepository::list(
        runtime.as_ref(),
        RequestRecordListQuery {
            limit: Some(2),
            ..Default::default()
        },
    )
    .await
    .expect("first PostgreSQL keyset page should query");
    let second = RequestRecordRepository::list(
        runtime.as_ref(),
        RequestRecordListQuery {
            cursor: first.next_cursor.clone(),
            limit: Some(2),
            ..Default::default()
        },
    )
    .await
    .expect("second PostgreSQL keyset page should query");
    let listed_ids = first
        .items
        .iter()
        .chain(second.items.iter())
        .map(|item| item.request_id.as_str())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(listed_ids.len(), 3);

    let mut connection = PgConnection::establish(&database_url)
        .expect("PostgreSQL constraint connection should establish");
    assert!(
        connection
            .batch_execute(&format!(
                "UPDATE request_record SET api_key_name = 'mutated' WHERE request_id = '{}';",
                request_ids[0]
            ))
            .is_err(),
        "PostgreSQL physical updates must be rejected"
    );
    assert!(
        connection
            .batch_execute(
                "INSERT INTO request_record (
                        request_id, api_key_id, api_key_name, api_key_prefix, api_key_last4,
                        operation, downstream_protocol, stream_mode, downstream_method,
                        status, terminal_stage, visibility,
                        received_at, completed_at, total_duration_ms
                     ) VALUES (
                        'df1cc9e5-12f7-45eb-a020-71a0b742fefd',
                        1, 'key', 'cyde', 'last',
                        'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                        'SUCCESS', 'downstream_send', 'headers_committed',
                        100, 110, 10
                     );",
            )
            .is_err(),
        "PostgreSQL must reject success without a target/upstream snapshot"
    );
}
