#[path = "fixtures/operations_statistics/mod.rs"]
mod fixture;
use cyder_database::{
    TestDatabase,
    catalog_v2::CatalogV2Repository,
    source27_query_v2::{QueryV2Repository, UserRequestFiltersV1},
    source27_statistics::{
        StatisticsBucketRange, StatisticsRepository, StatisticsSelfHistoryOptionsQuery,
        StatisticsSelfOptionKind, StatisticsSelfPage, StatisticsSelfUsageQuery, facts::*,
    },
    terminal_v20::TerminalStoreV20,
};
use cyder_domain::{
    credit::AccountCurrency,
    statistics::{StatisticsRange, operations::*, self_statistics::*},
};
use fixture::baseline::accounting::snapshot::rows;
use std::collections::BTreeMap;
const PG_NAME: &str = "cyder_facts_personal_test";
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
    for id in [4700, 4701] {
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

fn selection(
    user: i64,
    filters: SelfStatisticsFilters,
    grouping: OperationsGrouping,
) -> OperationsSelection {
    let (primary_model_id, logical_model_id) = match filters.model {
        Some(SelfStatisticsModelFilter::Physical { id }) => (Some(id), None),
        Some(SelfStatisticsModelFilter::Logical { id }) => (None, Some(id)),
        None => (None, None),
    };
    OperationsSelection {
        view: OperationsView::Request,
        grouping,
        money_metric: OperationsMoneyMetric::Valuation,
        filters: OperationsFilters {
            user_id: Some(user),
            api_key_id: filters.api_key_id,
            primary_model_id,
            logical_model_id,
            operation: filters.operation,
            ..Default::default()
        },
    }
}
fn zero(currency: AccountCurrency) -> SelfStatisticsTotals {
    SelfStatisticsTotals {
        wallet: SelfStatisticsWalletTotals {
            currency: Some(currency),
            ..Default::default()
        },
        ..Default::default()
    }
}
async fn matrix(db: &TestDatabase) {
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
    let range = StatisticsRange {
        start_ms: 1_790_128_799_000,
        end_ms: 1_790_137_000_000,
    };
    for key in [50, 60] {
        let user = rows(
            db,
            &format!("SELECT CAST(user_id AS TEXT) AS value FROM api_key WHERE id={key}"),
        )[0]
        .parse::<i64>()
        .unwrap();
        let currency = rows(
            db,
            &format!("SELECT currency_code AS value FROM credit_account WHERE user_id={user}"),
        )[0]
        .parse::<AccountCurrency>()
        .unwrap();
        let selected = selection(
            user,
            SelfStatisticsFilters::default(),
            OperationsGrouping::Physical,
        );
        let owned = StatisticsFacts::fold(
            db,
            FactReadPlan::lifetime(selected)
                .unwrap()
                .for_user(user)
                .unwrap(),
            Vec::new(),
            |v, s| {
                v.push(s);
                Ok(())
            },
        )
        .await
        .unwrap();
        assert_eq!(owned.len(), if key == 50 { 8 } else { 1 });
        let mut lifetime = zero(currency);
        for source in &owned {
            lifetime
                .merge(source.personal_totals(currency).unwrap())
                .unwrap();
        }
        let query = StatisticsSelfUsageQuery {
            user_id: user,
            from_ms: range.start_ms,
            to_ms: range.end_ms,
            filters: SelfStatisticsFilters::default(),
            buckets: vec![StatisticsBucketRange {
                start_ms: range.start_ms,
                end_ms: range.end_ms,
            }],
            physical_page: StatisticsSelfPage {
                limit: 100,
                offset: 0,
            },
            logical_page: StatisticsSelfPage {
                limit: 100,
                offset: 0,
            },
        };
        let posted = rows(
            db,
            &format!(
                "SELECT CAST(t.amount_picos AS TEXT) AS value FROM credit_transaction t JOIN credit_account a ON a.id=t.credit_account_id JOIN request_record r ON r.record_id=t.request_record_id WHERE a.user_id={user} AND r.user_id={user} AND t.kind='COST_DEBIT'"
            ),
        );
        let debit = posted.iter().fold(0_i128, |sum, v| {
            sum.checked_sub(v.parse::<i128>().unwrap()).unwrap()
        });
        assert_eq!(
            lifetime.wallet.known_debit_picos, debit,
            "wallet totals equal exact posted owned ledger debits"
        );
        let home = StatisticsRepository::personal_facts_home(
            db,
            user,
            range.start_ms,
            range.end_ms,
            query.buckets.clone(),
        )
        .await
        .unwrap();
        assert_eq!(home.lifetime, lifetime);
        assert!(home.query_complete);
        if key == 50 {
            assert!(home.lifetime.tokens.output.known_sum > i64::MAX as u128);
        }
        let mut filters = vec![
            SelfStatisticsFilters::default(),
            SelfStatisticsFilters {
                api_key_id: Some(if key == 50 { 60 } else { 50 }),
                ..Default::default()
            },
        ];
        for source in &owned {
            filters.push(SelfStatisticsFilters {
                model: source.request.primary().and_then(|p| {
                    p.identity()
                        .model
                        .as_ref()
                        .map(|p| SelfStatisticsModelFilter::Physical { id: p.id })
                }),
                api_key_id: source.request.dimensions().api_key.as_ref().map(|v| v.id),
                operation: Some(source.request.dimensions().operation),
            });
        }
        for filters in filters {
            let mut query = query.clone();
            query.filters = filters;
            let mut expected = zero(currency);
            let mut physical = BTreeMap::<OperationsGroup, SelfStatisticsTotals>::new();
            let mut logical = BTreeMap::<OperationsGroup, SelfStatisticsTotals>::new();
            for source in owned.iter().filter(|s| {
                range.start_ms <= s.request.dimensions().received_at
                    && s.request.dimensions().received_at < range.end_ms
            }) {
                let selected = selection(user, filters, OperationsGrouping::Physical);
                let contribution = source.contribution(selected).unwrap();
                if contribution.total.request.counts.total().unwrap() == 0 {
                    continue;
                }
                let totals = source.personal_totals(currency).unwrap();
                expected.merge(totals).unwrap();
                for (group, _) in contribution.groups {
                    physical
                        .entry(group)
                        .or_insert_with(|| zero(currency))
                        .merge(totals)
                        .unwrap();
                }
                for (group, _) in source
                    .contribution(selection(user, filters, OperationsGrouping::Logical))
                    .unwrap()
                    .groups
                {
                    logical
                        .entry(group)
                        .or_insert_with(|| zero(currency))
                        .merge(totals)
                        .unwrap();
                }
            }
            let actual = StatisticsRepository::personal_facts_usage(db, query.clone())
                .await
                .unwrap();
            assert_eq!(actual.totals, expected);
            assert_eq!(actual.trend, vec![expected]);
            assert!(actual.query_complete);
            for (page, groups) in [(&actual.physical, &physical), (&actual.logical, &logical)] {
                assert_eq!(page.total, groups.len() as i64);
                for row in &page.items {
                    assert_eq!(row.totals, groups[&row.group]);
                }
            }
            query.physical_page = StatisticsSelfPage {
                limit: 1,
                offset: 99999,
            };
            query.logical_page = query.physical_page;
            let beyond = StatisticsRepository::personal_facts_usage(db, query)
                .await
                .unwrap();
            assert!(beyond.physical.items.is_empty() && beyond.logical.items.is_empty());
            assert_eq!(beyond.totals, expected);
        }
        for kind in [
            StatisticsSelfOptionKind::Physical,
            StatisticsSelfOptionKind::Logical,
            StatisticsSelfOptionKind::ApiKey,
            StatisticsSelfOptionKind::Operation,
        ] {
            let all = StatisticsRepository::personal_facts_history_options(
                db,
                StatisticsSelfHistoryOptionsQuery {
                    user_id: user,
                    from_ms: range.start_ms,
                    to_ms: range.end_ms,
                    kind,
                    search: String::new(),
                    page: StatisticsSelfPage {
                        limit: 100,
                        offset: 0,
                    },
                },
            )
            .await
            .unwrap();
            if kind == StatisticsSelfOptionKind::ApiKey {
                assert!(all.items.iter().all(|v| v.identity
                    == cyder_database::source27_statistics::StatisticsSelfOptionIdentity::ApiKey(
                        key
                    )));
            }
        }
        let page = QueryV2Repository::list_user_requests(
            db,
            user,
            UserRequestFiltersV1::default(),
            range.end_ms,
            None,
            100,
        )
        .await
        .unwrap();
        assert_eq!(page.total, owned.len() as i64);
        assert_eq!(page.items.len(), owned.len());
        if key == 50 {
            let wide = (i64::MAX as u128 - 10).to_string();
            assert!(
                page.items
                    .iter()
                    .any(|r| r.known_output_tokens.as_deref() == Some(wide.as_str()))
            );
        }
        // Advance only the controlled query clock by 2000 days. Existing
        // immutable roots now lie beyond the interactive cap; lifetime remains
        // exact, even though the requested current period has no requests.
        let future = range.end_ms + 2000 * 86_400_000;
        let aged = StatisticsRepository::personal_facts_home(db, user, future, future, vec![])
            .await
            .unwrap();
        assert_eq!(aged.lifetime, lifetime);
        assert_eq!(aged.today, zero(currency));
        let empty =
            StatisticsRepository::personal_facts_home(db, user, range.end_ms, range.end_ms, vec![])
                .await
                .unwrap();
        assert_eq!(empty.today, zero(currency));
        assert_eq!(empty.lifetime, lifetime);
    }
    assert_eq!(
        fixture::login::source_graph(db),
        before,
        "personal reads never mutate any business or derived row"
    );
    let user = rows(
        db,
        "SELECT CAST(user_id AS TEXT) AS value FROM api_key WHERE id=50",
    )[0]
    .parse::<i64>()
    .unwrap();
    let query = StatisticsSelfUsageQuery {
        user_id: user,
        from_ms: range.start_ms,
        to_ms: range.end_ms,
        filters: SelfStatisticsFilters::default(),
        buckets: vec![StatisticsBucketRange {
            start_ms: range.start_ms,
            end_ms: range.end_ms,
        }],
        physical_page: StatisticsSelfPage {
            limit: 100,
            offset: 0,
        },
        logical_page: StatisticsSelfPage {
            limit: 100,
            offset: 0,
        },
    };
    let expected = StatisticsRepository::personal_facts_usage(db, query.clone())
        .await
        .unwrap();
    let barrier = FactReadBarrier::default();
    let read_db = db.runtime();
    let read_query = query.clone();
    let read_barrier = barrier.clone();
    let read = tokio::spawn(async move {
        StatisticsRepository::personal_facts_usage_with_test_barrier(
            &read_db,
            read_query,
            read_barrier,
        )
        .await
        .unwrap()
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), barrier.entered())
        .await
        .unwrap();
    let profile = cyder_database::catalog_v2::accounting_historical::SourceAccountingRepository::get_accounting_profile(db, 42)
        .await
        .unwrap();
    let source = sources.iter().find(|s| s.record_id == 1004).unwrap();
    let graph = fixture::transition::v19::input(source, &profile, 4702);
    TerminalStoreV20::persist(db, fixture::native(graph, db))
        .await
        .unwrap();
    barrier.release();
    assert_eq!(
        read.await.unwrap(),
        expected,
        "User currency, wallet, total, trend and both ranked pages share the first snapshot"
    );
    let fresh = StatisticsRepository::personal_facts_usage(db, query)
        .await
        .unwrap();
    assert_eq!(
        fresh.totals.requests.total_count().unwrap(),
        expected.totals.requests.total_count().unwrap() + 1
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_personal_facts_preserve_owner_lifetime_wallet_filters_and_wide_records() {
    matrix(&TestDatabase::new_sqlite_source16_default("facts-personal.sqlite").await).await;
}
#[tokio::test]
#[ignore = "named loopback PG17 cyder_facts_personal_test"]
async fn postgres17_personal_facts_preserve_owner_lifetime_wallet_filters_and_wide_records() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_NAME);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_NAME, "postgres");
    matrix(&TestDatabase::new_postgres_source16(&url).await).await;
}
