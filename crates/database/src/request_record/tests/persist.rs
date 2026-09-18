use super::contract::assert_insert_and_idempotent;
use super::*;
use cyder_domain::{
    cost::{
        UsdCostCoverage, UsdFxSnapshot, UsdInitialCapture, UsdSourceCost, UsdValuation,
        rate_card::{
            ChargeTrigger, CurrencyCode, PriceBandV1, PriceItemV1, PriceProfileV1,
            PricingPayloadV1, ValidatedPricingPayloadV1,
        },
        rating::{
            RateCardBindingSnapshot, RateCardVersionSnapshot, RatingContextSnapshot,
            RatingContextState, RatingEngineInput, RatingRequestOutcome, encode_cost_fact_detail,
            rate_cost_fact,
        },
    },
    enums::ModelKind,
    usage::UsageMeter,
};
use std::sync::Arc;

fn envelope_with_unavailable_usd(record: RequestRecord) -> EvidenceEnvelopeV16 {
    let usage = usage_fact();
    let context = RatingContextSnapshot::try_new(
        record.timing().upstream_request_sent_at.unwrap(),
        record
            .target()
            .unwrap()
            .channel_api
            .as_ref()
            .unwrap()
            .identity(),
        None,
        None,
        None,
        RatingContextState::MissingBinding,
    )
    .unwrap();
    let fact = rate_cost_fact(RatingEngineInput {
        request_outcome: RatingRequestOutcome::Succeeded,
        usage: &usage,
        context: Some(&context),
    })
    .unwrap();
    let detail = encode_cost_fact_detail(&fact).unwrap();
    let source = UsdSourceCost::try_new(
        UsdCostCoverage::Unknown,
        None,
        None,
        context.pricing_at(),
        fact.input_fingerprint(),
        *detail.digest().as_bytes(),
    )
    .unwrap();
    let capture = UsdInitialCapture::try_new(
        source.clone(),
        UsdValuation::from_source(&source, None).unwrap(),
    )
    .unwrap();
    let mut input = envelope_input(record);
    input.usage_fact = Some(usage);
    input.billing_context = None;
    input.rating_context = Some(context);
    input.initial_cost_fact = Some(fact);
    input.usd_initial_capture = Some(capture);
    EvidenceEnvelopeV16::try_new(input)
        .expect("current unrated execution has unavailable USD without a zero fact")
}

fn envelope_with_usd_fact(record: RequestRecord) -> EvidenceEnvelopeV16 {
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
        record.timing().upstream_request_sent_at.unwrap(),
        record
            .target()
            .unwrap()
            .channel_api
            .as_ref()
            .unwrap()
            .identity(),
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
    let mut input = envelope_input(record);
    input.usage_fact = Some(usage);
    input.billing_context = None;
    input.rating_context = Some(context);
    input.initial_cost_fact = Some(fact);
    input.usd_initial_capture = Some(capture);
    EvidenceEnvelopeV16::try_new(input).expect("current available USD capture should validate")
}

pub(super) fn dedicated_postgres_url() -> String {
    let value = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must point to dedicated loopback cyder_schema_test");
    let valid = value
        .strip_prefix("postgres://")
        .or_else(|| value.strip_prefix("postgresql://"))
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(authority, database)| {
            database == "cyder_schema_test"
                && !value.contains('?')
                && !value.contains('#')
                && authority
                    .rsplit_once('@')
                    .map(|(_, host)| host)
                    .unwrap_or(authority)
                    .strip_prefix("127.0.0.1:")
                    .or_else(|| {
                        authority
                            .rsplit_once('@')
                            .map(|(_, host)| host)
                            .unwrap_or(authority)
                            .strip_prefix("localhost:")
                    })
                    .is_some_and(|port| port.parse::<u16>().is_ok_and(|port| port > 0))
        });
    assert!(
        valid,
        "PG reset requires dedicated single-loopback URL without overrides"
    );
    value
}

