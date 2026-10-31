use super::*;
use crate::{
    TestDatabase,
    runtime::{DatabaseMeasurement, DatabaseWorkload, RuntimeConnection},
    terminal_v24::TerminalStoreV24,
    test_support::v24_terminal as fixture,
};
use cyder_domain::cost::accounting::AccountingMode;

async fn verify(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tools(&db, 3).await;
    for input in [
        fixture::input(40000, AccountingMode::WalletAndCost, None),
        fixture::input_with_tools(40001, AccountingMode::WalletAndCost, 3),
        fixture::input_with_repeated_tool_units(40002, 513),
    ] {
        TerminalStoreV24::persist(&db, input).await.unwrap();
    }
    db.execute_batch("UPDATE model SET current_public_name='renamed primary' WHERE id=10; UPDATE model SET current_public_name='renamed tool' WHERE id=20").await.unwrap();
    if db.database_url().starts_with("postgres") {
        db.execute_transactional_fixture_batch("ALTER TABLE request_record_data DISABLE TRIGGER USER; ALTER TABLE request_record_tool DISABLE TRIGGER USER; UPDATE request_record_data SET detail_json='{}'||repeat(' ',1048576),billing_json='{}'; UPDATE request_record_tool SET detail_json='{}',billing_json='{}'; ALTER TABLE request_record_data ENABLE TRIGGER USER; ALTER TABLE request_record_tool ENABLE TRIGGER USER").await.unwrap();
    } else {
        db.execute_transactional_fixture_batch("DROP TRIGGER trg_v24_request_record_data_immutable_update; DROP TRIGGER trg_v24_request_record_tool_immutable_update; UPDATE request_record_data SET detail_json='{}'||printf('%1048576s',''),billing_json='{}'; UPDATE request_record_tool SET detail_json='{}',billing_json='{}'; CREATE TRIGGER trg_v24_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'V24 fact is immutable'); END; CREATE TRIGGER trg_v24_request_record_tool_immutable_update BEFORE UPDATE ON request_record_tool BEGIN SELECT RAISE(ABORT,'V24 fact is immutable'); END;").await.unwrap();
    }
    let measurement = DatabaseMeasurement::default();
    db.runtime().set_test_measurement(Some(measurement.clone()));
    for personal in [false, true] {
        let budget = db.runtime();
        db.run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                let postgres = matches!(&*connection, RuntimeConnection::Postgres(_));
                crate::runtime::db_execute!(connection as conn, no_models, {
                    use diesel_async::AsyncConnection;
                    conn.transaction::<_, PersistenceError, _>(async move |conn| {
                        if postgres {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query(
                                    "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                ),
                                &mut *conn,
                            )
                            .await?;
                        }
                        let ids = [40002, 40000, 40001];
                        let parents = load_parents(conn, &budget, &ids, personal).await?;
                        let mut invalid_owner = parents[0].clone();
                        invalid_owner.record.provider_id = None;
                        assert!(invalid_owner.validate().is_err());
                        assert_eq!(
                            parents
                                .iter()
                                .map(|p| p.record.record_id)
                                .collect::<Vec<_>>(),
                            ids
                        );
                        assert_eq!(
                            parents[0].display.physical_model_name.as_deref(),
                            Some(if personal {
                                "native-terminal"
                            } else {
                                "renamed primary"
                            })
                        );
                        let mut sums = parents
                            .iter()
                            .map(|p| {
                                (
                                    p.record.record_id,
                                    (p.data.primary_wallet_amount_picos, 0_u64),
                                )
                            })
                            .collect::<BTreeMap<_, _>>();
                        scan_tools(conn, &budget, &ids, personal, postgres, |tool| {
                            tool.usage()?;
                            tool.money(Some(MoneyCurrencyV22::Usd))?;
                            let sum = sums.get_mut(&tool.request_record_id).unwrap();
                            sum.0 += tool.wallet_amount_picos;
                            sum.1 += 1;
                            if tool.model_id == Some(20) {
                                assert_eq!(
                                    tool.model_name.as_deref(),
                                    Some(if personal {
                                        "native-tool"
                                    } else {
                                        "renamed tool"
                                    })
                                );
                            }
                            Ok(())
                        })
                        .await?;
                        for p in parents {
                            let (amount, count) = sums[&p.record.record_id];
                            assert_eq!(
                                (amount, count),
                                match p.record.record_id {
                                    40000 => (10, 0),
                                    40001 => (13, 3),
                                    40002 => (523, 513),
                                    _ => unreachable!(),
                                }
                            );
                            assert_eq!(
                                p.verify_wallet(amount, true, [false, true, false, false])?,
                                WalletSettlementStatusV22::Settled
                            );
                        }
                        Ok(())
                    })
                    .await
                })
            })
        })
        .await
        .unwrap();
    }
    use crate::statistics::{
        StatisticsOperationsOrder, StatisticsOperationsPage, StatisticsOperationsQuery,
        StatisticsRepository, StatisticsSelfCurrentQuery, StatisticsSelfModelsQuery,
        StatisticsSelfRangeQuery,
    };
    use cyder_domain::statistics::{
        StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan, operations::*,
        self_statistics::*,
    };
    let range = StatisticsRange {
        start_ms: 0,
        end_ms: 1000,
    };
    for view in [OperationsView::Request, OperationsView::Component] {
        let selection = OperationsSelection {
            view,
            grouping: OperationsGrouping::Physical,
            filters: Default::default(),
            money_metric: OperationsMoneyMetric::WalletDebit,
        };
        for order in [
            StatisticsOperationsOrder::Requests,
            StatisticsOperationsOrder::Money,
            StatisticsOperationsOrder::OutputTokens,
        ] {
            let query = StatisticsOperationsQuery {
                plan: OperationsComparisonPlan::for_custom(
                    range,
                    StatisticsTimezone::parse("UTC").unwrap(),
                    range.end_ms,
                    selection,
                )
                .unwrap(),
                page: StatisticsOperationsPage {
                    limit: 100,
                    offset: 0,
                },
                order,
                include_usage_details: true,
            };
            let result = StatisticsRepository::operations_facts_snapshot(&db.runtime(), query)
                .await
                .unwrap();
            assert_eq!(result.current.totals.totals.requests.total().unwrap(), 3);
            assert_eq!(result.current.totals.totals.owner_count, 519);
            assert_eq!(result.current.totals.totals.valuation.known_usd_picos, 546);
            assert_eq!(result.current.totals.totals.cost.known_usd_picos, 546);
            assert_eq!(result.current.totals.totals.wallet_usd.known_usd_picos, 546);
            assert_eq!(
                result.current.totals.paired.wallet[&MoneyCurrencyV22::Usd].original_picos,
                546
            );
            assert_eq!(
                result.current.totals.paired.wallet[&MoneyCurrencyV22::Usd].usd_picos,
                546
            );
            assert_eq!(
                result.models.total,
                if view == OperationsView::Request {
                    1
                } else {
                    4
                }
            );
            assert_eq!(
                result
                    .models
                    .items
                    .iter()
                    .map(|r| r.current.totals.requests.total().unwrap())
                    .sum::<u64>(),
                3
            );
            if view == OperationsView::Component {
                for row in &result.models.items {
                    if row.group != OperationsGroup::Physical(10) {
                        assert_eq!(row.current.totals.requests.total().unwrap(), 0);
                    }
                }
            }
        }
    }
    let scope = StatisticsSelfRangeQuery {
        user_id: 7,
        range,
        filters: Default::default(),
    };
    use crate::statistics::facts::FactRankMetricV24;
    use cyder_domain::statistics::v24::{StatisticsGroupV24, StatisticsGroupingV24};
    let selection = OperationsSelection {
        view: OperationsView::Component,
        grouping: OperationsGrouping::Physical,
        filters: Default::default(),
        money_metric: OperationsMoneyMetric::Valuation,
    };
    for metric in [
        FactRankMetricV24::Requests,
        FactRankMetricV24::TotalTokens,
        FactRankMetricV24::Money(OperationsMoneyMetric::Cost),
    ] {
        let query = StatisticsOperationsQuery {
            plan: OperationsComparisonPlan::for_custom(
                range,
                StatisticsTimezone::parse("UTC").unwrap(),
                range.end_ms,
                selection,
            )
            .unwrap(),
            page: Default::default(),
            order: StatisticsOperationsOrder::Requests,
            include_usage_details: false,
        };
        let (total, groups) = StatisticsRepository::operations_v24_fact_rank_probe(
            &db.runtime(),
            query,
            StatisticsGroupingV24::Provider,
            metric,
        )
        .await
        .unwrap();
        assert_eq!(total, 1);
        assert_eq!(groups, vec![StatisticsGroupV24::Provider(1)]);
    }
    // Native management blocks remain independent and exact even when saved
    // payload JSON is damaged and one request spans two tool pages.
    use crate::statistics::facts::{StatisticsAdminModelsQueryV24, StatisticsAdminScopeV24};
    use cyder_domain::statistics::admin_time::{
        AdminStatisticsTimePlan, AdminStatisticsTimeSelection,
    };
    let admin_scope = StatisticsAdminScopeV24 {
        time: AdminStatisticsTimePlan::at_anchor(
            AdminStatisticsTimeSelection::Custom {
                start_local: "1970-01-01T00:00:00".into(),
                end_local: "1970-01-01T00:00:01".into(),
                start_offset_seconds: None,
                end_offset_seconds: None,
            },
            StatisticsTimezone::parse("UTC").unwrap(),
            1000,
            1000,
        )
        .unwrap(),
        view: OperationsView::Component,
        filters: Default::default(),
    };
    for descending in [false, true] {
        for order in [
            FactRankMetricV24::Requests,
            FactRankMetricV24::TotalTokens,
            FactRankMetricV24::Money(OperationsMoneyMetric::Valuation),
            FactRankMetricV24::Money(OperationsMoneyMetric::Cost),
            FactRankMetricV24::Money(OperationsMoneyMetric::WalletDebit),
        ] {
            measurement.reset();
            let page = StatisticsRepository::admin_models_v24(
                &db.runtime(),
                StatisticsAdminModelsQueryV24 {
                    scope: admin_scope.clone(),
                    grouping: StatisticsGroupingV24::Physical,
                    order,
                    descending,
                    page: StatisticsOperationsPage {
                        limit: 20,
                        offset: 0,
                    },
                },
            )
            .await
            .unwrap();
            let ids = page
                .rows
                .iter()
                .map(|row| match row.group {
                    StatisticsGroupV24::Physical(id) => id,
                    _ => panic!("physical group"),
                })
                .collect::<Vec<_>>();
            assert_eq!(
                ids,
                match (order, descending) {
                    (FactRankMetricV24::Requests, false) => vec![20, 30, 40, 10],
                    (FactRankMetricV24::Requests, true) => vec![10, 20, 30, 40],
                    (FactRankMetricV24::TotalTokens, _) => vec![10, 20, 30, 40],
                    (_, false) => vec![30, 40, 10, 20],
                    (_, true) => vec![20, 10, 30, 40],
                }
            );
            assert_eq!(page.total, 4);
            assert_eq!(
                page.rows
                    .iter()
                    .map(|r| r.current.requests.total().unwrap())
                    .sum::<u64>(),
                3
            );
            assert_eq!(
                page.rows
                    .iter()
                    .map(|r| r.current.money.wallet[&MoneyCurrencyV22::Usd].usd_picos)
                    .sum::<i128>(),
                546
            );
            assert!(page.rows.iter().all(|r| r.previous.is_none()));
            assert_eq!(
                page.rows
                    .iter()
                    .find(|r| r.group == StatisticsGroupV24::Physical(10))
                    .unwrap()
                    .name
                    .as_deref(),
                Some("renamed primary")
            );
            assert_eq!(measurement.snapshot().source_assemblies, 3);
            assert!(measurement.snapshot().statistics_max_batch_rows <= 512);
            assert_eq!(measurement.snapshot().request_json_read_statements, 0);
            assert_eq!(measurement.snapshot().writes, 0);
        }
    }
    let current = StatisticsRepository::personal_facts_current(
        &db.runtime(),
        StatisticsSelfCurrentQuery {
            scope: scope.clone(),
            buckets: vec![crate::statistics::StatisticsBucketRange {
                start_ms: range.start_ms,
                end_ms: range.end_ms,
            }],
        },
    )
    .await
    .unwrap();
    assert_eq!(current.totals.wallet.known_debit_picos, 546);
    for order in [
        SelfStatisticsModelOrder::Requests,
        SelfStatisticsModelOrder::TotalTokens,
        SelfStatisticsModelOrder::WalletDebit,
    ] {
        let result = StatisticsRepository::personal_facts_models(
            &db.runtime(),
            StatisticsSelfModelsQuery {
                scope: scope.clone(),
                grouping: SelfStatisticsGrouping::Physical,
                order,
                page: Default::default(),
            },
        )
        .await
        .unwrap();
        assert_eq!(result.models.total, 1);
        assert_eq!(result.models.items[0].totals.wallet.known_debit_picos, 546);
        assert!(
            result.models.items[0]
                .name
                .as_deref()
                .unwrap()
                .ends_with("/native-terminal")
        );
    }
    use crate::runtime::query_read::QueryReadScope;
    use crate::statistics::facts::{FactReadBarrier, FactReadPlan, StatisticsFacts};
    let runtime = db.runtime();
    let scope = QueryReadScope::new(&runtime, std::time::Duration::from_secs(30)).unwrap();
    let barrier = FactReadBarrier::default();
    let plan = FactReadPlan::ranges(selection, vec![range])
        .unwrap()
        .test_pages(1, Some(barrier.clone()))
        .unwrap();
    let cancelled_scope = scope.clone();
    let cancelled_runtime = runtime.clone();
    let read = tokio::spawn(async move {
        cancelled_scope
            .scope(StatisticsFacts::fold(
                &cancelled_runtime,
                plan,
                0_u64,
                |count, _| {
                    *count += 1;
                    Ok(())
                },
            ))
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(10), barrier.entered())
        .await
        .unwrap();
    scope.cancel();
    barrier.release();
    assert!(matches!(
        read.await.unwrap(),
        Err(PersistenceError::OperationDeadlineExceeded { .. })
    ));
    let healthy = StatisticsRepository::personal_facts_today(&runtime, 7, range)
        .await
        .unwrap();
    assert_eq!(
        healthy.requests.total().unwrap(),
        3,
        "cancelled read releases its owned connection"
    );
    assert_eq!(healthy.wallet.known_debit_picos, 546);
    let measured = measurement.snapshot();
    assert_eq!(
        measured.request_json_read_statements, 0,
        "statistics cannot select JSON values or lengths"
    );
    assert_eq!(measured.writes, 0);
    assert!(
        measured.reads >= 6,
        "parent plus at least two tool pages per read"
    );
    runtime.set_test_measurement(None);
    let template = fixture::input(40003, AccountingMode::CostOnly, None);
    let mut graph = template.terminal().input().clone();
    graph.artifacts.clear();
    graph.record.model_id = None;
    graph.record.model_version_id = None;
    graph.record.provider_id = None;
    graph.record.provider_version_id = None;
    graph.record.provider_credential_id = None;
    graph.record.api_id = None;
    graph.record.status = cyder_domain::enums::RequestRecordStatus::Cancelled;
    graph.record.visibility = cyder_domain::enums::ResponseVisibility::NotVisible;
    graph.record.actual_response_mode = cyder_domain::enums::ActualResponseMode::NotFormed;
    graph.record.upstream_outcome = cyder_domain::enums::UpstreamOutcome::NotDispatched;
    graph.record.error_code = Some(cyder_domain::enums::ProxyErrorCode::ClientCancelledError);
    graph.record.upstream_http_status = None;
    graph.record.upstream_request_sent_after_ms = None;
    graph.data.first_response_body_after_ms = None;
    graph.data.first_token_after_ms = None;
    graph.data.detail_json =
        serde_json::from_value(serde_json::json!({"terminal_stage":"PRE_DISPATCH"})).unwrap();
    TerminalStoreV24::persist(&db, fixture::rated_input(graph, Default::default(), None))
        .await
        .unwrap();
    // Structural SEARCH coverage only; production still emits actual IMAGE_MODEL rows.
    db.execute_batch("INSERT INTO request_record_tool(request_record_id,tool_ordinal,tool_kind,pricing_status,cost_status,wallet_settlement_status,detail_json,billing_json) VALUES(40000,0,'SEARCH','NOT_BILLABLE','NOT_BILLABLE','NOT_REQUIRED','{}','{}')").await.unwrap();
    let unknown_measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(unknown_measurement.clone()));
    for (grouping, group, expected) in [
        (
            OperationsGrouping::Physical,
            OperationsGroup::Unknown,
            (1, 2),
        ),
        (
            OperationsGrouping::Logical,
            OperationsGroup::Unknown,
            (1, 2),
        ),
        (
            OperationsGrouping::Logical,
            OperationsGroup::PhysicalDirect,
            (3, 519),
        ),
    ] {
        for selected_page in [false, true] {
            let selection = OperationsSelection {
                view: OperationsView::Component,
                grouping,
                filters: Default::default(),
                money_metric: OperationsMoneyMetric::Valuation,
            };
            let mut plan = FactReadPlan::ranges(selection, vec![range]).unwrap();
            if selected_page {
                plan.groups = Some(vec![group]);
            } else {
                plan.group = Some(group);
            }
            let result =
                StatisticsFacts::fold(&runtime, plan, (0_u64, 0_u64), move |totals, source| {
                    let cell = source.contribution(selection)?.total;
                    totals.0 += cell.request.counts.total().unwrap();
                    totals.1 += cell.usage.owner_count;
                    Ok(())
                })
                .await
                .unwrap();
            assert_eq!(
                result, expected,
                "each actual owner belongs to exactly its selected group; tools add no request"
            );
        }
    }
    assert_eq!(
        unknown_measurement.snapshot().request_json_read_statements,
        0
    );
    assert_eq!(unknown_measurement.snapshot().writes, 0);
    assert!(db.runtime().close_and_drain().await.completed);
}
#[tokio::test]
async fn sqlite_v24_narrow_parent_and_tool_batches_never_read_saved_json() {
    verify(TestDatabase::new_sqlite_default("v24-statistics-native.sqlite").await).await;
}
#[tokio::test]
#[ignore = "owned PostgreSQL17 V24 statistics fixture"]
async fn postgres17_v24_narrow_parent_and_tool_batches_never_read_saved_json() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_request_evidence_v24_statistics_test",
        "postgres",
    );
    verify(TestDatabase::new_postgres(&url).await).await;
}
