use super::*;

async fn assert_v11_v12_receipts_and_logical_snapshots_coexist(database: &TestDatabase) {
    let runtime = database.runtime();
    let received_at = 1_700_100_000_000;

    let v11 = envelope(models_list_record_fixture(
        "1d1cc9e5-12f7-45eb-a020-71a0b742fef1",
        received_at,
    ));
    let direct_v12 = envelope_v12(models_list_record_fixture(
        "2d1cc9e5-12f7-45eb-a020-71a0b742fef2",
        received_at + 1,
    ));
    let mut logical_record =
        success_record("3d1cc9e5-12f7-45eb-a020-71a0b742fef3", received_at + 2);
    logical_record.logical_model = Some(LogicalModelSnapshot {
        id: 601,
        name: "public-model".to_string(),
        revision: 7,
    });
    let logical_v12 = envelope_v12(logical_record);

    for envelope in [
        VersionedEvidenceEnvelope::from(v11.clone()),
        VersionedEvidenceEnvelope::from(direct_v12.clone()),
        VersionedEvidenceEnvelope::from(logical_v12.clone()),
    ] {
        assert!(matches!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
                .await
                .expect("versioned Envelope should persist"),
            PersistOutcome::Inserted { .. }
        ));
    }

    assert_eq!(
        evidence_storage_facts(database, v11.request_id().as_str())
            .await
            .receipt_schema_version,
        Some(11)
    );
    assert_eq!(
        evidence_storage_facts(database, direct_v12.request_id().as_str())
            .await
            .receipt_schema_version,
        Some(12)
    );
    assert_eq!(
        evidence_storage_facts(database, logical_v12.request_id().as_str())
            .await
            .receipt_schema_version,
        Some(12)
    );

    let legacy_row =
        RequestRecordRepository::get_by_request_id(runtime.as_ref(), v11.request_id().as_str())
            .await
            .unwrap();
    assert_eq!(legacy_row.logical_model_id, None);
    assert_eq!(legacy_row.logical_model_name_snapshot, None);
    assert_eq!(legacy_row.logical_model_revision, None);

    let direct_row = RequestRecordRepository::get_by_request_id(
        runtime.as_ref(),
        direct_v12.request_id().as_str(),
    )
    .await
    .unwrap();
    assert_eq!(direct_row.logical_model_id, None);
    assert_eq!(direct_row.logical_model_name_snapshot, None);
    assert_eq!(direct_row.logical_model_revision, None);

    let logical_row = RequestRecordRepository::get_by_request_id(
        runtime.as_ref(),
        logical_v12.request_id().as_str(),
    )
    .await
    .unwrap();
    assert_eq!(logical_row.logical_model_id, Some(601));
    assert_eq!(
        logical_row.logical_model_name_snapshot.as_deref(),
        Some("public-model")
    );
    assert_eq!(logical_row.logical_model_revision, Some(7));

    assert!(matches!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &v11)
            .await
            .expect("historical V11 receipt should still verify exactly"),
        PersistOutcome::AlreadyPersisted { .. }
    ));
    assert!(matches!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &logical_v12)
            .await
            .expect("V12 receipt should be idempotent"),
        PersistOutcome::AlreadyPersisted { .. }
    ));

    let mut changed_record = logical_v12.request_record().clone();
    changed_record.logical_model.as_mut().unwrap().revision = 8;
    let changed = envelope_v12(changed_record);
    assert_ne!(changed.content_sha256(), logical_v12.content_sha256());
    assert!(matches!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &changed)
            .await
            .expect("changed immutable Logical snapshot should conflict"),
        PersistOutcome::Conflict {
            conflict_kind: EvidenceConflictKind::ConflictingTerminal,
            ..
        }
    ));
}

#[tokio::test]
async fn sqlite_v11_v12_receipts_and_logical_snapshots_coexist() {
    let database = TestDatabase::new_sqlite_default("evidence-v11-v12-coexist.sqlite").await;
    assert_v11_v12_receipts_and_logical_snapshots_coexist(&database).await;
}

#[tokio::test]
#[ignore = "requires a destructive dedicated PostgreSQL 17 CYDER_R51_POSTGRES_URL database"]
async fn postgres_v11_v12_receipts_and_logical_snapshots_coexist() {
    const POSTGRES_URL_ENV: &str = "CYDER_R51_POSTGRES_URL";
    let database_url = std::env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be set for the PostgreSQL test"));
    let database = TestDatabase::new_postgres(&database_url).await;
    assert_v11_v12_receipts_and_logical_snapshots_coexist(&database).await;
}

