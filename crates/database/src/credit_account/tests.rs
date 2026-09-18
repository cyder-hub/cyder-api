use std::sync::Arc;

use cyder_domain::{
    cost::{analysis::CostAnalysisTimeRange, rating::RatingStatus},
    credit::{AccountCurrency, TerminalCreditSettlementDraft},
    fx::FxRatio,
};
use futures::future::join_all;

use super::*;
use crate::{DatabaseIoConfig, TestDatabase};

async fn sqlite_database(name: &str, pool_size: u32) -> TestDatabase {
    TestDatabase::new_sqlite(name, pool_size, DatabaseIoConfig::default()).await
}

async fn insert_api_key(database: &TestDatabase, id: i64) {
    let version_id = id + 10_000;
    database
        .execute_unbounded_fixture_batch(format!(
            "BEGIN;
             INSERT INTO api_key (
                id, current_version_id, current_name, description, revision,
                deleted_at, created_at, updated_at
             ) VALUES ({id}, {version_id}, 'credit-{id}', NULL, 0, NULL, 10, 10);
             INSERT INTO api_key_version (
                id, api_key_id, version_no, name, is_enabled, expires_at,
                default_action, rate_limit_rpm, max_concurrent_requests,
                quota_daily_requests, quota_daily_tokens, quota_monthly_tokens, created_at
             ) VALUES (
                {version_id}, {id}, 1, 'credit-{id}', TRUE, NULL,
                'ALLOW', NULL, NULL, NULL, NULL, NULL, 10
             );
             INSERT INTO api_key_credential (
                id, api_key_id, api_key_hash, key_prefix, key_last4,
                secret_ciphertext, secret_nonce, secret_format_version,
                secret_key_fingerprint, created_at, revoked_at
             ) VALUES (
                {credential_id}, {id}, 'credit-hash-{id}', 'ck-{id}', '{id:04}',
                NULL, NULL, NULL, NULL, 10, NULL
             );
             COMMIT;",
            credential_id = id + 20_000,
        ))
        .await;
}

