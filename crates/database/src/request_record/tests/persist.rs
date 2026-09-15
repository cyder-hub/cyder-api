use super::contract::assert_insert_and_idempotent;
use super::*;
use cyder_domain::{
    cost::{
        UsdCostCoverage, UsdFxSnapshot, UsdInitialCapture, UsdSourceCost, UsdValuation,
        rate_card::{
            ChargeTrigger, CurrencyCode, PriceBandV1, PriceItemV1, PriceProfileV1,
            PricingPayloadV1, ValidatedPricingPayloadV1,
        },
        rating::RatingFingerprint,
        rating::{
            RateCardBindingSnapshot, RateCardVersionSnapshot, RatingContextSnapshot,
            RatingContextState, RatingEngineInput, RatingRequestOutcome, encode_cost_fact_detail,
            rate_cost_fact,
        },
    },
    enums::ModelKind,
    request_evidence::EvidenceEnvelopeV14,
    usage::UsageMeter,
};
use std::sync::Arc;

fn envelope_v14_with_unavailable_usd(record: RequestRecord) -> EvidenceEnvelopeV14 {
    let source = UsdSourceCost::try_new(
        UsdCostCoverage::Unknown,
        None,
        None,
        0,
        RatingFingerprint::from_bytes([4; 32]),
        [5; 32],
    )
    .unwrap();
    let valuation = UsdValuation::from_source(&source, None).unwrap();
    let capture = UsdInitialCapture::try_new(source, valuation).unwrap();
    EvidenceEnvelopeV14::try_new_with_usd_capture(
        record.request_id.clone(),
        record,
        None,
        None,
        None,
        None,
        None,
        Some(capture),
        Vec::new(),
        Vec::new(),
    )
    .expect("V14 unavailable USD capture should validate")
}

fn envelope_v14_with_usd_fact(record: RequestRecord) -> EvidenceEnvelopeV14 {
    let usage = usage_fact();
    let pricing = ValidatedPricingPayloadV1::try_new(
        ModelKind::Chat,
        PricingPayloadV1 {
            standard: Some(PriceProfileV1 {
                base: PriceBandV1 {
                    min_total_input_tokens: 0,
                    items: vec![
                        PriceItemV1 {
                            meter: UsageMeter::RequestCount,
                            amount_picos: 0,
                            pricing_quantity: 1,
                            charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                        },
                        PriceItemV1 {
                            meter: UsageMeter::TokenUncachedInput,
                            amount_picos: 3,
                            pricing_quantity: 1,
                            charge_trigger: None,
                        },
                    ],
                },
                tiers: Vec::new(),
            }),
            scheduled: None,
        },
    )
    .unwrap();
    let context = RatingContextSnapshot::try_new(
        record.timing.upstream_request_sent_at.unwrap(),
        record.target.as_ref().unwrap().provider.id,
        record.target.as_ref().unwrap().model.id,
        record.target.as_ref().unwrap().source.as_ref().unwrap().id,
        Some(RateCardBindingSnapshot::try_new(301, 4, 9).unwrap()),
        Some(
            RateCardVersionSnapshot::try_new(
                9,
                10,
                1,
                ModelKind::Chat,
                CurrencyCode::parse("USD").unwrap(),
                1_000,
                pricing,
            )
            .unwrap(),
        ),
        None,
        RatingContextState::Resolved,
    )
    .unwrap();
    let fact = rate_cost_fact(RatingEngineInput {
        request_outcome: RatingRequestOutcome::Succeeded,
        usage: &usage,
        context: Some(&context),
    })
    .unwrap();
    let amount = fact.calculated().unwrap().amount_picos;
    let detail = encode_cost_fact_detail(&fact).unwrap();
    let source = UsdSourceCost::try_new(
        UsdCostCoverage::Complete,
        Some(CurrencyCode::parse("USD").unwrap()),
        Some(amount),
        context.pricing_at(),
        fact.input_fingerprint(),
        *detail.digest().as_bytes(),
    )
    .unwrap();
    let valuation = UsdValuation::from_source(
        &source,
        Some(UsdFxSnapshot::same_currency(context.pricing_at()).unwrap()),
    )
    .unwrap();
    let capture = UsdInitialCapture::try_new(source, valuation).unwrap();
    EvidenceEnvelopeV14::try_new_with_usd_capture(
        record.request_id.clone(),
        record,
        Some(usage),
        None,
        Some(context),
        Some(fact),
        None,
        Some(capture),
        Vec::new(),
        Vec::new(),
    )
    .expect("V14 available USD capture should validate")
}