#[tokio::test]
async fn sqlite_persist_envelope_is_atomic_idempotent_and_first_writer_wins() {
    let database = TestDatabase::new_sqlite_default("evidence-persist-envelope.sqlite").await;
    let runtime = database.runtime();
    assert_eq!(runtime.backend(), DatabaseBackendKind::Sqlite);
    assert!(runtime.background_capacity() >= 1);

    let request_id = "0a1cc9e5-12f7-45eb-a020-71a0b742fef0";
    let received_at = 1_700_000_001_000;
    let first_envelope = full_diagnostic_envelope(success_record(request_id, received_at));
    let inserted = RequestRecordRepository::persist_envelope(runtime.as_ref(), &first_envelope)
        .await
        .expect("first Envelope should persist");
    let request_record_id = match inserted {
        PersistOutcome::Inserted {
            request_record_id, ..
        } => request_record_id,
        other => panic!("first persistence returned {other:?}"),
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
        crate::usage_fact::UsageFactRepository::load_for_request_record(
            runtime.as_ref(),
            request_record_id,
        )
        .await
        .expect("persisted UsageFact should load"),
        first_envelope.usage_fact().cloned(),
    );
    let persisted_artifacts =
        RequestRecordRepository::get_artifacts_by_request_id(runtime.as_ref(), request_id)
            .await
            .expect("typed Artifact metadata should reconstruct");
    assert_eq!(persisted_artifacts.len(), 2);
    assert_eq!(
        persisted_artifacts
            .iter()
            .map(|artifact| artifact.initial_manifest.clone())
            .collect::<Vec<_>>(),
        first_envelope.artifact_initial_manifests(),
    );
    assert_eq!(
        persisted_artifacts
            .iter()
            .map(|artifact| artifact.object_state)
            .collect::<Vec<_>>(),
        vec![
            ArtifactObjectStateV4::Present,
            ArtifactObjectStateV4::NotCreated,
        ],
    );
    assert_eq!(
        first_facts.record_persisted_at,
        first_facts.receipt_persisted_at
    );
    let first_diagnostic_facts = diagnostic_storage_facts(&database, request_id).await;
    assert_eq!(first_diagnostic_facts, full_diagnostic_storage_facts());

    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &first_envelope)
            .await
            .expect("exact Envelope should be idempotent"),
        PersistOutcome::AlreadyPersisted { request_record_id }
    );
    assert_eq!(
        evidence_storage_facts(&database, request_id).await,
        first_facts,
        "exact persistence must not rewrite receipt or Record"
    );
    assert_eq!(
        diagnostic_storage_facts(&database, request_id).await,
        first_diagnostic_facts,
        "exact persistence must not reinsert diagnostic rows"
    );

    let conflict = conflicting_envelope(&first_envelope);
    assert_ne!(conflict.content_sha256(), first_envelope.content_sha256());
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &conflict)
            .await
            .expect("conflicting Envelope is a typed outcome"),
        PersistOutcome::Conflict {
            existing_request_record_id: request_record_id,
            conflict_kind: EvidenceConflictKind::ConflictingTerminal,
        }
    );
    assert_eq!(
        evidence_storage_facts(&database, request_id).await,
        first_facts,
        "conflict must preserve the first writer"
    );
    assert_eq!(
        diagnostic_storage_facts(&database, request_id).await,
        first_diagnostic_facts,
        "conflict must preserve the first diagnostic set"
    );
    let diagnostic_conflict = conflicting_diagnostic_envelope(&first_envelope);
    assert_ne!(
        diagnostic_conflict.content_sha256(),
        first_envelope.content_sha256()
    );
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &diagnostic_conflict)
            .await
            .expect("diagnostic-only digest difference is a typed conflict"),
        PersistOutcome::Conflict {
            existing_request_record_id: request_record_id,
            conflict_kind: EvidenceConflictKind::ConflictingTerminal,
        }
    );
    assert_eq!(
        diagnostic_storage_facts(&database, request_id).await,
        first_diagnostic_facts
    );
    let usage_conflict = conflicting_usage_envelope(&first_envelope);
    assert_ne!(
        usage_conflict.content_sha256(),
        first_envelope.content_sha256()
    );
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &usage_conflict)
            .await
            .expect("UsageFact-only digest difference is a typed conflict"),
        PersistOutcome::Conflict {
            existing_request_record_id: request_record_id,
            conflict_kind: EvidenceConflictKind::ConflictingTerminal,
        }
    );
    assert_eq!(
        evidence_storage_facts(&database, request_id).await,
        first_facts
    );

    let legacy_id = "0b1cc9e5-12f7-45eb-a020-71a0b742fef1";
    let legacy_record = models_list_record_fixture(legacy_id, received_at + 1);
    let legacy = RequestRecordRepository::insert_record_without_receipt_for_test(
        runtime.as_ref(),
        &legacy_record,
    )
    .await
    .expect("Record-without-receipt fixture should insert");
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope(legacy_record),)
            .await
            .expect("Record-without-receipt collision is a typed outcome"),
        PersistOutcome::Conflict {
            existing_request_record_id: legacy.record_id,
            conflict_kind: EvidenceConflictKind::RecordWithoutReceipt,
        }
    );
    let legacy_facts = evidence_storage_facts(&database, legacy_id).await;
    assert_eq!(legacy_facts.record_count, 1);
    assert_eq!(legacy_facts.usage_fact_count, 0);
    assert_eq!(legacy_facts.receipt_count, 0);
    assert_eq!(legacy_facts.artifact_count, 0);
    assert_eq!(legacy_facts.receipt_schema_version, None);
    assert_eq!(legacy_facts.receipt_artifact_count, None);
    assert_eq!(legacy_facts.receipt_usage_fact_present, None);
}

