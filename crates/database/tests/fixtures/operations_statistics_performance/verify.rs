use super::*;
use cyder_database::statistics::{
    StatisticsOperationsOrder, StatisticsOperationsPage, StatisticsOperationsQuery,
    StatisticsRepository,
};
use cyder_domain::statistics::{
    StatisticsPreset, StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan,
    operations::*,
};
use cyder_domain::{
    channel::ChannelApiId,
    enums::{ActualResponseMode, DownstreamProtocol, RequestOperation, RequestRecordStatus},
    statistics::quality::QualityFailureCategory,
};
use std::time::{Duration, Instant};

fn wire<T: serde::Serialize>(value: T) -> String {
    serde_json::to_value(value)
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned()
}
fn predicate(selection: OperationsSelection) -> String {
    let f = selection.filters;
    let mut conditions = vec!["1=1".to_owned()];
    for (column, value) in [
        ("r.user_id", f.user_id),
        ("r.api_key_id", f.api_key_id),
        ("r.logical_model_id", f.logical_model_id),
    ] {
        if let Some(value) = value {
            conditions.push(format!("{column}={value}"));
        }
    }
    if let Some(id) = f.primary_model_id {
        conditions.push(format!("EXISTS(SELECT 1 FROM request_execution_component p WHERE p.request_record_id=r.record_id AND p.component_role='PRIMARY' AND p.model_id={id})"));
    }
    for (column, value) in [
        ("r.downstream_protocol", f.protocol.map(wire)),
        ("r.operation", f.operation.map(wire)),
        ("r.status", f.status.map(wire)),
    ] {
        if let Some(value) = value {
            conditions.push(format!("{column}='{value}'"));
        }
    }
    if let Some(mode) = f.response_mode {
        conditions.push(format!("EXISTS(SELECT 1 FROM request_record_detail d WHERE d.request_record_id=r.record_id AND d.actual_response_mode='{}')",wire(mode)));
    }
    if let Some(source) = f.source {
        conditions.push(match source {OperationsTrafficSource::Traffic=>"NOT EXISTS(SELECT 1 FROM request_diagnostic_context d WHERE d.request_record_id=r.record_id)",OperationsTrafficSource::FormalDiagnostic=>"EXISTS(SELECT 1 FROM request_diagnostic_context d WHERE d.request_record_id=r.record_id)",OperationsTrafficSource::Unknown=>"1=0"}.to_owned());
    }
    if let Some(failure) = f.failure_category {
        assert_eq!(failure, QualityFailureCategory::UpstreamRateLimit);
        conditions.push("r.status='ERROR' AND EXISTS(SELECT 1 FROM request_channel_api_snapshot c JOIN request_record_detail d ON d.request_record_id=c.request_record_id WHERE c.request_record_id=r.record_id AND d.upstream_outcome='FAILED' AND d.upstream_http_status=429)".into());
    }
    let mut component = vec!["e.request_record_id=r.record_id".to_owned()];
    if selection.view == OperationsView::Request {
        component.push("e.component_role='PRIMARY'".into());
    }
    if let Some(id) = f.physical_model_id {
        component.push(format!("e.model_id={id}"));
    }
    if let Some(id) = f.provider_id {
        component.push(format!("e.provider_id={id}"));
    }
    if let Some(api) = f.channel_api {
        component.push(format!("EXISTS(SELECT 1 FROM request_channel_api_snapshot c WHERE c.request_record_id=e.request_record_id AND c.api_id='{}')",api.as_str()));
    }
    if selection.view == OperationsView::Component
        || f.physical_model_id.is_some()
        || f.provider_id.is_some()
        || f.channel_api.is_some()
    {
        conditions.push(format!(
            "EXISTS(SELECT 1 FROM request_execution_component e WHERE {})",
            component.join(" AND ")
        ));
    }
    conditions.join(" AND ")
}
fn expected(
    database: &TestDatabase,
    range: StatisticsRange,
    selection: OperationsSelection,
) -> u64 {
    scalar(database,&format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record r WHERE received_at>={} AND received_at<{} AND {}",range.start_ms,range.end_ms,predicate(selection))).parse().unwrap()
}

pub async fn run(
    database: &TestDatabase,
    runtime: &cyder_database::runtime::DatabaseRuntime,
    backend: Backend,
    fixture: &Fixture,
) {
    let before = super::rebuild::source_digest(database, fixture);
    for view in [OperationsView::Request, OperationsView::Component] {
        for grouping in [OperationsGrouping::Physical, OperationsGrouping::Logical] {
            let selection = OperationsSelection {
                view,
                grouping,
                filters: Default::default(),
                money_metric: OperationsMoneyMetric::Valuation,
            };
            let mut plans = vec![];
            for preset in [
                StatisticsPreset::Today,
                StatisticsPreset::Yesterday,
                StatisticsPreset::ThisWeek,
                StatisticsPreset::LastSevenDays,
                StatisticsPreset::ThisMonth,
                StatisticsPreset::LastThirtyDays,
            ] {
                plans.push((
                    format!("{preset:?}"),
                    OperationsComparisonPlan::for_preset(
                        preset,
                        StatisticsTimezone::parse("Asia/Shanghai").unwrap(),
                        fixture.as_of_ms,
                        selection,
                    )
                    .unwrap(),
                ));
            }
            for (name, range) in [
                (
                    "ninety_days",
                    StatisticsRange {
                        start_ms: fixture.history_start,
                        end_ms: fixture.as_of_ms,
                    },
                ),
                (
                    "exact_edges",
                    StatisticsRange {
                        start_ms: fixture.history_start + 12345,
                        end_ms: fixture.as_of_ms - 23456,
                    },
                ),
            ] {
                plans.push((
                    name.into(),
                    OperationsComparisonPlan::for_custom(
                        range,
                        StatisticsTimezone::parse("UTC").unwrap(),
                        fixture.as_of_ms,
                        selection,
                    )
                    .unwrap(),
                ));
            }
            for (name, filters) in [
                (
                    "user-key",
                    OperationsFilters {
                        user_id: Some(fixture.users[0]),
                        api_key_id: Some(8000),
                        ..Default::default()
                    },
                ),
                (
                    "historical-revoked-key",
                    OperationsFilters {
                        api_key_id: Some(8004),
                        ..Default::default()
                    },
                ),
                (
                    "provider-physical",
                    OperationsFilters {
                        physical_model_id: Some(4099),
                        provider_id: Some(1009),
                        ..Default::default()
                    },
                ),
                (
                    "same-component-negative",
                    OperationsFilters {
                        physical_model_id: Some(4099),
                        provider_id: Some(1001),
                        ..Default::default()
                    },
                ),
                (
                    "logical-primary",
                    OperationsFilters {
                        logical_model_id: Some(60001),
                        primary_model_id: Some(4051),
                        ..Default::default()
                    },
                ),
                (
                    "protocol-operation-stream",
                    OperationsFilters {
                        protocol: Some(DownstreamProtocol::Openai),
                        operation: Some(RequestOperation::Conversation),
                        response_mode: Some(ActualResponseMode::Streaming),
                        ..Default::default()
                    },
                ),
                (
                    "formal-diagnostic",
                    OperationsFilters {
                        source: Some(OperationsTrafficSource::FormalDiagnostic),
                        ..Default::default()
                    },
                ),
                (
                    "error-429",
                    OperationsFilters {
                        status: Some(RequestRecordStatus::Error),
                        failure_category: Some(QualityFailureCategory::UpstreamRateLimit),
                        ..Default::default()
                    },
                ),
                (
                    "removed-model-provider",
                    OperationsFilters {
                        physical_model_id: Some(4098),
                        provider_id: Some(1008),
                        ..Default::default()
                    },
                ),
                (
                    "joint-parent-component",
                    OperationsFilters {
                        user_id: Some(fixture.users[0]),
                        api_key_id: Some(8000),
                        provider_id: Some(1001),
                        physical_model_id: Some(4051),
                        primary_model_id: Some(4051),
                        logical_model_id: Some(60001),
                        ..Default::default()
                    },
                ),
                (
                    "all-thirteen-filters",
                    OperationsFilters {
                        user_id: Some(fixture.users[0]),
                        api_key_id: Some(8000),
                        physical_model_id: Some(4051),
                        primary_model_id: Some(4051),
                        logical_model_id: Some(60001),
                        provider_id: Some(1001),
                        channel_api: Some(ChannelApiId::ChatCompletions),
                        protocol: Some(DownstreamProtocol::Openai),
                        operation: Some(RequestOperation::Conversation),
                        status: Some(RequestRecordStatus::Error),
                        response_mode: Some(ActualResponseMode::Streaming),
                        source: Some(OperationsTrafficSource::Traffic),
                        failure_category: Some(QualityFailureCategory::UpstreamRateLimit),
                    },
                ),
            ] {
                let mut selected = selection;
                selected.filters = filters;
                plans.push((
                    name.into(),
                    OperationsComparisonPlan::for_preset(
                        StatisticsPreset::ThisMonth,
                        StatisticsTimezone::parse("Asia/Shanghai").unwrap(),
                        fixture.as_of_ms,
                        selected,
                    )
                    .unwrap(),
                ));
            }
            let mut cases = plans
                .into_iter()
                .map(|(case, plan)| {
                    (
                        case,
                        plan,
                        StatisticsOperationsPage {
                            limit: 50,
                            offset: 0,
                        },
                        StatisticsOperationsOrder::Requests,
                    )
                })
                .collect::<Vec<_>>();
            for (metric, order, offset) in [
                (
                    OperationsMoneyMetric::Valuation,
                    StatisticsOperationsOrder::OutputTokens,
                    50,
                ),
                (
                    OperationsMoneyMetric::Valuation,
                    StatisticsOperationsOrder::Money,
                    100,
                ),
                (
                    OperationsMoneyMetric::Cost,
                    StatisticsOperationsOrder::Money,
                    50,
                ),
                (
                    OperationsMoneyMetric::WalletDebit,
                    StatisticsOperationsOrder::Money,
                    100,
                ),
            ] {
                if view == OperationsView::Component && metric == OperationsMoneyMetric::WalletDebit
                {
                    continue;
                }
                let mut selected = selection;
                selected.money_metric = metric;
                cases.push((
                    format!("ninety_days/{metric:?}/{order:?}/offset{offset}"),
                    OperationsComparisonPlan::for_custom(
                        StatisticsRange {
                            start_ms: fixture.history_start,
                            end_ms: fixture.as_of_ms,
                        },
                        StatisticsTimezone::parse("UTC").unwrap(),
                        fixture.as_of_ms,
                        selected,
                    )
                    .unwrap(),
                    StatisticsOperationsPage { limit: 50, offset },
                    order,
                ));
            }
            for (case, plan, page, order) in cases {
                let query = StatisticsOperationsQuery { plan, page, order };
                let mut samples = vec![];
                for sample in 0..=20 {
                    let start = Instant::now();
                    let result = StatisticsRepository::operations_snapshot(runtime, query.clone())
                        .await
                        .unwrap();
                    let elapsed = start.elapsed();
                    assert!(
                        elapsed <= Duration::from_secs(3),
                        "{} {} {view:?}/{grouping:?} sample{sample} exceeded 3s: {elapsed:?}",
                        fixture.requests(),
                        case
                    );
                    let range = result.current.range;
                    let wanted = expected(database, range, query.plan.selection);
                    if case == "same-component-negative" {
                        assert_eq!(wanted, 0);
                    }
                    if case == "all-thirteen-filters" {
                        assert!(
                            wanted > 0,
                            "all thirteen conjunctive filters must match retained evidence"
                        );
                    }
                    assert_eq!(
                        result.current.totals.totals.requests.total().unwrap(),
                        wanted
                    );
                    assert_eq!(
                        result
                            .current
                            .trend
                            .iter()
                            .map(|v| v.totals.requests.total().unwrap())
                            .sum::<u64>(),
                        wanted
                    );
                    if let Some(previous) = &result.previous {
                        let prior = expected(database, previous.range, query.plan.selection);
                        assert_eq!(previous.totals.totals.requests.total().unwrap(), prior);
                        assert_eq!(
                            previous
                                .trend
                                .iter()
                                .map(|v| v.totals.requests.total().unwrap())
                                .sum::<u64>(),
                            prior
                        );
                    }
                    assert!(result.models.items.len() <= 50);
                    if case.starts_with("ninety_days") {
                        let expected_groups = match (view, grouping) {
                            (OperationsView::Request, OperationsGrouping::Physical) => 101,
                            (OperationsView::Component, OperationsGrouping::Physical) => 100,
                            (OperationsView::Request, OperationsGrouping::Logical) => 8,
                            _ => 7,
                        };
                        assert_eq!(result.models.total, expected_groups);
                        assert_eq!(result.resources.providers, 9);
                        assert_eq!(result.resources.models, 99);
                        if view == OperationsView::Request {
                            let success:u64=scalar(database,&format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record r WHERE received_at>={} AND received_at<{} AND status='SUCCESS'",range.start_ms,range.end_ms)).parse().unwrap();
                            let quality = result
                                .current
                                .totals
                                .quality
                                .total_duration
                                .histogram
                                .snapshot();
                            assert_eq!(quality.count, success);
                            assert_eq!(quality.sum_ms, u128::from(success) * 100);
                        } else {
                            assert_eq!(result.current.totals.quality, Default::default());
                        }
                    }
                    if sample == 0 {
                        println!(
                            "{}",
                            serde_json::json!({"backend":backend.name(),"requests":fixture.requests(),"case":case,"view":format!("{view:?}"),"grouping":format!("{grouping:?}"),"cold_ms":elapsed.as_secs_f64()*1000.0})
                        );
                    } else {
                        samples.push(elapsed.as_secs_f64() * 1000.0);
                    }
                }
                let native = StatisticsRepository::operations_native_plans(runtime, query.clone())
                    .await
                    .unwrap();
                for item in native {
                    println!(
                        "{}",
                        serde_json::json!({"backend":backend.name(),"requests":fixture.requests(),"case":case,"view":format!("{view:?}"),"grouping":format!("{grouping:?}"),"native_statement":item.statement,"sql":item.sql,"parameters":item.parameters,"native_plan":item.lines})
                    );
                }
                samples.sort_by(f64::total_cmp);
                println!(
                    "{}",
                    serde_json::json!({"backend":backend.name(),"requests":fixture.requests(),"case":case,"view":format!("{view:?}"),"grouping":format!("{grouping:?}"),"hot_samples":20,"min_ms":samples[0],"p50_ms":samples[9],"p95_ms":samples[18],"max_ms":samples[19],"peak_rss_kib":super::rebuild::peak_rss()})
                );
            }
        }
    }
    assert_eq!(super::rebuild::source_digest(database, fixture), before);
}