async fn exercise_terminal_persistence(database: &TestDatabase) {
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let request_id = "1d1cc9e5-12f7-45eb-a020-71a0b742fef1";
    let mut record = success_record(request_id, 1_700_100_000_000);
    record.logical_model =
        Some(LogicalModelSnapshot::try_new(601, 602, "public-model".to_string(), 7).unwrap());
    let envelope = envelope_v12(record);
    let request_record_id =
        match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("terminal Envelope should persist")
        {
            PersistOutcome::Inserted {
                request_record_id,
                credit_account: None,
            } => request_record_id,
            other => panic!("unexpected persistence outcome: {other:?}"),
        };
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("exact Envelope should be idempotent"),
        PersistOutcome::AlreadyPersisted { request_record_id }
    );

    let stored = RequestRecordRepository::get_by_request_id(runtime.as_ref(), request_id)
        .await
        .expect("terminal RequestRecord should load");
    let logical = stored.logical_model.as_ref().unwrap();
    assert_eq!(logical.id, 601);
    assert_eq!(logical.version_id, 602);
    assert_eq!(logical.public_name, "public-model");
    assert_eq!(logical.version_no, 7);

    let mut changed = envelope.request_record().clone();
    changed.client_ip = Some("192.0.2.44".to_string());
    let conflict = envelope_v12(changed);
    assert!(matches!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &conflict)
            .await
            .unwrap(),
        PersistOutcome::Conflict {
            existing_request_record_id,
            conflict_kind: EvidenceConflictKind::ConflictingTerminal,
        } if existing_request_record_id == request_record_id
    ));
}

#[tokio::test]
async fn sqlite_terminal_persistence_is_idempotent_and_first_writer_wins() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-idempotency.sqlite").await;
    exercise_terminal_persistence(&database).await;
}

#[tokio::test]
async fn versioned_v11_and_v12_envelopes_coexist() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-versions.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let v11 = envelope(success_record(
        "2d1cc9e5-12f7-45eb-a020-71a0b742fef1",
        1_700_100_000_100,
    ));
    let v12 = envelope_v12(success_record(
        "2d1cc9e5-12f7-45eb-a020-71a0b742fef2",
        1_700_100_000_101,
    ));
    for value in [
        VersionedEvidenceEnvelope::from(v11.clone()),
        VersionedEvidenceEnvelope::from(v12.clone()),
    ] {
        assert!(matches!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &value)
                .await
                .unwrap(),
            PersistOutcome::Inserted { .. }
        ));
    }
    assert_eq!(
        RequestRecordRepository::evidence_schema_version_for_test(
            runtime.as_ref(),
            v11.request_id().as_str(),
        )
        .await
        .unwrap(),
        11
    );
    assert_eq!(
        RequestRecordRepository::evidence_schema_version_for_test(
            runtime.as_ref(),
            v12.request_id().as_str(),
        )
        .await
        .unwrap(),
        12
    );
}

#[tokio::test]
async fn v14_initial_usd_payload_is_distinct_from_a_missing_usd_fact() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-usd-v14.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let envelope = envelope_v14_with_unavailable_usd(models_list_record_fixture(
        "6d1cc9e5-12f7-45eb-a020-71a0b742fef1",
        1_700_100_000_500,
    ));
    let request_record_id = match RequestRecordRepository::persist_envelope(
        runtime.as_ref(),
        &VersionedEvidenceEnvelope::from(envelope.clone()),
    )
    .await
    .unwrap()
    {
        PersistOutcome::Inserted {
            request_record_id, ..
        } => request_record_id,
        other => panic!("unexpected V14 persistence outcome: {other:?}"),
    };
    let evidence = RequestRecordRepository::get_usd_evidence_by_request_id(
        runtime.as_ref(),
        envelope.request_id().as_str(),
    )
    .await
    .unwrap();
    assert!(evidence.initial_payload.is_some());
    assert!(evidence.fact.is_none());
    assert_eq!(
        evidence.initial_payload.unwrap().request_record_id,
        request_record_id
    );
    assert!(matches!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .unwrap(),
        PersistOutcome::AlreadyPersisted {
            request_record_id: id
        } if id == request_record_id
    ));

    for (ordinal, failpoint) in [
        PersistEnvelopeFailpoint::AfterUsdInitialInsert,
        PersistEnvelopeFailpoint::AfterUsdFactInsert,
    ]
    .into_iter()
    .enumerate()
    {
        let request_id = format!("7d1cc9e5-12f7-45eb-a020-{ordinal:012x}");
        let envelope = envelope_v14_with_unavailable_usd(models_list_record_fixture(
            &request_id,
            1_700_100_000_600 + i64::try_from(ordinal).unwrap(),
        ));
        assert!(
            RequestRecordRepository::persist_envelope_with_failpoint(
                runtime.as_ref(),
                &envelope,
                failpoint,
            )
            .await
            .is_err()
        );
        assert!(matches!(
            RequestRecordRepository::get_usd_evidence_by_request_id(
                runtime.as_ref(),
                envelope.request_id().as_str(),
            )
            .await,
            Err(PersistenceError::NotFound(_))
        ));
    }
}

