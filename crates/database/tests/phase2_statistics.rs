//! Independent Current31 statistics oracles over facts committed by the native Store.
use cyder_database::{
    TestDatabase,
    statistics::{
        StatisticsBucketRange, StatisticsOperationsOrder, StatisticsOperationsPage,
        StatisticsOperationsQuery, StatisticsRepository, StatisticsSelfCurrentQuery,
        StatisticsSelfRangeQuery, facts::FactOperationsSnapshot,
    },
    terminal_v24::{TerminalRequestInputV24, TerminalStoreV24},
    test_support::{phase2_source28_postgres as pg, v24_terminal as fixture},
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    statistics::{
        StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan, operations::*,
    },
};

#[path = "phase2_statistics/personal_models.rs"]
mod personal_models;
use personal_models::{model_rankings, model_wide_rankings, wallet_currency_rankings};

fn personal_query(from_ms: i64, to_ms: i64) -> StatisticsSelfCurrentQuery {
    StatisticsSelfCurrentQuery {
        scope: StatisticsSelfRangeQuery {
            user_id: 7,
            range: StatisticsRange {
                start_ms: from_ms,
                end_ms: to_ms,
            },
            filters: Default::default(),
        },
        buckets: if from_ms == to_ms {
            vec![]
        } else {
            vec![StatisticsBucketRange {
                start_ms: from_ms,
                end_ms: to_ms,
            }]
        },
    }
}

fn query(
    view: OperationsView,
    metric: OperationsMoneyMetric,
    order: StatisticsOperationsOrder,
    details: bool,
) -> StatisticsOperationsQuery {
    let range = StatisticsRange {
        start_ms: 0,
        end_ms: 1000,
    };
    StatisticsOperationsQuery {
        plan: OperationsComparisonPlan::for_custom(
            range,
            StatisticsTimezone::parse("UTC").unwrap(),
            range.end_ms,
            OperationsSelection {
                view,
                grouping: OperationsGrouping::Physical,
                money_metric: metric,
                filters: OperationsFilters::default(),
            },
        )
        .unwrap(),
        page: StatisticsOperationsPage {
            limit: 100,
            offset: 0,
        },
        order,
        include_usage_details: details,
    }
}
async fn snapshot(
    db: &TestDatabase,
    view: OperationsView,
    metric: OperationsMoneyMetric,
    order: StatisticsOperationsOrder,
    details: bool,
) -> FactOperationsSnapshot {
    StatisticsRepository::operations_facts_snapshot(
        &db.runtime(),
        query(view, metric, order, details),
    )
    .await
    .unwrap()
}
async fn persist(db: &TestDatabase, value: TerminalRequestInputV24) {
    TerminalStoreV24::persist(
        db,
        TerminalRequestInputV24::new(
            value.terminal().clone(),
            value.rated().clone(),
            value.pricing().cloned().map(Box::new),
            None,
        ),
    )
    .await
    .unwrap();
}
async fn owner_shares(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    persist(&db, fixture::input_with_tool(31000)).await;
    for metric in [
        OperationsMoneyMetric::Valuation,
        OperationsMoneyMetric::Cost,
        OperationsMoneyMetric::WalletDebit,
    ] {
        let root = snapshot(
            &db,
            OperationsView::Request,
            metric,
            StatisticsOperationsOrder::Money,
            false,
        )
        .await;
        let root_totals = &root.current.totals.totals;
        assert_eq!(root_totals.requests.total().unwrap(), 1);
        assert_eq!(root_totals.owner_count, 2);
        assert_eq!(root_totals.valuation.known_usd_picos, 11);
        assert_eq!(root_totals.cost.known_usd_picos, 11);
        assert_eq!(root_totals.wallet_usd.known_usd_picos, 11);
        assert!(!root.usage_details_included);
        assert!(root_totals.quantities.is_empty());
        let split = snapshot(
            &db,
            OperationsView::Component,
            metric,
            StatisticsOperationsOrder::Money,
            false,
        )
        .await;
        assert_eq!(split.models.total, 2);
        assert_eq!(split.models.items[0].group, OperationsGroup::Physical(10));
        assert_eq!(split.models.items[1].group, OperationsGroup::Physical(20));
        assert_eq!(split.current.totals.totals.requests.total().unwrap(), 1);
        for (row, share, requests) in [
            (&split.models.items[0], 10, 1),
            (&split.models.items[1], 1, 0),
        ] {
            assert_eq!(row.current.totals.requests.total().unwrap(), requests);
            assert_eq!(row.current.totals.valuation.known_usd_picos, share);
            assert_eq!(row.current.totals.cost.known_usd_picos, share);
            assert_eq!(row.current.totals.wallet_usd.known_usd_picos, share);
            assert!(row.current.totals.wallet.is_none());
        }
    }
    for table in [
        "request_diagnostic_context",
        "request_transform_segment_projection",
        "request_transform_issue_projection",
    ] {
        assert!(
            db.execute_transactional_fixture_batch(format!("SELECT 1 FROM {table} LIMIT 1"))
                .await
                .is_err(),
            "retired table {table} must stay absent"
        );
    }
    // The explicit owner-output ranking is the only sort that needs selected billing.
    let detailed = snapshot(
        &db,
        OperationsView::Component,
        OperationsMoneyMetric::Valuation,
        StatisticsOperationsOrder::OutputTokens,
        true,
    )
    .await;
    assert!(detailed.usage_details_included);
    assert_eq!(detailed.models.total, 2);
    assert_eq!(
        detailed.models.items[0].group,
        OperationsGroup::Physical(10)
    );
    assert_eq!(
        detailed.current.totals.totals.usage.output_images.known_sum,
        1
    );
    assert!(db.runtime().close_and_drain().await.completed);
}

async fn wide_output(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::CostOnly, false).await;
    let output = i64::MAX as u64;
    for record in [31010, 31011] {
        persist(
            &db,
            fixture::input_with_output(record, AccountingMode::CostOnly, None, output),
        )
        .await;
    }
    let lifetime = snapshot(
        &db,
        OperationsView::Request,
        OperationsMoneyMetric::Valuation,
        StatisticsOperationsOrder::Requests,
        false,
    )
    .await
    .lifetime;
    assert_eq!(lifetime.output_sum, 2 * i64::MAX as u128);
    for view in [OperationsView::Request, OperationsView::Component] {
        let value = snapshot(
            &db,
            view,
            OperationsMoneyMetric::Valuation,
            StatisticsOperationsOrder::OutputTokens,
            false,
        )
        .await;
        assert_eq!(
            value.current.totals.totals.usage.output_tokens.known_sum,
            2 * output as u128
        );
        assert_eq!(
            value.models.items[0]
                .current
                .totals
                .usage
                .output_tokens
                .known_sum,
            2 * output as u128
        );
        assert_eq!(value.current.totals.totals.requests.total().unwrap(), 2);
        if view == OperationsView::Request {
            assert_eq!(
                value
                    .current
                    .totals
                    .quality
                    .end_to_end_output_rate
                    .output_tokens,
                2 * output as u128
            );
            assert_eq!(
                value
                    .current
                    .totals
                    .quality
                    .end_to_end_output_rate
                    .interval_ms,
                20
            );
            assert_eq!(value.current.totals.quality.output_rate.valid_samples, 0);
        }
        assert_eq!(value.current.totals.totals.valuation.known_usd_picos, 20);
        assert_eq!(value.current.totals.totals.valuation.affected_requests, 2);
        assert_eq!(
            value.current.totals.totals.valuation.request_gaps.unpriced,
            2
        );
    }
    db.execute_batch("INSERT INTO credit_account VALUES(7,'USD',0,0,0,0,1)")
        .await
        .unwrap();
    for summary in [
        StatisticsRepository::personal_facts_today(
            &db.runtime(),
            7,
            StatisticsRange {
                start_ms: 0,
                end_ms: 1000,
            },
        )
        .await
        .unwrap(),
        StatisticsRepository::personal_facts_lifetime(&db.runtime(), 7, 1000)
            .await
            .unwrap(),
    ] {
        assert_eq!(summary.requests.total().unwrap(), 2);
        assert_eq!(
            summary.usage.known_token_lower_bound.known_sum,
            2 * output as u128
        );
        assert_eq!(summary.usage.output_tokens.known_sum, 2 * output as u128);
    }
    let current =
        StatisticsRepository::personal_facts_current(&db.runtime(), personal_query(0, 1000))
            .await
            .unwrap();
    assert_eq!(
        current.totals.usage.known_token_lower_bound.known_sum,
        2 * output as u128
    );
    assert_eq!(current.trend[0], current.totals);
    let previous =
        StatisticsRepository::personal_facts_previous(&db.runtime(), personal_query(0, 1000).scope)
            .await
            .unwrap();
    assert_eq!(previous.usage, current.totals.usage);
    assert!(db.runtime().close_and_drain().await.completed);
}

