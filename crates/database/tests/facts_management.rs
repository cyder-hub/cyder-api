#[path = "fixtures/operations_statistics/mod.rs"]
mod fixture;
use cyder_database::{
    TestDatabase,
    catalog_v2::CatalogV2Repository,
    source27_statistics::{
        StatisticsOperationsOrder, StatisticsOperationsPage, StatisticsOperationsQuery,
        StatisticsRepository, facts::*,
    },
    terminal_v20::TerminalStoreV20,
};
use cyder_domain::statistics::{
    StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan, operations::*,
};
use fixture::baseline::accounting::snapshot::rows;
use std::collections::BTreeMap;
const DERIVED: &[&str] = &[
    "metric_request_rollup_minute",
    "metric_usage_rollup_minute",
    "metric_http_status_rollup_minute",
    "metric_ingested_request_record",
    "cost_analysis_component_projection",
    "cost_analysis_request_projection",
    "cost_analysis_projection_state",
    "statistics_request_minute",
    "statistics_request_day",
    "statistics_usage_minute",
    "statistics_usage_day",
    "statistics_money_minute",
    "statistics_money_day",
    "statistics_self_minute",
    "statistics_self_day",
    "statistics_lifetime",
    "statistics_operations_request",
    "statistics_operations_usage",
    "statistics_operations_quantity",
    "statistics_operations_quality",
    "statistics_operations_histogram",
    "statistics_operations_money",
    "statistics_operations_money_state",
    "statistics_operations_key",
    "statistics_ingest_state",
    "statistics_rebuild_state",
    "cost_usd_backfill_run",
];
const PG_NAME: &str = "cyder_facts_management_test";

