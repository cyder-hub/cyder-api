use super::*;
use cyder_database::statistics::{
    StatisticsBucketRange, StatisticsRepository, StatisticsSelfHistoryOptionsQuery,
    StatisticsSelfOptionKind, StatisticsSelfPage, StatisticsSelfUsageQuery,
    StatisticsSelfUsageSnapshot,
};
use cyder_domain::{
    enums::RequestOperation,
    statistics::{
        StatisticsGranularity, StatisticsTimezone,
        self_statistics::{
            SelfStatisticsFilters, SelfStatisticsGroup, SelfStatisticsModelFilter,
            SelfStatisticsPreset, SelfStatisticsTotals,
        },
    },
};
use diesel::sql_types::BigInt;
use std::{collections::BTreeMap, time::Instant};

pub fn query(
    fixture: &Fixture,
    user_index: usize,
    preset: SelfStatisticsPreset,
    filters: SelfStatisticsFilters,
) -> StatisticsSelfUsageQuery {
    let range = preset
        .resolve(StatisticsTimezone::parse("UTC").unwrap(), fixture.as_of_ms)
        .unwrap();
    let width = match StatisticsGranularity::for_range(range) {
        StatisticsGranularity::FiveMinute => 300_000,
        StatisticsGranularity::Hour => 3_600_000,
        StatisticsGranularity::Day => DAY_MS,
        StatisticsGranularity::Month => unreachable!(),
    };
    let mut buckets = Vec::new();
    let mut start = range.start_ms;
    while start < range.end_ms {
        let end = ((start / width + 1) * width).min(range.end_ms);
        buckets.push(StatisticsBucketRange {
            start_ms: start,
            end_ms: end,
        });
        start = end;
    }
    StatisticsSelfUsageQuery {
        user_id: fixture.users[user_index],
        from_ms: range.start_ms,
        to_ms: range.end_ms,
        filters,
        buckets,
        physical_page: StatisticsSelfPage {
            limit: 100,
            offset: 0,
        },
        logical_page: StatisticsSelfPage {
            limit: 100,
            offset: 0,
        },
    }
}

pub fn combined(logical: bool) -> SelfStatisticsFilters {
    SelfStatisticsFilters {
        model: Some(if logical {
            SelfStatisticsModelFilter::Logical { id: 60001 }
        } else {
            SelfStatisticsModelFilter::Physical { id: 4051 }
        }),
        api_key_id: Some(8000),
        operation: Some(RequestOperation::Conversation),
    }
}

fn dimensions(n: i64) -> (Option<i64>, Option<i64>) {
    if n % 97 == 0 {
        return (None, None);
    }
    let logical = (n % 7 > 0).then_some(60000 + n % 7);
    let model = if n % 7 > 0 {
        (if n > 500000 { 50 } else { 0 }) + n % 7
    } else {
        (n / 6) % 100
    };
    (Some(4000 + model), logical)
}

fn operation(n: i64) -> RequestOperation {
    [
        RequestOperation::Conversation,
        RequestOperation::Embedding,
        RequestOperation::Rerank,
        RequestOperation::ImageGeneration,
        RequestOperation::ImageEdit,
        RequestOperation::CountTokens,
    ][((n / 600) % 6) as usize]
}

fn contribution(n: i64) -> SelfStatisticsTotals {
    let mut totals = SelfStatisticsTotals::default();
    match n % 50 {
        0 => totals.requests.error_count = 1,
        1 => totals.requests.cancelled_count = 1,
        _ => totals.requests.success_count = 1,
    }
    totals.wallet.unknown_requests = 1;
    if n % 97 != 0 {
        totals.tokens.uncached_input.add(Some(5)).unwrap();
        totals.tokens.cache_write_input.add(Some(1)).unwrap();
        totals.tokens.cache_read_input.add(Some(2)).unwrap();
        totals
            .tokens
            .output
            .add((n % 17 != 0).then_some(3))
            .unwrap();
        totals
            .tokens
            .cache_ratio
            .add_component(Some(5), Some(1), Some(2))
            .unwrap();
        if n % 13 == 0 {
            totals.tokens.uncached_input.add(Some(2)).unwrap();
            totals.tokens.output.add(Some(1)).unwrap();
        }
    }
    totals
}