#[tokio::test]
async fn sqlite_gateway_shutdown_error_code_round_trips_and_filters_after_constraint_migration() {
    let database = TestDatabase::new_sqlite_default("gateway-shutdown-error-code.sqlite").await;
    let runtime = database.runtime();
    let request_id = "9a1cc9e5-12f7-45eb-a020-71a0b742fef9";
    let mut record = success_record(request_id, 1_700_000_009_000);
    record.upstream_outcome = UpstreamOutcome::Indeterminate;
    record.downstream_http_status = Some(503);
    record.outcome = TerminalOutcome::cancelled(
        ExecutionStage::UpstreamResponse,
        ResponseVisibility::NotVisible,
        ErrorFacts::try_new(
            ProxyErrorCode::GatewayShutdownError,
            503,
            None,
            None,
            "The gateway is shutting down.",
        )
        .expect("gateway shutdown error facts should be valid"),
    )
    .expect("gateway shutdown should form a cancelled terminal outcome");
    let shutdown_envelope = envelope(record);

    RequestRecordRepository::persist_envelope(runtime.as_ref(), &shutdown_envelope)
        .await
        .expect("gateway shutdown Envelope should persist");

    let row = RequestRecordRepository::get_by_request_id(runtime.as_ref(), request_id)
        .await
        .expect("gateway shutdown RequestRecord should read back");
    assert_eq!(row.status, RequestRecordStatus::Cancelled);
    assert_eq!(row.error_code.as_deref(), Some("gateway_shutdown_error"));
    assert_eq!(row.error_http_status, Some(503));
    assert_eq!(row.downstream_http_status, Some(503));

    let page = RequestRecordRepository::list(
        runtime.as_ref(),
        RequestRecordListQuery {
            filters: RequestRecordListFilters {
                error_code: Some(ProxyErrorCode::GatewayShutdownError),
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .await
    .expect("typed gateway shutdown error filter should query");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].request_id, request_id);
    assert_eq!(page.items[0].status, RequestRecordStatus::Cancelled);
    assert_eq!(
        page.items[0].error_code.as_deref(),
        Some("gateway_shutdown_error")
    );
}

#[tokio::test]
async fn sqlite_usage_fact_settlement_is_atomic_exactly_once_and_gap_explicit() {
    let database = TestDatabase::new_sqlite_default("usage-fact-settlement.sqlite").await;
    let runtime = database.runtime();
    let api_key_id = create_rollup_api_key(&database).await;
    let occurred_at = 1_744_000_000_000;

    let exact_record = record_for_api_key(
        "3a1cc9e5-12f7-45eb-a020-71a0b742fef0",
        occurred_at,
        api_key_id,
    );
    let exact = envelope_with_usage(
        exact_record,
        Some(usage_fact(
            UsageProducerProfile::OpenAiGeneration,
            &[
                (UsageMeter::TokenUncachedInput, 12),
                (UsageMeter::TokenCacheRead, 3),
                (UsageMeter::TokenOutput, 5),
            ],
            UsageFinality::Final,
        )),
    );
    let exact_record_id = match RequestRecordRepository::persist_envelope(runtime.as_ref(), &exact)
        .await
        .expect("complete UsageFact should settle")
    {
        PersistOutcome::Inserted {
            request_record_id, ..
        } => request_record_id,
        other => panic!("complete UsageFact persistence returned {other:?}"),
    };

    let partial = envelope_with_usage(
        record_for_api_key(
            "3b1cc9e5-12f7-45eb-a020-71a0b742fef1",
            occurred_at + 1,
            api_key_id,
        ),
        Some(usage_fact(
            UsageProducerProfile::OpenAiGeneration,
            &[(UsageMeter::TokenUncachedInput, 7)],
            UsageFinality::NonFinal,
        )),
    );
    RequestRecordRepository::persist_envelope(runtime.as_ref(), &partial)
        .await
        .expect("partial UsageFact should settle its known subtotal");

    let mut models_record =
        models_list_record_fixture("3c1cc9e5-12f7-45eb-a020-71a0b742fef2", occurred_at + 2);
    models_record.api_key.id = api_key_id;
    let models = envelope_with_usage(models_record, None);
    RequestRecordRepository::persist_envelope(runtime.as_ref(), &models)
        .await
        .expect("non-dispatched ModelsList should settle as known zero without a gap");

    let mut count_tokens_record = record_for_api_key(
        "3d1cc9e5-12f7-45eb-a020-71a0b742fef3",
        occurred_at + 3,
        api_key_id,
    );
    count_tokens_record.operation = RequestOperation::CountTokens;
    let count_tokens_source = count_tokens_record
        .target
        .as_mut()
        .and_then(|target| target.source.as_mut())
        .expect("CountTokens fixture should retain its source");
    count_tokens_source.profile_type = UpstreamProfileType::Gemini;
    count_tokens_source.upstream_protocol = UpstreamProtocol::Gemini;
    let count_tokens = envelope_with_usage(
        count_tokens_record,
        Some(usage_fact(
            UsageProducerProfile::GeminiCountTokens,
            &[],
            UsageFinality::NonFinal,
        )),
    );
    RequestRecordRepository::persist_envelope(runtime.as_ref(), &count_tokens)
        .await
        .expect("CountTokens should settle as natural known zero without a gap");

    let mut failed_record = record_for_api_key(
        "3e1cc9e5-12f7-45eb-a020-71a0b742fef4",
        occurred_at + 4,
        api_key_id,
    );
    failed_record.upstream_outcome = UpstreamOutcome::Failed;
    failed_record.downstream_http_status = Some(502);
    failed_record.outcome = TerminalOutcome::error(
        ExecutionStage::UpstreamResponse,
        ResponseVisibility::NotVisible,
        ErrorFacts::try_new(
            ProxyErrorCode::UpstreamServiceError,
            502,
            None,
            None,
            "upstream failed after reporting partial usage",
        )
        .expect("failed outcome facts should be valid"),
    )
    .expect("failed outcome should be valid");
    let failed = envelope_with_usage(
        failed_record,
        Some(usage_fact(
            UsageProducerProfile::OpenAiGeneration,
            &[(UsageMeter::TokenOutput, 3)],
            UsageFinality::NonFinal,
        )),
    );
    RequestRecordRepository::persist_envelope(runtime.as_ref(), &failed)
        .await
        .expect("failed request should settle its known subtotal");

    let mut cancelled_record = record_for_api_key(
        "3f1cc9e5-12f7-45eb-a020-71a0b742fef5",
        occurred_at + 5,
        api_key_id,
    );
    cancelled_record.upstream_outcome = UpstreamOutcome::Indeterminate;
    cancelled_record.downstream_http_status = Some(499);
    cancelled_record.outcome = TerminalOutcome::cancelled(
        ExecutionStage::DownstreamSend,
        ResponseVisibility::BodyStarted,
        ErrorFacts::try_new(
            ProxyErrorCode::ClientCancelledError,
            499,
            None,
            None,
            "client cancelled after partial usage",
        )
        .expect("cancelled outcome facts should be valid"),
    )
    .expect("cancelled outcome should be valid");
    let cancelled = envelope_with_usage(
        cancelled_record,
        Some(usage_fact(
            UsageProducerProfile::OpenAiGeneration,
            &[(UsageMeter::TokenOutput, 4)],
            UsageFinality::NonFinal,
        )),
    );
    RequestRecordRepository::persist_envelope(runtime.as_ref(), &cancelled)
        .await
        .expect("cancelled request should settle its known subtotal");

    let expected = ApiKeyRollupStorageFacts {
        daily_request_count: 6,
        daily_known_token_lower_bound: 34,
        daily_token_usage_gap_count: 3,
        monthly_request_count: 6,
        monthly_known_token_lower_bound: 34,
        monthly_token_usage_gap_count: 3,
    };
    assert_eq!(
        api_key_rollup_storage_facts(&database, api_key_id, occurred_at).await,
        expected,
        "daily and monthly settlement must use canonical meters only"
    );

    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &exact)
            .await
            .expect("duplicate completion should resolve by immutable RequestRecord identity"),
        PersistOutcome::AlreadyPersisted {
            request_record_id: exact_record_id,
        }
    );
    assert_eq!(
        api_key_rollup_storage_facts(&database, api_key_id, occurred_at).await,
        expected,
        "duplicate completion must not settle a second time"
    );
}