async fn large_tokens(
    db: &TestDatabase,
    sources: &[cyder_database::terminal_v18::TerminalRequestInputV18],
) {
    use cyder_domain::{
        cost::rating::v6::rate_cost_fact_v6,
        credit::{
            AccountCurrency,
            settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
        },
        request_evidence::v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
        usage::v2::*,
    };
    let source = sources.iter().find(|s| s.record_id == 1004).unwrap();
    let profile = cyder_database::catalog_v2::accounting_historical::SourceAccountingRepository::get_accounting_profile(db, 42)
        .await
        .unwrap();
    for id in [4600, 4601] {
        let mut graph = fixture::transition::v19::input(source, &profile, id);
        let original = &graph.envelope;
        let identity = original.usage_fact().components()[0].identity().clone();
        let mut component =
            UsageComponentObservation::new(identity, UsageProducerProfileV2::OpenAiConversation)
                .unwrap();
        for (key, amount) in [
            (TOKEN_INPUT_STANDARD, 10),
            (TOKEN_OUTPUT_STANDARD, i64::MAX as u64 - 10),
        ] {
            component
                .observe_quantity(
                    key,
                    amount,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .unwrap();
        }
        component.observe_terminal();
        let mut observation = RequestUsageObservation::default();
        observation.add_component(component).unwrap();
        let usage = observation.freeze(UsageFactFinality::Final).unwrap();
        let rating = original.rating_context().unwrap().clone();
        let cost = rate_cost_fact_v6(&usage, &rating).unwrap();
        let credit = TerminalCreditSettlementDraftV3::from_cost_fact(
            &cost,
            &rating,
            Some(CreditSettlementAccountV3 {
                api_key_id: 50,
                credit_account_id: 70,
                account_currency: AccountCurrency::Usd,
            }),
        )
        .unwrap();
        graph.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
            request_record: original.request_record().clone(),
            usage_fact: usage,
            rating_context: Some(rating),
            cost_fact: Some(cost),
            terminal_credit: credit,
            diagnostics: vec![],
            artifact_initial_manifests: vec![],
        })
        .unwrap();
        TerminalStoreV20::persist(db, fixture::native(graph, db))
            .await
            .unwrap();
    }
}
fn value(t: &FactTotals, order: StatisticsOperationsOrder, metric: OperationsMoneyMetric) -> u128 {
    match order {
        StatisticsOperationsOrder::Requests => u128::from(t.totals.requests.total().unwrap()),
        StatisticsOperationsOrder::OutputTokens => t.totals.tokens.output.known_sum,
        StatisticsOperationsOrder::Money => u128::try_from(match metric {
            OperationsMoneyMetric::Valuation => t.totals.valuation.known_usd_picos,
            OperationsMoneyMetric::Cost => t.totals.cost.known_usd_picos,
            OperationsMoneyMetric::WalletDebit => t.wallet_usd.as_ref().unwrap().known_usd_picos,
        })
        .unwrap(),
    }
}
fn range_for_legacy() -> StatisticsRange {
    StatisticsRange {
        start_ms: 1_790_128_799_000,
        end_ms: 1_790_137_000_000,
    }
}
async fn legacy(db: &TestDatabase, range: StatisticsRange) {
    let snapshot =
        StatisticsRepository::management_facts_dashboard(db, range.start_ms, range.end_ms)
            .await
            .unwrap();
    assert_eq!(snapshot.today.request_count, 8);
    assert_eq!(
        snapshot.today,
        StatisticsRepository::management_facts_requests(db, range.start_ms, range.end_ms)
            .await
            .unwrap()
    );
    assert_eq!(
        snapshot.provider_runtime,
        StatisticsRepository::management_facts_providers(db, range.start_ms, range.end_ms)
            .await
            .unwrap()
    );
    assert_eq!(
        snapshot.overview,
        StatisticsRepository::management_facts_overview(db)
            .await
            .unwrap()
    );
    assert_eq!(
        snapshot
            .provider_runtime
            .iter()
            .map(|v| v.request_count)
            .sum::<i64>(),
        8
    );
    let actual = StatisticsRepository::management_facts_usage(db, 0, range.end_ms)
        .await
        .unwrap();
    // Independent finite raw-row oracle. No integer SUM, rollup, domain
    // aggregation or current catalog label is used to obtain expected values.
    let sql = format!(
        "SELECT CAST(r.record_id AS TEXT)||'|'||q.measure||'|'||q.direction||'|'||q.modality||'|'||q.cache_kind||'|'||q.purpose||'|'||q.observation_scope||'|'||q.availability||'|'||COALESCE(CAST(q.quantity AS TEXT),'')||'|'||u.completeness||'|'||u.finality AS value FROM request_record r JOIN request_usage_fact u ON u.request_record_id=r.record_id JOIN request_usage_quantity q ON q.request_record_id=r.record_id WHERE r.received_at<{} ORDER BY r.record_id,q.component_ordinal,q.quantity_ordinal",
        range.end_ms
    );
    let mut expected = BTreeMap::<
        String,
        (
            u128,
            u64,
            u64,
            std::collections::BTreeSet<String>,
            std::collections::BTreeSet<String>,
        ),
    >::new();
    for row in rows(db, &sql) {
        let v = row.split('|').collect::<Vec<_>>();
        let key = v[1..7].join("|");
        let entry = expected.entry(key).or_default();
        match v[7] {
            "KNOWN" => {
                entry.0 += v[8].parse::<u128>().unwrap();
                entry.1 += 1;
            }
            "UNKNOWN" => entry.2 += 1,
            "NOT_APPLICABLE" => {}
            _ => panic!("invalid oracle"),
        }
        if v[9] == "PARTIAL" {
            entry.3.insert(v[0].into());
        }
        if v[10] == "NON_FINAL" {
            entry.4.insert(v[0].into());
        }
    }
    assert_eq!(actual.len(), expected.len());
    assert!(
        actual
            .iter()
            .any(|r| r.known_quantity_sum.parse::<u128>().unwrap() > i64::MAX as u128)
    );
    for item in actual {
        let key = [
            item.measure,
            item.direction,
            item.modality,
            item.cache_kind,
            item.purpose,
            item.accounting_scope,
        ]
        .join("|");
        let v = &expected[&key];
        assert_eq!(
            (
                item.known_quantity_sum.parse::<u128>().unwrap(),
                item.known_count,
                item.unknown_count,
                item.partial_fact_count,
                item.non_final_fact_count
            ),
            (v.0, v.1, v.2, v.3.len() as u64, v.4.len() as u64)
        );
    }
    assert_eq!(
        StatisticsRepository::management_facts_requests(db, 1, 1)
            .await
            .unwrap()
            .request_count,
        0
    );
    assert!(
        StatisticsRepository::management_facts_requests(db, -1, 1)
            .await
            .is_err()
    );
    assert!(
        StatisticsRepository::management_facts_providers(db, 2, 1)
            .await
            .is_err()
    );
}