pub struct Expected {
    pub totals: SelfStatisticsTotals,
    pub trend: Vec<SelfStatisticsTotals>,
    pub physical: BTreeMap<(String, i64), SelfStatisticsTotals>,
    pub logical: BTreeMap<(String, i64), SelfStatisticsTotals>,
    pub options: BTreeMap<String, BTreeMap<i64, (i64, String)>>,
}

pub fn expected(fixture: &Fixture, query: &StatisticsSelfUsageQuery) -> Expected {
    let currency = if query.user_id == fixture.users[0] {
        AccountCurrency::Usd
    } else {
        AccountCurrency::Cny
    };
    let zero = SelfStatisticsTotals {
        wallet: cyder_domain::statistics::self_statistics::SelfStatisticsWalletTotals {
            currency: Some(currency),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut out = Expected {
        totals: zero,
        trend: vec![zero; query.buckets.len()],
        physical: BTreeMap::new(),
        logical: BTreeMap::new(),
        options: BTreeMap::new(),
    };
    for n in 1..=REQUESTS {
        let received = fixture.history_start + (n - 1) * STEP_MS;
        let user = fixture.users[(n % 2) as usize];
        // Even request numbers belong to User 0.
        if user != query.user_id || received < query.from_ms || received >= query.to_ms {
            continue;
        }
        let (physical, logical) = dimensions(n);
        if query
            .filters
            .api_key_id
            .is_some_and(|id| id != 8000 + n % 6)
            || query.filters.operation.is_some_and(|op| op != operation(n))
        {
            continue;
        }
        if query.filters.model.is_some_and(|model| match model {
            SelfStatisticsModelFilter::Physical { id } => physical != Some(id),
            SelfStatisticsModelFilter::Logical { id } => logical != Some(id),
        }) {
            continue;
        }
        let delta = contribution(n);
        out.totals.merge(delta).unwrap();
        let index = query.buckets.partition_point(|b| b.end_ms <= received);
        out.trend[index].merge(delta).unwrap();
        let key = physical.map_or(("UNKNOWN".into(), 0), |id| ("PHYSICAL".into(), id));
        out.physical
            .entry(key)
            .or_insert(zero)
            .merge(delta)
            .unwrap();
        let key = logical.map_or_else(
            || {
                if physical.is_some() {
                    ("PHYSICAL_DIRECT".into(), 0)
                } else {
                    ("UNKNOWN".into(), 0)
                }
            },
            |id| ("LOGICAL".into(), id),
        );
        out.logical.entry(key).or_insert(zero).merge(delta).unwrap();
        if let Some(id) = physical {
            let name = if n > 500000 {
                format!("Renamed Model {}", id - 4000)
            } else if id <= 4001 {
                "Shared Frozen Name".into()
            } else {
                format!("Original Model {}", id - 4000)
            };
            out.options
                .entry("PHYSICAL".into())
                .or_default()
                .insert(id, (n, name));
        }
        if let Some(id) = logical {
            let name = format!(
                "{} Alias {}",
                if n > 500000 { "Renamed" } else { "Original" },
                id - 60000
            );
            out.options
                .entry("LOGICAL".into())
                .or_default()
                .insert(id, (n, name));
        }
        let id = 8000 + n % 6;
        out.options
            .entry("API_KEY".into())
            .or_default()
            .insert(id, (n, format!("Historical Capacity Key {}", n % 6)));
        let op = operation(n);
        out.options
            .entry("OPERATION".into())
            .or_default()
            .insert(op as i64, (n, op.as_str().into()));
    }
    out
}

fn group_key(group: &SelfStatisticsGroup) -> (String, i64) {
    match group {
        SelfStatisticsGroup::Physical(id) => ("PHYSICAL".into(), *id),
        SelfStatisticsGroup::Logical(id) => ("LOGICAL".into(), *id),
        SelfStatisticsGroup::PhysicalDirect => ("PHYSICAL_DIRECT".into(), 0),
        SelfStatisticsGroup::Unknown => ("UNKNOWN".into(), 0),
    }
}

pub fn snapshot(
    snapshot: &StatisticsSelfUsageSnapshot,
    query: &StatisticsSelfUsageQuery,
    expected: &Expected,
) {
    assert!(snapshot.coverage_complete);
    assert_eq!(snapshot.projection.pending_count, 0);
    assert_eq!(snapshot.totals, expected.totals);
    assert_eq!(snapshot.trend, expected.trend);
    assert!(snapshot.trend.len() <= 1000);
    for (actual, wanted) in [
        (&snapshot.physical, &expected.physical),
        (&snapshot.logical, &expected.logical),
    ] {
        assert_eq!(actual.total, wanted.len() as i64);
        assert!(actual.items.len() <= 100);
        let mut ordered = wanted.iter().collect::<Vec<_>>();
        ordered.sort_by(|(left_id, left), (right_id, right)| {
            right
                .requests
                .total_count()
                .unwrap()
                .cmp(&left.requests.total_count().unwrap())
                .then_with(|| left_id.cmp(right_id))
        });
        let offset = usize::try_from(actual.page.offset)
            .unwrap()
            .min(ordered.len());
        let selected = &ordered[offset..(offset + actual.page.limit as usize).min(ordered.len())];
        assert_eq!(actual.items.len(), selected.len());
        for (row, (identity, totals)) in actual.items.iter().zip(selected) {
            assert_eq!(&group_key(&row.group), *identity);
            assert_eq!(&row.totals, *totals);
            let kind = match row.group {
                SelfStatisticsGroup::Physical(_) => Some("PHYSICAL"),
                SelfStatisticsGroup::Logical(_) => Some("LOGICAL"),
                _ => None,
            };
            if let Some(kind) = kind {
                assert_eq!(
                    row.name.as_ref().unwrap(),
                    &expected.options[kind][&identity.1].1
                );
            } else {
                assert!(row.name.is_none());
            }
        }
    }
    assert_eq!(snapshot.physical.page, query.physical_page);
    assert_eq!(snapshot.logical.page, query.logical_page);
}

pub fn distribution(backend: Backend, case: &str, cold: f64, mut samples: Vec<f64>) {
    samples.sort_by(f64::total_cmp);
    assert_eq!(samples.len(), 20);
    let max = samples[19];
    println!(
        "{}",
        serde_json::json!({"backend":backend.name(),"case":case,"cache":"repository-direct","cold_ms":cold,"p50_ms":samples[9],"p95_ms":samples[18],"max_ms":max,"samples_ms":samples})
    );
    assert!(
        cold < 3000.0,
        "{case} cold read exceeded 3 seconds: {cold}ms"
    );
    assert!(max < 3000.0, "{case} read exceeded 3 seconds: {max}ms");
}

#[derive(QueryableByName)]
struct SqlitePlan {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    parent: i64,
    #[diesel(sql_type=Text)]
    detail: String,
}
#[derive(QueryableByName)]
struct PgPlan {
    #[diesel(sql_type=Text,column_name="QUERY PLAN")]
    plan: String,
}

pub fn plans(
    database: &TestDatabase,
    backend: Backend,
    case: &str,
    statements: Vec<(String, String)>,
) {
    for (name, sql) in statements {
        let plan = match backend {
            Backend::Sqlite => diesel::sql_query(format!("EXPLAIN QUERY PLAN {sql}"))
                .load::<SqlitePlan>(
                    &mut SqliteConnection::establish(database.database_url()).unwrap(),
                )
                .unwrap()
                .into_iter()
                .map(|r| format!("{}:{} {}", r.id, r.parent, r.detail))
                .collect::<Vec<_>>(),
            Backend::Postgres => diesel::sql_query(format!("EXPLAIN {sql}"))
                .load::<PgPlan>(&mut PgConnection::establish(database.database_url()).unwrap())
                .unwrap()
                .into_iter()
                .map(|r| r.plan)
                .collect::<Vec<_>>(),
        };
        assert!(
            sql.contains("user_id")
                && (sql.contains("received_at") || sql.contains("bucket_start_ms"))
        );
        assert!(
            plan.iter()
                .any(|p| p.contains("idx_request_record_user_received_at")
                    || p.contains("idx_statistics_self_")
                    || p.contains("idx_statistics_ingest"))
                || (plan.iter().any(|p| p.contains("idx_api_key_user"))
                    && plan.iter().any(|p| p.contains("idx_request_record_api_key")
                        && (p.contains("received_at>?") || p.contains("received_at >=")))),
            "no bounded subject/source index in {case}/{name}: {plan:?}"
        );
        if matches!(backend, Backend::Sqlite) {
            assert!(
                !plan.iter().any(|p| p.ends_with("SCAN r")),
                "unbounded source scan in {case}/{name}: {plan:?}"
            );
        }
        if matches!(backend, Backend::Postgres)
            && case == "ThisMonth/short-month-many-buckets"
            && name == "trend"
        {
            assert!(
                !plan
                    .iter()
                    .any(|line| line.contains("Seq Scan on request_record ")
                        || line.contains("Seq Scan on statistics_self_minute ")),
                "short-month trend scanned retained history before bucket bounds: {plan:?}"
            );
            assert!(
                plan.iter().any(|line| line.contains("Index Cond:")
                    && line.contains("bucket_start_ms >=")
                    && line.contains("bucket_start_ms <")),
                "short-month trend lacks a bounded time index: {plan:?}"
            );
        }
        println!(
            "{}",
            serde_json::json!({"backend":backend.name(),"case":case,"statement":name,"sql":sql,"plan":plan})
        );
    }
}

pub async fn run_reads(database: &TestDatabase, backend: Backend, fixture: &Fixture) {
    println!(
        "{}",
        serde_json::json!({"backend":backend.name(),"database_version":scalar(database, match backend { Backend::Sqlite => "SELECT sqlite_version() AS value", Backend::Postgres => "SELECT current_setting('server_version')::text AS value"}),"environment":std::env::consts::ARCH,"os":std::env::consts::OS,"cpu":std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default().lines().find(|s|s.starts_with("model name")).unwrap_or("unknown"),"peak_resident_kib":cyder_database::test_support::process_peak_resident_kib()})
    );
    // The original failure was a short month with hundreds of five-minute
    // display buckets, unlike the end-of-month ranges below. Keep the same
    // million facts and independently verify every result under a clipped as_of.
    let mut short = fixture.clone();
    short.as_of_ms = chrono::DateTime::parse_from_rfc3339("2026-10-02T06:12:27.123Z")
        .unwrap()
        .timestamp_millis();
    let regression = query(
        &short,
        0,
        SelfStatisticsPreset::ThisMonth,
        SelfStatisticsFilters::default(),
    );
    assert!(regression.buckets.len() > 300);
    let wanted = expected(&short, &regression);
    assert!(wanted.totals.requests.total_count().unwrap() > 0);
    let case = "ThisMonth/short-month-many-buckets";
    plans(
        database,
        backend,
        case,
        StatisticsRepository::self_usage_sql_for_test(&regression, AccountCurrency::Usd).unwrap(),
    );
    let mut cold = 0.0;
    let mut times = Vec::new();
    for sample in 0..=20 {
        let started = Instant::now();
        let value = StatisticsRepository::self_usage_snapshot(database, regression.clone())
            .await
            .unwrap();
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        snapshot(&value, &regression, &wanted);
        if sample == 0 {
            cold = ms;
        } else {
            times.push(ms);
        }
    }
    distribution(backend, case, cold, times);
    for preset in SelfStatisticsPreset::ALL {
        for (suffix, filters) in [
            ("all", SelfStatisticsFilters::default()),
            ("physical-key-operation", combined(false)),
            ("logical-key-operation", combined(true)),
        ] {
            let query = query(fixture, 0, preset, filters);
            let expected = expected(fixture, &query);
            assert!(
                expected.totals.requests.total_count().unwrap() > 0,
                "fixture has an empty acceptance case {preset:?}/{suffix}"
            );
            let case = format!("{preset:?}/{suffix}");
            plans(
                database,
                backend,
                &case,
                StatisticsRepository::self_usage_sql_for_test(&query, AccountCurrency::Usd)
                    .unwrap(),
            );
            let started = Instant::now();
            let first = StatisticsRepository::self_usage_snapshot(database, query.clone())
                .await
                .unwrap();
            let cold = started.elapsed().as_secs_f64() * 1000.0;
            snapshot(&first, &query, &expected);
            let mut samples = Vec::new();
            for _ in 0..20 {
                let started = Instant::now();
                let value = StatisticsRepository::self_usage_snapshot(database, query.clone())
                    .await
                    .unwrap();
                samples.push(started.elapsed().as_secs_f64() * 1000.0);
                snapshot(&value, &query, &expected);
            }
            distribution(backend, &case, cold, samples);
        }
        let base = query(fixture, 0, preset, SelfStatisticsFilters::default());
        let wanted = expected(fixture, &base);
        for (kind, name) in [
            (StatisticsSelfOptionKind::Physical, "PHYSICAL"),
            (StatisticsSelfOptionKind::Logical, "LOGICAL"),
            (StatisticsSelfOptionKind::ApiKey, "API_KEY"),
            (StatisticsSelfOptionKind::Operation, "OPERATION"),
        ] {
            let query = StatisticsSelfHistoryOptionsQuery {
                user_id: base.user_id,
                from_ms: base.from_ms,
                to_ms: base.to_ms,
                kind,
                search: String::new(),
                page: StatisticsSelfPage {
                    limit: 20,
                    offset: 0,
                },
            };
            let expected_total = wanted.options.get(name).map_or(0, |v| v.len()) as i64;
            let case = format!("{preset:?}/context-{name}");
            plans(
                database,
                backend,
                &case,
                StatisticsRepository::self_history_sql_for_test(&query).unwrap(),
            );
            let mut times = Vec::new();
            let mut cold = 0.0;
            for sample in 0..=20 {
                let started = Instant::now();
                let value = StatisticsRepository::self_history_options(database, query.clone())
                    .await
                    .unwrap();
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                assert_eq!(value.total, expected_total);
                assert!(value.items.len() <= 20);
                for row in value.items {
                    assert!(
                        wanted.options[name]
                            .values()
                            .any(|(_, label)| label == &row.name)
                    );
                }
                if sample == 0 {
                    cold = ms
                } else {
                    times.push(ms)
                }
            }
            distribution(backend, &case, cold, times);
        }
        // Maximum physical cardinality is 101: all 100 IDs plus unknown.
        // Each extra page remains a complete snapshot and has independent bounds.
        for offset in [20, 100] {
            let mut page = base.clone();
            page.physical_page = StatisticsSelfPage { limit: 20, offset };
            page.logical_page = StatisticsSelfPage {
                limit: 2,
                offset: 2,
            };
            let case = format!("{preset:?}/dual-pagination-{offset}");
            let mut times = Vec::new();
            let mut cold = 0.0;
            for sample in 0..=20 {
                let started = Instant::now();
                let value = StatisticsRepository::self_usage_snapshot(database, page.clone())
                    .await
                    .unwrap();
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                snapshot(&value, &page, &wanted);
                assert!(value.physical.items.len() <= 20);
                assert!(value.logical.items.len() <= 2);
                if sample == 0 {
                    cold = ms
                } else {
                    times.push(ms)
                }
            }
            distribution(backend, &case, cold, times);
        }
    }
    let user_b = query(
        fixture,
        1,
        SelfStatisticsPreset::LastThirtyDays,
        SelfStatisticsFilters::default(),
    );
    let wanted = expected(fixture, &user_b);
    snapshot(
        &StatisticsRepository::self_usage_snapshot(database, user_b.clone())
            .await
            .unwrap(),
        &user_b,
        &wanted,
    );
    let mut foreign = user_b.clone();
    foreign.filters.api_key_id = Some(8000);
    let wanted = expected(fixture, &foreign);
    snapshot(
        &StatisticsRepository::self_usage_snapshot(database, foreign.clone())
            .await
            .unwrap(),
        &foreign,
        &wanted,
    );
    assert_eq!(wanted.totals.requests.total_count().unwrap(), 0);
}
