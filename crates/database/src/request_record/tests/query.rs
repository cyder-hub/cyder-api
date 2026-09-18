use super::*;
use cyder_domain::request_evidence::{
    DiagnosticDetailV5, DiagnosticEventV5, TransformAction, TransformFailureOrigin,
    TransformIssueDetailV3, TransformOutcomeKind, TransformPhase, TransformProjectionOutcome,
    TransformReasonCode, TransformSegmentSummaryDetailV3, TransformSegmentV3,
    TransformSemanticUnit,
};

#[test]
fn cursor_round_trip_is_bound_to_terminal_filters() {
    let filters = RequestRecordListFilters {
        provider_id: Some(201),
        transform_outcome: Some(TransformProjectionOutcome::Lossy),
        ..Default::default()
    };
    let cursor = KeysetCursor {
        received_at: 1_700_000_000_000,
        record_id: 42,
    };
    let fingerprint = filters_fingerprint(&filters).unwrap();
    let encoded = encode_cursor(cursor, &fingerprint).expect("cursor should encode");
    assert!(!encoded.contains('='));
    assert_eq!(decode_cursor(&encoded, &fingerprint).unwrap(), cursor);
    let changed_fingerprint = filters_fingerprint(&RequestRecordListFilters {
        provider_id: Some(202),
        ..filters
    })
    .unwrap();
    assert_eq!(
        decode_cursor(&encoded, &changed_fingerprint),
        Err(CursorCodecError::FilterMismatch)
    );
}