#[tokio::test]
async fn sqlite_persist_envelope_writes_four_manifests_fact_and_v11_receipt_atomically() {
    let database = TestDatabase::new_sqlite_default("evidence-four-artifact-envelope.sqlite").await;
    let runtime = database.runtime();
    let request_id = "0d1cc9e5-12f7-45eb-a020-71a0b742fefd";
    let record = models_list_record_fixture(request_id, 1_700_000_001_500);
    let manifests = four_artifact_manifests(&record.request_id);
    let envelope = EvidenceEnvelopeV11::try_new(
        record.request_id.clone(),
        record,
        Vec::new(),
        manifests.clone(),
    )
    .expect("four-Artifact Envelope V11 should be valid");

    RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
        .await
        .expect("four-Artifact Envelope V11 should persist");
    let facts = evidence_storage_facts(&database, request_id).await;
    assert_eq!(facts.record_count, 1);
    assert_eq!(facts.usage_fact_count, 0);
    assert_eq!(facts.receipt_count, 1);
    assert_eq!(facts.artifact_count, 4);
    assert_eq!(facts.receipt_schema_version, Some(11));
    assert_eq!(facts.receipt_artifact_count, Some(4));
    assert_eq!(facts.receipt_usage_fact_present, Some(false));
    assert_eq!(facts.receipt_cost_fact_present, Some(false));
    assert_eq!(facts.receipt_credit_settlement_present, Some(false));
    assert_eq!(facts.receipt_credit_transaction_count, Some(0));

    let persisted =
        RequestRecordRepository::get_artifacts_by_request_id(runtime.as_ref(), request_id)
            .await
            .expect("four typed Artifact manifests should reconstruct");
    assert_eq!(persisted.len(), 4);
    for manifest in manifests {
        assert!(
            persisted
                .iter()
                .any(|artifact| artifact.initial_manifest == manifest)
        );
    }
}

#[tokio::test]
async fn sqlite_v11_initial_cost_reported_and_receipt_are_atomic_and_restart_idempotent() {
    let database = TestDatabase::new_sqlite_default("evidence-v11-initial-cost.sqlite").await;
    let request_id = "0e1cc9e5-12f7-45eb-a020-71a0b742fefe";
    let envelope = rated_envelope_with_children(
        success_record(request_id, 1_700_000_001_700),
        Vec::new(),
        Vec::new(),
    );
    let runtime = database.runtime();
    let request_record_id =
        match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("V11 initial aggregate should persist")
        {
            PersistOutcome::Inserted {
                request_record_id, ..
            } => request_record_id,
            other => panic!("unexpected initial persistence outcome: {other:?}"),
        };
    let facts = evidence_storage_facts(&database, request_id).await;
    assert_eq!(facts.record_count, 1);
    assert_eq!(facts.usage_fact_count, 1);
    assert_eq!(facts.cost_fact_count, 1);
    assert!(facts.cost_fact_line_count > 0);
    assert!(facts.cost_fact_issue_count > 0);
    assert_eq!(facts.reported_cost_evidence_count, 1);
    assert_eq!(facts.receipt_count, 1);
    assert_eq!(facts.receipt_schema_version, Some(11));
    assert_eq!(facts.receipt_usage_fact_present, Some(true));
    assert_eq!(facts.receipt_cost_fact_present, Some(true));
    assert_eq!(facts.receipt_credit_settlement_present, Some(false));
    assert_eq!(facts.receipt_credit_transaction_count, Some(0));

    let persisted = CostFactRepository::load(runtime.as_ref(), request_record_id)
        .await
        .expect("CostFact should load")
        .expect("CostFact should exist");
    assert_eq!(persisted.fact, *envelope.initial_cost_fact().unwrap());
    assert_eq!(
        ReportedCostEvidenceRepository::load(runtime.as_ref(), request_record_id)
            .await
            .expect("reported evidence should load")
            .unwrap()
            .evidence,
        *envelope.reported_cost_evidence().unwrap(),
    );
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("same-runtime duplicate should resolve"),
        PersistOutcome::AlreadyPersisted { request_record_id },
    );

    let restarted = DatabaseRuntime::connect(
        database.database_url(),
        1,
        crate::DatabaseIoConfig::default(),
        Arc::clone(runtime.id_generator()),
    )
    .await
    .expect("restarted SQLite runtime should connect");
    assert_eq!(
        RequestRecordRepository::persist_envelope(&restarted, &envelope)
            .await
            .expect("post-restart duplicate should resolve from the V11 receipt"),
        PersistOutcome::AlreadyPersisted { request_record_id },
    );
    assert_eq!(
        CostFactRepository::load(&restarted, request_record_id)
            .await
            .expect("post-restart CostFact should load")
            .is_some(),
        true,
        "duplicate persistence must retain exactly one CostFact",
    );
}

