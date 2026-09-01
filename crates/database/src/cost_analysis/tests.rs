use super::*;
use {
    crate::{
        TestDatabase,
        request_record::{PersistOutcome, RequestRecordRepository, success_record_fixture},
    },
    cyder_domain::request_evidence::EvidenceEnvelopeV11,
};

fn projection_fixture(
    snapshot: &CostAnalysisSourceSnapshot,
    projection_epoch: i64,
    projected_at: i64,
) -> ProjectedCostAnalysisRequest {
    let request = &snapshot.request;
    let upstream_protocol = request.upstream_protocol.map(|value| match value {
        UpstreamProtocol::Openai => "OPENAI".to_string(),
        UpstreamProtocol::Responses => "RESPONSES".to_string(),
        UpstreamProtocol::Anthropic => "ANTHROPIC".to_string(),
        UpstreamProtocol::Gemini => "GEMINI".to_string(),
    });
    let model_kind = request.model_kind.map(|value| match value {
        ModelKind::Chat => "CHAT".to_string(),
        ModelKind::Embedding => "EMBEDDING".to_string(),
        ModelKind::Rerank => "RERANK".to_string(),
    });
    ProjectedCostAnalysisRequest {
        parent: CostAnalysisRequestProjectionRow {
            request_record_id: request.request_record_id,
            projection_epoch,
            source_fingerprint: "a".repeat(64),
            source_changed_at: request.persisted_at,
            projected_at,
            request_id: request.request_id.clone(),
            api_key_id: request.api_key_id,
            api_key_name: request.api_key_name.clone(),
            api_key_prefix: request.api_key_prefix.clone(),
            api_key_last4: request.api_key_last4.clone(),
            provider_id: request.provider_id,
            provider_name: request.provider_name.clone(),
            model_id: request.model_id,
            model_name: request.model_name.clone(),
            source_id: request.source_id,
            source_label: request.source_label.clone(),
            downstream_protocol: match request.downstream_protocol {
                DownstreamProtocol::Openai => "OPENAI".to_string(),
                DownstreamProtocol::Responses => "RESPONSES".to_string(),
                DownstreamProtocol::Anthropic => "ANTHROPIC".to_string(),
                DownstreamProtocol::Gemini => "GEMINI".to_string(),
            },
            upstream_protocol,
            model_kind,
            request_status: request.request_status.as_str().to_string(),
            upstream_dispatched: request.upstream_request_sent_after_ms.is_some(),
            received_at: request.received_at,
            completed_at: request.completed_at,
            // Keep the repository fixture valid when later rows are assigned the
            // first row's event time for keyset-pagination assertions.
            cost_event_at: request.completed_at,
            requested_model_namespace: request.requested_model_namespace.as_str().to_string(),
            requested_model_variant: request.requested_model_variant.as_str().to_string(),
            requested_model_name: request.requested_model_name.clone(),
            base_requested_model_name: request.base_requested_model_name.clone(),
            resolved_patch_suffix: request.resolved_patch_suffix.clone(),
            logical_model_id: request.logical_model_id,
            logical_model_name_snapshot: request.logical_model_name_snapshot.clone(),
            logical_model_revision: request.logical_model_revision,
            rating_status: None,
            context_state: None,
            rate_card_id: None,
            rate_card_version_id: None,
            rate_card_version_number: None,
            promotion_id: None,
            version_currency_code: None,
            calculated_currency_code: None,
            calculated_amount_picos: None,
            known_subtotal_currency_code: None,
            known_subtotal_amount_picos: None,
            local_currency_code: None,
            reported_profile: "NONE".to_string(),
            reported_state: "ABSENT".to_string(),
            reported_currency_code: None,
            reported_amount_picos: None,
        },
        usage: CostAnalysisUsageProjectionRow {
            request_record_id: request.request_record_id,
            projection_epoch,
            usage_billability: None,
            usage_completeness: None,
            usage_finality: None,
            token_uncached_input_quantity: None,
            token_uncached_input_source: None,
            token_cache_write_quantity: None,
            token_cache_write_source: None,
            token_cache_read_quantity: None,
            token_cache_read_source: None,
            token_output_quantity: None,
            token_output_source: None,
            request_count_quantity: None,
            request_count_source: None,
            image_input_count_quantity: None,
            image_input_count_source: None,
            image_output_count_quantity: None,
            image_output_count_source: None,
            reasoning_output_tokens_quantity: None,
            reasoning_output_tokens_source: None,
            image_input_tokens_quantity: None,
            image_input_tokens_source: None,
            image_output_tokens_quantity: None,
            image_output_tokens_source: None,
        },
        gaps: Vec::new(),
    }
}