async fn rates_and_cache(db: TestDatabase) {
    use cyder_domain::{
        enums::*,
        model::BillingScene,
        usage::{v2::*, v24::*},
    };
    fixture::seed(&db, AccountingMode::CostOnly, false).await;
    for (record, status, mode, n, s, e, t, input, cache) in [
        (
            31100,
            RequestRecordStatus::Success,
            ActualResponseMode::Streaming,
            5,
            10,
            100,
            Some(30),
            100,
            Some(0),
        ),
        (
            31101,
            RequestRecordStatus::Success,
            ActualResponseMode::Streaming,
            1,
            20,
            60,
            Some(40),
            50,
            Some(10),
        ),
        (
            31102,
            RequestRecordStatus::Success,
            ActualResponseMode::NonStreaming,
            3,
            5,
            25,
            None,
            20,
            None,
        ),
        (
            31103,
            RequestRecordStatus::Error,
            ActualResponseMode::Streaming,
            9,
            0,
            90,
            Some(10),
            200,
            Some(50),
        ),
        (
            31104,
            RequestRecordStatus::Cancelled,
            ActualResponseMode::NonStreaming,
            2,
            0,
            20,
            None,
            100,
            Some(0),
        ),
    ] {
        let value = fixture::input(record, AccountingMode::CostOnly, None);
        let mut primary = UsageComponentObservation::new_all_modality_token_totals(
            UsageComponentIdentity::new(
                1,
                UsageComponentRole::Primary,
                BillingScene::Conversation,
                1,
                10,
                11,
                "native-terminal",
                "upstream",
            )
            .unwrap(),
            UsageProducerProfileV2::OpenAiConversation,
        )
        .unwrap();
        for (key, quantity) in [
            (
                UsageQuantityKey {
                    modality: UsageModality::All,
                    ..TOKEN_INPUT_TOTAL
                },
                Some(input),
            ),
            (
                UsageQuantityKey {
                    modality: UsageModality::All,
                    ..TOKEN_OUTPUT_STANDARD
                },
                Some(n),
            ),
            (
                UsageQuantityKey {
                    modality: UsageModality::All,
                    cache: UsageCache::Read,
                    ..TOKEN_INPUT_STANDARD
                },
                cache,
            ),
        ] {
            if let Some(quantity) = quantity {
                primary
                    .observe_quantity(
                        key,
                        quantity,
                        UsageQuantitySource::ProviderReported,
                        UsageAccountingRole::Chargeable,
                        UsageObservationSemantics::TerminalAbsolute,
                    )
                    .unwrap();
            }
        }
        primary.observe_terminal();
        let mut observation = RequestUsageObservation::default();
        observation.add_component(primary).unwrap();
        let usage =
            normalize_request_usage_v24(&observation.freeze(UsageFactFinality::Final).unwrap())
                .unwrap();
        let mut graph = value.terminal().input().clone();
        graph.artifacts.clear();
        graph.record.status = status;
        graph.record.actual_response_mode = mode;
        graph.record.total_duration_ms = e;
        graph.record.persisted_at = 100 + e;
        graph.record.upstream_outcome = if status == RequestRecordStatus::Success {
            UpstreamOutcome::Succeeded
        } else {
            UpstreamOutcome::Failed
        };
        graph.record.upstream_request_sent_after_ms = Some(s);
        graph.data.first_response_body_after_ms = Some(s);
        graph.data.first_token_after_ms = t;
        graph.data.detail_json.upstream_request_sent_at = Some(100 + s);
        persist(
            &db,
            fixture::rated_input(graph, usage, value.pricing().cloned()),
        )
        .await;
    }
    let value = snapshot(
        &db,
        OperationsView::Request,
        OperationsMoneyMetric::Valuation,
        StatisticsOperationsOrder::Requests,
        false,
    )
    .await;
    let q = &value.current.totals.quality;
    assert_eq!(
        (
            q.output_rate.output_tokens,
            q.output_rate.interval_ms,
            q.output_rate.valid_samples
        ),
        (4, 70, 1)
    );
    assert_eq!(
        (
            q.end_to_end_output_rate.output_tokens,
            q.end_to_end_output_rate.interval_ms,
            q.end_to_end_output_rate.valid_samples
        ),
        (9, 150, 3)
    );
    let golden: serde_json::Value = serde_json::from_str(include_str!(
        "../../../front/tests/fixtures/phase2-statistics-quality.json"
    ))
    .unwrap();
    for (key, rate) in [
        ("generation_output_rate", q.output_rate),
        ("end_to_end_output_rate", q.end_to_end_output_rate),
    ] {
        assert_eq!(golden[key]["output_tokens"], rate.output_tokens.to_string());
        assert_eq!(golden[key]["interval_ms"], rate.interval_ms.to_string());
        assert_eq!(golden[key]["valid_samples"], rate.valid_samples.to_string());
        assert_eq!(
            golden[key]["missing_samples"],
            rate.missing_samples.to_string()
        );
        assert_eq!(
            golden[key]["not_applicable_samples"],
            rate.not_applicable_samples.to_string()
        );
        let ratio = rate.tokens_per_second().unwrap().unwrap();
        assert_eq!(
            golden[key]["tokens_per_second"]["numerator"],
            ratio.numerator.to_string()
        );
        assert_eq!(
            golden[key]["tokens_per_second"]["denominator"],
            ratio.denominator.to_string()
        );
    }
    let u = &value.current.totals.totals.usage;
    assert_eq!(u.output_tokens.known_sum, 20);
    assert_eq!(
        (
            u.cache_ratio.read_tokens,
            u.cache_ratio.total_input_tokens,
            u.cache_ratio.valid_components
        ),
        (60, 450, 4)
    );
    assert_eq!(
        golden["cache_ratio"]["read_tokens"],
        u.cache_ratio.read_tokens.to_string()
    );
    assert_eq!(
        golden["cache_ratio"]["total_input_tokens"],
        u.cache_ratio.total_input_tokens.to_string()
    );
    assert_eq!(
        golden["cache_ratio"]["valid_samples"],
        u.cache_ratio.valid_components.to_string()
    );
    let mut failed = query(
        OperationsView::Request,
        OperationsMoneyMetric::Valuation,
        StatisticsOperationsOrder::Requests,
        false,
    );
    failed.plan.selection.filters.status = Some(RequestRecordStatus::Error);
    let only_failed = StatisticsRepository::operations_facts_snapshot(&db.runtime(), failed)
        .await
        .unwrap();
    assert_eq!(only_failed.current.totals.totals.requests.error, 1);
    assert_eq!(
        only_failed
            .current
            .totals
            .totals
            .usage
            .cache_ratio
            .ratio_parts(),
        Some((50, 200))
    );
    assert_eq!(
        only_failed.current.totals.quality.output_rate.valid_samples,
        0
    );
    assert_eq!(
        only_failed
            .current
            .totals
            .quality
            .end_to_end_output_rate
            .valid_samples,
        0
    );
    db.execute_batch("INSERT INTO credit_account VALUES(7,'USD',0,0,0,0,1)")
        .await
        .unwrap();
    for summary in [
        StatisticsRepository::personal_facts_today(
            &db.runtime(),
            7,
            StatisticsRange {
                start_ms: 0,
                end_ms: 1000,
            },
        )
        .await
        .unwrap(),
        StatisticsRepository::personal_facts_lifetime(&db.runtime(), 7, 1000)
            .await
            .unwrap(),
    ] {
        assert_eq!(summary.requests, value.current.totals.totals.requests);
        assert_eq!(summary.usage.output_tokens.known_sum, 20);
        assert_eq!(
            summary.usage, value.current.totals.totals.usage,
            "ordinary summaries preserve known and unknown coverage"
        );
        assert_eq!(
            (
                summary.usage.cache_ratio.read_tokens,
                summary.usage.cache_ratio.total_input_tokens,
                summary.usage.cache_ratio.valid_components
            ),
            (60, 450, 4)
        );
        assert_eq!(summary.wallet.complete_debit_picos(), Some(0));
    }
    let current =
        StatisticsRepository::personal_facts_current(&db.runtime(), personal_query(0, 1000))
            .await
            .unwrap();
    assert_eq!(current.totals.requests.total_count().unwrap(), 5);
    assert_eq!(current.totals.usage, value.current.totals.totals.usage);
    assert_eq!(current.trend[0], current.totals);
    assert_eq!(current.quality.total_duration.histogram.snapshot().count, 3);
    assert_eq!(
        current.quality.total_duration.histogram.snapshot().sum_ms,
        185
    );
    assert_eq!(current.quality.ttft.histogram.snapshot().count, 2);
    assert_eq!(current.quality.ttft.histogram.snapshot().sum_ms, 40);
    assert_eq!(
        (
            current.quality.output_rate.output_tokens,
            current.quality.output_rate.interval_ms
        ),
        (4, 70)
    );
    assert_eq!(
        (
            current.quality.end_to_end_output_rate.output_tokens,
            current.quality.end_to_end_output_rate.interval_ms
        ),
        (9, 150)
    );
    assert!(db.runtime().close_and_drain().await.completed);
}