async fn concurrent_snapshot(
    db: &TestDatabase,
    sources: &[cyder_database::terminal_v18::TerminalRequestInputV18],
) {
    let range = range_for_legacy();
    let selection = OperationsSelection {
        view: OperationsView::Request,
        grouping: OperationsGrouping::Physical,
        money_metric: OperationsMoneyMetric::Valuation,
        filters: OperationsFilters::default(),
    };
    let query = StatisticsOperationsQuery {
        plan: OperationsComparisonPlan::for_custom(
            range,
            StatisticsTimezone::parse("UTC").unwrap(),
            range.end_ms,
            selection,
        )
        .unwrap(),
        page: StatisticsOperationsPage {
            offset: 0,
            limit: 100,
        },
        order: StatisticsOperationsOrder::OutputTokens,
    };
    let expected = StatisticsRepository::operations_facts_snapshot(db, query.clone())
        .await
        .unwrap();
    let barrier = FactReadBarrier::default();
    let read_database = db.runtime();
    let read_query = query.clone();
    let read_barrier = barrier.clone();
    let read = tokio::spawn(async move {
        StatisticsRepository::operations_facts_snapshot_with_test_barrier(
            &read_database,
            read_query,
            read_barrier,
        )
        .await
        .unwrap()
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), barrier.entered())
        .await
        .unwrap();
    let source = sources.iter().find(|s| s.record_id == 1004).unwrap();
    let profile = cyder_database::catalog_v2::accounting_historical::SourceAccountingRepository::get_accounting_profile(db, 42)
        .await
        .unwrap();
    let graph = fixture::transition::v19::input(source, &profile, 4602);
    TerminalStoreV20::persist(db, fixture::native(graph, db))
        .await
        .unwrap();
    barrier.release();
    assert_eq!(
        read.await.unwrap(),
        expected,
        "current, prior, trends, rank, page, labels, lifetime and resources share one fact snapshot"
    );
    let fresh = StatisticsRepository::operations_facts_snapshot(db, query)
        .await
        .unwrap();
    assert_eq!(fresh.current.totals.totals.requests.total().unwrap(), 9);
    assert_eq!(fresh.lifetime.request_count, 10);
}