async fn insert_request(database: &TestDatabase, suffix: u64) -> i64 {
    let request_id = format!("75a50000-0000-4000-8000-{suffix:012x}");
    let record = success_record_fixture(&request_id, 1_000 + i64::try_from(suffix).unwrap());
    let envelope =
        EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
            .expect("repository fixture envelope should be valid");
    match RequestRecordRepository::persist_envelope(database, &envelope)
        .await
        .expect("repository fixture should persist")
    {
        PersistOutcome::Inserted {
            request_record_id, ..
        } => request_record_id,
        outcome => panic!("unexpected repository fixture outcome: {outcome:?}"),
    }
}

async fn snapshot_for(
    database: &TestDatabase,
    request_record_id: i64,
) -> CostAnalysisSourceSnapshot {
    let batch = CostAnalysisRepository::load_source_batch(
        database,
        &[request_record_id],
        DatabaseWorkload::Background,
    )
    .await
    .expect("source snapshot should load");
    assert_eq!(batch.query_count, COST_ANALYSIS_SOURCE_BATCH_QUERY_COUNT);
    assert_eq!(batch.snapshots.len(), 1);
    batch.snapshots.into_iter().next().unwrap()
}

fn add_integrity_gap(projection: &mut ProjectedCostAnalysisRequest) {
    projection.gaps.push(CostAnalysisGapProjectionRow {
        request_record_id: projection.parent.request_record_id,
        ordinal: 0,
        projection_epoch: projection.parent.projection_epoch,
        code: "PROJECTION_INTEGRITY".into(),
        meter: None,
        rule_id: None,
        safe_message: Some("test aggregate gap".into()),
    });
}

