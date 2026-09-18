use super::persist::{dedicated_postgres_url, seed_usd_rate_card};
use super::*;
use crate::{
    credit_account::{CreateCreditAccountInput, CreditAccountRepository},
    fx_rate::{FxManualObservationInput, FxRateRepository},
};
use cyder_domain::{
    cost::rate_card::{
        ChargeTrigger, CurrencyCode, PriceBandV1, PriceItemV1, PriceProfileV1, PricingPayloadV1,
        ValidatedPricingPayloadV1,
    },
    cost::rating::{
        RateCardBindingSnapshot, RateCardVersionSnapshot, RatingContextSnapshot,
        RatingContextState, RatingStatus,
    },
    cost::{UsdCostCoverage, UsdFxSnapshot, UsdInitialCapture, UsdSourceCost, UsdValuation},
    credit::AccountCurrency,
    enums::{
        BillingMode, CreditAccountStatus, CreditSettlementStatus, CreditTransactionKind, ModelKind,
        ProxyErrorCode, ResponseVisibility, UpstreamOutcome,
    },
    fx::{FxRatePair, FxRatio},
    request_evidence::{
        BillingContextSnapshot, BillingCreditFacts, BillingCreditRevision, BillingCreditSnapshot,
        BillingFxSnapshot, ErrorFacts, TerminalOutcome, build_initial_cost_fact,
        build_terminal_credit_settlement,
    },
};

const ACCOUNT_ID: i64 = 801;
const OPENING: i64 = 1000;
const RECEIVED: i64 = 1_700_100_003_000;

#[derive(Clone, Copy, Debug)]
enum Case {
    Rated,
    Partial,
    PartialZero,
    Zero,
    FxOverflow,
}

impl Case {
    fn amount(self) -> i64 {
        match self {
            Self::PartialZero | Self::Zero => 0,
            Self::FxOverflow => i64::MAX / 2,
            _ => 21,
        }
    }
    fn partial(self) -> bool {
        matches!(self, Self::Partial | Self::PartialZero)
    }
    fn currency(self) -> AccountCurrency {
        if matches!(self, Self::FxOverflow) {
            AccountCurrency::Cny
        } else {
            AccountCurrency::Usd
        }
    }
    fn expected(self, cancelled: bool) -> (CreditSettlementStatus, Option<i64>, u64) {
        let (status, amount, unknown) = match self {
            Self::Rated => (CreditSettlementStatus::Settled, Some(21), 0),
            Self::Partial => (CreditSettlementStatus::PartiallySettled, Some(21), 1),
            Self::PartialZero => (CreditSettlementStatus::PartiallySettled, Some(0), 1),
            Self::Zero => (CreditSettlementStatus::Settled, Some(0), 0),
            Self::FxOverflow => (CreditSettlementStatus::Unsettled, None, 1),
        };
        if cancelled && status == CreditSettlementStatus::Settled {
            (CreditSettlementStatus::PartiallySettled, amount, 1)
        } else {
            (status, amount, unknown)
        }
    }
}