async fn insert_rated_settlement_inputs(database: &TestDatabase, api_key_id: i64) -> (i64, i64) {
    database.seed_terminal_evidence_identity_fixture().await;
    database.execute_batch(
        "INSERT INTO rate_card(id,name_key,name,description,model_kind,currency_code,archived_at,revision,created_at,updated_at)
         VALUES(301,'credit-rate','Credit rate',NULL,'CHAT','USD',NULL,0,11,11)"
    ).await.unwrap();
    let observation = crate::fx_rate::FxRateRepository::append_manual(
        database.runtime().as_ref(),
        crate::fx_rate::FxManualObservationInput::try_new(
            uuid::Uuid::new_v4(),
            cyder_domain::fx::FxRatePair::try_new(
                cyder_domain::cost::rate_card::CurrencyCode::parse("USD").unwrap(),
                cyder_domain::cost::rate_card::CurrencyCode::parse("CNY").unwrap(),
            )
            .unwrap(),
            FxRatio::try_new(7, 1).unwrap(),
            "settlement test anchor",
            19,
            chrono::NaiveDate::from_ymd_opt(1970, 1, 1).unwrap(),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    let record_id = insert_current_rated_request(database, api_key_id, 501, 5, 31).await;
    (record_id, observation.observation.facts[0].id)
}

async fn insert_second_rated_request(database: &TestDatabase, api_key_id: i64) -> i64 {
    insert_current_rated_request(database, api_key_id, 502, 7, 32).await
}

/// Standalone settlement tests start with an actually admitted current Usage/Cost
/// graph, but no Billing/Credit draft: settlement itself remains the operation
/// under test. Never insert historical V13 or fabricate CostFact fingerprints.
async fn insert_current_rated_request(
    database: &TestDatabase,
    api_key_id: i64,
    ordinal: i64,
    amount_picos: i64,
    persisted_at: i64,
) -> i64 {
    use cyder_domain::{
        cost::rate_card::{
            ChargeTrigger, CurrencyCode, PriceBandV1, PriceItemV1, PriceProfileV1,
            PricingPayloadV1, ValidatedPricingPayloadV1,
        },
        cost::rating::{
            RateCardBindingSnapshot, RateCardVersionSnapshot, RatingContextSnapshot,
            RatingContextState,
        },
        enums::ModelKind,
        request_evidence::{
            EvidenceEnvelopeV15, EvidenceEnvelopeV15Input, RequestRecord, RequestTiming,
            RequestTimingInput, build_initial_cost_fact,
        },
        usage::{UsageFact, UsageFinality, UsageMeter, UsageObservation, UsageProducerProfile},
    };
    let pricing_at = 25 + ordinal - 501;
    let version_id = 302 + ordinal - 501;
    let pricing = ValidatedPricingPayloadV1::try_new(
        ModelKind::Chat,
        PricingPayloadV1 {
            standard: Some(PriceProfileV1 {
                base: PriceBandV1 {
                    min_total_input_tokens: 0,
                    items: vec![PriceItemV1 {
                        meter: UsageMeter::RequestCount,
                        amount_picos,
                        pricing_quantity: 1,
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    let payload = pricing.canonical().replace('\'', "''");
    let hash = pricing
        .digest()
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let blob = match database.runtime().backend() {
        DatabaseBackendKind::Sqlite => format!("X'{hash}'"),
        DatabaseBackendKind::Postgres => format!("decode('{hash}','hex')"),
    };
    database.execute_batch(format!(
        "INSERT INTO rate_card_version(id,rate_card_id,version_no,effective_from,pricing_schema_version,pricing_payload,payload_hash,cancelled_at,cancellation_reason,created_at)
         VALUES({version_id},301,{version_no},{pricing_at},1,'{payload}',{blob},NULL,NULL,11)",
        version_no = ordinal - 500,
    )).await.unwrap();
    let request_id = format!("00000000-0000-0000-0000-{ordinal:012}");
    let mut facts = crate::request_record::success_record_fixture(&request_id, 20)
        .facts()
        .clone();
    facts.api_key.id = api_key_id;
    facts.api_key.version_id = api_key_id + 10_000;
    facts.api_key.credential_id = api_key_id + 20_000;
    facts.api_key.name = format!("credit-{api_key_id}");
    facts.api_key.key_prefix = format!("ck-{api_key_id}");
    facts.api_key.key_last4 = format!("{api_key_id:04}");
    facts.timing = RequestTiming::try_new(RequestTimingInput {
        received_at: 20,
        total_duration_ms: persisted_at - 20,
        upstream_request_sent_at: Some(pricing_at),
        upstream_request_sent_after_ms: Some(pricing_at - 20),
        upstream_response_headers_after_ms: Some(7),
        upstream_first_body_chunk_after_ms: Some(8),
        first_response_body_after_ms: Some(9),
        first_token_after_ms: None,
        max_upstream_response_idle_ms: Some(1),
    })
    .unwrap();
    let record = RequestRecord::try_new(facts).unwrap();
    let rating = RatingContextSnapshot::try_new(
        pricing_at,
        record
            .target()
            .unwrap()
            .channel_api
            .as_ref()
            .unwrap()
            .identity(),
        Some(RateCardBindingSnapshot::try_new(301, 0, 301).unwrap()),
        Some(
            RateCardVersionSnapshot::try_new(
                301,
                version_id,
                ordinal - 500,
                ModelKind::Chat,
                CurrencyCode::parse("USD").unwrap(),
                pricing_at,
                pricing,
            )
            .unwrap(),
        ),
        None,
        RatingContextState::Resolved,
    )
    .unwrap();
    let usage = UsageFact::freeze(
        UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration),
        UsageFinality::Final,
    )
    .unwrap()
    .fact;
    let cost = build_initial_cost_fact(&record, Some(&usage), None, Some(&rating)).unwrap();
    assert_eq!(
        cost.as_ref().unwrap().calculated().unwrap().amount_picos,
        amount_picos
    );
    let envelope = EvidenceEnvelopeV15::try_new(EvidenceEnvelopeV15Input {
        request_record: record,
        usage_fact: Some(usage),
        billing_context: None,
        rating_context: Some(rating),
        initial_cost_fact: cost,
        usd_initial_capture: None,
        terminal_credit: None,
        diagnostic_events: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    match crate::request_record::RequestRecordRepository::persist_envelope(
        database.runtime().as_ref(),
        &envelope,
    )
    .await
    .unwrap()
    {
        crate::request_record::PersistOutcome::Inserted {
            request_record_id,
            credit_account: None,
        } => request_record_id,
        other => panic!("current pre-settlement graph must commit once: {other:?}"),
    }
}

async fn rated_settlement_input(
    database: &TestDatabase,
    api_key_id: i64,
    record_id: i64,
    fx_fact_id: i64,
) -> CreditSettlementInput {
    rated_settlement_input_for(database, api_key_id, record_id, fx_fact_id, 5, 31).await
}

async fn rated_settlement_input_for(
    database: &TestDatabase,
    api_key_id: i64,
    request_record_id: i64,
    fx_fact_id: i64,
    source_amount_picos: i64,
    created_at: i64,
) -> CreditSettlementInput {
    let cost =
        crate::cost_fact::CostFactRepository::load(database.runtime().as_ref(), request_record_id)
            .await
            .unwrap()
            .expect("actual current CostFact must exist before settlement");
    let terminal = TerminalCreditSettlementDraft::from_metered_cost(
        api_key_id,
        101,
        fx_fact_id,
        AccountCurrency::Usd,
        FxRatio::same_currency(),
        RatingStatus::Rated,
        Some(source_amount_picos),
    )
    .unwrap();
    CreditSettlementInput {
        request_record_id,
        settlement: terminal.settlement,
        admitted_account_revision: 0,
        created_at: created_at.max(cost.created_at),
    }
}

async fn create_account(
    database: &TestDatabase,
    account_id: i64,
    api_key_id: i64,
    opening_amount_picos: i64,
) -> CreditAccountSnapshot {
    create_account_with_currency(
        database,
        account_id,
        api_key_id,
        AccountCurrency::Usd,
        opening_amount_picos,
    )
    .await
}

async fn create_account_with_currency(
    database: &TestDatabase,
    account_id: i64,
    api_key_id: i64,
    currency: AccountCurrency,
    opening_amount_picos: i64,
) -> CreditAccountSnapshot {
    CreditAccountRepository::create(
        database.runtime().as_ref(),
        CreateCreditAccountInput {
            account_id,
            api_key_id,
            currency,
            opening_amount_picos,
            created_at: 20,
        },
    )
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_api_key_balance_snapshot_is_one_statement_and_fails_closed() {
    let database = sqlite_database("account-balance-snapshot.sqlite", 2).await;
    insert_api_key(&database, 1).await;
    create_account_with_currency(&database, 101, 1, AccountCurrency::Cny, 29_050_000_000_000).await;

    let counter = database.query_counter().await;
    let before = counter.queries();
    let snapshot = CreditAccountRepository::load_api_key_balance_snapshot(
        database.runtime().as_ref(),
        "credit-hash-1",
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        counter.queries() - before,
        ACCOUNT_BALANCE_SNAPSHOT_QUERY_COUNT as u64 + 1,
        "bb8 validates the checked-out SQLite connection once in addition to the one balance SQL statement"
    );
    assert_eq!(snapshot.api_key_id, 1);
    assert_eq!(snapshot.name, "credit-1");
    assert!(snapshot.is_enabled);
    assert_eq!(
        snapshot.account,
        Some(AccountBalanceSnapshot {
            currency: AccountCurrency::Cny,
            available_amount_picos: 29_050_000_000_000,
        })
    );

    database
        .execute_unbounded_fixture_batch(
            "DELETE FROM credit_balance_projection WHERE credit_account_id = 101",
        )
        .await;
    let missing_projection = CreditAccountRepository::load_api_key_balance_snapshot(
        database.runtime().as_ref(),
        "credit-hash-1",
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(missing_projection.account, None);

    database
        .execute_unbounded_fixture_batch(
            "UPDATE api_key_credential
                SET api_key_hash = NULL, revoked_at = 30
              WHERE api_key_id = 1 AND revoked_at IS NULL",
        )
        .await;
    assert_eq!(
        CreditAccountRepository::load_api_key_balance_snapshot(
            database.runtime().as_ref(),
            "credit-hash-1",
        )
        .await
        .unwrap(),
        None
    );
}

fn adjustment(
    account_id: i64,
    operation_id: u128,
    operation: CreditAdjustmentOperation,
    amount_micros: i64,
    created_at: i64,
) -> ManagerAdjustmentInput {
    ManagerAdjustmentInput {
        account_id,
        operation_id: Uuid::from_u128(operation_id),
        operation,
        amount: ManagerAmountMicros::try_new(amount_micros).unwrap(),
        reason: " operator correction ".to_string(),
        created_at,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_adjustment_receipt_idempotency_zero_set_and_batched_reasons() {
    let database = sqlite_database("r99-credit-adjustment.sqlite", 4).await;
    insert_api_key(&database, 1).await;
    insert_api_key(&database, 2).await;
    let account = create_account(&database, 101, 1, 5_000_000).await;
    assert_eq!(account.projection.revision, 1);

    let add = adjustment(101, 1, CreditAdjustmentOperation::Add, 1, 30);
    let added = CreditAccountRepository::adjust(database.runtime().as_ref(), add.clone())
        .await
        .unwrap();
    assert!(added.created);
    assert_eq!(added.receipt.requested_amount_picos, 1_000_000);
    assert_eq!(added.receipt.applied_delta_picos, 1_000_000);
    assert_eq!(added.receipt.balance_revision, 2);
    assert_eq!(added.projection.available_amount_picos, 6_000_000);

    let replayed = CreditAccountRepository::adjust(database.runtime().as_ref(), add)
        .await
        .unwrap();
    assert!(!replayed.created);
    assert_eq!(replayed.receipt, added.receipt);
    let mut changed_reason = adjustment(101, 1, CreditAdjustmentOperation::Add, 1, 30);
    changed_reason.reason = "different reason".to_string();
    assert!(matches!(
        CreditAccountRepository::adjust(database.runtime().as_ref(), changed_reason).await,
        Err(CreditAccountRepositoryError::OperationConflict(_))
    ));

    create_account(&database, 102, 2, 0).await;
    let conflict = CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(102, 1, CreditAdjustmentOperation::Add, 1, 30),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        conflict,
        CreditAccountRepositoryError::OperationConflict(_)
    ));

    let deducted = CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(101, 2, CreditAdjustmentOperation::Deduct, 8, 31),
    )
    .await
    .unwrap();
    assert_eq!(deducted.projection.available_amount_picos, -2_000_000);
    let set_zero = CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(101, 3, CreditAdjustmentOperation::SetTo, 0, 32),
    )
    .await
    .unwrap();
    assert_eq!(set_zero.receipt.resulting_available_amount_picos, 0);
    assert_eq!(set_zero.transaction.unwrap().amount_picos, 2_000_000);
    let zero_revision = set_zero.projection.revision;

    let no_op = CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(101, 4, CreditAdjustmentOperation::SetTo, 0, 33),
    )
    .await
    .unwrap();
    assert!(no_op.transaction.is_none());
    assert_eq!(no_op.receipt.balance_revision, zero_revision);
    assert_eq!(no_op.projection.revision, zero_revision);

    let page =
        CreditAccountRepository::list_transactions(database.runtime().as_ref(), 101, None, 20)
            .await
            .unwrap();
    assert_eq!(page.items.len(), 4);
    assert!(page.items.iter().take(3).all(|item| {
        item.manager_operation_id.is_some() && item.reason.as_deref() == Some("operator correction")
    }));
    assert!(page.items.last().unwrap().manager_operation_id.is_none());
    assert!(page.items.last().unwrap().reason.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_adjustment_failure_rolls_back_receipt_transaction_and_projection() {
    let database = sqlite_database("r99-credit-adjustment-rollback.sqlite", 2).await;
    insert_api_key(&database, 1).await;
    create_account(&database, 101, 1, 0).await;
    let input = adjustment(101, 1, CreditAdjustmentOperation::Add, 1, 30);
    let error = CreditAccountRepository::adjust_with_failpoint(
        database.runtime().as_ref(),
        input.clone(),
        CreditRepositoryFailpoint::AfterTransactionInsert,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        CreditAccountRepositoryError::InjectedFailure
    ));
    let account = CreditAccountRepository::load(database.runtime().as_ref(), 101)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account.projection.revision, 0);
    assert_eq!(account.projection.available_amount_picos, 0);
    assert!(
        CreditAccountRepository::list_transactions(database.runtime().as_ref(), 101, None, 20,)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert!(
        CreditAccountRepository::adjust(database.runtime().as_ref(), input)
            .await
            .unwrap()
            .created
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_same_operation_concurrency_creates_one_receipt_and_transaction() {
    let database = sqlite_database("r99-credit-adjustment-concurrency.sqlite", 8).await;
    insert_api_key(&database, 1).await;
    create_account(&database, 101, 1, 0).await;
    let runtime = database.runtime();
    let input = adjustment(101, 1, CreditAdjustmentOperation::Add, 1, 30);
    let results = join_all((0..8).map(|_| {
        let runtime = Arc::clone(&runtime);
        let input = input.clone();
        async move { CreditAccountRepository::adjust(&runtime, input).await }
    }))
    .await
    .into_iter()
    .collect::<Result<Vec<_>, _>>()
    .unwrap();
    assert_eq!(results.iter().filter(|result| result.created).count(), 1);
    assert!(results.iter().all(|result| {
        result.receipt == results[0].receipt
            && result.projection.available_amount_picos == 1_000_000
    }));
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_projection_audit_rebuilds_each_terminal_field_and_missing_is_corruption() {
    let database = sqlite_database("r99-credit-projection-rebuild.sqlite", 2).await;
    insert_api_key(&database, 1).await;
    insert_api_key(&database, 2).await;
    create_account(&database, 101, 1, 5_000_000).await;
    CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(101, 1, CreditAdjustmentOperation::Deduct, 2, 30),
    )
    .await
    .unwrap();
    let healthy = CreditAccountRepository::audit_projection(database.runtime().as_ref(), 101)
        .await
        .unwrap();
    assert!(healthy.consistent);
    assert_eq!(healthy.expected.available_amount_picos, 3_000_000);
    assert_eq!(healthy.expected.consumed_amount_picos, 0);
    assert_eq!(healthy.expected.unknown_exposure_count, 0);
    assert_eq!(healthy.expected.revision, 2);

    database
        .execute_unbounded_fixture_batch(
            "UPDATE credit_balance_projection SET revision = 99,
             available_amount_picos = -9, consumed_amount_picos = 8,
             unknown_exposure_count = 7, updated_at = 99
             WHERE credit_account_id = 101",
        )
        .await;
    let damaged = CreditAccountRepository::audit_projection(database.runtime().as_ref(), 101)
        .await
        .unwrap();
    assert!(!damaged.consistent);
    let rebuilt = CreditAccountRepository::rebuild_projection(database.runtime().as_ref(), 101)
        .await
        .unwrap();
    assert!(!rebuilt.consistent);
    assert_eq!(
        rebuilt.expected,
        CreditAccountRepository::load(database.runtime().as_ref(), 101)
            .await
            .unwrap()
            .unwrap()
            .projection
    );

    create_account(&database, 102, 2, 0).await;
    database
        .execute_unbounded_fixture_batch(
            "DELETE FROM credit_balance_projection WHERE credit_account_id = 102",
        )
        .await;
    assert!(matches!(
        CreditAccountRepository::load(database.runtime().as_ref(), 102).await,
        Err(CreditAccountRepositoryError::Integrity(_))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_admitted_request_settles_after_close_exactly_once() {
    let database = sqlite_database("r99-credit-closed-tail-settlement.sqlite", 2).await;
    insert_api_key(&database, 1).await;
    create_account(&database, 101, 1, 10).await;
    let (record_id, fx_fact_id) = insert_rated_settlement_inputs(&database, 1).await;

    let closed = CreditAccountRepository::close(database.runtime().as_ref(), 101, 30)
        .await
        .unwrap();
    assert_eq!(closed.status, CreditAccountStatus::Closed);
    let input = rated_settlement_input(&database, 1, record_id, fx_fact_id).await;
    let settled = CreditAccountRepository::settle(database.runtime().as_ref(), input.clone())
        .await
        .unwrap();
    assert!(settled.created);
    assert_eq!(settled.settlement.request_record_id, record_id);
    assert_eq!(settled.settlement.fx_rate_fact_id, fx_fact_id);
    assert_eq!(settled.transaction.as_ref().unwrap().amount_picos, -5);
    assert_eq!(settled.projection.available_amount_picos, 5);
    assert_eq!(settled.projection.consumed_amount_picos, 5);
    assert_eq!(settled.projection.unknown_exposure_count, 0);

    let replayed = CreditAccountRepository::settle(database.runtime().as_ref(), input)
        .await
        .unwrap();
    assert!(!replayed.created);
    assert_eq!(replayed.settlement, settled.settlement);
    assert_eq!(replayed.projection, settled.projection);
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_settlement_failpoints_roll_back_fact_debit_and_balance() {
    for (name, failpoint) in [
        (
            "r99-credit-settlement-after-fact.sqlite",
            CreditRepositoryFailpoint::AfterSettlementInsert,
        ),
        (
            "r99-credit-settlement-after-debit.sqlite",
            CreditRepositoryFailpoint::AfterTransactionInsert,
        ),
        (
            "r99-credit-settlement-before-balance.sqlite",
            CreditRepositoryFailpoint::BeforeProjectionReplace,
        ),
    ] {
        let database = sqlite_database(name, 2).await;
        insert_api_key(&database, 1).await;
        let before = create_account(&database, 101, 1, 10).await;
        let (record_id, fx_fact_id) = insert_rated_settlement_inputs(&database, 1).await;
        let input = rated_settlement_input(&database, 1, record_id, fx_fact_id).await;

        assert!(matches!(
            CreditAccountRepository::settle_with_failpoint(
                database.runtime().as_ref(),
                input.clone(),
                failpoint,
            )
            .await,
            Err(CreditAccountRepositoryError::InjectedFailure)
        ));
        assert!(
            CreditAccountRepository::load_settlement_by_request(
                database.runtime().as_ref(),
                input.request_record_id,
            )
            .await
            .unwrap()
            .is_none()
        );
        let after = CreditAccountRepository::load(database.runtime().as_ref(), 101)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after.projection, before.projection);
        let transactions =
            CreditAccountRepository::list_transactions(database.runtime().as_ref(), 101, None, 10)
                .await
                .unwrap();
        assert_eq!(transactions.items.len(), 1, "only opening grant may remain");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_consumption_batches_all_accounts_and_uses_received_at() {
    let database = sqlite_database("r99-credit-consumption.sqlite", 4).await;
    for api_key_id in 1..=21 {
        insert_api_key(&database, api_key_id).await;
        create_account_with_currency(
            &database,
            100 + api_key_id,
            api_key_id,
            if api_key_id % 2 == 0 {
                AccountCurrency::Cny
            } else {
                AccountCurrency::Usd
            },
            0,
        )
        .await;
    }

    let (record_id, fx_fact_id) = insert_rated_settlement_inputs(&database, 1).await;
    let second_record_id = insert_second_rated_request(&database, 1).await;
    let settled = CreditAccountRepository::settle(
        database.runtime().as_ref(),
        rated_settlement_input(&database, 1, record_id, fx_fact_id).await,
    )
    .await
    .unwrap();
    let settled_at = settled.settlement.created_at;
    assert_eq!(settled.transaction.unwrap().amount_picos, -5);
    let second_settled = CreditAccountRepository::settle(
        database.runtime().as_ref(),
        rated_settlement_input_for(&database, 1, second_record_id, fx_fact_id, 7, 32).await,
    )
    .await
    .unwrap();
    assert_eq!(second_settled.transaction.unwrap().amount_picos, -7);
    let adjustment_at = second_settled.projection.updated_at.max(100);
    CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(101, 7, CreditAdjustmentOperation::Add, 1, adjustment_at),
    )
    .await
    .unwrap();

    let range = CostAnalysisTimeRange::try_new(20, 21).unwrap();
    let batch = CreditAccountRepository::load_consumption_batch(
        database.runtime().as_ref(),
        &(1..=21).collect::<Vec<_>>(),
        range,
        DatabaseWorkload::Foreground,
    )
    .await
    .unwrap();
    assert_eq!(batch.accounts.len(), 21);
    assert_eq!(batch.settlements.len(), 2);
    assert_eq!(batch.transactions.len(), 2);
    assert!(
        batch
            .transactions
            .iter()
            .all(|transaction| transaction.received_at == 20)
    );
    assert_eq!(
        batch
            .transactions
            .iter()
            .map(|transaction| transaction.amount_picos)
            .sum::<i64>(),
        -12
    );
    assert_eq!(batch.accounts[1].currency, AccountCurrency::Cny);

    let created_at_only = CreditAccountRepository::load_consumption_batch(
        database.runtime().as_ref(),
        &[1],
        CostAnalysisTimeRange::try_new(settled_at, settled_at + 1).unwrap(),
        DatabaseWorkload::Foreground,
    )
    .await
    .unwrap();
    assert!(created_at_only.settlements.is_empty());
    assert!(created_at_only.transactions.is_empty());

    assert!(matches!(
        CreditAccountRepository::load_consumption_batch(
            database.runtime().as_ref(),
            &[2, 1, 2],
            range,
            DatabaseWorkload::Foreground,
        )
        .await,
        Err(CreditAccountRepositoryError::InvalidInput(_))
    ));
    assert!(matches!(
        CreditAccountRepository::load_consumption_batch(
            database.runtime().as_ref(),
            &(1..=101).collect::<Vec<_>>(),
            range,
            DatabaseWorkload::Foreground,
        )
        .await,
        Err(CreditAccountRepositoryError::InvalidInput(_))
    ));
}