#[tokio::test]
async fn sqlite_v11_metered_credit_settlement_debits_and_projects_exactly_once() {
    let database = TestDatabase::new_sqlite_default("evidence-v11-credit-settlement.sqlite").await;
    let request_id = "111cc9e5-12f7-45eb-a020-71a0b742fe11";
    let (envelope, before) =
        metered_credit_envelope(&database, success_record(request_id, 1_700_000_002_000)).await;
    let settlement_draft = envelope.credit_settlement().unwrap().clone();
    let transaction_draft = *envelope.credit_transaction().unwrap();
    let mutation = *envelope.credit_balance_projection().unwrap();
    let runtime = database.runtime();
    let (request_record_id, committed) =
        match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("metered V11 aggregate should persist")
        {
            PersistOutcome::Inserted {
                request_record_id,
                credit_account: Some(account),
            } => (request_record_id, account),
            other => panic!("unexpected metered persistence outcome: {other:?}"),
        };

    assert_eq!(committed.id, before.id);
    assert_eq!(
        committed.projection.revision,
        before.projection.revision + 1
    );
    assert_eq!(
        committed.projection.available_amount_picos,
        before.projection.available_amount_picos + mutation.available_amount_delta_picos,
    );
    assert_eq!(
        committed.projection.consumed_amount_picos,
        before.projection.consumed_amount_picos + mutation.consumed_amount_delta_picos,
    );
    assert_eq!(
        committed.projection.unknown_exposure_count,
        before.projection.unknown_exposure_count + mutation.unknown_exposure_delta,
    );
    assert!(committed.projection.last_transaction_id.is_some());

    let settlement =
        CreditAccountRepository::load_settlement_by_request(runtime.as_ref(), request_record_id)
            .await
            .expect("CreditSettlement should load")
            .expect("CreditSettlement should exist");
    assert_eq!(settlement.credit_account_id, before.id);
    assert_eq!(settlement.fx_rate_fact_id, settlement_draft.fx_rate_fact_id);
    assert_eq!(settlement.status, settlement_draft.status);
    assert_eq!(
        settlement.source_amount_picos,
        settlement_draft.source_amount_picos
    );
    assert_eq!(
        settlement.converted_amount_picos,
        settlement_draft.converted_amount_picos,
    );
    assert_eq!(
        settlement.unknown_exposure_delta,
        settlement_draft.unknown_exposure_delta,
    );
    let transactions =
        CreditAccountRepository::list_transactions(runtime.as_ref(), before.id, None, 10)
            .await
            .expect("CreditTransactions should list");
    assert_eq!(transactions.items.len(), 2, "opening grant plus one debit");
    assert_eq!(transactions.items[0].kind, CreditTransactionKind::CostDebit);
    assert_eq!(
        transactions.items[0].amount_picos,
        transaction_draft.amount_picos
    );
    assert_eq!(
        transactions.items[0].request_record_id,
        Some(request_record_id)
    );
    assert_eq!(
        RequestRecordRepository::load_request_ids_by_record_ids(
            runtime.as_ref(),
            &[request_record_id],
        )
        .await
        .expect("request IDs for credit transactions should load")
        .get(&request_record_id)
        .map(String::as_str),
        Some(request_id),
    );
    let facts = evidence_storage_facts(&database, request_id).await;
    assert_eq!(facts.receipt_credit_settlement_present, Some(true));
    assert_eq!(facts.receipt_credit_transaction_count, Some(1));
    assert!(
        CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
            .await
            .expect("credit projection should audit")
            .consistent
    );

    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("duplicate metered V11 aggregate should resolve"),
        PersistOutcome::AlreadyPersisted { request_record_id },
    );
    assert_eq!(
        CreditAccountRepository::load(runtime.as_ref(), before.id)
            .await
            .unwrap()
            .unwrap(),
        committed,
        "duplicate persistence must not project twice",
    );
    assert_eq!(
        CreditAccountRepository::list_transactions(runtime.as_ref(), before.id, None, 10)
            .await
            .unwrap()
            .items
            .len(),
        2,
        "duplicate persistence must not create a second debit",
    );
}

#[tokio::test]
async fn admitted_metered_terminal_settles_after_its_api_key_is_deleted() {
    let database =
        TestDatabase::new_sqlite_default("evidence-v11-credit-api-key-delete-settlement.sqlite")
            .await;
    let request_id = "161cc9e5-12f7-45eb-a020-71a0b742fe16";
    let (envelope, before) =
        metered_credit_envelope(&database, success_record(request_id, 1_700_000_002_025)).await;
    let runtime = database.runtime();

    crate::api_key::ApiKeyRepository::delete(runtime.as_ref(), before.api_key_id)
        .await
        .expect("API key delete should close the admitted request's account");
    let closed = CreditAccountRepository::load(runtime.as_ref(), before.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(closed.status, CreditAccountStatus::Closed);
    assert_eq!(closed.revision, before.revision + 1);

    let committed = RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
        .await
        .expect("already-admitted terminal evidence must survive API key deletion");
    let request_record_id = match committed {
        PersistOutcome::Inserted {
            request_record_id,
            credit_account: Some(account),
        } => {
            assert_eq!(account.status, CreditAccountStatus::Closed);
            request_record_id
        }
        other => panic!("unexpected deleted-key persistence outcome: {other:?}"),
    };
    assert!(
        CreditAccountRepository::load_settlement_by_request(runtime.as_ref(), request_record_id,)
            .await
            .unwrap()
            .is_some()
    );
    let audit = CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
        .await
        .unwrap();
    assert!(audit.consistent);
    assert_eq!(audit.transaction_count, 2);
    assert_eq!(audit.settlement_count, 1);
}

#[tokio::test]
async fn sqlite_v11_metered_credit_precommit_transient_retry_commits_exactly_once() {
    let database =
        TestDatabase::new_sqlite_default("evidence-v11-credit-precommit-retry.sqlite").await;
    let request_id = "151cc9e5-12f7-45eb-a020-71a0b742fe15";
    let (envelope, before) =
        metered_credit_envelope(&database, success_record(request_id, 1_700_000_002_050)).await;
    let runtime = database.runtime();

    assert_eq!(
        RequestRecordRepository::persist_envelope_with_failpoint(
            runtime.as_ref(),
            &envelope,
            PersistEnvelopeFailpoint::BeforeTransactionTransient,
        )
        .await,
        Err(EvidencePersistenceError::Transient {
            category: EvidenceErrorCategory::Execution,
        }),
    );
    let failed_facts = evidence_storage_facts(&database, request_id).await;
    assert_eq!(failed_facts.record_count, 0);
    assert_eq!(failed_facts.cost_fact_count, 0);
    assert_eq!(failed_facts.receipt_count, 0);
    assert_eq!(
        CreditAccountRepository::load(runtime.as_ref(), before.id)
            .await
            .unwrap()
            .unwrap(),
        before,
    );
    let failed_audit = CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
        .await
        .unwrap();
    assert!(failed_audit.consistent);
    assert_eq!(failed_audit.transaction_count, 1);
    assert_eq!(failed_audit.settlement_count, 0);

    let (request_record_id, committed) =
        match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("retry after a pre-commit transient failure should persist")
        {
            PersistOutcome::Inserted {
                request_record_id,
                credit_account: Some(account),
            } => (request_record_id, account),
            other => panic!("unexpected retry persistence outcome: {other:?}"),
        };
    let committed_facts = evidence_storage_facts(&database, request_id).await;
    assert_eq!(committed_facts.record_count, 1);
    assert_eq!(committed_facts.cost_fact_count, 1);
    assert_eq!(committed_facts.receipt_count, 1);
    assert_eq!(
        committed_facts.receipt_credit_settlement_present,
        Some(true)
    );
    assert_eq!(committed_facts.receipt_credit_transaction_count, Some(1));
    assert_eq!(
        committed.projection.revision,
        before.projection.revision + 1
    );
    let committed_audit = CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
        .await
        .unwrap();
    assert!(committed_audit.consistent);
    assert_eq!(committed_audit.transaction_count, 2);
    assert_eq!(committed_audit.settlement_count, 1);

    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("post-retry duplicate should resolve from the receipt"),
        PersistOutcome::AlreadyPersisted { request_record_id },
    );
    assert_eq!(
        CreditAccountRepository::load(runtime.as_ref(), before.id)
            .await
            .unwrap()
            .unwrap(),
        committed,
    );
    let duplicate_audit = CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
        .await
        .unwrap();
    assert!(duplicate_audit.consistent);
    assert_eq!(duplicate_audit.transaction_count, 2);
    assert_eq!(duplicate_audit.settlement_count, 1);
}

