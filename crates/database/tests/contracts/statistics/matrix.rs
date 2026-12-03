//! Finite input-row oracle for the current summary, filters and exact model pages.
use cyder_database::{
    TestDatabase,
    runtime::DatabaseMeasurement,
    statistics::{
        StatisticsOperationsPage, StatisticsRepository,
        facts::{
            FactRankMetric, StatisticsAdminModelsQuery, StatisticsAdminScope,
            StatisticsAdminSummary,
        },
    },
    terminal::{TerminalRequestInput, TerminalStore},
    test_support::terminal as fixture,
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    enums::*,
    request_evidence::facts::*,
    statistics::{
        StatisticsTimezone,
        admin_time::{AdminStatisticsTimePlan, AdminStatisticsTimeSelection},
        operations::*,
        quality::{QualityFailureCategory, QualityFailureEvidence, classify_quality_failure},
        request::{StatisticsGroup, StatisticsGrouping, UsageTotals},
    },
    usage::owners::OwnerUsageSummary,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
struct Owner {
    model: Option<i64>,
    provider: Option<i64>,
    primary: bool,
    usage: OwnerUsageSummary,
    money: OwnerMoney,
}
fn owners(input: &TerminalRecordInput) -> Vec<Owner> {
    std::iter::once(Owner {
        model: input.record.model_id.map(FactId::get),
        provider: input.record.provider_id.map(FactId::get),
        primary: true,
        usage: input.data.usage(),
        money: input.data.money(),
    })
    .chain(input.tools.iter().map(|tool| Owner {
        // The fixture creates model M's immutable version M+1.
        model: tool.model_version_id.map(|id| id.get() - 1),
        provider: input.record.provider_id.map(FactId::get),
        primary: false,
        usage: tool.usage(),
        money: tool.money(input.data.wallet_currency_code),
    }))
    .collect()
}
fn failure(r: &RequestRecordFact) -> Option<QualityFailureCategory> {
    classify_quality_failure(QualityFailureEvidence {
        status: r.status,
        code: r.error_code,
        dispatched: Some(r.upstream_request_sent_after_ms.is_some()),
        upstream_outcome: Some(r.upstream_outcome),
        upstream_http_status: r.upstream_http_status,
        user_known: true,
        primary_model_known: r.model_id.is_some(),
    })
    .map(|f| f.category)
}
fn parent_matches(r: &RequestRecordFact, f: OperationsFilters) -> bool {
    f.user_id.is_none_or(|id| r.user_id.get() == id)
        && f.api_key_id
            .is_none_or(|id| r.api_key_id.map(|key| key.get()) == Some(id))
        && f.primary_model_id
            .is_none_or(|id| r.model_id.map(FactId::get) == Some(id))
        && f.logical_model_id
            .is_none_or(|id| r.logical_model_id.map(FactId::get) == Some(id))
        && f.channel_api.is_none_or(|api| r.api_id == Some(api))
        && f.protocol.is_none_or(|v| r.downstream_protocol == v)
        && f.operation.is_none_or(|v| r.operation == v)
        && f.status.is_none_or(|v| r.status == v)
        && f.response_mode.is_none_or(|v| r.actual_response_mode == v)
        && f.source
            .is_none_or(|v| v == OperationsTrafficSource::Traffic)
        && f.failure_category.is_none_or(|v| failure(r) == Some(v))
}
fn owner_matches(owner: &Owner, f: OperationsFilters) -> bool {
    f.physical_model_id.is_none_or(|id| owner.model == Some(id))
        && f.provider_id.is_none_or(|id| owner.provider == Some(id))
}
fn summary(
    view: OperationsView,
    status: RequestRecordStatus,
    owners: &[Owner],
) -> StatisticsAdminSummary {
    let mut result = StatisticsAdminSummary::default();
    if owners.iter().any(|o| o.primary) {
        result.requests = OperationsRequestCounts::one(status);
    }
    if view == OperationsView::Request {
        result.usage =
            UsageTotals::observe_request(&owners.iter().map(|o| o.usage).collect::<Vec<_>>())
                .unwrap();
    } else {
        for owner in owners {
            result
                .usage
                .merge(UsageTotals::observe_owner(owner.usage).unwrap())
                .unwrap();
        }
    }
    for owner in owners {
        result.money.observe(owner.money).unwrap();
    }
    result
}
fn merge(target: &mut StatisticsAdminSummary, value: &StatisticsAdminSummary) {
    target.requests.merge(value.requests).unwrap();
    target.usage.merge(value.usage).unwrap();
    target.money.merge(&value.money).unwrap();
}
fn group(r: &RequestRecordFact, owner: &Owner, grouping: StatisticsGrouping) -> StatisticsGroup {
    match grouping {
        StatisticsGrouping::Provider => r
            .provider_id
            .map(|id| StatisticsGroup::Provider(id.get()))
            .unwrap_or(StatisticsGroup::Unknown),
        StatisticsGrouping::Physical => owner
            .model
            .map(StatisticsGroup::Physical)
            .unwrap_or(StatisticsGroup::Unknown),
        StatisticsGrouping::Logical => r
            .logical_model_id
            .map(|id| StatisticsGroup::Logical(id.get()))
            .unwrap_or(if owner.model.is_some() {
                StatisticsGroup::PhysicalDirect
            } else {
                StatisticsGroup::Unknown
            }),
    }
}
fn oracle(
    inputs: &[TerminalRecordInput],
    scope: &StatisticsAdminScope,
    grouping: StatisticsGrouping,
) -> (
    StatisticsAdminSummary,
    BTreeMap<StatisticsGroup, (StatisticsAdminSummary, Vec<Owner>)>,
) {
    let mut total = StatisticsAdminSummary::default();
    let mut groups = BTreeMap::<StatisticsGroup, (StatisticsAdminSummary, Vec<Owner>)>::new();
    for input in inputs {
        let r = &input.record;
        if r.received_at < scope.time.current.start_ms
            || r.received_at >= scope.time.current.end_ms
            || !parent_matches(r, scope.filters)
        {
            continue;
        }
        let mut selected = owners(input);
        if scope.view == OperationsView::Request {
            if !owner_matches(&selected[0], scope.filters) {
                continue;
            }
        } else {
            selected.retain(|owner| owner_matches(owner, scope.filters));
            if selected.is_empty() {
                continue;
            }
        }
        merge(&mut total, &summary(scope.view, r.status, &selected));
        let mut per_request = BTreeMap::<StatisticsGroup, Vec<Owner>>::new();
        if scope.view == OperationsView::Request {
            per_request.insert(group(r, &selected[0], grouping), selected);
        } else {
            for owner in selected {
                per_request
                    .entry(group(r, &owner, grouping))
                    .or_default()
                    .push(owner);
            }
        }
        for (group, selected) in per_request {
            let target = groups.entry(group).or_default();
            merge(&mut target.0, &summary(scope.view, r.status, &selected));
            target.1.extend(selected);
        }
    }
    (total, groups)
}
fn rank(value: &(StatisticsAdminSummary, Vec<Owner>), metric: FactRankMetric) -> Option<u128> {
    match metric {
        FactRankMetric::Requests => Some(value.0.requests.total().unwrap().into()),
        FactRankMetric::TotalTokens => value
            .1
            .iter()
            .any(|o| o.usage.flags.known(0))
            .then_some(value.0.usage.quantities[0].known_sum),
        FactRankMetric::Money(metric) => {
            let known = value.1.iter().any(|o| match metric {
                OperationsMoneyMetric::Valuation => o.money.pricing_currency.is_some(),
                OperationsMoneyMetric::Cost => {
                    !o.money
                        .accounting_flags
                        .contains(AccountingFlags::COST_INCLUDED)
                        || o.money.pricing_currency.is_some()
                }
                OperationsMoneyMetric::WalletDebit => true,
            });
            known.then(|| {
                value
                    .1
                    .iter()
                    .map(|o| match metric {
                        OperationsMoneyMetric::Valuation => o.money.usd_amount_picos.get() as u128,
                        OperationsMoneyMetric::Cost => {
                            if o.money
                                .accounting_flags
                                .contains(AccountingFlags::COST_INCLUDED)
                            {
                                o.money.usd_amount_picos.get() as u128
                            } else {
                                0
                            }
                        }
                        OperationsMoneyMetric::WalletDebit => {
                            if o.money.wallet_amount_picos.get() > 0 {
                                o.money.usd_amount_picos.get() as u128
                            } else {
                                0
                            }
                        }
                    })
                    .sum()
            })
        }
        _ => unreachable!("matrix uses the current model sort fields"),
    }
}
async fn verify(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tools(&db, 3).await;
    db.execute_transactional_fixture_batch("INSERT INTO logical_model(id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(70,71,'matrix-alias',0,1,1); INSERT INTO logical_model_version(id,logical_model_id,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(71,70,'matrix-alias',10,TRUE,'FOLLOW_TARGET',1)").await.unwrap();
    let mut inputs = Vec::new();
    for index in 0..6 {
        let value = match index {
            0 => fixture::input_with_tools(9850, AccountingMode::WalletAndCost, 3),
            1 | 2 => fixture::input_with_output(
                9850 + index,
                AccountingMode::WalletAndCost,
                None,
                i64::MAX as u64,
            ),
            _ => fixture::input_with_output(9850 + index, AccountingMode::WalletAndCost, None, 7),
        };
        let mut graph = value.terminal().input().clone();
        graph.artifacts.clear();
        if index == 0 || index == 5 {
            graph.record.logical_model_id = Some(FactId::try_new(70).unwrap());
            graph.record.logical_model_version_id = Some(FactId::try_new(71).unwrap());
        }
        let value = if index == 4 {
            graph.record.model_id = None;
            graph.record.model_version_id = None;
            graph.record.provider_id = None;
            graph.record.provider_version_id = None;
            graph.record.provider_credential_id = None;
            graph.record.api_id = None;
            graph.record.status = RequestRecordStatus::Cancelled;
            graph.record.visibility = ResponseVisibility::NotVisible;
            graph.record.actual_response_mode = ActualResponseMode::NotFormed;
            graph.record.upstream_outcome = UpstreamOutcome::NotDispatched;
            graph.record.upstream_http_status = None;
            graph.record.upstream_request_sent_after_ms = None;
            graph.data.first_response_body_after_ms = None;
            graph.data.first_token_after_ms = None;
            graph.data.detail_json =
                serde_json::from_value(serde_json::json!({"terminal_stage":"PRE_DISPATCH"}))
                    .unwrap();
            fixture::rated_input(graph, Default::default(), None)
        } else {
            if index == 3 {
                graph.record.status = RequestRecordStatus::Error;
                graph.record.visibility = ResponseVisibility::BodyStarted;
                graph.record.error_code = Some(ProxyErrorCode::DownstreamSendError);
                graph.record.actual_response_mode = ActualResponseMode::Streaming;
                graph.data.first_token_after_ms = Some(2);
            }
            TerminalRequestInput::new(
                TerminalRecord::try_new(graph).unwrap(),
                value.rated().clone(),
                value.pricing().cloned().map(Box::new),
                None,
            )
        };
        inputs.push(value.terminal().input().clone());
        TerminalStore::persist(&db, value).await.unwrap();
    }
    let time = AdminStatisticsTimePlan::at_anchor(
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
    .unwrap();
    let before = crate::support::snapshot(&db);
    let runtime = db.runtime();
    let measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(measurement.clone()));
    let mut filters = vec![
        OperationsFilters::default(),
        OperationsFilters {
            user_id: Some(8),
            ..Default::default()
        },
        OperationsFilters {
            physical_model_id: Some(20),
            primary_model_id: Some(10),
            provider_id: Some(1),
            ..Default::default()
        },
    ];
    macro_rules! filter {
        ($field:ident, $value:expr) => {
            filters.push(OperationsFilters {
                $field: Some($value),
                ..Default::default()
            });
        };
    }
    filter!(user_id, 7);
    filter!(api_key_id, 50);
    filter!(api_key_id, 999);
    filter!(primary_model_id, 10);
    filter!(logical_model_id, 70);
    filter!(physical_model_id, 10);
    filter!(physical_model_id, 20);
    filter!(provider_id, 99);
    filter!(channel_api, inputs[0].record.api_id.unwrap());
    filter!(protocol, DownstreamProtocol::Openai);
    filter!(operation, RequestOperation::Conversation);
    for status in [
        RequestRecordStatus::Success,
        RequestRecordStatus::Error,
        RequestRecordStatus::Cancelled,
    ] {
        filter!(status, status);
    }
    for mode in [
        ActualResponseMode::Streaming,
        ActualResponseMode::NonStreaming,
        ActualResponseMode::NotFormed,
    ] {
        filter!(response_mode, mode);
    }
    filter!(source, OperationsTrafficSource::Traffic);
    filter!(source, OperationsTrafficSource::FormalDiagnostic);
    filter!(failure_category, failure(&inputs[3].record).unwrap());
    for view in [OperationsView::Request, OperationsView::Component] {
        for filters in &filters {
            let scope = StatisticsAdminScope {
                time: time.clone(),
                view,
                filters: *filters,
            };
            let (expected, _) = oracle(&inputs, &scope, StatisticsGrouping::Physical);
            let current = StatisticsRepository::admin_current(&runtime, scope)
                .await
                .unwrap();
            assert_eq!(current.summary, expected, "{view:?}/{filters:?}");
            let mut trend = StatisticsAdminSummary::default();
            for bucket in current.trend {
                merge(&mut trend, &bucket);
            }
            assert_eq!(trend, expected);
        }
        let scope = StatisticsAdminScope {
            time: time.clone(),
            view,
            filters: Default::default(),
        };
        let (total, _) = oracle(&inputs, &scope, StatisticsGrouping::Physical);
        assert_eq!(total.requests.total().unwrap(), 6);
        assert!(total.usage.quantities[0].known_sum > i64::MAX as u128);
        for grouping in [
            StatisticsGrouping::Provider,
            StatisticsGrouping::Physical,
            StatisticsGrouping::Logical,
        ] {
            let (_, groups) = oracle(&inputs, &scope, grouping);
            for order in [
                FactRankMetric::Requests,
                FactRankMetric::TotalTokens,
                FactRankMetric::Money(OperationsMoneyMetric::Valuation),
                FactRankMetric::Money(OperationsMoneyMetric::Cost),
                FactRankMetric::Money(OperationsMoneyMetric::WalletDebit),
            ] {
                for descending in [false, true] {
                    let mut expected = groups.keys().copied().collect::<Vec<_>>();
                    expected.sort_by(|a, b| {
                        match (rank(&groups[a], order), rank(&groups[b], order)) {
                            (Some(a), Some(b)) => {
                                if descending {
                                    b.cmp(&a)
                                } else {
                                    a.cmp(&b)
                                }
                            }
                            (Some(_), None) => std::cmp::Ordering::Less,
                            (None, Some(_)) => std::cmp::Ordering::Greater,
                            (None, None) => std::cmp::Ordering::Equal,
                        }
                        .then_with(|| a.cmp(b))
                    });
                    for offset in [0, 1, 999] {
                        let actual = StatisticsRepository::admin_models(
                            &runtime,
                            StatisticsAdminModelsQuery {
                                scope: scope.clone(),
                                grouping,
                                order,
                                descending,
                                page: StatisticsOperationsPage { limit: 20, offset },
                            },
                        )
                        .await
                        .unwrap();
                        assert_eq!(actual.total, groups.len() as i64);
                        assert_eq!(
                            actual.rows.iter().map(|row| row.group).collect::<Vec<_>>(),
                            expected
                                .iter()
                                .skip(offset as usize)
                                .take(20)
                                .copied()
                                .collect::<Vec<_>>(),
                            "{view:?}/{grouping:?}/{order:?}/{descending}/{offset}"
                        );
                        for row in actual.rows {
                            assert_eq!(row.current, groups[&row.group].0);
                            assert!(row.previous.is_none());
                        }
                    }
                }
            }
        }
    }
    let measured = measurement.snapshot();
    assert_eq!(measured.request_json_read_statements, 0);
    assert_eq!(measured.writes, 0);
    assert!(measured.statistics_max_batch_rows <= 512);
    runtime.set_test_measurement(None);
    assert_eq!(crate::support::snapshot(&db), before);
    assert!(runtime.close_and_drain().await.completed);
    drop(db.startup_connection());
    assert_eq!(
        crate::support::snapshot(&db),
        before,
        "startup preserves committed financial facts, wallet and ledger IDs"
    );
}

both!(
    sqlite_input_oracle_all_filters_groups_sorts_and_pages,
    postgres_input_oracle_all_filters_groups_sorts_and_pages,
    verify
);