async fn repository_contract(database: &TestDatabase) {
    let empty =
        CostAnalysisRepository::load_source_batch(database, &[], DatabaseWorkload::Background)
            .await
            .expect("empty source batch should succeed");
    assert!(empty.snapshots.is_empty());
    assert_eq!(empty.query_count, 0);
    assert!(matches!(
        CostAnalysisRepository::load_source_batch(
            database,
            &vec![1; COST_ANALYSIS_SOURCE_BATCH_MAX + 1],
            DatabaseWorkload::Background,
        )
        .await,
        Err(CostAnalysisRepositoryError::SourceBatchTooLarge)
    ));

    let first_id = insert_request(database, 1).await;
    let second_id = insert_request(database, 2).await;
    let batch = CostAnalysisRepository::load_source_batch(
        database,
        &[second_id, first_id, first_id],
        DatabaseWorkload::Background,
    )
    .await
    .expect("deduplicated source batch should load");
    assert_eq!(batch.query_count, COST_ANALYSIS_SOURCE_BATCH_QUERY_COUNT);
    assert_eq!(batch.snapshots.len(), 2);
    assert!(
        batch
            .snapshots
            .iter()
            .all(|snapshot| snapshot.usage.is_some())
    );
    assert!(
        batch
            .snapshots
            .iter()
            .all(|snapshot| snapshot.reported.is_some())
    );

    let source_v1 = snapshot_for(database, first_id).await;
    let initial = match &source_v1.latest_cost_fact {
        LatestCostFactSource::Valid(cost_fact) => cost_fact.clone(),
        latest => panic!("expected valid CostFact, got {latest:?}"),
    };
    let mut projection_v1 = projection_fixture(&source_v1, 1, initial.created_at + 10);
    projection_v1.parent.requested_model_namespace = "LOGICAL".into();
    projection_v1.parent.requested_model_variant = "SUFFIX".into();
    projection_v1.parent.logical_model_id = Some(707);
    projection_v1.parent.logical_model_name_snapshot = Some("logical-v1".into());
    projection_v1.parent.logical_model_revision = Some(4);
    assert_eq!(
        CostAnalysisRepository::write_projection(
            database,
            &projection_v1,
            DatabaseWorkload::Background,
        )
        .await
        .expect("initial projection should persist"),
        ProjectionWriteOutcome::Inserted
    );
    assert_eq!(
        CostAnalysisRepository::write_projection(
            database,
            &projection_v1,
            DatabaseWorkload::Background,
        )
        .await
        .expect("identical projection should be idempotent"),
        ProjectionWriteOutcome::NoOp
    );

    let mut newer_source = projection_v1.clone();
    newer_source.parent.source_changed_at += 1;
    newer_source.parent.source_fingerprint = "e".repeat(64);
    assert_eq!(
        CostAnalysisRepository::write_projection(
            database,
            &newer_source,
            DatabaseWorkload::Background,
        )
        .await
        .expect("newer source content should replace within the active epoch"),
        ProjectionWriteOutcome::Replaced
    );

    let stored_v4 =
        CostAnalysisRepository::load_projection(database, first_id, DatabaseWorkload::Foreground)
            .await
            .expect("projection should load for query assertions")
            .expect("projection should exist for query assertions");
    assert_eq!(
        stored_v4.parent.source_fingerprint,
        newer_source.parent.source_fingerprint
    );
    let mut conflicting = newer_source.clone();
    conflicting.parent.source_fingerprint = "f".repeat(64);
    assert!(matches!(
        CostAnalysisRepository::write_projection(
            database,
            &conflicting,
            DatabaseWorkload::Background,
        )
        .await,
        Err(CostAnalysisRepositoryError::Integrity(_))
    ));
    let parent = &stored_v4.parent;
    assert!(
        CostAnalysisRepository::load_live_logical_model_ids(
            database,
            &[707],
            DatabaseWorkload::Foreground,
        )
        .await
        .expect("historical logical existence lookup should execute")
        .is_empty(),
        "a projection snapshot must not imply that the current Logical Model still exists",
    );
    let range = CostAnalysisTimeRange::try_new(
        parent.cost_event_at,
        parent.cost_event_at.saturating_add(1),
    )
    .unwrap();
    let matching_filters = vec![
        CostAnalysisFilter {
            api_key_id: Some(parent.api_key_id),
            ..Default::default()
        },
        CostAnalysisFilter {
            provider_id: parent.provider_id,
            ..Default::default()
        },
        CostAnalysisFilter {
            model_id: parent.model_id,
            ..Default::default()
        },
        CostAnalysisFilter {
            source_id: parent.source_id,
            ..Default::default()
        },
        CostAnalysisFilter {
            logical_model_id: parent.logical_model_id,
            ..Default::default()
        },
        CostAnalysisFilter {
            requested_model_namespace: Some(RequestedModelNamespace::Logical),
            ..Default::default()
        },
        CostAnalysisFilter {
            requested_model_variant: Some(RequestedModelVariant::Suffix),
            ..Default::default()
        },
        CostAnalysisFilter {
            downstream_protocol: Some(match parent.downstream_protocol.as_str() {
                "OPENAI" => DownstreamProtocol::Openai,
                "RESPONSES" => DownstreamProtocol::Responses,
                "ANTHROPIC" => DownstreamProtocol::Anthropic,
                "GEMINI" => DownstreamProtocol::Gemini,
                value => panic!("unexpected downstream protocol {value}"),
            }),
            ..Default::default()
        },
        CostAnalysisFilter {
            upstream_protocol: parent
                .upstream_protocol
                .as_deref()
                .map(|value| match value {
                    "OPENAI" => UpstreamProtocol::Openai,
                    "RESPONSES" => UpstreamProtocol::Responses,
                    "ANTHROPIC" => UpstreamProtocol::Anthropic,
                    "GEMINI" => UpstreamProtocol::Gemini,
                    value => panic!("unexpected upstream protocol {value}"),
                }),
            ..Default::default()
        },
        CostAnalysisFilter {
            model_kind: parent.model_kind.as_deref().map(|value| match value {
                "CHAT" => ModelKind::Chat,
                "EMBEDDING" => ModelKind::Embedding,
                "RERANK" => ModelKind::Rerank,
                value => panic!("unexpected model kind {value}"),
            }),
            ..Default::default()
        },
        CostAnalysisFilter {
            request_status: Some(match parent.request_status.as_str() {
                "SUCCESS" => cyder_domain::enums::RequestRecordStatus::Success,
                "ERROR" => cyder_domain::enums::RequestRecordStatus::Error,
                "CANCELLED" => cyder_domain::enums::RequestRecordStatus::Cancelled,
                value => panic!("unexpected request status {value}"),
            }),
            ..Default::default()
        },
        CostAnalysisFilter {
            usage_completeness: stored_v4.usage.usage_completeness.map(|value| match value {
                0 => UsageCompleteness::Partial,
                1 => UsageCompleteness::Complete,
                value => panic!("unexpected usage completeness {value}"),
            }),
            ..Default::default()
        },
        CostAnalysisFilter {
            usage_finality: stored_v4.usage.usage_finality.map(|value| match value {
                0 => UsageFinality::NonFinal,
                1 => UsageFinality::Final,
                value => panic!("unexpected usage finality {value}"),
            }),
            ..Default::default()
        },
        CostAnalysisFilter {
            rating_status: parent.rating_status.as_deref().map(|value| match value {
                "RATED" => RatingStatus::Rated,
                "PARTIALLY_RATED" => RatingStatus::PartiallyRated,
                "UNRATED" => RatingStatus::Unrated,
                "RATING_FAILED" => RatingStatus::RatingFailed,
                "NOT_BILLABLE" => RatingStatus::NotBillable,
                value => panic!("unexpected rating status {value}"),
            }),
            ..Default::default()
        },
        CostAnalysisFilter {
            currency_code: parent
                .local_currency_code
                .as_deref()
                .map(|value| cyder_domain::cost::rate_card::CurrencyCode::parse(value).unwrap()),
            ..Default::default()
        },
    ];
    for filters in &matching_filters {
        assert_eq!(
            CostAnalysisRepository::count_filtered_projections(
                database,
                1,
                range,
                filters,
                DatabaseWorkload::Foreground,
            )
            .await
            .expect("each individual filter should execute"),
            1,
            "individual filter did not match its projected value: {filters:?}",
        );
    }
    let mut combined = CostAnalysisFilter::default();
    for filters in matching_filters {
        combined.api_key_id = combined.api_key_id.or(filters.api_key_id);
        combined.provider_id = combined.provider_id.or(filters.provider_id);
        combined.model_id = combined.model_id.or(filters.model_id);
        combined.source_id = combined.source_id.or(filters.source_id);
        combined.logical_model_id = combined.logical_model_id.or(filters.logical_model_id);
        combined.requested_model_namespace = combined
            .requested_model_namespace
            .or(filters.requested_model_namespace);
        combined.requested_model_variant = combined
            .requested_model_variant
            .or(filters.requested_model_variant);
        combined.downstream_protocol = combined.downstream_protocol.or(filters.downstream_protocol);
        combined.upstream_protocol = combined.upstream_protocol.or(filters.upstream_protocol);
        combined.model_kind = combined.model_kind.or(filters.model_kind);
        combined.request_status = combined.request_status.or(filters.request_status);
        combined.usage_completeness = combined.usage_completeness.or(filters.usage_completeness);
        combined.usage_finality = combined.usage_finality.or(filters.usage_finality);
        combined.rating_status = combined.rating_status.or(filters.rating_status);
        combined.currency_code = combined.currency_code.or(filters.currency_code);
    }
    assert_eq!(
        CostAnalysisRepository::count_filtered_projections(
            database,
            1,
            range,
            &combined,
            DatabaseWorkload::Foreground,
        )
        .await
        .expect("combined filters should execute"),
        1,
    );
    let outside = CostAnalysisTimeRange::try_new(
        parent.cost_event_at.saturating_add(1),
        parent.cost_event_at.saturating_add(2),
    )
    .unwrap();
    assert_eq!(
        CostAnalysisRepository::count_filtered_projections(
            database,
            1,
            outside,
            &CostAnalysisFilter::default(),
            DatabaseWorkload::Foreground,
        )
        .await
        .expect("exclusive end boundary should execute"),
        0,
    );
    let conflicting = CostAnalysisFilter {
        logical_model_id: Some(707),
        requested_model_namespace: Some(RequestedModelNamespace::Direct),
        ..Default::default()
    };
    assert!(matches!(
        CostAnalysisRepository::count_filtered_projections(
            database,
            1,
            range,
            &conflicting,
            DatabaseWorkload::Foreground,
        )
        .await,
        Err(CostAnalysisRepositoryError::Integrity(_))
    ));
    let mismatch = CostAnalysisFilter {
        api_key_id: Some(parent.api_key_id.saturating_add(999)),
        ..Default::default()
    };
    assert_eq!(
        CostAnalysisRepository::count_filtered_projections(
            database,
            1,
            range,
            &mismatch,
            DatabaseWorkload::Foreground,
        )
        .await
        .expect("empty filter result should execute"),
        0,
    );

    let third_id = insert_request(database, 3).await;
    for request_record_id in [second_id, third_id] {
        let source = snapshot_for(database, request_record_id).await;
        let mut projection = projection_fixture(
            &source,
            1,
            stored_v4
                .parent
                .projected_at
                .saturating_add(request_record_id),
        );
        projection.parent.cost_event_at = parent.cost_event_at;
        CostAnalysisRepository::write_projection(
            database,
            &projection,
            DatabaseWorkload::Background,
        )
        .await
        .expect("pagination projection should persist");
    }
    let pagination_range = CostAnalysisTimeRange::try_new(
        parent.cost_event_at,
        parent.cost_event_at.saturating_add(1),
    )
    .unwrap();
    let mut cursor = None;
    let mut paged_ids = Vec::new();
    loop {
        let page = CostAnalysisRepository::scan_filtered_projections(
            database,
            1,
            pagination_range,
            &CostAnalysisFilter::default(),
            cursor,
            1,
            DatabaseWorkload::Foreground,
        )
        .await
        .expect("keyset page should load");
        paged_ids.extend(page.rows.iter().map(|row| row.parent.request_record_id));
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(paged_ids, vec![third_id, second_id, first_id]);
    assert_eq!(paged_ids.iter().copied().collect::<BTreeSet<_>>().len(), 3);
    let post_upgrade_state =
        CostAnalysisRepository::load_state(database, DatabaseWorkload::Foreground)
            .await
            .expect("post-upgrade projection state should load");
    let mut ready_state = post_upgrade_state.clone();
    ready_state.mode = "READY".into();
    ready_state.health = "HEALTHY".into();
    ready_state.consecutive_failures = 0;
    ready_state.last_safe_error_code = None;
    ready_state.updated_at = ready_state.updated_at.saturating_add(1);
    assert!(
        CostAnalysisRepository::compare_and_set_state(
            database,
            post_upgrade_state.active_epoch,
            &post_upgrade_state.mode,
            post_upgrade_state.updated_at,
            &ready_state,
            DatabaseWorkload::Background,
        )
        .await
        .expect("repository fixture should acknowledge its completed V2 projection set")
    );
    let export = CostAnalysisRepository::load_export_snapshot(
        database,
        1,
        pagination_range,
        &CostAnalysisFilter::default(),
        3,
        DatabaseWorkload::Foreground,
    )
    .await
    .expect("exact-limit export snapshot should load");
    assert_eq!(
        export
            .rows
            .iter()
            .map(|row| row.parent.request_record_id)
            .collect::<Vec<_>>(),
        vec![third_id, second_id, first_id],
    );
    assert!(matches!(
        CostAnalysisRepository::load_export_snapshot(
            database,
            1,
            pagination_range,
            &CostAnalysisFilter::default(),
            2,
            DatabaseWorkload::Foreground,
        )
        .await,
        Err(CostAnalysisRepositoryError::ExportScopeTooLarge { count: 3 })
    ));
    let empty_export = CostAnalysisRepository::load_export_snapshot(
        database,
        1,
        outside,
        &CostAnalysisFilter::default(),
        3,
        DatabaseWorkload::Foreground,
    )
    .await
    .expect("empty export snapshot should load");
    assert!(empty_export.rows.is_empty());
    if database.backend() == DatabaseBackendKind::Sqlite {
        let indexed_shapes = [
            ("1 = 1", "idx_cost_analysis_projection_time"),
            (
                "api_key_id = 1",
                "idx_cost_analysis_projection_api_key_time",
            ),
            (
                "provider_id = 1",
                "idx_cost_analysis_projection_provider_time",
            ),
            ("model_id = 1", "idx_cost_analysis_projection_model_time"),
            ("source_id = 1", "idx_cost_analysis_projection_source_time"),
            (
                "logical_model_id = 707",
                "idx_cost_analysis_projection_logical_model_time",
            ),
            (
                "requested_model_namespace = 'LOGICAL'",
                "idx_cost_analysis_projection_requested_namespace_time",
            ),
            (
                "requested_model_variant = 'SUFFIX'",
                "idx_cost_analysis_projection_requested_variant_time",
            ),
            (
                "request_status = 'SUCCESS'",
                "idx_cost_analysis_projection_status_time",
            ),
            (
                "downstream_protocol = 'OPENAI'",
                "idx_cost_analysis_projection_downstream_time",
            ),
            (
                "upstream_protocol = 'OPENAI'",
                "idx_cost_analysis_projection_upstream_time",
            ),
            (
                "model_kind = 'CHAT'",
                "idx_cost_analysis_projection_model_kind_time",
            ),
            (
                "rating_status = 'RATED'",
                "idx_cost_analysis_projection_rating_status_time",
            ),
            (
                "local_currency_code = 'USD'",
                "idx_cost_analysis_projection_currency_time",
            ),
        ];
        for (predicate, expected_index) in indexed_shapes {
            let plan = database.sqlite_query_plan(&format!(
                "SELECT request_record_id FROM cost_analysis_request_projection \
                     WHERE projection_epoch = 1 AND cost_event_at >= 0 \
                       AND cost_event_at < 9223372036854775807 AND {predicate} \
                     ORDER BY cost_event_at DESC, request_record_id DESC LIMIT 201"
            ));
            assert!(
                plan.iter().any(|line| line.contains(expected_index)),
                "query should use {expected_index}: {plan:?}",
            );
            assert!(
                plan.iter().all(|line| !line.contains("USE TEMP B-TREE")),
                "filtered keyset query must not require an unindexed sort: {plan:?}",
            );
        }
        let usage_index_plan = database.sqlite_query_plan(
            "SELECT p.request_record_id
             FROM cost_analysis_request_projection p
             INNER JOIN cost_analysis_usage_projection u
               ON u.request_record_id = p.request_record_id
              AND u.projection_epoch = p.projection_epoch
             WHERE p.projection_epoch = 1 AND p.cost_event_at >= 0
               AND p.cost_event_at < 9223372036854775807
               AND u.usage_completeness = 1
             ORDER BY p.cost_event_at DESC, p.request_record_id DESC LIMIT 201",
        );
        assert!(
            usage_index_plan
                .iter()
                .any(|line| line.contains("idx_cost_analysis_usage_completeness")),
            "usage filter should use the V2 usage child index: {usage_index_plan:?}"
        );
    }

    let state = CostAnalysisRepository::load_state(database, DatabaseWorkload::Foreground)
        .await
        .expect("projection state should load");
    let mut degraded = state.clone();
    degraded.health = "DEGRADED".into();
    degraded.consecutive_failures = 1;
    degraded.last_safe_error_code = Some("TEST_DEGRADED".into());
    degraded.updated_at = degraded.updated_at.saturating_add(1);
    assert!(
        CostAnalysisRepository::compare_and_set_state(
            database,
            state.active_epoch,
            &state.mode,
            state.updated_at,
            &degraded,
            DatabaseWorkload::Background,
        )
        .await
        .expect("matching state CAS should succeed")
    );
    assert!(
        !CostAnalysisRepository::compare_and_set_state(
            database,
            state.active_epoch,
            &state.mode,
            state.updated_at,
            &state,
            DatabaseWorkload::Background,
        )
        .await
        .expect("stale state CAS should report false")
    );
}

#[tokio::test]
async fn sqlite_r54_cost_source_filters_query_plan_atomic_gaps_and_state_cas() {
    let database = TestDatabase::new_sqlite_default("r75-cost-analysis-repository.sqlite").await;
    repository_contract(&database).await;
}

#[tokio::test]
async fn sqlite_projection_v2_writer_failpoint_rolls_back_parent_usage_and_gaps() {
    let database = TestDatabase::new_sqlite_default("r54-cost-v2-writer-rollback.sqlite").await;
    let request_record_id = insert_request(&database, 54_101).await;
    let source = snapshot_for(&database, request_record_id).await;
    let mut projection = projection_fixture(&source, 1, source.request.persisted_at + 1);
    add_integrity_gap(&mut projection);

    CostAnalysisRepository::fail_projection_write_after_parent_once_for_test(
        &projection.parent.request_id,
    );
    assert!(matches!(
        CostAnalysisRepository::write_projection(
            &database,
            &projection,
            DatabaseWorkload::Background,
        )
        .await,
        Err(CostAnalysisRepositoryError::Integrity(_))
    ));
    assert!(
        CostAnalysisRepository::load_projection(
            &database,
            request_record_id,
            DatabaseWorkload::Foreground,
        )
        .await
        .expect("rolled-back projection lookup should succeed")
        .is_none()
    );
    let validation =
        CostAnalysisRepository::validate_rebuild(&database, 1, DatabaseWorkload::Background)
            .await
            .expect("rolled-back aggregate should validate as absent");
    assert_eq!(validation.projection_count, 0);
    assert_eq!(validation.usage_projection_count, 0);
    assert_eq!(validation.orphan_usage_count, 0);
    assert_eq!(validation.orphan_gap_count, 0);
}

#[tokio::test]
async fn sqlite_projection_v2_child_corruption_and_parent_cascade_fail_closed() {
    let database = TestDatabase::new_sqlite_default("r54-cost-v2-integrity.sqlite").await;

    let cascade_id = insert_request(&database, 54_102).await;
    let cascade_source = snapshot_for(&database, cascade_id).await;
    let mut cascade_projection =
        projection_fixture(&cascade_source, 1, cascade_source.request.persisted_at + 1);
    add_integrity_gap(&mut cascade_projection);
    CostAnalysisRepository::write_projection(
        &database,
        &cascade_projection,
        DatabaseWorkload::Background,
    )
    .await
    .expect("cascade aggregate should persist");
    database
        .execute_sqlite_batch(format!(
            "DELETE FROM cost_analysis_request_projection WHERE request_record_id = {cascade_id};"
        ))
        .await
        .expect("projection parent delete should cascade");
    assert_eq!(
        CostAnalysisRepository::write_projection(
            &database,
            &cascade_projection,
            DatabaseWorkload::Background,
        )
        .await
        .expect("cascade must remove child keys so aggregate can be reinserted"),
        ProjectionWriteOutcome::Inserted
    );

    let missing_id = insert_request(&database, 54_103).await;
    let missing_source = snapshot_for(&database, missing_id).await;
    let missing_projection =
        projection_fixture(&missing_source, 1, missing_source.request.persisted_at + 1);
    CostAnalysisRepository::write_projection(
        &database,
        &missing_projection,
        DatabaseWorkload::Background,
    )
    .await
    .expect("missing-child fixture should persist");
    database
        .execute_sqlite_batch(format!(
            "DELETE FROM cost_analysis_usage_projection WHERE request_record_id = {missing_id};"
        ))
        .await
        .expect("usage child corruption fixture should delete");
    assert!(matches!(
        CostAnalysisRepository::load_projection(
            &database,
            missing_id,
            DatabaseWorkload::Foreground,
        )
        .await,
        Err(CostAnalysisRepositoryError::Integrity(_))
    ));
    let missing_validation =
        CostAnalysisRepository::validate_rebuild(&database, 1, DatabaseWorkload::Background)
            .await
            .expect("missing child should produce rebuild validation evidence");
    assert_eq!(missing_validation.projection_count, 2);
    assert_eq!(missing_validation.usage_projection_count, 1);
    assert_eq!(missing_validation.inconsistent_count, 1);
    assert_eq!(missing_validation.orphan_usage_count, 0);

    let wrong_epoch_id = insert_request(&database, 54_104).await;
    let wrong_epoch_source = snapshot_for(&database, wrong_epoch_id).await;
    let wrong_epoch_projection = projection_fixture(
        &wrong_epoch_source,
        1,
        wrong_epoch_source.request.persisted_at + 1,
    );
    CostAnalysisRepository::write_projection(
        &database,
        &wrong_epoch_projection,
        DatabaseWorkload::Background,
    )
    .await
    .expect("wrong-epoch fixture should persist");
    database
        .execute_sqlite_batch(format!(
            "PRAGMA foreign_keys = OFF;
             UPDATE cost_analysis_usage_projection SET projection_epoch = 2
             WHERE request_record_id = {wrong_epoch_id};
             PRAGMA foreign_keys = ON;"
        ))
        .await
        .expect("wrong-epoch corruption fixture should bypass the composite FK");
    assert!(matches!(
        CostAnalysisRepository::load_projection(
            &database,
            wrong_epoch_id,
            DatabaseWorkload::Foreground,
        )
        .await,
        Err(CostAnalysisRepositoryError::Integrity(_))
    ));
    let wrong_epoch_validation =
        CostAnalysisRepository::validate_rebuild(&database, 1, DatabaseWorkload::Background)
            .await
            .expect("wrong epoch should produce rebuild validation evidence");
    assert_eq!(wrong_epoch_validation.projection_count, 3);
    assert_eq!(wrong_epoch_validation.usage_projection_count, 1);
    assert_eq!(wrong_epoch_validation.inconsistent_count, 2);
    assert_eq!(wrong_epoch_validation.orphan_usage_count, 1);

    assert_eq!(
        CostAnalysisRepository::repair_projection_content(
            &database,
            &missing_projection,
            DatabaseWorkload::Background,
        )
        .await
        .expect("missing child should be repairable as one aggregate"),
        ProjectionWriteOutcome::Replaced
    );
    assert_eq!(
        CostAnalysisRepository::repair_projection_content(
            &database,
            &wrong_epoch_projection,
            DatabaseWorkload::Background,
        )
        .await
        .expect("wrong-epoch child should be replaced as one aggregate"),
        ProjectionWriteOutcome::Replaced
    );
    let repaired_validation =
        CostAnalysisRepository::validate_rebuild(&database, 1, DatabaseWorkload::Background)
            .await
            .expect("repaired V2 aggregates should validate");
    assert_eq!(repaired_validation.source_count, 3);
    assert_eq!(repaired_validation.projection_count, 3);
    assert_eq!(repaired_validation.usage_projection_count, 3);
    assert_eq!(repaired_validation.inconsistent_count, 0);
    assert_eq!(repaired_validation.orphan_usage_count, 0);
    assert_eq!(repaired_validation.orphan_gap_count, 0);
}

#[tokio::test]
#[ignore = "requires dedicated PostgreSQL 17 database cyder_r75_migration_test"]
async fn postgres17_r54_cost_source_filters_query_plan_atomic_gaps_and_state_cas() {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must name the dedicated PostgreSQL 17 database");
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        "cyder_r75_migration_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    repository_contract(&database).await;
}