async fn wide_money(db: TestDatabase) {
    use cyder_domain::{
        cost::{
            rate_card::{ChargeTrigger, v2::PriceSelectorV2, v5::*},
            rating::{v22::*, v24::FrozenRequestPricingV24},
        },
        fx::FxRatio,
        model::BillingScene,
        request_evidence::{v22::*, v23::*},
    };
    let payload = ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV5 {
                        selector: PriceSelectorV2::RequestCount,
                        unit_price: UnitPriceV5::Flat {
                            amount_picos: i64::MAX,
                        },
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    fixture::seed_with_pricing(&db, AccountingMode::CostOnly, false, payload.clone()).await;
    let id = |n| FactIdV22::try_new(n).unwrap();
    let context = FrozenRequestPricingV24::try_new(
        100,
        FrozenOwnerPricingV22::try_new(OwnerPricingDraftV22 {
            model_version_id: id(11),
            billing_profile_version_id: id(31),
            scene: BillingScene::Conversation,
            mode: AccountingMode::CostOnly,
            card: Some(
                FrozenRateCardV5::try_new(id(101), MoneyCurrencyV22::Usd, payload, 1, None, 100)
                    .unwrap(),
            ),
            adjustment: None,
            token_contract: TokenPriceContractV22::WireTotals,
            image_namespaces: ImageSpecNamespacesV22::default(),
            dispatch_issues: vec![],
        })
        .unwrap(),
        Default::default(),
        None,
        FrozenRequestFxV22::try_new(id(500), FxRatio::try_new(7, 1).unwrap(), 1).unwrap(),
    )
    .unwrap();
    for record in [31200, 31201] {
        let value = fixture::input(record, AccountingMode::CostOnly, None);
        persist(
            &db,
            fixture::rated_input(
                value.terminal().input().clone(),
                fixture::token_observations(&value),
                Some(context.clone()),
            ),
        )
        .await;
    }
    for view in [OperationsView::Request, OperationsView::Component] {
        let value = snapshot(
            &db,
            view,
            OperationsMoneyMetric::Cost,
            StatisticsOperationsOrder::Money,
            false,
        )
        .await;
        assert_eq!(
            value.current.totals.totals.valuation.known_usd_picos,
            2 * i128::from(i64::MAX)
        );
        assert_eq!(
            value.current.totals.totals.cost.known_usd_picos,
            2 * i128::from(i64::MAX)
        );
        assert_eq!(
            value.models.items[0].current.totals.cost.known_usd_picos,
            2 * i128::from(i64::MAX)
        );
        assert_eq!(value.current.totals.totals.wallet_usd.known_usd_picos, 0);
    }
    assert!(db.runtime().close_and_drain().await.completed);
}

async fn filters_and_options(db: TestDatabase) {
    use cyder_database::statistics::{
        StatisticsOperationsOptionKind as Kind, StatisticsOperationsOptionsQuery,
    };
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    persist(&db, fixture::input_with_tool(31300)).await;
    persist(
        &db,
        fixture::input(31301, AccountingMode::WalletAndCost, None),
    )
    .await;
    // A selected Provider identity is not proof of an actual upstream call.
    let value = fixture::input(31302, AccountingMode::WalletAndCost, None);
    let mut graph = value.terminal().input().clone();
    graph.artifacts.clear();
    graph.record.status = cyder_domain::enums::RequestRecordStatus::Error;
    graph.record.upstream_outcome = cyder_domain::enums::UpstreamOutcome::NotDispatched;
    graph.record.actual_response_mode = cyder_domain::enums::ActualResponseMode::NotFormed;
    graph.record.visibility = cyder_domain::enums::ResponseVisibility::NotVisible;
    graph.record.upstream_http_status = None;
    graph.record.upstream_request_sent_after_ms = None;
    graph.data.first_response_body_after_ms = None;
    graph.data.detail_json =
        serde_json::from_value(serde_json::json!({"terminal_stage":"PRE_DISPATCH"})).unwrap();
    persist(&db, fixture::rated_input(graph, Default::default(), None)).await;
    let provider = StatisticsRepository::management_facts_providers(&db.runtime(), 0, 1000)
        .await
        .unwrap();
    assert_eq!(provider.len(), 1);
    assert_eq!(provider[0].request_count, 2);
    let mut selected = query(
        OperationsView::Component,
        OperationsMoneyMetric::WalletDebit,
        StatisticsOperationsOrder::Money,
        false,
    );
    selected.plan.selection.filters = OperationsFilters {
        user_id: Some(7),
        primary_model_id: Some(10),
        physical_model_id: Some(20),
        provider_id: Some(1),
        ..Default::default()
    };
    let tool = StatisticsRepository::operations_facts_snapshot(&db.runtime(), selected.clone())
        .await
        .unwrap();
    assert_eq!(tool.current.totals.totals.requests.total().unwrap(), 0);
    assert_eq!(tool.current.totals.totals.owner_count, 1);
    assert_eq!(tool.current.totals.totals.wallet_usd.known_usd_picos, 1);
    assert_eq!(tool.models.total, 1);
    assert_eq!(tool.models.items[0].group, OperationsGroup::Physical(20));
    for (user, provider, view) in [
        (8, 1, OperationsView::Component),
        (7, 99, OperationsView::Component),
        (7, 1, OperationsView::Request),
    ] {
        let mut invalid = selected.clone();
        invalid.plan.selection.filters.user_id = Some(user);
        invalid.plan.selection.filters.provider_id = Some(provider);
        invalid.plan.selection.view = view;
        let empty = StatisticsRepository::operations_facts_snapshot(&db.runtime(), invalid)
            .await
            .unwrap();
        assert_eq!(empty.current.totals.totals.requests.total().unwrap(), 0);
        assert_eq!(empty.current.totals.totals.wallet_usd.known_usd_picos, 0);
        assert_eq!(empty.models.total, 0);
    }
    db.execute_batch("UPDATE api_key SET name='Renamed key',is_enabled=FALSE,revoked_at=200 WHERE id=50; UPDATE model SET current_public_name='new tool' WHERE id=20").await.unwrap();
    for view in [OperationsView::Request, OperationsView::Component] {
        let mut q = query(
            view,
            OperationsMoneyMetric::Valuation,
            StatisticsOperationsOrder::Money,
            false,
        );
        q.page = StatisticsOperationsPage {
            limit: 1,
            offset: 1,
        };
        let page = StatisticsRepository::operations_facts_snapshot(&db.runtime(), q.clone())
            .await
            .unwrap();
        assert_eq!(page.current.totals.totals.requests.total().unwrap(), 3);
        if view == OperationsView::Component {
            assert_eq!(page.models.total, 2);
            assert_eq!(page.models.items.len(), 1);
            assert_eq!(page.models.items[0].group, OperationsGroup::Physical(20));
            assert_eq!(page.models.items[0].name.as_deref(), Some("new tool"));
        } else {
            assert_eq!(page.models.total, 1);
            assert!(page.models.items.is_empty());
        }
        for kind in [
            Kind::Physical,
            Kind::Key,
            Kind::Provider,
            Kind::User,
            Kind::Primary,
        ] {
            let options = StatisticsRepository::operations_facts_options(
                &db.runtime(),
                StatisticsOperationsOptionsQuery {
                    range: q.plan.current,
                    selection: q.plan.selection,
                    kind,
                    page: StatisticsOperationsPage::default(),
                    search: String::new(),
                },
            )
            .await
            .unwrap();
            let count = if kind == Kind::Physical && view == OperationsView::Component {
                2
            } else {
                1
            };
            assert_eq!(options.total, count, "{kind:?} {view:?}");
            if kind == Kind::Key {
                assert_eq!(options.items[0].name.as_deref(), Some("Renamed key"));
            }
            if kind == Kind::Physical && view == OperationsView::Component {
                assert!(
                    options
                        .items
                        .iter()
                        .any(|o| o.id == 20 && o.name.as_deref() == Some("new tool"))
                );
            }
        }
    }
    assert!(db.runtime().close_and_drain().await.completed);
}
async fn concurrent_snapshot(db: TestDatabase) {
    use cyder_database::statistics::facts::FactReadBarrier;
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    persist(&db, fixture::input_with_tool(31400)).await;
    persist(
        &db,
        fixture::input(31401, AccountingMode::WalletAndCost, None),
    )
    .await;
    let q = query(
        OperationsView::Request,
        OperationsMoneyMetric::WalletDebit,
        StatisticsOperationsOrder::Money,
        false,
    );
    let barrier = FactReadBarrier::default();
    let entered = barrier.clone();
    let runtime = db.runtime();
    let read_query = q.clone();
    let mut read = tokio::spawn(async move {
        StatisticsRepository::operations_facts_snapshot_with_test_barrier(
            &runtime, read_query, entered,
        )
        .await
    });
    tokio::select! {
        entered = tokio::time::timeout(std::time::Duration::from_secs(10), barrier.entered()) => entered.unwrap(),
        result = &mut read => panic!("statistics snapshot ended before its barrier: {result:?}"),
    }
    persist(
        &db,
        fixture::input(31402, AccountingMode::WalletAndCost, None),
    )
    .await;
    barrier.release();
    let old = read.await.unwrap().unwrap();
    assert_eq!(old.current.totals.totals.requests.total().unwrap(), 2);
    assert_eq!(old.lifetime.request_count, 2);
    assert_eq!(old.current.totals.totals.wallet_usd.known_usd_picos, 21);
    assert_eq!(
        old.models.items[0]
            .current
            .totals
            .wallet_usd
            .known_usd_picos,
        21
    );
    let new = StatisticsRepository::operations_facts_snapshot(&db.runtime(), q)
        .await
        .unwrap();
    assert_eq!(new.current.totals.totals.requests.total().unwrap(), 3);
    assert_eq!(new.lifetime.request_count, 3);
    assert_eq!(
        new.models.items[0]
            .current
            .totals
            .wallet_usd
            .known_usd_picos,
        31
    );
    assert!(db.runtime().close_and_drain().await.completed);
}

async fn combined_personal_pages(db: TestDatabase) {
    use cyder_database::{
        runtime::{DatabaseMeasurement, query_read::QueryReadScope},
        statistics::{StatisticsSelfModelsQuery, StatisticsSelfPage},
    };
    use std::time::Duration;
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    let count = 515_u64;
    for n in 0..count {
        persist(
            &db,
            if n % 7 == 0 {
                fixture::input_with_tool(32000 + n as i64)
            } else {
                fixture::input(32000 + n as i64, AccountingMode::WalletAndCost, None)
            },
        )
        .await;
    }
    let runtime = db.runtime();
    let measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(measurement.clone()));
    let personal = personal_query(0, 1000);
    let budget = QueryReadScope::new(&runtime, Duration::from_secs(30)).unwrap();
    let value = budget
        .scope(StatisticsRepository::personal_facts_current(
            &runtime,
            personal.clone(),
        ))
        .await
        .unwrap();
    assert_eq!(value.totals.requests.total_count().unwrap(), count);
    assert_eq!(value.trend[0], value.totals);
    assert_eq!(
        value.totals.wallet.known_debit_picos,
        i128::from(count * 10 + count.div_ceil(7))
    );
    assert_eq!(
        measurement.snapshot().source_assemblies,
        count,
        "current totals and trend share one fact read"
    );
    assert!(measurement.snapshot().statistics_max_batch_rows <= 512);

    for lifetime in [false, true] {
        measurement.reset();
        let summary = if lifetime {
            StatisticsRepository::personal_facts_lifetime(&runtime, 7, 1000)
                .await
                .unwrap()
        } else {
            StatisticsRepository::personal_facts_today(
                &runtime,
                7,
                StatisticsRange {
                    start_ms: 0,
                    end_ms: 1000,
                },
            )
            .await
            .unwrap()
        };
        assert_eq!(summary.requests.total().unwrap(), count);
        assert_eq!(summary.usage, value.totals.usage);
        assert_eq!(summary.wallet, value.totals.wallet);
        assert_eq!(measurement.snapshot().source_assemblies, count);
        assert_eq!(measurement.snapshot().statistics_batches, 3);
        assert_eq!(measurement.snapshot().statistics_max_batch_rows, 512);
        assert_eq!(measurement.snapshot().statistics_max_billing_bytes, 0);
        assert_eq!(
            measurement.snapshot().reads,
            7,
            "currency and two independent ID/parent/tool batches, without ranking"
        );
    }

    for grouping in [
        cyder_domain::statistics::self_statistics::SelfStatisticsGrouping::Physical,
        cyder_domain::statistics::self_statistics::SelfStatisticsGrouping::Logical,
    ] {
        let query = StatisticsSelfModelsQuery {
            scope: personal.scope.clone(),
            grouping,
            order: Default::default(),
            page: StatisticsSelfPage {
                limit: 1,
                offset: 0,
            },
        };
        let page = StatisticsRepository::personal_facts_models(&runtime, query.clone())
            .await
            .unwrap();
        assert_eq!(page.models.items[0].totals.requests, value.totals.requests);
        assert_eq!(page.models.items[0].totals.usage, value.totals.usage);
        assert_eq!(page.models.items[0].totals.wallet, value.totals.wallet);
        let empty = StatisticsRepository::personal_facts_models(
            &runtime,
            StatisticsSelfModelsQuery {
                page: StatisticsSelfPage {
                    limit: 1,
                    offset: 1,
                },
                ..query
            },
        )
        .await
        .unwrap();
        assert_eq!(empty.models.total, 1);
        assert!(empty.models.items.is_empty());
    }

    measurement.reset();
    let mut management = query(
        OperationsView::Component,
        OperationsMoneyMetric::WalletDebit,
        StatisticsOperationsOrder::Money,
        true,
    );
    management.page = StatisticsOperationsPage {
        limit: 1,
        offset: 1,
    };
    let value = StatisticsRepository::operations_facts_snapshot(&runtime, management)
        .await
        .unwrap();
    assert_eq!(value.current.totals.totals.requests.total().unwrap(), count);
    assert_eq!(value.models.items[0].group, OperationsGroup::Physical(20));
    assert_eq!(
        value.models.items[0]
            .current
            .totals
            .wallet_usd
            .known_usd_picos,
        i128::from(count.div_ceil(7))
    );
    assert_eq!(
        measurement.snapshot().source_assemblies,
        count * 2,
        "one period scan and one independent lifetime scan"
    );
    runtime.set_test_measurement(None);

    let barrier = cyder_database::statistics::facts::FactReadBarrier::default();
    let entered = barrier.clone();
    let read_runtime = runtime.clone();
    let mut read = tokio::spawn(async move {
        StatisticsRepository::personal_facts_current_with_test_barrier(
            &read_runtime,
            personal,
            entered,
        )
        .await
    });
    tokio::select! {
        entered = tokio::time::timeout(Duration::from_secs(10), barrier.entered()) => entered.unwrap(),
        result = &mut read => panic!("personal snapshot ended before its barrier: {result:?}"),
    }
    persist(
        &db,
        fixture::input(33000, AccountingMode::WalletAndCost, None),
    )
    .await;
    barrier.release();
    let old = read.await.unwrap().unwrap();
    assert_eq!(old.totals.requests.total_count().unwrap(), count);
    assert_eq!(old.trend[0], old.totals);
    assert!(runtime.close_and_drain().await.completed);
}