#[tokio::test]
async fn sqlite_v11_metered_credit_failpoints_roll_back_the_whole_evidence_transaction() {
    for (index, failpoint) in [
        PersistEnvelopeFailpoint::AfterCreditTransactionInsert,
        PersistEnvelopeFailpoint::AfterCreditSettlementInsert,
        PersistEnvelopeFailpoint::AfterCreditProjectionUpdate,
    ]
    .into_iter()
    .enumerate()
    {
        let database = TestDatabase::new_sqlite_default(&format!(
            "evidence-v11-credit-failpoint-{index}.sqlite"
        ))
        .await;
        let request_id = format!("121cc9e5-12f7-45eb-a020-{index:012x}");
        let (envelope, before) = metered_credit_envelope(
            &database,
            success_record(&request_id, 1_700_000_002_100 + index as i64 * 100),
        )
        .await;
        let runtime = database.runtime();
        assert_eq!(
            RequestRecordRepository::persist_envelope_with_failpoint(
                runtime.as_ref(),
                &envelope,
                failpoint,
            )
            .await,
            Err(EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Invariant,
            }),
        );
        assert_eq!(
            evidence_storage_facts(&database, &request_id)
                .await
                .record_count,
            0
        );
        assert_eq!(
            CreditAccountRepository::load(runtime.as_ref(), before.id)
                .await
                .unwrap()
                .unwrap(),
            before,
        );
        let audit = CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
            .await
            .unwrap();
        assert!(audit.consistent);
        assert_eq!(audit.transaction_count, 1);
        assert_eq!(audit.settlement_count, 0);
    }
}

#[tokio::test]
async fn sqlite_v11_concurrent_duplicate_metered_envelopes_create_one_debit() {
    async fn persist_with_retry(
        runtime: &DatabaseRuntime,
        envelope: &EvidenceEnvelopeV11,
    ) -> PersistOutcome {
        for attempt in 0..20 {
            match RequestRecordRepository::persist_envelope(runtime, envelope).await {
                Ok(outcome) => return outcome,
                Err(error) if error.is_transient() && attempt < 19 => {
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                }
                Err(error) => panic!("concurrent persistence did not recover: {error:?}"),
            }
        }
        unreachable!("bounded retry loop must return")
    }

    let database = TestDatabase::new_sqlite(
        "evidence-v11-credit-concurrent.sqlite",
        4,
        crate::DatabaseIoConfig::default(),
    )
    .await;
    let request_id = "131cc9e5-12f7-45eb-a020-71a0b742fe13";
    let (envelope, before) =
        metered_credit_envelope(&database, success_record(request_id, 1_700_000_002_500)).await;
    let runtime = database.runtime();
    let (left, right) = tokio::join!(
        persist_with_retry(runtime.as_ref(), &envelope),
        persist_with_retry(runtime.as_ref(), &envelope),
    );
    let outcomes = [left, right];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, PersistOutcome::Inserted { .. }))
            .count(),
        1,
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, PersistOutcome::AlreadyPersisted { .. }))
            .count(),
        1,
    );
    let audit = CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
        .await
        .unwrap();
    assert!(audit.consistent);
    assert_eq!(audit.transaction_count, 2, "opening grant plus one debit");
    assert_eq!(audit.settlement_count, 1);
}