pub(super) async fn seed_usd_rate_card(database: &TestDatabase, envelope: &EvidenceEnvelopeV16) {
    let version = envelope.rating_context().unwrap().version().unwrap();
    let pricing =
        ValidatedPricingPayloadV1::try_new(ModelKind::Chat, version.pricing().clone()).unwrap();
    let hash = pricing
        .digest()
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let blob = match database.runtime().backend() {
        DatabaseBackendKind::Sqlite => format!("X'{hash}'"),
        DatabaseBackendKind::Postgres => format!("decode('{hash}','hex')"),
    };
    let payload = pricing.canonical().replace('\'', "''");
    let version_no = version.version_number();
    let effective_from = version.effective_from();
    database.execute_batch(format!(
        "INSERT INTO rate_card(id,name_key,name,description,model_kind,currency_code,archived_at,revision,created_at,updated_at) VALUES(9,'usd-test','USD Test',NULL,'CHAT','USD',NULL,0,1,1);INSERT INTO rate_card_version(id,rate_card_id,version_no,effective_from,pricing_schema_version,pricing_payload,payload_hash,cancelled_at,cancellation_reason,created_at) VALUES(10,9,{version_no},{effective_from},1,'{payload}',{blob},NULL,NULL,1);"
    )).await.unwrap();
}

async fn exercise_terminal_persistence(database: &TestDatabase) {
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let request_id = "1d1cc9e5-12f7-45eb-a020-71a0b742fef1";
    let mut record = success_record(request_id, 1_700_100_000_000)
        .facts()
        .clone();
    record.logical_model =
        Some(LogicalModelSnapshot::try_new(601, 602, "public-model".to_string(), 7).unwrap());
    let envelope = envelope(RequestRecord::try_new(record).unwrap());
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

    let mut changed = envelope.request_record().facts().clone();
    changed.client_ip = Some("192.0.2.44".to_string());
    let conflict = super::envelope(RequestRecord::try_new(changed).unwrap());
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
async fn current_execution_and_local_directory_records_are_v16_only() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-versions.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let execution = envelope(success_record(
        "2d1cc9e5-12f7-45eb-a020-71a0b742fef1",
        1_700_100_000_100,
    ));
    let local = envelope(models_list_record_fixture(
        "2d1cc9e5-12f7-45eb-a020-71a0b742fef2",
        1_700_100_000_101,
    ));
    for value in [&execution, &local] {
        assert!(matches!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), value)
                .await
                .unwrap(),
            PersistOutcome::Inserted { .. }
        ));
        assert_eq!(
            RequestRecordRepository::evidence_schema_version_for_test(
                runtime.as_ref(),
                value.request_id().as_str()
            )
            .await
            .unwrap(),
            16
        );
    }
    assert!(execution.usage_fact().is_some());
    assert!(execution.initial_cost_fact().is_some());
    assert!(local.usage_fact().is_none());
    assert!(local.initial_cost_fact().is_none());
    for version in [11, 12, 13, 14, 17] {
        assert!(!super::super::persist::is_supported_evidence_schema(
            version
        ));
    }
    assert!(super::super::persist::is_supported_evidence_schema(15));
    assert!(super::super::persist::is_supported_evidence_schema(16));
}