async fn filter_matrix(db: &TestDatabase) {
    let range = range_for_legacy();
    let base = OperationsSelection {
        view: OperationsView::Request,
        grouping: OperationsGrouping::Physical,
        money_metric: OperationsMoneyMetric::Valuation,
        filters: OperationsFilters::default(),
    };
    // Only this finite nine-root fixture resides in the independent domain
    // oracle; production accumulators retain at most the selected page.
    let sources = StatisticsFacts::fold(
        db,
        FactReadPlan::lifetime(base).unwrap(),
        Vec::new(),
        |rows, source| {
            rows.push(source);
            Ok(())
        },
    )
    .await
    .unwrap();
    assert_eq!(sources.len(), 9);
    let mut filters = vec![
        OperationsFilters::default(),
        OperationsFilters {
            api_key_id: Some(i64::MAX),
            ..Default::default()
        },
    ];
    for source in &sources {
        let d = source.request.dimensions();
        let p = source.request.primary();
        filters.push(OperationsFilters {
            user_id: d.user.as_ref().map(|v| v.id),
            api_key_id: d.api_key.as_ref().map(|v| v.id),
            physical_model_id: p.and_then(|p| p.identity().model.as_ref().map(|v| v.id)),
            primary_model_id: p.and_then(|p| p.identity().model.as_ref().map(|v| v.id)),
            logical_model_id: d.logical_model.as_ref().map(|v| v.id),
            provider_id: p.and_then(|p| p.identity().provider.as_ref().map(|v| v.id)),
            channel_api: p.and_then(|p| p.identity().channel_api),
            protocol: Some(d.protocol),
            operation: Some(d.operation),
            status: Some(d.status),
            response_mode: d.response_mode,
            source: Some(d.source),
            failure_category: d.failure_category,
        });
        for component in source.request.components() {
            filters.push(OperationsFilters {
                physical_model_id: component.identity().model.as_ref().map(|v| v.id),
                provider_id: component.identity().provider.as_ref().map(|v| v.id),
                ..Default::default()
            });
        }
    }
    for view in [OperationsView::Request, OperationsView::Component] {
        for filters in &filters {
            let selection = OperationsSelection {
                view,
                filters: *filters,
                ..base
            };
            let plan = OperationsComparisonPlan::for_custom(
                range,
                StatisticsTimezone::parse("America/New_York").unwrap(),
                range.end_ms,
                selection,
            )
            .unwrap();
            let expected = fixture::oracle::range_oracle(&sources, selection, range);
            let previous =
                fixture::oracle::range_oracle(&sources, selection, plan.previous.unwrap());
            let actual = StatisticsRepository::operations_facts_snapshot(
                db,
                StatisticsOperationsQuery {
                    plan: plan.clone(),
                    page: StatisticsOperationsPage {
                        limit: 100,
                        offset: 0,
                    },
                    order: StatisticsOperationsOrder::Requests,
                },
            )
            .await
            .unwrap();
            assert_eq!(actual.current.totals, expected, "{view:?}/{filters:?}");
            assert_eq!(actual.previous.unwrap().totals, previous);
            let mut trend = FactTotals::empty(view);
            for bucket in &actual.current.trend {
                trend.merge(bucket).unwrap();
            }
            assert_eq!(trend, expected);
        }
    }
}