#[tokio::test]
async fn sqlite_v11_one_hundred_concurrent_metered_terminals_preserve_every_debit() {
    async fn persist_with_retry(
        runtime: &DatabaseRuntime,
        envelope: EvidenceEnvelopeV11,
    ) -> PersistOutcome {
        for attempt in 0..20 {
            match RequestRecordRepository::persist_envelope(runtime, &envelope).await {
                Ok(outcome) => return outcome,
                Err(error) if error.is_transient() && attempt < 19 => {
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                }
                Err(error) => panic!("concurrent persistence did not recover: {error:?}"),
            }
        }
        unreachable!("bounded retry loop must return")
    }

    const TERMINAL_COUNT: usize = 100;
    const RECEIVED_AT: i64 = 1_700_000_003_000;
    let started = std::time::Instant::now();
    let database = TestDatabase::new_sqlite(
        "evidence-v11-credit-100-concurrent.sqlite",
        1,
        crate::DatabaseIoConfig::default(),
    )
    .await;
    let first_request_id = "76000000-0000-4000-8000-000000000000";
    let (first, before) =
        metered_credit_envelope(&database, success_record(first_request_id, RECEIVED_AT)).await;
    let mutation = *first
        .credit_balance_projection()
        .expect("metered terminal must mutate the projection");
    let cost = first
        .initial_cost_fact()
        .expect("metered terminal must carry a CostFact");
    // Normal SQLite METERED persistence executes 19 fixed statements plus one
    // insert per CostFact line/issue. Transaction-control statements are not
    // counted, matching the repository query-count constants.
    let statements_per_terminal = 19 + cost.lines().len() + cost.issues().len();
    let observed_at = RECEIVED_AT - 10;
    let mut envelopes = Vec::with_capacity(TERMINAL_COUNT);
    envelopes.push(first);
    for ordinal in 1..TERMINAL_COUNT {
        let request_id = format!("76000000-0000-4000-8000-{ordinal:012}");
        let base = rated_envelope_with_children(
            success_record(&request_id, RECEIVED_AT + ordinal as i64),
            Vec::new(),
            Vec::new(),
        );
        envelopes.push(attach_metered_credit_context(base, &before, observed_at));
    }

    let runtime = database.runtime();
    let persistence_window = Arc::new(tokio::sync::Semaphore::new(8));
    let tasks = envelopes.into_iter().map(|envelope| {
        let runtime = Arc::clone(&runtime);
        let persistence_window = Arc::clone(&persistence_window);
        tokio::spawn(async move {
            let _permit = persistence_window
                .acquire_owned()
                .await
                .expect("bounded persistence window should remain open");
            persist_with_retry(runtime.as_ref(), envelope).await
        })
    });
    let outcomes = join_all(tasks).await;
    assert_eq!(outcomes.len(), TERMINAL_COUNT);
    assert!(outcomes.into_iter().all(|result| matches!(
        result.expect("metered persistence task should join"),
        PersistOutcome::Inserted { .. }
    )));

    let audit = CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
        .await
        .expect("100-terminal projection should audit");
    assert!(audit.consistent);
    assert_eq!(audit.transaction_count, TERMINAL_COUNT + 1);
    assert_eq!(audit.settlement_count, TERMINAL_COUNT);
    assert_eq!(
        audit.stored.revision,
        before.projection.revision + TERMINAL_COUNT as i64
    );
    assert_eq!(
        audit.stored.available_amount_picos,
        before.projection.available_amount_picos
            + mutation.available_amount_delta_picos * TERMINAL_COUNT as i64
    );
    assert_eq!(
        audit.stored.consumed_amount_picos,
        before.projection.consumed_amount_picos
            + mutation.consumed_amount_delta_picos * TERMINAL_COUNT as i64
    );
    eprintln!(
        "R7.6 performance: fixture=100 concurrent METERED terminals; elapsed_ms={}; query_count={}; peak_rss_kib={}; transaction_count={}; settlement_count={}",
        started.elapsed().as_millis(),
        statements_per_terminal * TERMINAL_COUNT + CREDIT_PROJECTION_AUDIT_QUERY_COUNT,
        crate::test_support::process_peak_resident_kib().unwrap_or(0),
        audit.transaction_count,
        audit.settlement_count,
    );
}

#[tokio::test]
async fn sqlite_v11_model_free_cost_fact_is_atomic_without_credit_settlement() {
    let database = TestDatabase::new_sqlite_default("evidence-v11-model-free.sqlite").await;
    let request_id = "101cc9e5-12f7-45eb-a020-71a0b742fe10";
    let envelope = model_free_envelope(success_record(request_id, 1_700_000_001_900));
    let runtime = database.runtime();
    let request_record_id =
        match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("FREE V11 aggregate should persist")
        {
            PersistOutcome::Inserted {
                request_record_id, ..
            } => request_record_id,
            other => panic!("unexpected FREE persistence outcome: {other:?}"),
        };
    let facts = evidence_storage_facts(&database, request_id).await;
    assert_eq!(facts.record_count, 1);
    assert_eq!(facts.usage_fact_count, 1);
    assert_eq!(facts.cost_fact_count, 1);
    assert_eq!(facts.cost_fact_line_count, 0);
    assert_eq!(facts.cost_fact_issue_count, 0);
    assert_eq!(facts.reported_cost_evidence_count, 1);
    assert_eq!(facts.receipt_schema_version, Some(11));
    assert_eq!(facts.receipt_cost_fact_present, Some(true));
    assert_eq!(facts.receipt_credit_settlement_present, Some(false));
    assert_eq!(facts.receipt_credit_transaction_count, Some(0));
    let persisted = CostFactRepository::load(runtime.as_ref(), request_record_id)
        .await
        .expect("FREE CostFact should load")
        .expect("FREE CostFact should exist");
    assert_eq!(persisted.fact.billing_mode(), BillingMode::Free);
    assert_eq!(
        persisted.fact.non_billable_reason(),
        Some(CostNonBillableReason::ModelFree),
    );
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("duplicate FREE envelope should resolve"),
        PersistOutcome::AlreadyPersisted { request_record_id },
    );
}