#[tokio::test]
async fn v15_initial_usd_payload_is_distinct_from_a_missing_usd_fact() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-usd-v14.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let envelope = envelope_with_unavailable_usd(success_record(
        "6d1cc9e5-12f7-45eb-a020-71a0b742fef1",
        1_700_100_000_500,
    ));
    let request_record_id =
        match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .unwrap()
        {
            PersistOutcome::Inserted {
                request_record_id, ..
            } => request_record_id,
            other => panic!("unexpected V15 persistence outcome: {other:?}"),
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
        let envelope = envelope_with_unavailable_usd(success_record(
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
async fn v15_available_usd_fact_is_atomic_and_idempotent() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-usd-fact.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let envelope = envelope_with_usd_fact(success_record(
        "8d1cc9e5-12f7-45eb-a020-71a0b742fef1",
        1_700_100_000_700,
    ));
    seed_usd_rate_card(&database, &envelope).await;
    let request_record_id =
        match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .unwrap()
        {
            PersistOutcome::Inserted {
                request_record_id, ..
            } => request_record_id,
            other => panic!("unexpected V15 USD fact outcome: {other:?}"),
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
        let envelope = envelope_with_usd_fact(success_record(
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
    let artifacts = artifact_manifests(record.request_id());
    let envelope =
        envelope_with_usage_and_artifacts(record, expected_usage.clone(), Vec::new(), artifacts);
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
        PersistEnvelopeFailpoint::AfterChannelApiSnapshotInsert,
        PersistEnvelopeFailpoint::AfterDiagnosticInsert,
        PersistEnvelopeFailpoint::AfterUsageFactInsert,
        PersistEnvelopeFailpoint::AfterInitialCostFactInsert,
        PersistEnvelopeFailpoint::AfterQuotaRollupInsert,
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

#[derive(diesel::QueryableByName, Debug)]
struct TerminalGraphCounts {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    records: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    details: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    snapshots: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    usage: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    costs: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    usd_initial: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    usd_facts: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    quota_requests: i64,
}

async fn exercise_ambiguous_commit_and_retry(database: &TestDatabase) {
    database.seed_terminal_evidence_identity_fixture().await;
    let request_id = "bd1cc9e5-12f7-45eb-a020-71a0b742fef1";
    let envelope = envelope_with_usd_fact(success_record(request_id, 1_700_100_002_000));
    seed_usd_rate_card(database, &envelope).await;
    let runtime = database.runtime();
    let outcome = RequestRecordRepository::persist_envelope_with_failpoint(
        runtime.as_ref(),
        &envelope,
        PersistEnvelopeFailpoint::AfterCommitAmbiguous,
    )
    .await
    .unwrap();
    let record_id = match outcome {
        PersistOutcome::AlreadyPersisted { request_record_id } => request_record_id,
        other => panic!("committed ambiguous write must resolve to existing evidence: {other:?}"),
    };
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .unwrap(),
        PersistOutcome::AlreadyPersisted {
            request_record_id: record_id
        }
    );
    let counts = runtime.run_db(DatabaseWorkload::Foreground, move |connection| {
        Box::pin(async move {
            async_db_execute!(connection as conn, {
                diesel_async::RunQueryDsl::get_result::<TerminalGraphCounts>(diesel::sql_query(format!(
                    "SELECT (SELECT count(*) FROM request_record WHERE record_id={record_id}) AS records,
                      (SELECT count(*) FROM request_record_detail WHERE request_record_id={record_id}) AS details,
                      (SELECT count(*) FROM request_channel_api_snapshot WHERE request_record_id={record_id}) AS snapshots,
                      (SELECT count(*) FROM usage_fact WHERE request_record_id={record_id}) AS usage,
                      (SELECT count(*) FROM cost_fact WHERE request_record_id={record_id}) AS costs,
                      (SELECT count(*) FROM request_record_usd_initial WHERE request_record_id={record_id}) AS usd_initial,
                      (SELECT count(*) FROM cost_usd_fact WHERE request_record_id={record_id}) AS usd_facts,
                      CAST((SELECT sum(request_count) FROM api_key_quota_rollup WHERE api_key_id=101) AS BIGINT) AS quota_requests"
                )), &mut **conn).await.map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))
            })
        })
    }).await.unwrap();
    assert_eq!(
        [
            counts.records,
            counts.details,
            counts.snapshots,
            counts.usage,
            counts.costs,
            counts.usd_initial,
            counts.usd_facts
        ],
        [1; 7]
    );
    assert_eq!(
        counts.quota_requests, 2,
        "one request in each of day/month windows, not two writes"
    );
    let stored = RequestRecordRepository::get_by_request_id(runtime.as_ref(), request_id)
        .await
        .unwrap();
    assert_eq!(
        stored
            .target
            .unwrap()
            .channel_api
            .unwrap()
            .identity
            .provider_version_id(),
        202
    );
    assert_eq!(
        RequestRecordRepository::get_usd_evidence_by_request_id(runtime.as_ref(), request_id)
            .await
            .unwrap()
            .fact
            .unwrap()
            .fact
            .usd_amount_picos(),
        21
    );
}

#[tokio::test]
async fn sqlite_ambiguous_commit_and_retry_preserve_one_complete_current_graph() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-ambiguous.sqlite").await;
    exercise_ambiguous_commit_and_retry(&database).await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL 17 database"]
async fn postgres_ambiguous_commit_and_retry_preserve_one_complete_current_graph() {
    let database_url = dedicated_postgres_url();
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, "cyder_schema_test", "postgres");
    let database = TestDatabase::new_postgres(&database_url).await;
    exercise_ambiguous_commit_and_retry(&database).await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL 17 database"]
async fn postgres_v15_initial_usd_payload_matches_sqlite_contract() {
    const DATABASE: &str = "cyder_schema_test";
    let database_url = dedicated_postgres_url();
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&database_url).await;
    database.seed_terminal_evidence_identity_fixture().await;
    let envelope = envelope_with_unavailable_usd(success_record(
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
    const DATABASE: &str = "cyder_schema_test";
    let database_url = dedicated_postgres_url();
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&database_url).await;
    exercise_terminal_persistence(&database).await;
    failed_generation_policy_source_contract(&database).await;
}

async fn failed_generation_policy_source_contract(database: &TestDatabase) {
    use cyder_domain::{
        channel::{ChannelApiId, ChannelType, GenerationApiPolicy},
        enums::{ProxyErrorCode, ResponseVisibility},
        request_evidence::{
            ChannelApiPlanningFailedDetailV3, ChannelApiPlanningFailureV2, DiagnosticDetailV5,
            ErrorFacts, FrozenGenerationApiPolicy, FrozenGenerationPlanningFailure,
            FrozenGenerationPlanningFailureInput, GenerationCandidateDisposition,
            GenerationCandidateEvidence, GenerationCandidateExclusion, TerminalOutcome,
        },
    };
    let runtime = database.runtime();
    for (index, policy, valid) in [
        (1, GenerationApiPolicy::initial(ChannelType::Openai), true),
        (
            2,
            GenerationApiPolicy::try_new(ChannelType::Openai, ChannelApiId::ChatCompletions, [])
                .unwrap(),
            false,
        ),
    ] {
        let request_id = format!("d4100000-0000-4000-8000-{index:012}");
        let mut facts =
            super::super::fixtures::parse_error_record_fixture(&request_id, 1_700_000_000_600)
                .facts()
                .clone();
        facts.target = success_record(&request_id, 1_700_000_000_600)
            .target()
            .cloned();
        facts.target.as_mut().unwrap().channel_api = None;
        facts.stream_mode = cyder_domain::enums::RequestStreamMode::NonStreaming;
        facts.requested_model_name = Some("gateway-model".into());
        facts.base_requested_model_name = Some("gateway-model".into());
        facts.outcome = TerminalOutcome::error(
            ExecutionStage::Capability,
            ResponseVisibility::NotVisible,
            ErrorFacts::try_new(
                ProxyErrorCode::InvalidRequestError,
                400,
                None,
                None,
                "No legal generation API.",
            )
            .unwrap(),
        )
        .unwrap();
        let record = RequestRecord::try_new(facts).unwrap();
        let proof =
            FrozenGenerationPlanningFailure::try_from(FrozenGenerationPlanningFailureInput {
                policy: FrozenGenerationApiPolicy::capture(201, 202, ChannelType::Openai, policy)
                    .unwrap(),
                model_id: 301,
                model_version_id: 302,
                downstream_protocol: DownstreamProtocol::Openai,
                candidates: ChannelType::Openai
                    .generation_api_priority()
                    .iter()
                    .map(|&api_id| GenerationCandidateEvidence {
                        api_id,
                        disposition: GenerationCandidateDisposition::Excluded {
                            reason: GenerationCandidateExclusion::SemanticRejected,
                        },
                    })
                    .collect(),
            })
            .unwrap();
        let mut collector = DiagnosticCollectorV5::new(record.request_id().clone());
        collector
            .try_record(
                ExecutionStage::Capability,
                1,
                DiagnosticDetailV5::ChannelApiPlanningFailed(ChannelApiPlanningFailedDetailV3 {
                    provider_id: 201,
                    channel_type: ChannelType::Openai,
                    operation: cyder_domain::enums::RequestOperation::Generation,
                    downstream_protocol: DownstreamProtocol::Openai,
                    failure: ChannelApiPlanningFailureV2::NoLegalApi,
                    total_count: 2,
                    eligible_count: 0,
                    protocol_match_count: 0,
                    generation_planning_failure: Some(proof),
                }),
            )
            .unwrap();
        let mut input = envelope_input(record);
        input.diagnostic_events = collector.into_events();
        // Domain admission can prove self-consistency, while persistence must
        // additionally prove the policy came from the immutable database row.
        let envelope = EvidenceEnvelopeV16::try_new(input).unwrap();
        let result = RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope).await;
        if valid {
            assert!(matches!(result.unwrap(), PersistOutcome::Inserted { .. }));
            let fetched = RequestRecordRepository::get_by_request_id(runtime.as_ref(), &request_id)
                .await
                .unwrap();
            assert!(fetched.target.unwrap().channel_api.is_none());
        } else {
            assert_eq!(
                result,
                Err(EvidencePersistenceError::Permanent {
                    category: cyder_domain::request_evidence::EvidenceErrorCategory::Validation
                })
            );
            assert!(
                matches!(
                    RequestRecordRepository::get_by_request_id(runtime.as_ref(), &request_id).await,
                    Err(PersistenceError::NotFound(_))
                ),
                "rejected proof must leave no partial request record"
            );
        }
    }
}

#[tokio::test]
async fn sqlite_no_legal_generation_proof_requires_exact_immutable_policy_source() {
    let database = TestDatabase::new_sqlite_default("request-record-failed-policy.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    failed_generation_policy_source_contract(&database).await;
}