#[tokio::test]
async fn terminal_record_reads_nested_identity_and_rejects_mutation() {
    let database = TestDatabase::new_sqlite_default("request-record-terminal-read.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let record = success_record("2f1cc9e5-12f7-45eb-a020-71a0b742fef2", 1_700_000_000_000);
    let inserted = RequestRecordRepository::insert(runtime.as_ref(), &record)
        .await
        .expect("record should persist");

    assert_eq!(inserted.api_key.id, 101);
    assert_eq!(inserted.api_key.version_id, record.api_key().version_id);
    let target = inserted.target.as_ref().expect("successful target");
    assert_eq!(target.provider.id, 201);
    assert_eq!(target.provider.version_id, 202);
    assert_eq!(target.model.id, 301);
    assert_eq!(target.model.version_id, 302);
    let api = target.channel_api.as_ref().unwrap();
    assert_eq!(api.identity.provider_version_id(), 202);
    assert_eq!(api.identity.model_version_id(), 302);
    assert_eq!(
        api.identity.request_contract(),
        cyder_domain::channel::ApiRequestContractId::ChatCompletions
    );
    assert_eq!(
        inserted.provider_credential.as_ref().map(|value| value.id),
        Some(501)
    );
    assert_eq!(inserted.completed_at().unwrap() - inserted.received_at, 50);
    assert!(
        api.actual_upstream_url.as_deref().is_some_and(
            |target| target.starts_with("https://upstream.example/v1/chat/completions")
        )
    );

    assert!(
        database
            .execute_sqlite_batch(format!(
                "UPDATE request_record SET status = 'ERROR' WHERE request_id = '{}';",
                record.request_id().as_str()
            ))
            .await
            .is_err(),
        "terminal RequestRecord rows must be immutable"
    );
}

#[tokio::test]
async fn keyset_list_and_terminal_identity_filters_are_exact() {
    let database = TestDatabase::new_sqlite_default("request-record-terminal-list.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    for (offset, request_id) in [
        "3f1cc9e5-12f7-45eb-a020-71a0b742fef1",
        "3f1cc9e5-12f7-45eb-a020-71a0b742fef2",
        "3f1cc9e5-12f7-45eb-a020-71a0b742fef3",
    ]
    .into_iter()
    .enumerate()
    {
        let mut record = success_record(request_id, 1_700_000_000_100)
            .facts()
            .clone();
        if offset == 0 {
            record.logical_model = Some(
                LogicalModelSnapshot::try_new(601, 602, "public-model".to_string(), 7).unwrap(),
            );
        }
        RequestRecordRepository::persist_envelope(
            runtime.as_ref(),
            &envelope(RequestRecord::try_new(record).unwrap()),
        )
        .await
        .expect("fixture should persist");
    }

    let first = RequestRecordRepository::list(
        runtime.as_ref(),
        RequestRecordListQuery {
            limit: Some(2),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let second = RequestRecordRepository::list(
        runtime.as_ref(),
        RequestRecordListQuery {
            cursor: first.next_cursor.clone(),
            limit: Some(2),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let ids = first
        .items
        .iter()
        .chain(second.items.iter())
        .map(|row| row.request_id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 3);

    for filters in [
        RequestRecordListFilters {
            provider_id: Some(201),
            ..Default::default()
        },
        RequestRecordListFilters {
            model_id: Some(301),
            ..Default::default()
        },
        RequestRecordListFilters {
            channel_type: Some(cyder_domain::channel::ChannelType::Openai),
            api_id: Some(cyder_domain::channel::ChannelApiId::ChatCompletions),
            ..Default::default()
        },
        RequestRecordListFilters {
            provider_credential_id: Some(501),
            ..Default::default()
        },
    ] {
        assert_eq!(
            RequestRecordRepository::list(
                runtime.as_ref(),
                RequestRecordListQuery {
                    filters,
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .items
            .len(),
            3
        );
    }
    let logical = RequestRecordRepository::list(
        runtime.as_ref(),
        RequestRecordListQuery {
            filters: RequestRecordListFilters {
                logical_model_id: Some(601),
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(logical.items.len(), 1);
    let snapshot = logical.items[0].logical_model.as_ref().unwrap();
    assert_eq!(snapshot.version_id, 602);
    assert_eq!(snapshot.version_no, 7);
}

#[tokio::test]
async fn numbered_list_keeps_a_stable_snapshot_across_pages() {
    let database = TestDatabase::new_sqlite_default("request-record-numbered-list.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    for suffix in 1..=5 {
        let request_id = format!("95040000-0000-4000-8000-{suffix:012}");
        RequestRecordRepository::persist_envelope(
            runtime.as_ref(),
            &envelope(success_record(&request_id, 1_700_950_000_000 + suffix)),
        )
        .await
        .expect("numbered pagination fixture should persist");
    }

    let first = RequestRecordRepository::list(
        runtime.as_ref(),
        RequestRecordListQuery {
            page: Some(1),
            page_size: Some(2),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(first.page, Some(1));
    assert_eq!(first.page_size, Some(2));
    assert_eq!(first.total, Some(5));
    assert_eq!(first.items.len(), 2);
    assert!(first.next_cursor.is_none());
    let snapshot_at = first
        .snapshot_at
        .expect("first page should establish a snapshot");

    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    RequestRecordRepository::persist_envelope(
        runtime.as_ref(),
        &envelope(success_record(
            "95040000-0000-4000-8000-000000000006",
            1_700_950_000_100,
        )),
    )
    .await
    .expect("newer fixture should persist after the snapshot");

    let second = RequestRecordRepository::list(
        runtime.as_ref(),
        RequestRecordListQuery {
            page: Some(2),
            page_size: Some(2),
            snapshot_at: Some(snapshot_at),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(second.page, Some(2));
    assert_eq!(second.total, Some(5));
    assert_eq!(second.snapshot_at, Some(snapshot_at));
    assert_eq!(second.items.len(), 2);
    assert!(first.items.iter().all(|left| {
        second
            .items
            .iter()
            .all(|right| left.record_id() != right.record_id())
    }));
}

fn transform_summary(outcome: TransformOutcomeKind) -> TransformSegmentSummaryDetailV3 {
    let mut counts = [0_u64; 7];
    counts[match outcome {
        TransformOutcomeKind::Passthrough => 0,
        TransformOutcomeKind::Lossless => 1,
        TransformOutcomeKind::ControlledLossMinor => 2,
        TransformOutcomeKind::ControlledLossMajor => 3,
        TransformOutcomeKind::ExplicitReject => 4,
        TransformOutcomeKind::FatalError => 5,
        TransformOutcomeKind::ObservationDegraded => 6,
    }] = 1;
    TransformSegmentSummaryDetailV3 {
        segment: TransformSegmentV3::Request,
        total_fact_count: 1,
        internal_retained_count: 1,
        internal_dropped_count: 0,
        issue_group_retained_count: u32::from(matches!(
            outcome,
            TransformOutcomeKind::ControlledLossMinor | TransformOutcomeKind::FatalError
        )),
        omitted_fatal_issue_fact_count: 0,
        omitted_reject_issue_fact_count: 0,
        omitted_major_loss_issue_fact_count: 0,
        omitted_observation_degraded_issue_fact_count: 0,
        omitted_minor_loss_issue_fact_count: 0,
        passthrough_count: counts[0],
        lossless_count: counts[1],
        controlled_loss_minor_count: counts[2],
        controlled_loss_major_count: counts[3],
        explicit_reject_count: counts[4],
        fatal_error_count: counts[5],
        observation_degraded_count: counts[6],
        highest_outcome: outcome,
    }
}

fn transform_events(
    request_id: RequestRecordId,
    outcome: TransformOutcomeKind,
) -> Vec<DiagnosticEventV5> {
    let mut collector = DiagnosticCollectorV5::new(request_id);
    let mut details = Vec::new();
    if matches!(
        outcome,
        TransformOutcomeKind::ControlledLossMinor | TransformOutcomeKind::FatalError
    ) {
        details.push(DiagnosticDetailV5::TransformIssueGrouped(
            TransformIssueDetailV3 {
                segment: TransformSegmentV3::Request,
                phase: TransformPhase::RequestEncode,
                semantic_unit: TransformSemanticUnit::RequestEnvelope,
                outcome,
                action: if outcome == TransformOutcomeKind::FatalError {
                    TransformAction::Terminate
                } else {
                    TransformAction::Drop
                },
                reason_code: TransformReasonCode::UnsupportedContent,
                occurrence_count: 1,
                first_internal_sequence: 1,
                failure_origin: (outcome == TransformOutcomeKind::FatalError)
                    .then_some(TransformFailureOrigin::InternalInvariant),
            },
        ));
    }
    details.push(DiagnosticDetailV5::TransformSegmentSummarized(
        transform_summary(outcome),
    ));
    collector
        .record_transform_segment(
            ExecutionStage::Transform,
            1,
            TransformSegmentV3::Request,
            details,
        )
        .expect("transform fixture should validate");
    collector.into_events()
}

#[tokio::test]
async fn terminal_transform_projections_drive_filters_and_aggregates() {
    let database =
        TestDatabase::new_sqlite_default("request-record-transform-projection.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    for (request_id, raw_outcome) in [
        (
            "84040000-0000-4000-8000-000000000001",
            TransformOutcomeKind::Lossless,
        ),
        (
            "84040000-0000-4000-8000-000000000002",
            TransformOutcomeKind::ControlledLossMinor,
        ),
        (
            "84040000-0000-4000-8000-000000000003",
            TransformOutcomeKind::FatalError,
        ),
    ] {
        let record = success_record(request_id, 1_700_840_000_000);
        let diagnostics = transform_events(record.request_id().clone(), raw_outcome);
        let mut input = envelope_input(record);
        input.diagnostic_events = diagnostics;
        let envelope = EvidenceEnvelopeV16::try_new(input).unwrap();
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .unwrap();
    }

    for outcome in TransformProjectionOutcome::ALL {
        let page = RequestRecordRepository::list(
            runtime.as_ref(),
            RequestRecordListQuery {
                filters: RequestRecordListFilters {
                    transform_outcome: Some(outcome),
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(page.items.len(), 1, "projection {outcome:?}");
    }

    let summary = crate::transform_diagnostics::TransformDiagnosticsRepository::global_summary(
        runtime.as_ref(),
        1_700_840_000_000,
        1_700_840_000_001,
    )
    .await
    .unwrap();
    assert_eq!(summary.scope_request_count, 3);
    assert_eq!(summary.classified_request_count, 3);
    assert_eq!(summary.attention_request_count, 2);
    assert_eq!(summary.top_issues.len(), 2);
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL 17 database"]
async fn postgres_terminal_repository_matches_sqlite_contract() {
    const URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
    const DATABASE: &str = "cyder_schema_test";
    let database_url = std::env::var(URL_ENV)
        .unwrap_or_else(|_| panic!("{URL_ENV} must point to the dedicated PostgreSQL database"));
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&database_url).await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let request_id = "af1cc9e5-12f7-45eb-a020-71a0b742fefa";
    RequestRecordRepository::insert(
        runtime.as_ref(),
        &success_record(request_id, 1_700_000_000_200),
    )
    .await
    .expect("PostgreSQL record should persist");
    let fetched = RequestRecordRepository::get_by_request_id(runtime.as_ref(), request_id)
        .await
        .expect("PostgreSQL terminal record should load");
    assert_eq!(fetched.status, RequestRecordStatus::Success);
    assert_eq!(
        fetched.target.as_ref().map(|target| target.provider.id),
        Some(201)
    );
    frozen_policy_survives_current_configuration_changes(&database).await;
}

async fn frozen_policy_survives_current_configuration_changes(database: &TestDatabase) {
    use crate::provider::ProviderVersionedRepository;
    use cyder_domain::{
        channel::{
            ChannelApiId, ChannelConfig, ChannelType, GenerationApiPolicy, KnownApiRootConfig,
        },
        provider::ProviderVersionDraft,
    };
    let runtime = database.runtime();
    let record = success_record("c41cc9e5-12f7-45eb-a020-71a0b742fef2", 1_700_000_000_500);
    let old_api = record.target().unwrap().channel_api.as_ref().unwrap();
    let old_policy = old_api.generation_api_policy().unwrap().clone();
    let old_proof = old_api.generation_selection().unwrap().clone();
    let before = ProviderVersionedRepository::get(runtime.as_ref(), 201)
        .await
        .unwrap();
    let override_policy = GenerationApiPolicy::try_new(
        ChannelType::Openai,
        ChannelApiId::Responses,
        [ChannelApiId::ChatCompletions],
    )
    .unwrap();
    let config = ChannelConfig::Openai(KnownApiRootConfig {
        generation_api_policy: override_policy.clone(),
        ..KnownApiRootConfig::default()
    });
    ProviderVersionedRepository::update_provider(
        runtime.as_ref(),
        201,
        before.root.revision,
        203,
        2,
        ProviderVersionDraft {
            name: before.current.name.clone(),
            is_enabled: true,
            credential_selection_mode: before.current.credential_selection_mode.clone(),
            channel_type: ChannelType::Openai,
            config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: config,
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        ProviderVersionedRepository::get(runtime.as_ref(), 201)
            .await
            .unwrap()
            .current
            .channel_config
            .generation_api_policy(),
        &override_policy
    );

    let new_request_id = "c51cc9e5-12f7-45eb-a020-71a0b742fef2";
    let new_identity = cyder_domain::channel::FrozenChannelApiIdentity::try_new_current(
        cyder_domain::channel::FrozenChannelApiIdentityInput {
            provider_id: 201,
            provider_version_id: 203,
            model_id: 301,
            model_version_id: 302,
            api: cyder_domain::channel::ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses,
            },
            request_contract: cyder_domain::channel::ApiRequestContractId::Responses,
            rules_version: cyder_domain::channel::CHANNEL_RULES_VERSION,
        },
    )
    .unwrap();
    let credential = cyder_domain::provider::ProviderCredentialSummary {
        id: 501,
        provider_id: 201,
        credential_form: cyder_domain::channel::ChannelCredentialForm::ApiKey,
        description: None,
        key_prefix: "sk-test".into(),
        key_last4: "test".into(),
        is_enabled: true,
        created_at: 1,
        updated_at: 1,
    };
    let new_patch = cyder_domain::request_evidence::FrozenRequestPatchSnapshot::capture(
        new_identity,
        &cyder_domain::request_patch::evaluate_request_patch_variants_for_channel(
            &[],
            201,
            ChannelType::Openai,
            cyder_domain::channel::ApiRequestContractId::Responses,
            Some(301),
            None,
        ),
    )
    .unwrap();
    let make_current_record = |request_id: &str, policy: GenerationApiPolicy| {
        let mut facts = success_record(request_id, 1_700_000_000_550)
            .facts()
            .clone();
        let target = facts.target.as_mut().unwrap();
        target.provider.version_id = 203;
        target.channel_api = Some(cyder_domain::request_evidence::SelectedChannelApiSnapshot::current_with_policy_for_test(
            new_identity, DownstreamProtocol::Openai, Some(&credential), Some(new_patch.clone()), policy,
        ).unwrap());
        facts.upstream.as_mut().unwrap().request_url =
            cyder_domain::request_evidence::normalize_url("https://upstream.example/v1/responses");
        RequestRecord::try_new(facts).unwrap()
    };
    let new_record = make_current_record(new_request_id, override_policy.clone());
    assert_eq!(
        new_record
            .target()
            .unwrap()
            .channel_api
            .as_ref()
            .unwrap()
            .selection_reason(),
        cyder_domain::request_evidence::ChannelApiSelectionReason::InstanceDefault
    );
    RequestRecordRepository::insert(runtime.as_ref(), &new_record)
        .await
        .unwrap();
    let forged_id = "c61cc9e5-12f7-45eb-a020-71a0b742fef2";
    let forged = envelope(make_current_record(
        forged_id,
        GenerationApiPolicy::initial(ChannelType::Openai),
    ));
    let error = RequestRecordRepository::persist_envelope(runtime.as_ref(), &forged)
        .await
        .unwrap_err();
    assert!(
        !error.is_transient(),
        "self-consistent proof from another policy must be rejected permanently"
    );
    assert!(
        matches!(
            RequestRecordRepository::get_by_request_id(runtime.as_ref(), forged_id).await,
            Err(PersistenceError::NotFound(_))
        ),
        "policy-source rejection must leave no partial record"
    );

    // The request was captured before the configuration append but persists
    // afterwards. Its API remains legal under its own immutable version.
    RequestRecordRepository::insert(runtime.as_ref(), &record)
        .await
        .unwrap();
    let current = ProviderVersionedRepository::get(runtime.as_ref(), 201)
        .await
        .unwrap();
    let switched = current
        .current
        .channel_config
        .plan_type_switch(ChannelType::Gemini, None)
        .unwrap()
        .config;
    ProviderVersionedRepository::update_provider(
        runtime.as_ref(),
        201,
        current.root.revision,
        204,
        3,
        ProviderVersionDraft {
            name: current.current.name.clone(),
            is_enabled: true,
            credential_selection_mode: current.current.credential_selection_mode.clone(),
            channel_type: ChannelType::Gemini,
            config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: switched,
        },
        None,
    )
    .await
    .unwrap();
    let fetched =
        RequestRecordRepository::get_by_request_id(runtime.as_ref(), record.request_id().as_str())
            .await
            .unwrap();
    let api = fetched.target.unwrap().channel_api.unwrap();
    assert_eq!(api.identity.provider_version_id(), 202);
    assert_eq!(api.identity.api().channel_type, ChannelType::Openai);
    assert_eq!(api.generation_api_policy, Some(old_policy));
    assert_eq!(api.generation_selection, Some(old_proof));
    let fetched_new = RequestRecordRepository::get_by_request_id(runtime.as_ref(), new_request_id)
        .await
        .unwrap();
    let new_api = fetched_new.target.unwrap().channel_api.unwrap();
    assert_eq!(new_api.identity.provider_version_id(), 203);
    assert_eq!(
        new_api.generation_api_policy.unwrap().policy(),
        &override_policy
    );
    assert_eq!(
        new_api.generation_selection.unwrap().selected_api(),
        ChannelApiId::Responses
    );
}

#[tokio::test]
async fn sqlite_generation_history_keeps_capture_policy_after_append_and_type_switch() {
    let database = TestDatabase::new_sqlite_default("request-record-frozen-policy.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    frozen_policy_survives_current_configuration_changes(&database).await;
}