async fn ranking_matrix(db: &TestDatabase) {
    let (_, sources) = fixture::install_21(db).await;
    fixture::start(db).unwrap();
    db.refresh_statistics_schema_boundary();
    large_tokens(db, &sources).await;
    let before = fixture::login::source_graph(db);
    for table in DERIVED {
        assert!(
            !before.contains_key(*table),
            "retired table remains: {table}"
        );
    }
    legacy(db, range_for_legacy()).await;
    filter_matrix(db).await;
    let range = StatisticsRange {
        start_ms: 1_790_128_799_000,
        end_ms: 1_790_137_000_000,
    };
    for view in [OperationsView::Request, OperationsView::Component] {
        for grouping in [OperationsGrouping::Physical, OperationsGrouping::Logical] {
            for metric in [
                OperationsMoneyMetric::Valuation,
                OperationsMoneyMetric::Cost,
                OperationsMoneyMetric::WalletDebit,
            ] {
                if view == OperationsView::Component && metric == OperationsMoneyMetric::WalletDebit
                {
                    continue;
                }
                let selection = OperationsSelection {
                    view,
                    grouping,
                    money_metric: metric,
                    filters: OperationsFilters::default(),
                };
                // Pure per-request domain contributions provide the independent
                // rank oracle over this finite fixture, never stored rollups.
                let groups = StatisticsFacts::fold(
                    db,
                    FactReadPlan::ranges(selection, vec![range]).unwrap(),
                    BTreeMap::<OperationsGroup, FactTotals>::new(),
                    move |groups, source| {
                        for (group, cell) in source.contribution(selection)?.groups {
                            groups
                                .entry(group)
                                .or_insert_with(|| FactTotals::empty(view))
                                .merge(&FactTotals::from_cell(&cell, &source, selection))?;
                        }
                        Ok(())
                    },
                )
                .await
                .unwrap();
                for order in [
                    StatisticsOperationsOrder::Requests,
                    StatisticsOperationsOrder::OutputTokens,
                    StatisticsOperationsOrder::Money,
                ] {
                    let mut expected = groups.iter().collect::<Vec<_>>();
                    expected.sort_by(|(ga, a), (gb, b)| {
                        value(b, order, metric)
                            .cmp(&value(a, order, metric))
                            .then_with(|| ga.cmp(gb))
                    });
                    let expected = expected.into_iter().map(|(g, _)| *g).collect::<Vec<_>>();
                    let plan = OperationsComparisonPlan::for_custom(
                        range,
                        StatisticsTimezone::parse("UTC").unwrap(),
                        range.end_ms,
                        selection,
                    )
                    .unwrap();
                    let snapshot_query = StatisticsOperationsQuery {
                        plan: plan.clone(),
                        page: StatisticsOperationsPage {
                            offset: 0,
                            limit: 2,
                        },
                        order,
                    };
                    let snapshot =
                        StatisticsRepository::operations_facts_snapshot(db, snapshot_query)
                            .await
                            .unwrap();
                    assert_eq!(
                        snapshot
                            .models
                            .items
                            .iter()
                            .map(|r| r.group)
                            .collect::<Vec<_>>(),
                        expected.iter().take(2).copied().collect::<Vec<_>>()
                    );
                    assert_eq!(snapshot.current.totals.totals.requests.total().unwrap(), 8);
                    assert_eq!(snapshot.lifetime.request_count, 9);
                    assert!(snapshot.lifetime.output_sum > i64::MAX as u128);
                    for row in &snapshot.models.items {
                        assert_eq!(row.current, groups[&row.group]);
                    }
                    assert!(snapshot.current.query_complete);
                    for (offset, limit) in [(0, 100), (0, 1), (1, 1), (99999, 1)] {
                        let query = StatisticsOperationsQuery {
                            plan: plan.clone(),
                            page: StatisticsOperationsPage { offset, limit },
                            order,
                        };
                        let (total, actual) =
                            StatisticsRepository::operations_fact_rank_probe(db, query)
                                .await
                                .unwrap();
                        assert_eq!(total, expected.len() as i64, "complete match membership");
                        assert_eq!(
                            actual,
                            expected
                                .iter()
                                .skip(offset as usize)
                                .take(limit as usize)
                                .copied()
                                .collect::<Vec<_>>(),
                            "{view:?}/{grouping:?}/{metric:?}/{order:?}/{offset}"
                        );
                    }
                }
                if view == OperationsView::Request && grouping == OperationsGrouping::Physical {
                    assert!(
                        groups[&OperationsGroup::Physical(22)]
                            .totals
                            .tokens
                            .output
                            .known_sum
                            > i64::MAX as u128
                    );
                }
            }
        }
    }
    assert_eq!(
        fixture::login::source_graph(db),
        before,
        "rank and domain reads never write"
    );
    assert!(
        rows(
            db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record WHERE record_id IN (4600,4601)"
        )[0] == "2"
    );
    concurrent_snapshot(db, &sources).await;
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_fact_ranks_match_domain_all_views_metrics_pages_and_wide_tokens() {
    ranking_matrix(&TestDatabase::new_sqlite_source16_default("facts-management.sqlite").await)
        .await;
}
#[tokio::test]
#[ignore = "requires named loopback PG17 cyder_facts_management_test"]
async fn postgres17_fact_ranks_match_domain_all_views_metrics_pages_and_wide_tokens() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_NAME);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_NAME, "postgres");
    ranking_matrix(&TestDatabase::new_postgres_source16(&url).await).await;
}
