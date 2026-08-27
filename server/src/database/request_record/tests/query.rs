use super::*;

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
            "version": 2,
            "received_at": 1,
            "record_id": 1,
            "filters_fingerprint": fingerprint,
        }),
        serde_json::json!({
            "version": 1,
            "received_at": -1,
            "record_id": 1,
            "filters_fingerprint": fingerprint,
        }),
        serde_json::json!({
            "version": 1,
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
}

#[tokio::test]
async fn sqlite_repository_inserts_once_reads_by_request_id_and_rejects_update() {
    let database =
        crate::database::TestDatabase::new_sqlite_default("request-record-immutable.sqlite").await;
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
async fn sqlite_keyset_list_has_no_duplicates_or_gaps_for_equal_timestamps() {
    let database =
        crate::database::TestDatabase::new_sqlite_default("request-record-keyset.sqlite").await;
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
async fn sqlite_list_applies_every_typed_filter_and_range() {
    let database =
        crate::database::TestDatabase::new_sqlite_default("request-record-filters.sqlite").await;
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
            received_at_to: Some(received_at),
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
        crate::database::TestDatabase::new_sqlite_default("request-record-constraints.sqlite")
            .await;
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
    crate::database::TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_SMOKE_DATABASE,
        "postgres",
    );
    let database = crate::database::TestDatabase::new_postgres(&database_url).await;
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