#[tokio::test]
async fn v14_available_usd_fact_is_atomic_and_idempotent() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-usd-fact.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    database
        .execute_sqlite_batch(
            "INSERT INTO rate_card (
                id, name_key, name, description, model_kind, currency_code,
                archived_at, revision, created_at, updated_at
             ) VALUES (9, 'usd-test', 'USD Test', NULL, 'CHAT', 'USD', NULL, 0, 1, 1);
             INSERT INTO rate_card_version (
                id, rate_card_id, version_no, effective_from, pricing_schema_version,
                pricing_payload, payload_hash, cancelled_at, cancellation_reason, created_at
             ) VALUES (10, 9, 1, 1000, 1, '{}', X'0101010101010101010101010101010101010101010101010101010101010101', NULL, NULL, 1);",
        )
        .await
        .unwrap();
    let runtime = database.runtime();
    let envelope = envelope_v14_with_usd_fact(success_record(
        "8d1cc9e5-12f7-45eb-a020-71a0b742fef1",
        1_700_100_000_700,
    ));
    let request_record_id =
        match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .unwrap()
        {
            PersistOutcome::Inserted {
                request_record_id, ..
            } => request_record_id,
            other => panic!("unexpected V14 USD fact outcome: {other:?}"),
        };
    let evidence = RequestRecordRepository::get_usd_evidence_by_request_id(
        runtime.as_ref(),
        envelope.request_id().as_str(),
    )
    .await
    .unwrap();
    assert_eq!(
        evidence.initial_payload.as_ref().unwrap().request_record_id,
        request_record_id
    );
    let fact = evidence.fact.expect("available USD fact");
    assert_eq!(fact.request_record_id, request_record_id);
    assert_eq!(fact.fact.usd_amount_picos(), 21);
    assert!(matches!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .unwrap(),
        PersistOutcome::AlreadyPersisted {
            request_record_id: id
        } if id == request_record_id
    ));

    for (ordinal, failpoint) in [
        PersistEnvelopeFailpoint::AfterUsdInitialInsert,
        PersistEnvelopeFailpoint::AfterUsdFactInsert,
    ]
    .into_iter()
    .enumerate()
    {
        let request_id = format!("9d1cc9e5-12f7-45eb-a020-{ordinal:012x}");
        let envelope = envelope_v14_with_usd_fact(success_record(
            &request_id,
            1_700_100_000_800 + i64::try_from(ordinal).unwrap(),
        ));
        assert!(
            RequestRecordRepository::persist_envelope_with_failpoint(
                runtime.as_ref(),
                &envelope,
                failpoint,
            )
            .await
            .is_err()
        );
        assert!(matches!(
            RequestRecordRepository::get_usd_evidence_by_request_id(
                runtime.as_ref(),
                envelope.request_id().as_str(),
            )
            .await,
            Err(PersistenceError::NotFound(_))
        ));
    }
}