#[tokio::test]
async fn sqlite_v11_resolution_failure_persists_queryable_rating_failed_fact() {
    let database = TestDatabase::new_sqlite_default("evidence-v11-rating-failed.sqlite").await;
    let record = success_record("0f1cc9e5-12f7-45eb-a020-71a0b742feff", 1_700_000_001_800);
    let usage = usage_fact(
        UsageProducerProfile::OpenAiGeneration,
        &[(UsageMeter::TokenUncachedInput, 7)],
        UsageFinality::NonFinal,
    );
    let target = record.target.as_ref().unwrap();
    let source = target.source.as_ref().unwrap();
    let context = RatingContextSnapshot::try_new(
        record
            .timing
            .received_at
            .saturating_add(record.timing.upstream_request_sent_after_ms.unwrap_or(0)),
        target.provider.id,
        target.model.id,
        source.id,
        Some(RateCardBindingSnapshot::try_new(target.model.id, 9, 901).unwrap()),
        None,
        None,
        RatingContextState::ResolutionFailed,
    )
    .unwrap();
    let cost = rate_cost_fact(RatingEngineInput {
        request_outcome: RatingRequestOutcome::Succeeded,
        usage: &usage,
        context: Some(&context),
    })
    .unwrap();
    assert_eq!(
        cost.status(),
        cyder_domain::cost::rating::RatingStatus::RatingFailed
    );
    let reported = ReportedCostEvidence::try_new(
        ReportedCostProfile::None,
        ReportedCostState::Absent,
        None,
        None,
        None,
        None,
        None,
        record.timing.completed_at,
    )
    .unwrap();
    let envelope = EvidenceEnvelopeV11::try_new_with_cost_evidence(
        record.request_id.clone(),
        record,
        Some(usage),
        Some(context),
        Some(cost),
        Some(reported),
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let request_record_id =
        match RequestRecordRepository::persist_envelope(database.runtime().as_ref(), &envelope)
            .await
            .unwrap()
        {
            PersistOutcome::Inserted {
                request_record_id, ..
            } => request_record_id,
            other => panic!("unexpected rating-failed persistence outcome: {other:?}"),
        };
    let persisted = CostFactRepository::load(database.runtime().as_ref(), request_record_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        persisted.fact.status(),
        cyder_domain::cost::rating::RatingStatus::RatingFailed
    );
    assert_eq!(
        persisted.fact.issues()[0].code,
        cyder_domain::cost::rating::RatingIssueCode::ContextResolutionFailed,
    );
}

#[tokio::test]
async fn sqlite_transaction_failpoints_rollback_record_every_detail_and_receipt() {
    let database = TestDatabase::new_sqlite_default("evidence-transaction-rollback.sqlite").await;
    let runtime = database.runtime();
    let api_key_id = create_rollup_api_key(&database).await;

    for (index, failpoint) in [
        PersistEnvelopeFailpoint::BeforeRequestRecordInsert,
        PersistEnvelopeFailpoint::BeforeRequestRecordUrlSnapshotInsert,
        PersistEnvelopeFailpoint::AfterRequestRecordInsert,
        PersistEnvelopeFailpoint::AfterUsageFactInsert,
        PersistEnvelopeFailpoint::AfterInitialCostFactInsert,
        PersistEnvelopeFailpoint::AfterInitialCostFactLineInsert,
        PersistEnvelopeFailpoint::AfterInitialCostFactIssueInsert,
        PersistEnvelopeFailpoint::AfterReportedCostEvidenceInsert,
        PersistEnvelopeFailpoint::AfterApiKeyRollupInsert,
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
        let request_id = format!("1a1cc9e5-12f7-45eb-a020-{index:012x}");
        let occurred_at = 1_700_000_002_000 + index as i64;
        let envelope = full_rated_diagnostic_envelope(record_for_api_key(
            &request_id,
            occurred_at,
            api_key_id,
        ));
        assert_eq!(
            RequestRecordRepository::persist_envelope_with_failpoint(
                runtime.as_ref(),
                &envelope,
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
            request_record_url_snapshot_count(&database).await,
            0,
            "RequestRecord parent/URL child must roll back together"
        );
        assert_eq!(
            diagnostic_storage_facts(&database, &request_id).await,
            empty_diagnostic_storage_facts()
        );
        assert_eq!(
            api_key_rollup_storage_facts(&database, api_key_id, occurred_at).await,
            ApiKeyRollupStorageFacts {
                daily_request_count: 0,
                daily_known_token_lower_bound: 0,
                daily_token_usage_gap_count: 0,
                monthly_request_count: 0,
                monthly_known_token_lower_bound: 0,
                monthly_token_usage_gap_count: 0,
            },
            "rollup writes must roll back with every Envelope failpoint"
        );
    }
}

#[tokio::test]
async fn sqlite_ambiguous_commit_and_concurrent_races_resolve_by_receipt() {
    let database = TestDatabase::new_sqlite(
        "evidence-ambiguous-race.sqlite",
        1,
        crate::DatabaseIoConfig::default(),
    )
    .await;
    let runtime = database.runtime();
    assert_eq!(runtime.background_capacity(), 1);

    let ambiguous_id = "2a1cc9e5-12f7-45eb-a020-71a0b742fef0";
    let ambiguous =
        full_diagnostic_envelope(models_list_record_fixture(ambiguous_id, 1_700_000_003_000));
    let ambiguous_outcome = RequestRecordRepository::persist_envelope_with_failpoint(
        runtime.as_ref(),
        &ambiguous,
        PersistEnvelopeFailpoint::AfterCommitAmbiguous,
    )
    .await
    .expect("ambiguous post-commit result should resolve through receipt");
    let ambiguous_record_id = match ambiguous_outcome {
        PersistOutcome::AlreadyPersisted { request_record_id } => request_record_id,
        other => panic!("ambiguous commit resolved as {other:?}"),
    };
    assert_eq!(
        evidence_storage_facts(&database, ambiguous_id)
            .await
            .receipt_count,
        1
    );
    assert_eq!(
        diagnostic_storage_facts(&database, ambiguous_id).await,
        full_diagnostic_storage_facts()
    );

    let same_id = "2b1cc9e5-12f7-45eb-a020-71a0b742fef1";
    let same = Arc::new(full_diagnostic_envelope(models_list_record_fixture(
        same_id,
        1_700_000_003_001,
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
        .expect("one same-digest contender should insert");
    assert_insert_and_idempotent(&outcomes, same_record_id);
    assert_eq!(
        diagnostic_storage_facts(&database, same_id).await,
        full_diagnostic_storage_facts()
    );

    let conflict_id = "2c1cc9e5-12f7-45eb-a020-71a0b742fef2";
    let first =
        full_diagnostic_envelope(models_list_record_fixture(conflict_id, 1_700_000_003_002));
    let second = conflicting_envelope(&first);
    let (left, right) = tokio::join!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &first),
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &second),
    );
    let outcomes = [left.unwrap(), right.unwrap()];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, PersistOutcome::Inserted { .. }))
            .count(),
        1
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
        "different-digest SQLite outcomes: {outcomes:?}"
    );
    assert_eq!(
        evidence_storage_facts(&database, conflict_id)
            .await
            .receipt_count,
        1
    );
    assert_eq!(
        diagnostic_storage_facts(&database, conflict_id).await,
        full_diagnostic_storage_facts()
    );
    assert!(ambiguous_record_id > 0);
}