async fn byte_bounded_pages(db: TestDatabase) {
    use cyder_database::{
        runtime::DatabaseMeasurement,
        statistics::facts::{FactReadPlan, StatisticsFacts},
    };
    fixture::seed(&db, AccountingMode::CostOnly, false).await;
    for id in 34000..34003 {
        persist(&db, fixture::input(id, AccountingMode::CostOnly, None)).await;
    }
    let postgres = db.database_url().starts_with("postgres");
    let (drop, restore, spaces) = if postgres {
        (
            "DROP TRIGGER trg_v24_request_record_data_immutable ON request_record_data",
            "CREATE TRIGGER trg_v24_request_record_data_immutable BEFORE UPDATE OR DELETE ON request_record_data FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation()",
            "repeat(' ',4718592)",
        )
    } else {
        (
            "DROP TRIGGER trg_v24_request_record_data_immutable_update",
            "CREATE TRIGGER trg_v24_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END",
            "printf('%4718592s','')",
        )
    };
    db.execute_transactional_fixture_batch(format!(
        "{drop}; UPDATE request_record_data SET billing_json=billing_json || {spaces}; {restore};"
    ))
    .await
    .unwrap();
    let runtime = db.runtime();
    let measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(measurement.clone()));
    let plan = FactReadPlan::ranges(
        query(
            OperationsView::Request,
            OperationsMoneyMetric::Valuation,
            StatisticsOperationsOrder::Requests,
            false,
        )
        .plan
        .selection,
        vec![StatisticsRange {
            start_ms: 0,
            end_ms: 1000,
        }],
    )
    .unwrap();
    let ids = StatisticsFacts::fold(&runtime, plan.clone(), Vec::new(), |ids, source| {
        ids.push(source.request.dimensions().request_record_id);
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(
        ids,
        [34000, 34001, 34002],
        "large saved JSON cannot split or suppress ordinary parent pages"
    );
    assert_eq!(measurement.snapshot().statistics_batches, 1);
    assert_eq!(measurement.snapshot().statistics_max_batch_rows, 3);
    assert_eq!(measurement.snapshot().statistics_max_billing_bytes, 0);
    assert_eq!(measurement.snapshot().request_json_read_statements, 0);
    db.execute_batch("INSERT INTO credit_account VALUES(7,'USD',0,0,0,0,1)")
        .await
        .unwrap();
    measurement.reset();
    let current = StatisticsRepository::personal_facts_current(&runtime, personal_query(0, 1000))
        .await
        .unwrap();
    assert_eq!(current.totals.requests.total_count().unwrap(), 3);
    assert_eq!(current.trend[0], current.totals);
    assert_eq!(measurement.snapshot().statistics_batches, 1);
    assert_eq!(measurement.snapshot().statistics_max_batch_rows, 3);
    assert_eq!(measurement.snapshot().statistics_max_billing_bytes, 0);
    assert_eq!(measurement.snapshot().request_json_read_statements, 0);
    measurement.reset();
    let previous =
        StatisticsRepository::personal_facts_previous(&runtime, personal_query(0, 1000).scope)
            .await
            .unwrap();
    assert_eq!(previous.requests.total().unwrap(), 3);
    assert_eq!(measurement.snapshot().statistics_batches, 1);
    assert_eq!(measurement.snapshot().statistics_max_billing_bytes, 0);
    // A legal single body exceeding the preferred page budget remains readable.
    db.execute_transactional_fixture_batch(format!("{drop}; UPDATE request_record_data SET billing_json=billing_json || {spaces} WHERE request_record_id=34000; {restore};")).await.unwrap();
    measurement.reset();
    let count = StatisticsFacts::fold(&runtime, plan, 0, |count, _| {
        *count += 1;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(count, 3);
    assert_eq!(measurement.snapshot().statistics_max_batch_rows, 3);
    assert_eq!(measurement.snapshot().statistics_max_billing_bytes, 0);
    assert_eq!(measurement.snapshot().request_json_read_statements, 0);
    assert!(runtime.close_and_drain().await.completed);
}

async fn keyset_order(db: TestDatabase) {
    use cyder_database::statistics::facts::{FactReadPlan, StatisticsFacts};
    fixture::seed(&db, AccountingMode::CostOnly, false).await;
    for (index, at) in [300, 100, 200, 100, 400].into_iter().enumerate() {
        let value = fixture::input(35000 + index as i64, AccountingMode::CostOnly, None);
        let mut graph = value.terminal().input().clone();
        graph.artifacts.clear();
        graph.record.received_at = at;
        graph.record.persisted_at = at + 10;
        graph.data.detail_json.upstream_request_sent_at = Some(at);
        persist(
            &db,
            fixture::rated_input(
                graph,
                fixture::token_observations(&value),
                value.pricing().cloned(),
            ),
        )
        .await;
    }
    for _repeated_read in [false, true] {
        for size in [2, 256] {
            let plan = FactReadPlan::ranges(
                query(
                    OperationsView::Request,
                    OperationsMoneyMetric::Valuation,
                    StatisticsOperationsOrder::Requests,
                    false,
                )
                .plan
                .selection,
                vec![StatisticsRange {
                    start_ms: 0,
                    end_ms: 1000,
                }],
            )
            .unwrap()
            .test_pages(size, None)
            .unwrap();
            let ids = StatisticsFacts::fold(&db, plan, Vec::new(), |ids, source| {
                ids.push(source.request.dimensions().request_record_id);
                Ok(())
            })
            .await
            .unwrap();
            assert_eq!(
                ids,
                [35001, 35003, 35002, 35000, 35004],
                "keyset order must survive unordered PK batch reads"
            );
        }
    }
    assert!(db.runtime().close_and_drain().await.completed);
}
async fn resource_counts(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::CostOnly, false).await;
    db.execute_transactional_fixture_batch("INSERT INTO logical_model(id,current_version_id,current_public_name,revision,created_at,updated_at,deleted_at) VALUES(60,61,'counted-logical',0,1,1,NULL),(62,63,'deleted-logical',0,1,1,2);
INSERT INTO logical_model_version(id,logical_model_id,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(61,60,'counted-logical',10,FALSE,'FOLLOW_TARGET',1),(63,62,'deleted-logical',10,TRUE,'FOLLOW_TARGET',1);
INSERT INTO user_group(id,name,default_action,is_enabled,revision,created_at,updated_at,deleted_at) VALUES(70,'disabled group','DENY',FALSE,0,1,1,NULL),(71,'deleted group','DENY',TRUE,0,1,1,2);
INSERT INTO rate_card(id,name_key,name,description,billing_scene,currency_code,revision,archived_at,created_at,updated_at) SELECT 102,'archived card','Archived card',description,billing_scene,currency_code,revision,2,created_at,updated_at FROM rate_card WHERE id=100;
INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_schema_version,pricing_payload,canonical_sha256,created_at) SELECT 103,102,effective_from,pricing_schema_version,pricing_payload,canonical_sha256,created_at FROM rate_card_version WHERE id=101;
INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(8,'disabled-count','Disabled User',FALSE,0,1,1,'user',NULL,'00000000-0000-4000-8000-000000000002',0);".to_owned()).await.unwrap();
    let page = StatisticsRepository::operations_facts_snapshot(
        &db.runtime(),
        query(
            OperationsView::Request,
            OperationsMoneyMetric::Valuation,
            StatisticsOperationsOrder::Requests,
            false,
        ),
    )
    .await
    .unwrap();
    assert_eq!(page.resources.providers, 1);
    assert_eq!(page.resources.models, 1);
    assert_eq!(page.resources.logical_models, 1);
    assert_eq!(page.resources.rate_cards, 1);
    assert_eq!(page.resources.user_groups, 1);
    assert_eq!(page.resources.users, 2);
    assert_eq!(page.resources.enabled_users, 1);
    assert!(db.runtime().close_and_drain().await.completed);
}

async fn personal_home_additions(db: TestDatabase) {
    use cyder_database::{
        runtime::DatabaseMeasurement, statistics::StatisticsBucketRange, user::UserKeyRepository,
    };
    use cyder_domain::enums::{ActualResponseMode, RequestRecordStatus, UpstreamOutcome};
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    for (id, at, duration, first, output, status) in [
        (39000, 100, 80, 30, 8, RequestRecordStatus::Success),
        (39001, 300, 200, 50, 30, RequestRecordStatus::Success),
        (39002, 400, 700, 100, 30, RequestRecordStatus::Error),
        (39003, 600, 200, 50, 30, RequestRecordStatus::Success),
    ] {
        let value = fixture::input_with_output(id, AccountingMode::WalletAndCost, None, output);
        let mut graph = value.terminal().input().clone();
        graph.artifacts.clear();
        graph.record.received_at = at;
        graph.record.persisted_at = at + duration;
        graph.record.total_duration_ms = duration;
        graph.record.actual_response_mode = ActualResponseMode::Streaming;
        graph.record.status = status;
        graph.record.upstream_outcome = if status == RequestRecordStatus::Success {
            UpstreamOutcome::Succeeded
        } else {
            UpstreamOutcome::Failed
        };
        graph.record.upstream_request_sent_after_ms = Some(10);
        graph.data.first_response_body_after_ms = Some(20);
        graph.data.first_token_after_ms = Some(first);
        graph.data.detail_json.upstream_request_sent_at = Some(at + 10);
        persist(
            &db,
            fixture::rated_input(
                graph,
                fixture::token_observations(&value),
                value.pricing().cloned(),
            ),
        )
        .await;
    }
    let runtime = db.runtime();
    let measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(measurement.clone()));
    let today = StatisticsRepository::personal_facts_today(
        &runtime,
        7,
        StatisticsRange {
            start_ms: 200,
            end_ms: 600,
        },
    )
    .await
    .unwrap();
    assert_eq!(today.requests.total().unwrap(), 2);
    assert_eq!(measurement.snapshot().source_assemblies, 2);
    assert_eq!(measurement.snapshot().statistics_max_billing_bytes, 0);
    let lifetime = StatisticsRepository::personal_facts_lifetime(&runtime, 7, 600)
        .await
        .unwrap();
    assert_eq!(lifetime.requests.total().unwrap(), 3);
    measurement.reset();
    let current = StatisticsRepository::personal_facts_current(&runtime, personal_query(200, 600))
        .await
        .unwrap();
    assert_eq!(
        current.totals.requests.total_count().unwrap(),
        today.requests.total().unwrap()
    );
    assert_eq!(current.totals.usage, today.usage);
    assert_eq!(current.totals.wallet, today.wallet);
    assert_eq!(current.totals.tokens.uncached_input.known_sum, 0);
    assert_eq!(
        current.totals.tokens.uncached_input.known_samples, 2,
        "current loads detailed token leaves, unlike ordinary home summaries"
    );
    assert_eq!(current.trend[0], current.totals);
    assert_eq!(current.quality.total_duration.histogram.snapshot().count, 1);
    assert_eq!(
        current.quality.total_duration.histogram.snapshot().sum_ms,
        200
    );
    assert_eq!(current.quality.ttft.histogram.snapshot().sum_ms, 40);
    assert_eq!(current.quality.output_rate.valid_samples, 1);
    assert_eq!(current.quality.output_rate.output_tokens, 29);
    assert_eq!(current.quality.output_rate.interval_ms, 150);
    assert_eq!(
        measurement.snapshot().source_assemblies,
        2,
        "current never scans lifetime or previous"
    );
    assert_eq!(
        measurement.snapshot().reads,
        4,
        "no model ranking or other period queries"
    );
    measurement.reset();
    let previous =
        StatisticsRepository::personal_facts_previous(&runtime, personal_query(0, 200).scope)
            .await
            .unwrap();
    assert_eq!(previous.requests.total().unwrap(), 1);
    assert_eq!(measurement.snapshot().source_assemblies, 1);
    assert_eq!(measurement.snapshot().statistics_max_billing_bytes, 0);
    for current_scope in [true, false] {
        let mut filtered = personal_query(0, 600);
        filtered.scope.filters.api_key_id = Some(99);
        if current_scope {
            let filtered = StatisticsRepository::personal_facts_current(&runtime, filtered)
                .await
                .unwrap();
            assert_eq!(filtered.totals.requests.total_count().unwrap(), 0);
        } else {
            let filtered = StatisticsRepository::personal_facts_previous(&runtime, filtered.scope)
                .await
                .unwrap();
            assert_eq!(filtered.requests.total().unwrap(), 0);
        }
    }
    let empty = StatisticsRepository::personal_facts_current(&runtime, personal_query(200, 200))
        .await
        .unwrap();
    assert_eq!(empty.totals.requests.total_count().unwrap(), 0);
    assert!(empty.trend.is_empty());
    assert_eq!(empty.quality.total_duration.histogram.snapshot().count, 0);
    assert!(
        StatisticsRepository::personal_facts_previous(
            &runtime,
            personal_query(0, 33 * 86_400_000).scope
        )
        .await
        .is_err()
    );

    db.execute_transactional_fixture_batch("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(8,'home-other','Other',TRUE,0,1,1,'user',NULL,'00000000-0000-4000-8000-000000000002',0);
        INSERT INTO api_key(id,user_id,name,is_enabled,expires_at,revision,revoked_at,created_at,updated_at) VALUES
        (60,7,'expired',TRUE,1000,0,NULL,1,1),(61,7,'soon',TRUE,1100,0,NULL,1,1),(62,7,'later',TRUE,700000000,0,NULL,1,1),(63,7,'disabled',FALSE,1050,0,NULL,1,1),(64,7,'seven-day-boundary',TRUE,604801000,0,NULL,1,1),(65,7,'revoked',FALSE,NULL,0,900,1,900),(66,7,'credential-revoked',TRUE,NULL,0,NULL,1,1),(67,8,'other-owner',TRUE,1001,0,NULL,1,1);
        INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at,revoked_at) VALUES
        (600,60,'home-key-60','masked',1,NULL),(601,61,'home-key-61','masked',1,NULL),(602,62,'home-key-62','masked',1,NULL),(603,63,'home-key-63','masked',1,NULL),(604,64,'home-key-64','masked',1,NULL),(605,65,NULL,'masked',1,900),(606,66,NULL,'masked',1,900),(607,67,'home-key-67','masked',1,NULL);".to_owned()).await.unwrap();
    let keys = UserKeyRepository::summary_for_user(&runtime, 7, 1000)
        .await
        .unwrap();
    assert_eq!(
        (keys.total, keys.active, keys.expiring, keys.next_expires_at),
        (7, 4, 2, Some(1100))
    );
    let other = UserKeyRepository::summary_for_user(&runtime, 8, 1000)
        .await
        .unwrap();
    assert_eq!((other.total, other.active, other.expiring), (1, 1, 1));
    assert!(
        UserKeyRepository::summary_for_user(&runtime, 0, 1000)
            .await
            .is_err()
    );
    assert!(runtime.close_and_drain().await.completed);
}

async fn personal_model_labels(db: TestDatabase) {
    use cyder_database::statistics::{
        StatisticsSelfHistoryOptionsQuery, StatisticsSelfModelsQuery, StatisticsSelfOptionKind,
        StatisticsSelfPage,
    };
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    persist(
        &db,
        fixture::input(35100, AccountingMode::WalletAndCost, None),
    )
    .await;
    db.execute_transactional_fixture_batch(
        "UPDATE model SET current_public_name='Renamed current catalog' WHERE id=10".to_owned(),
    )
    .await
    .unwrap();
    let runtime = db.runtime();
    for grouping in [
        cyder_domain::statistics::self_statistics::SelfStatisticsGrouping::Physical,
        cyder_domain::statistics::self_statistics::SelfStatisticsGrouping::Logical,
    ] {
        let page = StatisticsRepository::personal_facts_models(
            &runtime,
            StatisticsSelfModelsQuery {
                scope: personal_query(0, 1000).scope,
                grouping,
                order: Default::default(),
                page: StatisticsSelfPage::default(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            page.models.items[0].name.as_deref(),
            if grouping
                == cyder_domain::statistics::self_statistics::SelfStatisticsGrouping::Physical
            {
                Some("Native terminal/native-terminal")
            } else {
                None
            }
        );
    }
    for search in [
        "Native terminal/",
        "native-terminal",
        "Renamed current catalog",
    ] {
        let options = StatisticsRepository::personal_facts_history_options(
            &runtime,
            StatisticsSelfHistoryOptionsQuery {
                user_id: 7,
                from_ms: 0,
                to_ms: 1000,
                kind: StatisticsSelfOptionKind::Physical,
                search: search.to_owned(),
                page: StatisticsSelfPage {
                    limit: 1,
                    offset: 0,
                },
            },
        )
        .await
        .unwrap();
        if search == "Renamed current catalog" {
            assert_eq!(options.total, 0);
        } else {
            assert_eq!(options.total, 1);
            assert_eq!(options.items[0].name, "Native terminal/native-terminal");
        }
    }
    assert!(runtime.close_and_drain().await.completed);
}

async fn personal_key_directory(db: TestDatabase) {
    use cyder_database::statistics::{
        StatisticsSelfHistoryOptionsQuery, StatisticsSelfOptionIdentity, StatisticsSelfOptionKind,
        StatisticsSelfPage,
    };
    fixture::seed(&db, AccountingMode::CostOnly, true).await;
    db.execute_transactional_fixture_batch("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(8,'key-options-other','Other',TRUE,0,1,1,'user',NULL,'00000000-0000-4000-8000-000000000002',0);
        INSERT INTO api_key(id,user_id,name,is_enabled,expires_at,revision,revoked_at,created_at,updated_at) VALUES
        (60,7,'Key!%_',TRUE,NULL,0,NULL,1,1),(61,7,'Revoked without requests',FALSE,NULL,0,2,1,2),(62,8,'Other owner',TRUE,NULL,0,NULL,1,1);".to_owned()).await.unwrap();
    let runtime = db.runtime();
    let query = StatisticsSelfHistoryOptionsQuery {
        user_id: 7,
        from_ms: 100,
        to_ms: 101,
        kind: StatisticsSelfOptionKind::ApiKey,
        search: String::new(),
        page: StatisticsSelfPage {
            limit: 1,
            offset: 1,
        },
    };
    let page = StatisticsRepository::personal_facts_history_options(&runtime, query.clone())
        .await
        .unwrap();
    assert_eq!(page.total, 3);
    assert_eq!(
        page.items[0].identity,
        StatisticsSelfOptionIdentity::ApiKey(60)
    );
    let literal = StatisticsRepository::personal_facts_history_options(
        &runtime,
        StatisticsSelfHistoryOptionsQuery {
            search: "!%_".into(),
            page: StatisticsSelfPage::default(),
            ..query.clone()
        },
    )
    .await
    .unwrap();
    assert_eq!(literal.total, 1);
    assert_eq!(literal.items[0].name, "Key!%_");
    let revoked = StatisticsRepository::personal_facts_history_options(
        &runtime,
        StatisticsSelfHistoryOptionsQuery {
            search: "revoked".into(),
            page: StatisticsSelfPage::default(),
            ..query.clone()
        },
    )
    .await
    .unwrap();
    assert_eq!(revoked.total, 1);
    assert_eq!(
        revoked.items[0].identity,
        StatisticsSelfOptionIdentity::ApiKey(61)
    );
    let other = StatisticsRepository::personal_facts_history_options(
        &runtime,
        StatisticsSelfHistoryOptionsQuery {
            user_id: 8,
            ..query
        },
    )
    .await
    .unwrap();
    assert_eq!(other.total, 1);
    assert!(
        other.items.is_empty(),
        "offset still applies within the current User's directory"
    );
    assert!(runtime.close_and_drain().await.completed);
}

async fn personal_ordinary_summaries(db: TestDatabase) {
    use cyder_database::{error::PersistenceError, runtime::DatabaseMeasurement};
    use cyder_domain::{enums::RequestRecordStatus, enums::UpstreamOutcome};
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    db.execute_transactional_fixture_batch("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(8,'summary-other','Other',TRUE,0,1,1,'user',NULL,'00000000-0000-4000-8000-000000000002',0);
        INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(60,8,'other',TRUE,0,1,1);
        INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(600,60,'summary-other-key','masked',1);
        INSERT INTO credit_account VALUES(8,'CNY',0,0,0,0,1);").await.unwrap();
    for (id, at, owner, status) in [
        (39300, 100, 7, RequestRecordStatus::Success),
        (39301, 200, 7, RequestRecordStatus::Success),
        (39302, 300, 7, RequestRecordStatus::Error),
        (39303, 400, 7, RequestRecordStatus::Cancelled),
        (39304, 500, 7, RequestRecordStatus::Success),
        (39305, 250, 8, RequestRecordStatus::Success),
    ] {
        let value = fixture::input_with_output(id, AccountingMode::WalletAndCost, None, 3);
        let mut graph = value.terminal().input().clone();
        graph.artifacts.clear();
        graph.record.received_at = at;
        graph.record.persisted_at = at + graph.record.total_duration_ms;
        graph.record.status = status;
        graph.record.upstream_outcome = if status == RequestRecordStatus::Success {
            UpstreamOutcome::Succeeded
        } else {
            UpstreamOutcome::Failed
        };
        graph.data.detail_json.upstream_request_sent_at = Some(at);
        if owner == 8 {
            graph.record.user_id =
                cyder_domain::request_evidence::v22::FactIdV22::try_new(8).unwrap();
            graph.record.api_key_id =
                cyder_domain::request_evidence::v22::FactIdV22::try_new(60).unwrap();
            graph.record.api_key_credential_id =
                cyder_domain::request_evidence::v22::FactIdV22::try_new(600).unwrap();
        }
        let pricing = if owner == 8 {
            use cyder_domain::{
                cost::rating::v24::FrozenRequestPricingV24, request_evidence::v22::MoneyCurrencyV22,
            };
            let context = value.pricing().unwrap();
            Some(
                FrozenRequestPricingV24::try_new(
                    100,
                    context.primary().clone(),
                    Default::default(),
                    Some(MoneyCurrencyV22::Cny),
                    context.fx(),
                )
                .unwrap(),
            )
        } else {
            value.pricing().cloned()
        };
        persist(
            &db,
            fixture::rated_input(graph, fixture::token_observations(&value), pricing),
        )
        .await;
    }
    let runtime = db.runtime();
    let measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(measurement.clone()));
    let range = StatisticsRange {
        start_ms: 200,
        end_ms: 500,
    };
    let today = StatisticsRepository::personal_facts_today(&runtime, 7, range)
        .await
        .unwrap();
    assert!(today.query_complete);
    assert_eq!(today.range, range);
    assert_eq!(
        (
            today.requests.success,
            today.requests.error,
            today.requests.cancelled
        ),
        (1, 1, 1)
    );
    assert_eq!(today.usage.known_token_lower_bound.known_sum, 9);
    assert_eq!(today.usage.output_tokens.known_sum, 9);
    assert_eq!(today.wallet.known_debit_picos, 30);
    assert_eq!(today.wallet.partial_requests, 3);
    assert_eq!(today.wallet.complete_debit_picos(), None);
    assert_eq!(
        measurement.snapshot().source_assemblies,
        3,
        "today excludes retained history, upper bound and other Users"
    );
    assert_eq!(
        measurement.snapshot().reads,
        4,
        "only currency, range IDs, parent and tool batches, no ranking"
    );
    assert_eq!(measurement.snapshot().statistics_max_billing_bytes, 0);
    measurement.reset();
    let lifetime = StatisticsRepository::personal_facts_lifetime(&runtime, 7, 500)
        .await
        .unwrap();
    assert_eq!(
        lifetime.range,
        StatisticsRange {
            start_ms: 0,
            end_ms: 500
        }
    );
    assert_eq!(lifetime.requests.total().unwrap(), 4);
    assert_eq!(lifetime.wallet.known_debit_picos, 40);
    assert_eq!(lifetime.wallet.partial_requests, 4);
    assert_eq!(measurement.snapshot().source_assemblies, 4);
    assert_eq!(measurement.snapshot().reads, 4);
    assert_eq!(measurement.snapshot().statistics_max_billing_bytes, 0);
    let other = StatisticsRepository::personal_facts_today(&runtime, 8, range)
        .await
        .unwrap();
    assert_eq!(other.requests.total().unwrap(), 1);
    assert_eq!(
        other.wallet.currency,
        Some(cyder_domain::credit::AccountCurrency::Cny)
    );
    assert_eq!(other.wallet.known_debit_picos, 70);
    let empty = StatisticsRepository::personal_facts_today(
        &runtime,
        7,
        StatisticsRange {
            start_ms: 200,
            end_ms: 200,
        },
    )
    .await
    .unwrap();
    assert_eq!(empty.requests.total().unwrap(), 0);
    assert_eq!(empty.wallet.complete_debit_picos(), Some(0));
    for invalid in [
        StatisticsRange {
            start_ms: -1,
            end_ms: 500,
        },
        StatisticsRange {
            start_ms: 500,
            end_ms: 200,
        },
        StatisticsRange {
            start_ms: 0,
            end_ms: 33 * 86_400_000,
        },
    ] {
        assert!(
            StatisticsRepository::personal_facts_today(&runtime, 7, invalid)
                .await
                .is_err()
        );
    }
    assert!(
        StatisticsRepository::personal_facts_lifetime(&runtime, 0, 500)
            .await
            .is_err()
    );
    assert!(
        StatisticsRepository::personal_facts_lifetime(&runtime, 7, -1)
            .await
            .is_err()
    );

    let postgres = db.database_url().starts_with("postgres");
    let (drop_data, restore_data, drop_ledger, restore_ledger) = if postgres {
        (
            "DROP TRIGGER trg_v24_request_record_data_immutable ON request_record_data",
            "CREATE TRIGGER trg_v24_request_record_data_immutable BEFORE UPDATE OR DELETE ON request_record_data FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation()",
            "DROP TRIGGER trg_phase2_credit_transaction_immutable ON credit_transaction",
            "CREATE TRIGGER trg_phase2_credit_transaction_immutable BEFORE UPDATE OR DELETE ON credit_transaction FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation()",
        )
    } else {
        (
            "DROP TRIGGER trg_v24_request_record_data_immutable_update",
            "CREATE TRIGGER trg_v24_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END",
            "DROP TRIGGER trg_phase2_credit_transaction_immutable_update",
            "CREATE TRIGGER trg_phase2_credit_transaction_immutable_update BEFORE UPDATE ON credit_transaction BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END",
        )
    };
    db.execute_transactional_fixture_batch(format!("{drop_data}; UPDATE request_record_data SET billing_json='{{\"pricing_at\":100,\"pricing_at\":100}}'; {restore_data};")).await.unwrap();
    assert_eq!(
        StatisticsRepository::personal_facts_today(&runtime, 7, range)
            .await
            .unwrap(),
        today
    );
    assert_eq!(
        StatisticsRepository::personal_facts_lifetime(&runtime, 7, 500)
            .await
            .unwrap(),
        lifetime
    );
    assert_eq!(
        StatisticsRepository::personal_facts_previous(&runtime, personal_query(200, 500).scope)
            .await
            .unwrap(),
        today
    );
    let current = StatisticsRepository::personal_facts_current(&runtime, personal_query(200, 500))
        .await
        .unwrap();
    assert_eq!(
        current.totals.requests.total_count().unwrap(),
        today.requests.total().unwrap()
    );
    assert_eq!(
        current.totals.wallet, today.wallet,
        "current also ignores unrelated saved JSON"
    );
    assert_eq!(measurement.snapshot().request_json_read_statements, 0);
    db.execute_transactional_fixture_batch(format!("{drop_ledger}; UPDATE credit_transaction SET amount_picos=-11 WHERE request_record_id=39300; {restore_ledger};")).await.unwrap();
    assert_eq!(
        StatisticsRepository::personal_facts_today(&runtime, 7, range)
            .await
            .unwrap(),
        today,
        "today does not even validate out-of-range history"
    );
    assert!(
        matches!(
            StatisticsRepository::personal_facts_lifetime(&runtime, 7, 500).await,
            Err(PersistenceError::DatabaseFatal(_))
        ),
        "lifetime retains actual debit integrity validation"
    );
    assert!(runtime.close_and_drain().await.completed);
}

async fn personal_wide_wallet_and_coverage(db: TestDatabase) {
    use cyder_domain::{
        cost::{
            rate_card::{ChargeTrigger, v2::PriceSelectorV2, v5::*},
            rating::{v22::*, v24::FrozenRequestPricingV24},
        },
        fx::FxRatio,
        model::BillingScene,
        request_evidence::v22::*,
    };
    let payload = ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV5 {
                        selector: PriceSelectorV2::RequestCount,
                        unit_price: UnitPriceV5::Flat {
                            amount_picos: i64::MAX,
                        },
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    fixture::seed_with_pricing(&db, AccountingMode::WalletAndCost, true, payload.clone()).await;
    let id = |value| FactIdV22::try_new(value).unwrap();
    let context = FrozenRequestPricingV24::try_new(
        100,
        FrozenOwnerPricingV22::try_new(OwnerPricingDraftV22 {
            model_version_id: id(11),
            billing_profile_version_id: id(31),
            scene: BillingScene::Conversation,
            mode: AccountingMode::WalletAndCost,
            card: Some(
                FrozenRateCardV5::try_new(id(101), MoneyCurrencyV22::Usd, payload, 1, None, 100)
                    .unwrap(),
            ),
            adjustment: None,
            token_contract: TokenPriceContractV22::WireTotals,
            image_namespaces: ImageSpecNamespacesV22::default(),
            dispatch_issues: vec![],
        })
        .unwrap(),
        Default::default(),
        Some(MoneyCurrencyV22::Usd),
        FrozenRequestFxV22::try_new(id(500), FxRatio::try_new(7, 1).unwrap(), 1).unwrap(),
    )
    .unwrap();
    for record in [39400, 39401] {
        // Each persisted balance is i64; replenish between debits so only the aggregate crosses i64.
        db.execute_batch(format!("UPDATE credit_account SET available_amount_picos={},consumed_amount_picos=0 WHERE user_id=7", i64::MAX)).await.unwrap();
        let value = fixture::input(record, AccountingMode::WalletAndCost, None);
        persist(
            &db,
            fixture::rated_input(
                value.terminal().input().clone(),
                fixture::token_observations(&value),
                Some(context.clone()),
            ),
        )
        .await;
    }
    let runtime = db.runtime();
    let range = StatisticsRange {
        start_ms: 0,
        end_ms: 1000,
    };
    for summary in [
        StatisticsRepository::personal_facts_today(&runtime, 7, range)
            .await
            .unwrap(),
        StatisticsRepository::personal_facts_lifetime(&runtime, 7, 1000)
            .await
            .unwrap(),
        StatisticsRepository::personal_facts_previous(&runtime, personal_query(0, 1000).scope)
            .await
            .unwrap(),
    ] {
        assert_eq!(
            summary.wallet.complete_debit_picos(),
            Some(2 * i128::from(i64::MAX))
        );
        assert_eq!(summary.wallet.known_requests, 2);
    }
    let current = StatisticsRepository::personal_facts_current(&runtime, personal_query(0, 1000))
        .await
        .unwrap();
    assert_eq!(
        current.totals.wallet.complete_debit_picos(),
        Some(2 * i128::from(i64::MAX))
    );
    assert_eq!(current.trend[0], current.totals);
    // A saved zero with incomplete settlement remains a known lower bound.
    let missing = fixture::input(39402, AccountingMode::WalletAndCost, None);
    let unpriced = FrozenRequestPricingV24::try_new(
        100,
        FrozenOwnerPricingV22::try_new(OwnerPricingDraftV22 {
            model_version_id: id(11),
            billing_profile_version_id: id(31),
            scene: BillingScene::Conversation,
            mode: AccountingMode::WalletAndCost,
            card: None,
            adjustment: None,
            token_contract: TokenPriceContractV22::WireTotals,
            image_namespaces: ImageSpecNamespacesV22::default(),
            dispatch_issues: vec![],
        })
        .unwrap(),
        Default::default(),
        Some(MoneyCurrencyV22::Usd),
        context.fx(),
    )
    .unwrap();
    persist(
        &db,
        fixture::rated_input(
            missing.terminal().input().clone(),
            fixture::token_observations(&missing),
            Some(unpriced),
        ),
    )
    .await;
    // An accounting policy with no wallet debit is a complete, known zero.
    db.execute_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(32,30,10,'COST_ONLY',100,1)").await.unwrap();
    let mut no_debit = context.primary().draft().clone();
    no_debit.billing_profile_version_id = id(32);
    no_debit.mode = AccountingMode::CostOnly;
    let no_debit = FrozenRequestPricingV24::try_new(
        100,
        FrozenOwnerPricingV22::try_new(no_debit).unwrap(),
        Default::default(),
        None,
        context.fx(),
    )
    .unwrap();
    let value = fixture::input(39403, AccountingMode::CostOnly, None);
    persist(
        &db,
        fixture::rated_input(
            value.terminal().input().clone(),
            fixture::token_observations(&value),
            Some(no_debit),
        ),
    )
    .await;
    for summary in [
        StatisticsRepository::personal_facts_today(&runtime, 7, range)
            .await
            .unwrap(),
        StatisticsRepository::personal_facts_lifetime(&runtime, 7, 1000)
            .await
            .unwrap(),
    ] {
        assert_eq!(summary.requests.total().unwrap(), 4);
        assert_eq!(summary.wallet.known_debit_picos, 2 * i128::from(i64::MAX));
        assert_eq!(summary.wallet.known_requests, 4);
        assert_eq!(summary.wallet.partial_requests, 1);
        assert_eq!(summary.wallet.complete_debit_picos(), None);
        assert_eq!(summary.usage.known_token_lower_bound.known_sum, 0);
    }
    assert!(runtime.close_and_drain().await.completed);
}

async fn personal_current_snapshot(db: TestDatabase) {
    use cyder_database::{runtime::DatabaseMeasurement, statistics::facts::FactReadBarrier};
    use cyder_domain::statistics::self_statistics::SelfStatisticsModelFilter;
    use std::time::Duration;
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    persist(&db, fixture::input_with_tool(39500)).await;
    persist(
        &db,
        fixture::input(39501, AccountingMode::WalletAndCost, None),
    )
    .await;
    let runtime = db.runtime();
    let measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(measurement.clone()));
    let mut query = personal_query(0, 1000);
    query.buckets = vec![
        StatisticsBucketRange {
            start_ms: 0,
            end_ms: 100,
        },
        StatisticsBucketRange {
            start_ms: 100,
            end_ms: 1000,
        },
    ];
    query.scope.filters.model = Some(SelfStatisticsModelFilter::Physical { id: 10 });
    query.scope.filters.api_key_id = Some(50);
    query.scope.filters.operation = Some(cyder_domain::enums::RequestOperation::Conversation);
    let barrier = FactReadBarrier::default();
    let read_runtime = runtime.clone();
    let read_query = query.clone();
    let read_barrier = barrier.clone();
    let mut read = tokio::spawn(async move {
        StatisticsRepository::personal_facts_current_with_test_barrier(
            &read_runtime,
            read_query,
            read_barrier,
        )
        .await
    });
    tokio::select! {
        entered = tokio::time::timeout(Duration::from_secs(10), barrier.entered()) => entered.unwrap(),
        result = &mut read => panic!("current ended before read snapshot barrier: {result:?}"),
    }
    runtime.set_test_measurement(None);
    persist(
        &db,
        fixture::input(39502, AccountingMode::WalletAndCost, None),
    )
    .await;
    runtime.set_test_measurement(Some(measurement.clone()));
    barrier.release();
    let current = read.await.unwrap().unwrap();
    assert_eq!(
        current.totals.requests.total_count().unwrap(),
        2,
        "a tool contributes usage, never another request"
    );
    assert_eq!(current.totals.wallet.known_debit_picos, 21);
    assert_eq!(current.quality.total_duration.histogram.snapshot().count, 2);
    assert_eq!(current.trend[0].requests.total_count().unwrap(), 0);
    assert_eq!(
        current.trend[1], current.totals,
        "summary, detail and trend remain on the pre-commit snapshot"
    );
    assert_eq!(measurement.snapshot().source_assemblies, 2);
    assert_eq!(
        measurement.snapshot().reads,
        4,
        "one currency read and one ID/parent/tool batch"
    );
    measurement.reset();
    let previous = StatisticsRepository::personal_facts_previous(&runtime, query.scope.clone())
        .await
        .unwrap();
    assert_eq!(
        previous.requests.total().unwrap(),
        3,
        "independent blocks can see a late commit with the same range"
    );
    assert_eq!(previous.wallet.known_debit_picos, 31);
    assert_eq!(measurement.snapshot().statistics_max_billing_bytes, 0);
    for filter in [
        Some(SelfStatisticsModelFilter::Physical { id: 99 }),
        Some(SelfStatisticsModelFilter::Logical { id: 99 }),
    ] {
        let mut filtered = query.clone();
        filtered.scope.filters.model = filter;
        assert_eq!(
            StatisticsRepository::personal_facts_current(&runtime, filtered.clone())
                .await
                .unwrap()
                .totals
                .requests
                .total_count()
                .unwrap(),
            0
        );
        assert_eq!(
            StatisticsRepository::personal_facts_previous(&runtime, filtered.scope)
                .await
                .unwrap()
                .requests
                .total()
                .unwrap(),
            0
        );
    }
    let mut invalid = query;
    invalid.buckets[1].start_ms = 101;
    assert!(
        StatisticsRepository::personal_facts_current(&runtime, invalid)
            .await
            .is_err()
    );
    assert!(runtime.close_and_drain().await.completed);
}

async fn personal_partial_token_lower_bounds(db: TestDatabase) {
    use cyder_domain::{
        model::BillingScene,
        request_evidence::v22::UsageStatusV22,
        statistics::self_statistics::*,
        usage::{v2::*, v24::*},
    };
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    let value = fixture::input(39900, AccountingMode::WalletAndCost, None);
    let mut component = UsageComponentObservation::new_all_modality_token_totals(
        UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            1,
            10,
            11,
            "native-terminal",
            "upstream",
        )
        .unwrap(),
        UsageProducerProfileV2::OpenAiConversation,
    )
    .unwrap();
    component
        .observe_quantity(
            UsageQuantityKey {
                modality: UsageModality::All,
                ..TOKEN_OUTPUT_STANDARD
            },
            5,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
    component.observe_terminal();
    let mut observation = RequestUsageObservation::default();
    observation.add_component(component).unwrap();
    let usage = normalize_request_usage_v24(&observation.freeze(UsageFactFinality::Final).unwrap())
        .unwrap();
    let partial = fixture::rated_input(
        value.terminal().input().clone(),
        usage,
        value.pricing().cloned(),
    );
    assert_eq!(
        partial
            .terminal()
            .input()
            .data
            .primary_usage_flags
            .request_status(),
        Some(UsageStatusV22::FinalPartial)
    );
    assert_eq!(
        partial
            .terminal()
            .input()
            .data
            .primary_token_lower_bound
            .get(),
        5
    );
    persist(&db, partial).await;
    persist(
        &db,
        fixture::input(39901, AccountingMode::WalletAndCost, None),
    )
    .await;
    let runtime = db.runtime();
    for summary in [
        StatisticsRepository::personal_facts_today(
            &runtime,
            7,
            StatisticsRange {
                start_ms: 0,
                end_ms: 1000,
            },
        )
        .await
        .unwrap(),
        StatisticsRepository::personal_facts_lifetime(&runtime, 7, 1000)
            .await
            .unwrap(),
        StatisticsRepository::personal_facts_previous(&runtime, personal_query(0, 1000).scope)
            .await
            .unwrap(),
    ] {
        assert_eq!(summary.usage.known_token_lower_bound.known_sum, 5);
        assert_eq!(
            summary.usage.known_token_lower_bound.unknown_samples, 0,
            "a known lower bound alone cannot prove completeness"
        );
        assert_eq!(summary.token_partial_requests, 1);
    }
    let current = StatisticsRepository::personal_facts_current(&runtime, personal_query(0, 1000))
        .await
        .unwrap();
    assert_eq!(current.totals.token_partial_requests, 1);
    assert_eq!(current.trend[0].token_partial_requests, 1);
    let models = StatisticsRepository::personal_facts_models(
        &runtime,
        cyder_database::statistics::StatisticsSelfModelsQuery {
            scope: personal_query(0, 1000).scope,
            grouping: SelfStatisticsGrouping::Physical,
            order: SelfStatisticsModelOrder::TotalTokens,
            page: Default::default(),
        },
    )
    .await
    .unwrap();
    assert_eq!(models.models.items[0].totals.token_partial_requests, 1);
    assert!(runtime.close_and_drain().await.completed);
}

async fn fresh_pg() -> TestDatabase {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    pg::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
    TestDatabase::new_postgres(&url).await
}
macro_rules! paired {
    ($sq:ident,$pg:ident,$case:ident) => {
        #[tokio::test]
        async fn $sq() {
            $case(TestDatabase::new_sqlite_default(concat!(stringify!($sq), ".sqlite")).await)
                .await;
        }
        #[tokio::test]
        #[ignore = "requires owned phase2 PostgreSQL17 fixture"]
        async fn $pg() {
            $case(fresh_pg().await).await;
        }
    };
}
paired!(
    sqlite_owner_usd_shares_and_tool_request_counts,
    postgres17_owner_usd_shares_and_tool_request_counts,
    owner_shares
);
paired!(
    sqlite_exact_output_totals_and_rank_cross_i64,
    postgres17_exact_output_totals_and_rank_cross_i64,
    wide_output
);

paired!(
    sqlite_rates_use_success_sums_and_cache_uses_paired_all_status_samples,
    postgres17_rates_use_success_sums_and_cache_uses_paired_all_status_samples,
    rates_and_cache
);
paired!(
    sqlite_money_totals_and_rank_cross_i64,
    postgres17_money_totals_and_rank_cross_i64,
    wide_money
);

paired!(
    sqlite_owner_filters_options_pagination_and_frozen_model_labels,
    postgres17_owner_filters_options_pagination_and_frozen_model_labels,
    filters_and_options
);
paired!(
    sqlite_one_snapshot_survives_concurrent_native_commit,
    postgres17_one_snapshot_survives_concurrent_native_commit,
    concurrent_snapshot
);
paired!(
    sqlite_combined_personal_and_management_pages,
    postgres17_combined_personal_and_management_pages,
    combined_personal_pages
);
paired!(
    sqlite_billing_byte_pages_keep_every_request,
    postgres17_billing_byte_pages_keep_every_request,
    byte_bounded_pages
);
paired!(
    sqlite_keyset_order_survives_unordered_batch_reads,
    postgres17_keyset_order_survives_unordered_batch_reads,
    keyset_order
);
paired!(
    sqlite_overview_counts_current_resources_and_enabled_users,
    postgres17_overview_counts_current_resources_and_enabled_users,
    resource_counts
);

paired!(
    sqlite_personal_home_additions,
    postgres17_personal_home_additions,
    personal_home_additions
);
paired!(
    sqlite_personal_model_labels_include_provider_and_frozen_model,
    postgres17_personal_model_labels_include_provider_and_frozen_model,
    personal_model_labels
);

paired!(
    sqlite_personal_key_directory_ignores_fact_range,
    postgres17_personal_key_directory_ignores_fact_range,
    personal_key_directory
);
paired!(
    sqlite_personal_today_and_lifetime_are_independent_ordinary_reads,
    postgres17_personal_today_and_lifetime_are_independent_ordinary_reads,
    personal_ordinary_summaries
);
paired!(
    sqlite_personal_summaries_preserve_wide_wallet_and_coverage,
    postgres17_personal_summaries_preserve_wide_wallet_and_coverage,
    personal_wide_wallet_and_coverage
);
paired!(
    sqlite_personal_current_single_snapshot_and_previous_independence,
    postgres17_personal_current_single_snapshot_and_previous_independence,
    personal_current_snapshot
);
paired!(
    sqlite_personal_model_ranks_pages_and_integrity,
    postgres17_personal_model_ranks_pages_and_integrity,
    model_rankings
);
paired!(
    sqlite_personal_model_ranks_cross_i64_exactly,
    postgres17_personal_model_ranks_cross_i64_exactly,
    model_wide_rankings
);
paired!(
    sqlite_personal_model_ranks_use_wallet_original_currency,
    postgres17_personal_model_ranks_use_wallet_original_currency,
    wallet_currency_rankings
);
paired!(
    sqlite_personal_partial_token_lower_bounds_keep_coverage,
    postgres17_personal_partial_token_lower_bounds_keep_coverage,
    personal_partial_token_lower_bounds
);
