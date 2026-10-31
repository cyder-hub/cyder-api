use super::*;
use cyder_database::{
    error::PersistenceError,
    runtime::DatabaseMeasurement,
    statistics::{StatisticsSelfModelsQuery, StatisticsSelfPage},
};
use cyder_domain::{
    cost::{
        rate_card::{ChargeTrigger, CurrencyCode, v2::PriceSelectorV2, v5::*},
        rating::{v22::*, v24::FrozenRequestPricingV24},
    },
    enums::{ActualResponseMode, RequestRecordStatus, ResponseVisibility, UpstreamOutcome},
    fx::FxRatio,
    model::BillingScene,
    request_evidence::v22::*,
    statistics::self_statistics::*,
    usage::{v2::*, v24::*},
};

fn id(value: i64) -> FactIdV22 {
    FactIdV22::try_new(value).unwrap()
}

async fn models(db: &TestDatabase) {
    for model in [20, 30, 40] {
        db.execute_transactional_fixture_batch(format!("INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES({model},1,{},'model-{model}',0,1,1);
            INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES({},{model},1,'frozen-{model}','upstream',TRUE,TRUE,1);
            INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES({},{model},'CONVERSATION',{},0,1,1);
            INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES({},{},{model},'WALLET_AND_COST',100,1);", model+1,model+1,model+20,model+21,model+21,model+20)).await.unwrap();
    }
    db.execute_transactional_fixture_batch("INSERT INTO logical_model(id,current_version_id,current_public_name,revision,created_at,updated_at,deleted_at) VALUES(60,61,'logical-current-60',0,1,1,NULL),(62,63,'logical-current-62',0,1,1,NULL);
        INSERT INTO logical_model_version(id,logical_model_id,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(61,60,'logical-frozen-60',10,TRUE,'FOLLOW_TARGET',1),(63,62,'logical-frozen-62',20,TRUE,'FOLLOW_TARGET',1);").await.unwrap();
}

fn input(
    record: i64,
    model: i64,
    logical: Option<i64>,
    input: u64,
    output: u64,
    status: RequestRecordStatus,
) -> TerminalRequestInputV24 {
    let value = fixture::input_with_output(record, AccountingMode::WalletAndCost, None, output);
    let mut component = UsageComponentObservation::new_all_modality_token_totals(
        UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            1,
            model,
            model + 1,
            if model == 10 {
                "native-terminal"
            } else {
                "upstream"
            },
            "upstream",
        )
        .unwrap(),
        UsageProducerProfileV2::OpenAiConversation,
    )
    .unwrap();
    for (key, quantity) in [(TOKEN_INPUT_TOTAL, input), (TOKEN_OUTPUT_STANDARD, output)] {
        component
            .observe_quantity(
                UsageQuantityKey {
                    modality: UsageModality::All,
                    ..key
                },
                quantity,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
    }
    component.observe_terminal();
    let mut observation = RequestUsageObservation::default();
    observation.add_component(component).unwrap();
    let usage = normalize_request_usage_v24(&observation.freeze(UsageFactFinality::Final).unwrap())
        .unwrap();
    let mut graph = value.terminal().input().clone();
    graph.artifacts.clear();
    graph.record.model_id = Some(id(model));
    graph.record.model_version_id = Some(id(model + 1));
    graph.record.logical_model_id = logical.map(id);
    graph.record.logical_model_version_id = logical.map(|logical| id(logical + 1));
    graph.record.status = status;
    graph.record.upstream_outcome = if status == RequestRecordStatus::Success {
        UpstreamOutcome::Succeeded
    } else {
        UpstreamOutcome::Failed
    };
    let mut owner = value.pricing().unwrap().primary().draft().clone();
    owner.model_version_id = id(model + 1);
    owner.billing_profile_version_id = id(model + 21);
    let context = FrozenRequestPricingV24::try_new(
        100,
        FrozenOwnerPricingV22::try_new(owner).unwrap(),
        Default::default(),
        Some(MoneyCurrencyV22::Usd),
        value.pricing().unwrap().fx(),
    )
    .unwrap();
    fixture::rated_input(graph, usage, Some(context))
}

fn model_query(
    grouping: SelfStatisticsGrouping,
    order: SelfStatisticsModelOrder,
    offset: i64,
    limit: i64,
) -> StatisticsSelfModelsQuery {
    StatisticsSelfModelsQuery {
        scope: personal_query(0, 1000).scope,
        grouping,
        order,
        page: StatisticsSelfPage { limit, offset },
    }
}

async fn page(
    db: &TestDatabase,
    query: StatisticsSelfModelsQuery,
) -> cyder_database::statistics::facts::FactPersonalModels {
    StatisticsRepository::personal_facts_models(&db.runtime(), query)
        .await
        .unwrap()
}

pub(super) async fn model_rankings(db: TestDatabase) {
    use SelfStatisticsGroup::*;
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    models(&db).await;
    for (record, model, logical, input_tokens, status) in [
        (39600, 10, Some(60), 1, RequestRecordStatus::Success),
        (39601, 10, Some(60), 1, RequestRecordStatus::Error),
        (39602, 20, Some(62), 1, RequestRecordStatus::Success),
        (39603, 20, Some(62), 1, RequestRecordStatus::Cancelled),
        (39604, 30, None, 100, RequestRecordStatus::Success),
        (39605, 40, None, 0, RequestRecordStatus::Success),
    ] {
        persist(
            &db,
            input(
                record,
                model,
                logical,
                input_tokens,
                u64::from(model != 40),
                status,
            ),
        )
        .await;
    }
    let value = fixture::input(39606, AccountingMode::WalletAndCost, None);
    let mut graph = value.terminal().input().clone();
    graph.artifacts.clear();
    graph.record.status = RequestRecordStatus::Error;
    graph.record.upstream_outcome = UpstreamOutcome::NotDispatched;
    graph.record.actual_response_mode = ActualResponseMode::NotFormed;
    graph.record.visibility = ResponseVisibility::NotVisible;
    graph.record.upstream_http_status = None;
    graph.record.upstream_request_sent_after_ms = None;
    graph.record.model_id = None;
    graph.record.model_version_id = None;
    graph.record.provider_id = None;
    graph.record.provider_version_id = None;
    graph.record.provider_credential_id = None;
    graph.record.api_id = None;
    graph.data.first_response_body_after_ms = None;
    graph.data.first_token_after_ms = None;
    graph.data.detail_json =
        serde_json::from_value(serde_json::json!({"terminal_stage":"PRE_DISPATCH"})).unwrap();
    persist(&db, fixture::rated_input(graph, Default::default(), None)).await;
    db.execute_transactional_fixture_batch("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(8,'rank-other','Other',TRUE,0,1,1,'user',NULL,'00000000-0000-4000-8000-000000000002',0);
        INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(60,8,'other',TRUE,0,1,1);
        INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(600,60,'rank-other-key','masked',1);
        INSERT INTO credit_account VALUES(8,'USD',0,0,0,0,1);").await.unwrap();
    let other = input(39607, 40, None, 0, 9999, RequestRecordStatus::Success);
    let mut graph = other.terminal().input().clone();
    graph.record.user_id = id(8);
    graph.record.api_key_id = id(60);
    graph.record.api_key_credential_id = id(600);
    persist(
        &db,
        fixture::rated_input(
            graph,
            fixture::token_observations(&other),
            other.pricing().cloned(),
        ),
    )
    .await;
    db.execute_batch("UPDATE api_key SET name='renamed revoked key',is_enabled=FALSE,revoked_at=200 WHERE id=50; UPDATE model SET current_public_name='renamed live model' WHERE id=10; UPDATE logical_model SET current_public_name='renamed live logical',deleted_at=200 WHERE id=60").await.unwrap();
    for (grouping, order, expected) in [
        (
            SelfStatisticsGrouping::Physical,
            SelfStatisticsModelOrder::Requests,
            vec![
                Physical(10),
                Physical(20),
                Physical(30),
                Physical(40),
                Unknown,
            ],
        ),
        (
            SelfStatisticsGrouping::Physical,
            SelfStatisticsModelOrder::TotalTokens,
            vec![
                Physical(30),
                Physical(10),
                Physical(20),
                Physical(40),
                Unknown,
            ],
        ),
        (
            SelfStatisticsGrouping::Physical,
            SelfStatisticsModelOrder::WalletDebit,
            vec![
                Physical(10),
                Physical(20),
                Physical(30),
                Physical(40),
                Unknown,
            ],
        ),
        (
            SelfStatisticsGrouping::Logical,
            SelfStatisticsModelOrder::Requests,
            vec![Logical(60), Logical(62), PhysicalDirect, Unknown],
        ),
        (
            SelfStatisticsGrouping::Logical,
            SelfStatisticsModelOrder::TotalTokens,
            vec![PhysicalDirect, Logical(60), Logical(62), Unknown],
        ),
        (
            SelfStatisticsGrouping::Logical,
            SelfStatisticsModelOrder::WalletDebit,
            vec![Logical(60), Logical(62), PhysicalDirect, Unknown],
        ),
    ] {
        let mut actual = Vec::new();
        for offset in 0..expected.len() + 1 {
            let result = page(&db, model_query(grouping, order, offset as i64, 1)).await;
            assert!(result.query_complete);
            assert_eq!(result.models.total, expected.len() as i64);
            actual.extend(result.models.items.into_iter().map(|row| row.group));
        }
        assert_eq!(actual, expected, "{grouping:?}/{order:?}");
    }
    let runtime = db.runtime();
    let measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(measurement.clone()));
    let result = page(
        &db,
        model_query(
            SelfStatisticsGrouping::Physical,
            SelfStatisticsModelOrder::Requests,
            0,
            1,
        ),
    )
    .await;
    let row = &result.models.items[0];
    assert_eq!(row.name.as_deref(), Some("Native terminal/native-terminal"));
    assert_eq!(
        (
            row.totals.requests.success_count,
            row.totals.requests.error_count,
            row.totals.requests.cancelled_count
        ),
        (1, 1, 0)
    );
    assert_eq!(row.totals.usage.known_token_lower_bound.known_sum, 4);
    assert_eq!(row.totals.wallet.known_debit_picos, 20);
    assert_eq!(row.totals.output_rates, Default::default());
    assert_eq!(
        measurement.snapshot().source_assemblies,
        9,
        "seven bounded integrity checks and only two selected model-row contributions"
    );
    assert_eq!(measurement.snapshot().statistics_max_billing_bytes, 0);
    assert_eq!(
        measurement.snapshot().reads,
        8,
        "currency, bounded integrity parent/tool rows, one ranking and selected parent/tool rows"
    );
    assert_eq!(
        page(
            &db,
            model_query(
                SelfStatisticsGrouping::Logical,
                SelfStatisticsModelOrder::Requests,
                0,
                1
            )
        )
        .await
        .models
        .items[0]
            .name
            .as_deref(),
        Some("logical-frozen-60")
    );
    for grouping in [
        SelfStatisticsGrouping::Physical,
        SelfStatisticsGrouping::Logical,
    ] {
        let mut query = model_query(grouping, SelfStatisticsModelOrder::Requests, 0, 100);
        query.scope.filters.model = Some(SelfStatisticsModelFilter::Physical { id: 10 });
        query.scope.filters.api_key_id = Some(50);
        let selected = page(&db, query).await;
        assert_eq!(selected.models.total, 1);
        assert_eq!(
            selected.models.items[0]
                .totals
                .requests
                .total_count()
                .unwrap(),
            2
        );
    }
    let mut other = model_query(
        SelfStatisticsGrouping::Physical,
        SelfStatisticsModelOrder::TotalTokens,
        0,
        100,
    );
    other.scope.user_id = 8;
    let other = page(&db, other).await;
    assert_eq!(other.models.total, 1);
    assert_eq!(
        other.models.items[0]
            .totals
            .usage
            .known_token_lower_bound
            .known_sum,
        9999
    );
    let mut empty = model_query(
        SelfStatisticsGrouping::Logical,
        SelfStatisticsModelOrder::Requests,
        0,
        100,
    );
    empty.scope.filters.operation = Some(cyder_domain::enums::RequestOperation::Embedding);
    assert!(page(&db, empty).await.models.items.is_empty());
    let mut invalid = model_query(
        SelfStatisticsGrouping::Physical,
        SelfStatisticsModelOrder::Requests,
        0,
        101,
    );
    assert!(
        StatisticsRepository::personal_facts_models(&runtime, invalid.clone())
            .await
            .is_err()
    );
    invalid.page = StatisticsSelfPage {
        limit: 1,
        offset: -1,
    };
    assert!(
        StatisticsRepository::personal_facts_models(&runtime, invalid)
            .await
            .is_err()
    );
    let postgres = db.database_url().starts_with("postgres");
    let (drop, restore) = if postgres {
        (
            "DROP TRIGGER trg_phase2_credit_transaction_immutable ON credit_transaction",
            "CREATE TRIGGER trg_phase2_credit_transaction_immutable BEFORE UPDATE OR DELETE ON credit_transaction FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation()",
        )
    } else {
        (
            "DROP TRIGGER trg_phase2_credit_transaction_immutable_update",
            "CREATE TRIGGER trg_phase2_credit_transaction_immutable_update BEFORE UPDATE ON credit_transaction BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END",
        )
    };
    db.execute_transactional_fixture_batch(format!("{drop}; UPDATE credit_transaction SET amount_picos=-11 WHERE request_record_id=39605; {restore};")).await.unwrap();
    for offset in [0, 999] {
        for order in [
            SelfStatisticsModelOrder::Requests,
            SelfStatisticsModelOrder::TotalTokens,
            SelfStatisticsModelOrder::WalletDebit,
        ] {
            assert!(
                matches!(
                    StatisticsRepository::personal_facts_models(
                        &runtime,
                        model_query(SelfStatisticsGrouping::Physical, order, offset, 1)
                    )
                    .await,
                    Err(PersistenceError::DatabaseFatal(_))
                ),
                "an off-page damaged debit cannot be hidden"
            );
        }
    }
    assert!(runtime.close_and_drain().await.completed);
}

fn card(amount_picos: i64) -> ValidatedPricingPayloadV5 {
    ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV5 {
                        selector: PriceSelectorV2::RequestCount,
                        unit_price: UnitPriceV5::Flat { amount_picos },
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap()
}

async fn second_card(db: &TestDatabase, payload: ValidatedPricingPayloadV5) {
    use cyder_database::catalog_v2::rate_card_json::v5::RateCardPricingRepositoryV5;
    RateCardPricingRepositoryV5::insert_with_initial_version(
        db,
        RateCardAggregateV5 {
            root: RateCardRootV5 {
                id: 200,
                name_key: "rank second".into(),
                name: "Rank second".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                revision: 0,
                archived_at: None,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersionV5 {
                id: 201,
                rate_card_id: 200,
                effective_from: 1,
                pricing_schema_version: 5,
                pricing_payload: payload.canonical().into(),
                schedule_id: None,
                payload_hash: payload.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            }],
        },
        1,
    )
    .await
    .unwrap();
    db.execute_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(42,40,20,'WALLET_AND_COST',200,1)").await.unwrap();
}

fn priced(
    value: TerminalRequestInputV24,
    payload: ValidatedPricingPayloadV5,
    model: i64,
    currency: MoneyCurrencyV22,
    fx: FrozenRequestFxV22,
) -> TerminalRequestInputV24 {
    let mut owner = value.pricing().unwrap().primary().draft().clone();
    owner.billing_profile_version_id = id(if model == 20 { 42 } else { 31 });
    owner.card = Some(
        FrozenRateCardV5::try_new(
            id(if model == 20 { 201 } else { 101 }),
            MoneyCurrencyV22::Usd,
            payload,
            1,
            None,
            100,
        )
        .unwrap(),
    );
    let context = FrozenRequestPricingV24::try_new(
        100,
        FrozenOwnerPricingV22::try_new(owner).unwrap(),
        Default::default(),
        Some(currency),
        fx,
    )
    .unwrap();
    fixture::rated_input(
        value.terminal().input().clone(),
        fixture::token_observations(&value),
        Some(context),
    )
}

pub(super) async fn model_wide_rankings(db: TestDatabase) {
    let first = card(i64::MAX - 1);
    let second = card(i64::MAX);
    fixture::seed_with_pricing(&db, AccountingMode::WalletAndCost, true, first.clone()).await;
    models(&db).await;
    second_card(&db, second.clone()).await;
    for (record, model, output) in [
        (39700, 10, i64::MAX),
        (39701, 10, i64::MAX - 1),
        (39702, 20, i64::MAX),
        (39703, 20, i64::MAX),
    ] {
        db.execute_batch(format!("UPDATE credit_account SET available_amount_picos={},consumed_amount_picos=0 WHERE user_id=7",i64::MAX)).await.unwrap();
        let value = input(
            record,
            model,
            None,
            0,
            output as u64,
            RequestRecordStatus::Success,
        );
        let fx = value.pricing().unwrap().fx();
        persist(
            &db,
            priced(
                value,
                if model == 10 {
                    first.clone()
                } else {
                    second.clone()
                },
                model,
                MoneyCurrencyV22::Usd,
                fx,
            ),
        )
        .await;
    }
    for order in [
        SelfStatisticsModelOrder::TotalTokens,
        SelfStatisticsModelOrder::WalletDebit,
    ] {
        let result = page(
            &db,
            model_query(SelfStatisticsGrouping::Physical, order, 0, 100),
        )
        .await;
        assert_eq!(result.models.total, 2);
        assert_eq!(
            result
                .models
                .items
                .iter()
                .map(|r| r.group)
                .collect::<Vec<_>>(),
            [
                SelfStatisticsGroup::Physical(20),
                SelfStatisticsGroup::Physical(10)
            ],
            "wide values differing below f64 precision must not fall back to ID order"
        );
        assert_eq!(
            result.models.items[0]
                .totals
                .usage
                .known_token_lower_bound
                .known_sum,
            2 * i64::MAX as u128
        );
        assert_eq!(
            result.models.items[1]
                .totals
                .usage
                .known_token_lower_bound
                .known_sum,
            2 * i64::MAX as u128 - 1
        );
        assert_eq!(
            result.models.items[0].totals.wallet.known_debit_picos,
            2 * i128::from(i64::MAX)
        );
        assert_eq!(
            result.models.items[1].totals.wallet.known_debit_picos,
            2 * i128::from(i64::MAX) - 2
        );
        assert_eq!(result.models.items[0].totals.wallet.partial_requests, 2);
        let next = page(
            &db,
            model_query(SelfStatisticsGrouping::Physical, order, 1, 1),
        )
        .await;
        assert_eq!(
            next.models.items[0].group,
            SelfStatisticsGroup::Physical(10)
        );
    }
    assert!(db.runtime().close_and_drain().await.completed);
}

pub(super) async fn wallet_currency_rankings(db: TestDatabase) {
    let first = card(10);
    let second = card(11);
    fixture::seed_with_pricing(&db, AccountingMode::WalletAndCost, false, first.clone()).await;
    models(&db).await;
    second_card(&db, second.clone()).await;
    db.execute_transactional_fixture_batch("INSERT INTO credit_account VALUES(7,'CNY',0,0,0,0,1);
        INSERT INTO fx_rate_fact VALUES(503,'USD','CNY',10,1,'MANUAL',NULL,NULL,2),(504,'USD','CNY',1,1,'MANUAL',NULL,NULL,3);").await.unwrap();
    for (record, model, fx_id, numerator, at) in [(39800, 10, 503, 10, 2), (39801, 20, 504, 1, 3)] {
        let value = input(record, model, None, 0, 0, RequestRecordStatus::Success);
        let fx =
            FrozenRequestFxV22::try_new(id(fx_id), FxRatio::try_new(numerator, 1).unwrap(), at)
                .unwrap();
        persist(
            &db,
            priced(
                value,
                if model == 10 {
                    first.clone()
                } else {
                    second.clone()
                },
                model,
                MoneyCurrencyV22::Cny,
                fx,
            ),
        )
        .await;
    }
    let personal = page(
        &db,
        model_query(
            SelfStatisticsGrouping::Physical,
            SelfStatisticsModelOrder::WalletDebit,
            0,
            100,
        ),
    )
    .await;
    assert_eq!(
        personal.wallet_currency,
        cyder_domain::credit::AccountCurrency::Cny
    );
    assert_eq!(
        personal.models.items[0].group,
        SelfStatisticsGroup::Physical(10)
    );
    assert_eq!(
        personal.models.items[0].totals.wallet.known_debit_picos,
        100
    );
    assert_eq!(personal.models.items[1].totals.wallet.known_debit_picos, 11);
    let usd = snapshot(
        &db,
        OperationsView::Request,
        OperationsMoneyMetric::WalletDebit,
        StatisticsOperationsOrder::Money,
        false,
    )
    .await;
    assert_eq!(usd.models.items[0].group, OperationsGroup::Physical(20));
    assert_eq!(
        usd.models.items[0]
            .current
            .totals
            .wallet_usd
            .known_usd_picos,
        11
    );
    assert_eq!(
        usd.models.items[1]
            .current
            .totals
            .wallet_usd
            .known_usd_picos,
        10
    );
    assert!(db.runtime().close_and_drain().await.completed);
}