#[tokio::test]
async fn usage_fact_and_artifacts_commit_atomically_with_terminal_record() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-children.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let record = success_record("3d1cc9e5-12f7-45eb-a020-71a0b742fef1", 1_700_100_000_200);
    let expected_usage = usage_fact();
    let artifacts = artifact_manifests(&record.request_id);
    let envelope = EvidenceEnvelopeV11::try_new_with_usage_fact(
        record.request_id.clone(),
        record,
        Some(expected_usage.clone()),
        Vec::new(),
        artifacts,
    )
    .unwrap();
    let request_record_id =
        match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .unwrap()
        {
            PersistOutcome::Inserted {
                request_record_id, ..
            } => request_record_id,
            other => panic!("unexpected persistence outcome: {other:?}"),
        };
    assert_eq!(
        crate::usage_fact::UsageFactRepository::load_for_request_record(
            runtime.as_ref(),
            request_record_id,
        )
        .await
        .unwrap(),
        Some(expected_usage)
    );
    assert_eq!(
        RequestRecordRepository::get_artifacts_by_request_id(
            runtime.as_ref(),
            envelope.request_id().as_str(),
        )
        .await
        .unwrap()
        .len(),
        2
    );
}

#[tokio::test]
async fn failpoints_roll_back_parent_detail_and_children() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-rollback.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    for (ordinal, failpoint) in [
        PersistEnvelopeFailpoint::AfterRequestRecordInsert,
        PersistEnvelopeFailpoint::AfterRequestDetailInsert,
        PersistEnvelopeFailpoint::AfterDiagnosticInsert,
        PersistEnvelopeFailpoint::AfterArtifactInsert,
    ]
    .into_iter()
    .enumerate()
    {
        let request_id = format!("4d1cc9e5-12f7-45eb-a020-{ordinal:012x}");
        let envelope = full_diagnostic_envelope(success_record(
            &request_id,
            1_700_100_000_300 + i64::try_from(ordinal).unwrap(),
        ));
        assert!(
            RequestRecordRepository::persist_envelope_with_failpoint(
                runtime.as_ref(),
                &envelope,
                failpoint,
            )
            .await
            .is_err()
        );
        assert!(matches!(
            RequestRecordRepository::get_by_request_id(runtime.as_ref(), &request_id).await,
            Err(PersistenceError::NotFound(_))
        ));
        assert!(matches!(
            RequestRecordRepository::get_artifacts_by_request_id(runtime.as_ref(), &request_id)
                .await,
            Err(PersistenceError::NotFound(_))
        ));
    }
}

#[tokio::test]
async fn concurrent_exact_envelopes_create_one_terminal_graph() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-race.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let envelope = Arc::new(envelope(success_record(
        "5d1cc9e5-12f7-45eb-a020-71a0b742fef1",
        1_700_100_000_400,
    )));
    let (left, right) = tokio::join!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), envelope.as_ref()),
        RequestRecordRepository::persist_envelope(runtime.as_ref(), envelope.as_ref()),
    );
    let outcomes = [left.unwrap(), right.unwrap()];
    let inserted_id = outcomes
        .iter()
        .find_map(|outcome| match outcome {
            PersistOutcome::Inserted {
                request_record_id, ..
            } => Some(*request_record_id),
            _ => None,
        })
        .expect("one writer should insert");
    assert_insert_and_idempotent(&outcomes, inserted_id);
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL 17 database"]
async fn postgres_v14_initial_usd_payload_matches_sqlite_contract() {
    const URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
    const DATABASE: &str = "cyder_schema_test";
    let database_url = std::env::var(URL_ENV)
        .unwrap_or_else(|_| panic!("{URL_ENV} must point to the dedicated PostgreSQL database"));
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&database_url).await;
    database.seed_terminal_evidence_identity_fixture().await;
    let envelope = envelope_v14_with_unavailable_usd(models_list_record_fixture(
        "ad1cc9e5-12f7-45eb-a020-71a0b742fef1",
        1_700_100_001_000,
    ));
    let runtime = database.runtime();
    assert!(matches!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .unwrap(),
        PersistOutcome::Inserted { .. }
    ));
    let evidence = RequestRecordRepository::get_usd_evidence_by_request_id(
        runtime.as_ref(),
        envelope.request_id().as_str(),
    )
    .await
    .unwrap();
    assert!(evidence.initial_payload.is_some());
    assert!(evidence.fact.is_none());
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL 17 database"]
async fn postgres_terminal_persistence_matches_sqlite_contract() {
    const URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
    const DATABASE: &str = "cyder_r1_migration_smoke";
    let database_url = std::env::var(URL_ENV)
        .unwrap_or_else(|_| panic!("{URL_ENV} must point to the dedicated PostgreSQL database"));
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&database_url).await;
    exercise_terminal_persistence(&database).await;
}