async fn fixture(database: &TestDatabase, case: Case, cancelled: bool) -> EvidenceEnvelopeV16 {
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let account = CreditAccountRepository::create(
        runtime.as_ref(),
        CreateCreditAccountInput {
            account_id: ACCOUNT_ID,
            api_key_id: 101,
            currency: case.currency(),
            opening_amount_picos: OPENING,
            created_at: 1,
        },
    )
    .await
    .unwrap();
    FxRateRepository::append_manual(
        runtime.as_ref(),
        FxManualObservationInput::try_new(
            uuid::Uuid::new_v4(),
            FxRatePair::try_new(
                CurrencyCode::parse("USD").unwrap(),
                CurrencyCode::parse("CNY").unwrap(),
            )
            .unwrap(),
            FxRatio::try_new(7, 1).unwrap(),
            "terminal credit fixture",
            1,
            chrono::NaiveDate::from_ymd_opt(1970, 1, 1).unwrap(),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    let mut facts = success_record("cd1cc9e5-12f7-45eb-a020-71a0b742fef1", RECEIVED)
        .facts()
        .clone();
    if cancelled {
        facts.upstream_outcome = UpstreamOutcome::Indeterminate;
        facts.outcome = TerminalOutcome::cancelled(
            ExecutionStage::UpstreamResponse,
            ResponseVisibility::HeadersCommitted,
            ErrorFacts::try_new(
                ProxyErrorCode::ClientCancelledError,
                499,
                None,
                None,
                "cancelled after dispatch",
            )
            .unwrap(),
        )
        .unwrap();
    }
    let record = RequestRecord::try_new(facts).unwrap();
    let identity = record
        .target()
        .unwrap()
        .channel_api
        .as_ref()
        .unwrap()
        .identity();
    let usage = UsageFact::freeze(
        UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration),
        if cancelled {
            UsageFinality::NonFinal
        } else {
            UsageFinality::Final
        },
    )
    .unwrap()
    .fact;
    let mut items = vec![PriceItemV1 {
        meter: UsageMeter::RequestCount,
        amount_picos: case.amount(),
        pricing_quantity: 1,
        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
    }];
    if case.partial() {
        items.push(PriceItemV1 {
            meter: UsageMeter::TokenOutput,
            amount_picos: 3,
            pricing_quantity: 1,
            charge_trigger: None,
        });
    }
    let pricing = ValidatedPricingPayloadV1::try_new(
        ModelKind::Chat,
        PricingPayloadV1 {
            standard: Some(PriceProfileV1 {
                base: PriceBandV1 {
                    min_total_input_tokens: 0,
                    items,
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    let pricing_at = record.timing().upstream_request_sent_at.unwrap();
    let rating = RatingContextSnapshot::try_new(
        pricing_at,
        identity,
        Some(RateCardBindingSnapshot::try_new(301, 0, 9).unwrap()),
        Some(
            RateCardVersionSnapshot::try_new(
                9,
                10,
                1,
                ModelKind::Chat,
                CurrencyCode::parse("USD").unwrap(),
                1,
                pricing,
            )
            .unwrap(),
        ),
        None,
        RatingContextState::Resolved,
    )
    .unwrap();
    let fx = FxRateRepository::resolve(
        runtime.as_ref(),
        CurrencyCode::parse("USD").unwrap(),
        CurrencyCode::parse(case.currency().as_str()).unwrap(),
        pricing_at,
    )
    .await
    .unwrap();
    let billing = BillingContextSnapshot::try_new(
        pricing_at,
        BillingMode::Metered,
        Some(rating.clone()),
        Some(BillingFxSnapshot {
            source_currency: fx.source_currency,
            account_currency: fx.account_currency,
            ratio: fx.ratio,
            fact_id: fx.fact_id,
            observation_id: fx.observation_id,
            derivation: fx.derivation,
            readiness_anchor_only: fx.readiness_anchor_only,
            provider: fx.provider,
            provider_date: fx.provider_date.map(|date| date.to_string()),
            published_at: fx.published_at,
            fetched_at: fx.observed_at,
            effective_at: fx.effective_at,
            created_at: fx.observed_at,
        }),
        Some(BillingCreditSnapshot {
            facts: BillingCreditFacts {
                account_id: account.id,
                api_key_id: account.api_key_id,
                currency: account.currency,
                status: account.status,
                revision: BillingCreditRevision {
                    account: account.revision,
                    projection: account.projection.revision,
                },
                available_amount_picos: account.projection.available_amount_picos,
                consumed_amount_picos: account.projection.consumed_amount_picos,
                unknown_exposure_count: account.projection.unknown_exposure_count,
                updated_at: account.projection.updated_at,
            },
            verified_at: pricing_at,
            in_flight_count: 1,
        }),
    )
    .unwrap();
    let cost =
        build_initial_cost_fact(&record, Some(&usage), Some(&billing), Some(&rating)).unwrap();
    let terminal_credit = build_terminal_credit_settlement(Some(&billing), cost.as_ref()).unwrap();
    let fact = cost.as_ref().unwrap();
    let money = fact.calculated().or_else(|| fact.known_subtotal()).unwrap();
    let detail = cyder_domain::cost::rating::encode_cost_fact_detail(fact).unwrap();
    let source = UsdSourceCost::try_new(
        if fact.status() == RatingStatus::Rated {
            UsdCostCoverage::Complete
        } else {
            UsdCostCoverage::Partial
        },
        Some(money.currency.clone()),
        Some(money.amount_picos),
        pricing_at,
        fact.input_fingerprint(),
        *detail.digest().as_bytes(),
    )
    .unwrap();
    let usd = UsdInitialCapture::try_new(
        source.clone(),
        UsdValuation::from_source(
            &source,
            Some(UsdFxSnapshot::same_currency(pricing_at).unwrap()),
        )
        .unwrap(),
    )
    .unwrap();
    let envelope = EvidenceEnvelopeV16::try_new(EvidenceEnvelopeV16Input {
        request_record: record,
        usage_fact: Some(usage),
        billing_context: Some(billing),
        rating_context: Some(rating),
        initial_cost_fact: cost,
        usd_initial_capture: Some(usd),
        terminal_credit,
        diagnostic_events: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    seed_usd_rate_card(database, &envelope).await;
    envelope
}

async fn exercise_case(
    database: &TestDatabase,
    case: Case,
    cancelled: bool,
    close_in_flight: bool,
) {
    let envelope = fixture(database, case, cancelled).await;
    let runtime = database.runtime();
    let expected = case.expected(cancelled);
    let draft = envelope.credit_settlement().unwrap();
    assert_eq!(
        (
            draft.status,
            draft.converted_amount_picos,
            u64::from(draft.adds_unknown_exposure())
        ),
        expected
    );
    let cost = envelope.initial_cost_fact().unwrap();
    if case.partial() || cancelled {
        assert_eq!(cost.status(), RatingStatus::PartiallyRated);
        assert!(cost.calculated().is_none());
        assert_eq!(cost.known_subtotal().unwrap().amount_picos, case.amount());
    }
    if cancelled {
        assert_eq!(
            envelope.usage_fact().unwrap().finality(),
            UsageFinality::NonFinal
        );
    }
    if close_in_flight {
        CreditAccountRepository::close(runtime.as_ref(), ACCOUNT_ID, RECEIVED + 20)
            .await
            .unwrap();
    }
    let record_id = match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
        .await
        .unwrap()
    {
        PersistOutcome::Inserted {
            request_record_id,
            credit_account: Some(_),
        } => request_record_id,
        other => panic!("complete credit graph must commit: {other:?}"),
    };
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .unwrap(),
        PersistOutcome::AlreadyPersisted {
            request_record_id: record_id
        }
    );
    let settlement =
        CreditAccountRepository::load_settlement_by_request(runtime.as_ref(), record_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        (settlement.status, settlement.converted_amount_picos),
        (expected.0, expected.1)
    );
    let account = CreditAccountRepository::load(runtime.as_ref(), ACCOUNT_ID)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        account.status,
        if close_in_flight {
            CreditAccountStatus::Closed
        } else {
            CreditAccountStatus::Open
        }
    );
    assert_eq!(
        account.projection.available_amount_picos,
        OPENING - expected.1.unwrap_or(0)
    );
    assert_eq!(
        account.projection.consumed_amount_picos,
        expected.1.unwrap_or(0)
    );
    assert_eq!(account.projection.unknown_exposure_count, expected.2);
    let ledger =
        CreditAccountRepository::list_transactions(runtime.as_ref(), ACCOUNT_ID, None, 100)
            .await
            .unwrap();
    let debits = ledger
        .items
        .iter()
        .filter(|row| row.kind == CreditTransactionKind::CostDebit)
        .collect::<Vec<_>>();
    assert_eq!(
        debits.len(),
        usize::from(expected.1.is_some_and(|amount| amount > 0))
    );
    if let Some(debit) = debits.first() {
        assert_eq!(debit.amount_picos, -expected.1.unwrap());
        assert_eq!(debit.request_record_id, Some(record_id));
    }
}

#[tokio::test]
async fn rated_credit_commits_once() {
    exercise_case(
        &TestDatabase::new_sqlite_default("credit-terminal-rated.sqlite").await,
        Case::Rated,
        false,
        false,
    )
    .await;
}
#[tokio::test]
async fn partial_credit_debits_known_subtotal_and_tracks_unknown_once() {
    exercise_case(
        &TestDatabase::new_sqlite_default("credit-terminal-partial.sqlite").await,
        Case::Partial,
        false,
        false,
    )
    .await;
}
#[tokio::test]
async fn partial_zero_is_unknown_not_a_fully_known_zero() {
    exercise_case(
        &TestDatabase::new_sqlite_default("credit-terminal-partial-zero.sqlite").await,
        Case::PartialZero,
        false,
        false,
    )
    .await;
}
#[tokio::test]
async fn fully_known_zero_has_no_debit_or_unknown_exposure() {
    exercise_case(
        &TestDatabase::new_sqlite_default("credit-terminal-zero.sqlite").await,
        Case::Zero,
        false,
        false,
    )
    .await;
}
#[tokio::test]
async fn fx_overflow_is_unsettled_without_an_invented_zero_debit() {
    exercise_case(
        &TestDatabase::new_sqlite_default("credit-terminal-overflow.sqlite").await,
        Case::FxOverflow,
        false,
        false,
    )
    .await;
}
#[tokio::test]
async fn cancelled_dispatch_keeps_its_request_charge() {
    exercise_case(
        &TestDatabase::new_sqlite_default("credit-terminal-cancelled.sqlite").await,
        Case::Rated,
        true,
        false,
    )
    .await;
}
#[tokio::test]
async fn cancelled_unknown_usage_keeps_partial_charge_and_exposure() {
    exercise_case(
        &TestDatabase::new_sqlite_default("credit-terminal-cancelled-partial.sqlite").await,
        Case::Partial,
        true,
        false,
    )
    .await;
}
#[tokio::test]
async fn admitted_request_settles_after_account_closes() {
    exercise_case(
        &TestDatabase::new_sqlite_default("credit-terminal-close.sqlite").await,
        Case::Rated,
        false,
        true,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17; run reset groups individually"]
async fn postgres_current_terminal_credit_contracts() {
    let url = dedicated_postgres_url();
    for (case, cancelled, closed) in [
        (Case::Rated, false, false),
        (Case::Partial, false, false),
        (Case::PartialZero, false, false),
        (Case::Zero, false, false),
        (Case::FxOverflow, false, false),
        (Case::Rated, true, false),
        (Case::Partial, true, false),
        (Case::Rated, false, true),
    ] {
        TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_schema_test", "postgres");
        let database = TestDatabase::new_postgres(&url).await;
        exercise_case(&database, case, cancelled, closed).await;
    }
}

#[derive(diesel::QueryableByName, Debug)]
struct CreditGraphCounts {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    facts: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    settlements: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    debits: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    quota_requests: i64,
}

const TERMINAL_FACT_TABLES: [&str; 8] = [
    "request_record",
    "request_record_detail",
    "request_channel_api_snapshot",
    "request_diagnostic",
    "usage_fact",
    "cost_fact",
    "request_record_usd_initial",
    "cost_usd_fact",
];

async fn graph_counts(database: &TestDatabase) -> CreditGraphCounts {
    database.runtime().run_db(DatabaseWorkload::Foreground, |connection| {
        Box::pin(async move {
            async_db_execute!(connection as conn, {
                diesel_async::RunQueryDsl::get_result::<CreditGraphCounts>(diesel::sql_query(
                    "SELECT
                      ((SELECT count(*) FROM request_record)
                       + (SELECT count(*) FROM request_record_detail)
                       + (SELECT count(*) FROM request_channel_api_snapshot)
                       + (SELECT count(*) FROM request_diagnostic)
                       + (SELECT count(*) FROM usage_fact)
                       + (SELECT count(*) FROM cost_fact)
                       + (SELECT count(*) FROM request_record_usd_initial)
                       + (SELECT count(*) FROM cost_usd_fact)
                       + (SELECT count(*) FROM request_artifact)) AS facts,
                      (SELECT count(*) FROM credit_settlement) AS settlements,
                      (SELECT count(*) FROM credit_transaction
                       WHERE request_record_id IS NOT NULL) AS debits,
                      CAST(COALESCE((SELECT sum(request_count) FROM api_key_quota_rollup), 0) AS BIGINT) AS quota_requests"
                ), &mut **conn).await.map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))
            })
        })
    }).await.unwrap()
}

async fn exercise_credit_atomicity(database: &TestDatabase, case: Case) {
    let original = fixture(database, case, true).await;
    let diagnostics = DiagnosticCollectorV5::full_non_patch_contract_for_record_for_test(
        original.request_record(),
        "credit-atomicity",
    )
    .into_events();
    let artifact = ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
        request_id: original.request_record().request_id().clone(),
        artifact_kind: ArtifactKindV4::UpstreamResponse,
        failure_code: ArtifactFailureCodeV4::BodyReadFailed,
        content_type: ArtifactContentTypeV4::Unknown,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: None,
        captured_at: RECEIVED + 30,
    })
    .unwrap();
    let envelope = EvidenceEnvelopeV16::try_new(EvidenceEnvelopeV16Input {
        request_record: original.request_record().clone(),
        usage_fact: original.usage_fact().cloned(),
        billing_context: original.billing_context().cloned(),
        rating_context: original.rating_context().cloned(),
        initial_cost_fact: original.initial_cost_fact().cloned(),
        usd_initial_capture: original.usd_initial_capture().cloned(),
        terminal_credit: build_terminal_credit_settlement(
            original.billing_context(),
            original.initial_cost_fact(),
        )
        .unwrap(),
        diagnostic_events: diagnostics,
        artifact_initial_manifests: vec![artifact],
    })
    .unwrap();
    let runtime = database.runtime();
    let before = CreditAccountRepository::load(runtime.as_ref(), ACCOUNT_ID)
        .await
        .unwrap()
        .unwrap();
    let ledger_before =
        CreditAccountRepository::list_transactions(runtime.as_ref(), ACCOUNT_ID, None, 100)
            .await
            .unwrap();
    for failpoint in [
        PersistEnvelopeFailpoint::AfterRequestRecordInsert,
        PersistEnvelopeFailpoint::AfterRequestDetailInsert,
        PersistEnvelopeFailpoint::AfterChannelApiSnapshotInsert,
        PersistEnvelopeFailpoint::AfterDiagnosticInsert,
        PersistEnvelopeFailpoint::AfterUsageFactInsert,
        PersistEnvelopeFailpoint::AfterInitialCostFactInsert,
        PersistEnvelopeFailpoint::AfterUsdInitialInsert,
        PersistEnvelopeFailpoint::AfterUsdFactInsert,
        PersistEnvelopeFailpoint::AfterCreditSettlementInsert,
        PersistEnvelopeFailpoint::AfterCreditTransactionInsert,
        PersistEnvelopeFailpoint::AfterCreditProjectionUpdate,
        PersistEnvelopeFailpoint::AfterQuotaRollupInsert,
        PersistEnvelopeFailpoint::AfterArtifactInsert,
    ] {
        assert!(
            RequestRecordRepository::persist_envelope_with_failpoint(
                runtime.as_ref(),
                &envelope,
                failpoint,
            )
            .await
            .is_err(),
            "{case:?}/{failpoint:?} must abort the whole terminal transaction"
        );
        let counts = graph_counts(database).await;
        assert_eq!(
            [
                counts.facts,
                counts.settlements,
                counts.debits,
                counts.quota_requests
            ],
            [0; 4],
            "{case:?}/{failpoint:?} left terminal evidence or quota behind"
        );
        assert_eq!(
            CreditAccountRepository::load(runtime.as_ref(), ACCOUNT_ID)
                .await
                .unwrap()
                .unwrap(),
            before,
            "{case:?}/{failpoint:?} changed account/projection despite rollback"
        );
        assert_eq!(
            CreditAccountRepository::list_transactions(runtime.as_ref(), ACCOUNT_ID, None, 100)
                .await
                .unwrap()
                .items,
            ledger_before.items,
            "{case:?}/{failpoint:?} must preserve the opening grant and not leak a debit"
        );
    }
    let record_id = match RequestRecordRepository::persist_envelope_with_failpoint(
        runtime.as_ref(),
        &envelope,
        PersistEnvelopeFailpoint::AfterCommitAmbiguous,
    )
    .await
    .unwrap()
    {
        PersistOutcome::AlreadyPersisted { request_record_id } => request_record_id,
        other => panic!("ambiguous credit commit must resolve the immutable graph: {other:?}"),
    };
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .unwrap(),
        PersistOutcome::AlreadyPersisted {
            request_record_id: record_id
        }
    );
    let counts = graph_counts(database).await;
    assert_eq!(
        counts.facts,
        8 + i64::try_from(envelope.artifact_initial_manifests().len()).unwrap(),
        "one final Timeline row per request, not one row per diagnostic event"
    );
    assert_eq!(
        database.fixture_row_counts(&TERMINAL_FACT_TABLES),
        vec![1; 8],
        "each immutable terminal fact must be present exactly once after ambiguous resolution"
    );
    assert_eq!(counts.settlements, 1);
    assert_eq!(
        counts.debits,
        i64::from(case.expected(true).1.is_some_and(|amount| amount > 0))
    );
    assert_eq!(counts.quota_requests, 2);
    let after = CreditAccountRepository::load(runtime.as_ref(), ACCOUNT_ID)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.projection.available_amount_picos,
        OPENING - case.expected(true).1.unwrap_or(0)
    );
    assert_eq!(
        after.projection.consumed_amount_picos,
        case.expected(true).1.unwrap_or(0)
    );
    assert_eq!(
        after.projection.unknown_exposure_count,
        case.expected(true).2
    );
}

#[tokio::test]
async fn every_credit_stage_rolls_back_and_ambiguous_retry_commits_once() {
    for (index, case) in [
        Case::Rated,
        Case::Partial,
        Case::PartialZero,
        Case::Zero,
        Case::FxOverflow,
    ]
    .into_iter()
    .enumerate()
    {
        let database =
            TestDatabase::new_sqlite_default(&format!("credit-atomicity-{index}.sqlite")).await;
        exercise_credit_atomicity(&database, case).await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17; run reset groups individually"]
async fn postgres_every_credit_stage_rolls_back_and_ambiguous_retry_commits_once() {
    let url = dedicated_postgres_url();
    for case in [
        Case::Rated,
        Case::Partial,
        Case::PartialZero,
        Case::Zero,
        Case::FxOverflow,
    ] {
        TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_schema_test", "postgres");
        exercise_credit_atomicity(&TestDatabase::new_postgres(&url).await, case).await;
    }
}

fn admitted_for_request_id(
    envelope: &EvidenceEnvelopeV16,
    request_id: &str,
) -> EvidenceEnvelopeV16 {
    let mut facts = envelope.request_record().facts().clone();
    facts.request_id = RequestRecordId::parse(request_id).unwrap();
    EvidenceEnvelopeV16::try_new(EvidenceEnvelopeV16Input {
        request_record: RequestRecord::try_new(facts).unwrap(),
        usage_fact: envelope.usage_fact().cloned(),
        billing_context: envelope.billing_context().cloned(),
        rating_context: envelope.rating_context().cloned(),
        initial_cost_fact: envelope.initial_cost_fact().cloned(),
        usd_initial_capture: envelope.usd_initial_capture().cloned(),
        terminal_credit: build_terminal_credit_settlement(
            envelope.billing_context(),
            envelope.initial_cost_fact(),
        )
        .unwrap(),
        diagnostic_events: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap()
}

async fn exercise_frozen_credit_history(database: &TestDatabase) {
    use crate::{
        cost_fact::CostFactRepository, logical_model_lifecycle::LogicalModelLifecycleRepository,
        provider::ProviderVersionedRepository,
    };
    use cyder_domain::{
        channel::{ChannelConfig, ChannelType, KnownApiRootConfig},
        logical_model::lifecycle::LIFECYCLE_CONTRACT_VERSION,
        provider::ProviderVersionDraft,
    };

    let envelope = fixture(database, Case::Partial, true).await;
    // Both requests were admitted before the configuration switch/delete. The
    // second graph must be allowed to finish from its immutable admission data.
    let in_flight = admitted_for_request_id(&envelope, "ed1cc9e5-12f7-45eb-a020-71a0b742fef1");
    let runtime = database.runtime();
    let first_id = match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
        .await
        .unwrap()
    {
        PersistOutcome::Inserted {
            request_record_id, ..
        } => request_record_id,
        other => panic!("first admitted request must commit: {other:?}"),
    };
    let before = RequestRecordRepository::get_by_request_id(
        runtime.as_ref(),
        envelope.request_record().request_id().as_str(),
    )
    .await
    .unwrap();
    let cost_before = CostFactRepository::load(runtime.as_ref(), first_id)
        .await
        .unwrap()
        .unwrap();
    let settlement_before =
        CreditAccountRepository::load_settlement_by_request(runtime.as_ref(), first_id)
            .await
            .unwrap()
            .unwrap();
    let provider = ProviderVersionedRepository::get(runtime.as_ref(), 201)
        .await
        .unwrap();
    ProviderVersionedRepository::update_provider(
        runtime.as_ref(),
        201,
        provider.root.revision,
        203,
        RECEIVED + 60,
        ProviderVersionDraft {
            name: "provider-after-dispatch".into(),
            is_enabled: true,
            credential_selection_mode: provider.current.credential_selection_mode,
            channel_type: ChannelType::Gemini,
            config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Gemini(KnownApiRootConfig::for_channel(
                cyder_domain::channel::ChannelType::Gemini,
            )),
        },
        None,
    )
    .await
    .unwrap();
    let preview = LogicalModelLifecycleRepository::preview_delete_provider(runtime.as_ref(), 201)
        .await
        .unwrap();
    LogicalModelLifecycleRepository::apply_delete_provider(
        runtime.as_ref(),
        201,
        LIFECYCLE_CONTRACT_VERSION,
        preview.state_fingerprint,
    )
    .await
    .unwrap();
    let after = RequestRecordRepository::get_by_request_id(
        runtime.as_ref(),
        envelope.request_record().request_id().as_str(),
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(&after).unwrap(),
        serde_json::to_value(&before).unwrap(),
        "history must not load current channel/config/name or scrubbed credential secrets"
    );
    assert_eq!(
        CostFactRepository::load(runtime.as_ref(), first_id)
            .await
            .unwrap()
            .unwrap(),
        cost_before
    );
    assert_eq!(
        CreditAccountRepository::load_settlement_by_request(runtime.as_ref(), first_id)
            .await
            .unwrap()
            .unwrap(),
        settlement_before
    );
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .unwrap(),
        PersistOutcome::AlreadyPersisted {
            request_record_id: first_id
        }
    );
    let second_id = match RequestRecordRepository::persist_envelope(runtime.as_ref(), &in_flight)
        .await
        .unwrap()
    {
        PersistOutcome::Inserted {
            request_record_id, ..
        } => request_record_id,
        other => panic!("in-flight immutable graph must finish after provider deletion: {other:?}"),
    };
    let second = RequestRecordRepository::get_by_request_id(
        runtime.as_ref(),
        in_flight.request_record().request_id().as_str(),
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(&second.target).unwrap(),
        serde_json::to_value(&before.target).unwrap()
    );
    assert_eq!(
        CreditAccountRepository::load_settlement_by_request(runtime.as_ref(), second_id)
            .await
            .unwrap()
            .unwrap()
            .converted_amount_picos,
        Some(21)
    );
    let account = CreditAccountRepository::load(runtime.as_ref(), ACCOUNT_ID)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account.projection.available_amount_picos, OPENING - 42);
    assert_eq!(account.projection.consumed_amount_picos, 42);
    assert_eq!(account.projection.unknown_exposure_count, 2);
    let ledger =
        CreditAccountRepository::list_transactions(runtime.as_ref(), ACCOUNT_ID, None, 100)
            .await
            .unwrap();
    assert_eq!(
        ledger
            .items
            .iter()
            .filter(|row| row.kind == CreditTransactionKind::CostDebit)
            .count(),
        2
    );
}

#[tokio::test]
async fn admitted_credit_and_history_survive_channel_switch_and_owned_delete() {
    exercise_frozen_credit_history(
        &TestDatabase::new_sqlite_default("credit-frozen-history.sqlite").await,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17; run reset groups individually"]
async fn postgres_admitted_credit_and_history_survive_channel_switch_and_owned_delete() {
    let url = dedicated_postgres_url();
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_schema_test", "postgres");
    exercise_frozen_credit_history(&TestDatabase::new_postgres(&url).await).await;
}

async fn exercise_concurrent_credit(database: &TestDatabase) {
    let envelope = fixture(database, Case::Partial, true).await;
    let second = admitted_for_request_id(&envelope, "fd1cc9e5-12f7-45eb-a020-71a0b742fef1");
    let third = admitted_for_request_id(&envelope, "0d1cc9e5-12f7-45eb-a020-71a0b742fef1");
    let runtime = database.runtime();
    let (left, right) = tokio::join!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope),
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope),
    );
    let outcomes = [left.unwrap(), right.unwrap()];
    let first_id = outcomes
        .iter()
        .find_map(|outcome| match outcome {
            PersistOutcome::Inserted {
                request_record_id,
                credit_account: Some(_),
            } => Some(*request_record_id),
            _ => None,
        })
        .expect("one exact writer must commit its complete financial graph");
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(
                outcome,
                PersistOutcome::Inserted {
                    credit_account: Some(_),
                    ..
                }
            ))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| **outcome
                == PersistOutcome::AlreadyPersisted {
                    request_record_id: first_id,
                })
            .count(),
        1
    );
    let counts = graph_counts(database).await;
    assert_eq!(
        [
            counts.facts,
            counts.settlements,
            counts.debits,
            counts.quota_requests
        ],
        [8, 1, 1, 2]
    );
    assert_eq!(
        database.fixture_row_counts(&TERMINAL_FACT_TABLES),
        vec![1; 8]
    );
    let (left, right) = tokio::join!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &second),
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &third),
    );
    let mut ids = vec![first_id];
    for outcome in [left.unwrap(), right.unwrap()] {
        match outcome {
            PersistOutcome::Inserted {
                request_record_id,
                credit_account: Some(_),
            } => ids.push(request_record_id),
            other => panic!(
                "distinct admitted requests must serialize their account mutations: {other:?}"
            ),
        }
    }
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 3);
    let account = CreditAccountRepository::load(runtime.as_ref(), ACCOUNT_ID)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account.projection.available_amount_picos, OPENING - 63);
    assert_eq!(account.projection.consumed_amount_picos, 63);
    assert_eq!(account.projection.unknown_exposure_count, 3);
    let counts = graph_counts(database).await;
    assert_eq!(
        [
            counts.facts,
            counts.settlements,
            counts.debits,
            counts.quota_requests
        ],
        [24, 3, 3, 6]
    );
    assert_eq!(
        database.fixture_row_counts(&TERMINAL_FACT_TABLES),
        vec![3; 8]
    );
}

#[tokio::test]
async fn concurrent_exact_and_distinct_credit_graphs_debit_each_request_once() {
    exercise_concurrent_credit(&TestDatabase::new_sqlite_default("credit-concurrent.sqlite").await)
        .await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17; run reset groups individually"]
async fn postgres_concurrent_exact_and_distinct_credit_graphs_debit_each_request_once() {
    let url = dedicated_postgres_url();
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_schema_test", "postgres");
    exercise_concurrent_credit(&TestDatabase::new_postgres(&url).await).await;
}
