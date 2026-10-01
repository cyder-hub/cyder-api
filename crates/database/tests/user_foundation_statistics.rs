#[path = "fixtures/user_foundation_baseline/mod.rs"]
#[allow(dead_code)]
mod baseline;
#[path = "fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod transition;

use baseline::accounting::snapshot::rows;
use cyder_database::{
    TestDatabase,
    api_key::ApiKeyIssuance,
    catalog_v2::CatalogV2Repository,
    credit_account::CreditAccountRepository,
    query_v2::{QueryV2Repository, RequestListFiltersV2},
    runtime::DatabaseWorkload,
    statistics::{
        StatisticsBucketRange, StatisticsEntityKind, StatisticsMoneyKind, StatisticsRepository,
    },
    terminal_v20::{TerminalPersistOutcomeV20, TerminalRequestInputV20, TerminalStoreV20},
    user::{CreateUserKeyInput, UserKeyRepository, UserRepository},
};
use cyder_domain::{
    cost::analysis::CostAnalysisTimeRange,
    credit::settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
    request_evidence::{
        v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
        v20::{EvidenceEnvelopeV20, EvidenceEnvelopeV20Input},
    },
    statistics::{MoneyMetric, StatisticsFilters},
    user::UserIdentity,
};

fn owner(database: &TestDatabase, key_id: i64) -> i64 {
    rows(
        database,
        &format!("SELECT CAST(user_id AS TEXT) AS value FROM api_key WHERE id={key_id}"),
    )[0]
    .parse::<i64>()
    .unwrap()
}

async fn assert_user_key_filters_share_retained_facts(database: &TestDatabase) {
    baseline::seed(database).await;
    assert!(transition::apply(database, false).unwrap());
    let end = rows(
        database,
        "SELECT CAST(MAX(received_at)+1 AS TEXT) AS value FROM request_record",
    )[0]
    .parse::<i64>()
    .unwrap();
    let range = 0..end;
    let user50 = owner(database, 50);
    let user60 = owner(database, 60);
    assert_ne!(user50, user60);
    if matches!(
        database.backend(),
        cyder_database::runtime::DatabaseBackendKind::Sqlite
    ) {
        let raw = database.sqlite_query_plan(&format!("SELECT COUNT(*) FROM request_record r WHERE r.user_id={user50} AND r.received_at>=0 AND r.received_at<{end}"));
        assert!(
            raw.iter()
                .any(|step| step.contains("idx_request_record_user_received_at")),
            "User request read must use its received-at index: {raw:?}"
        );
        let rollup = database.sqlite_query_plan(&format!("SELECT COUNT(*) FROM statistics_request_day r WHERE r.api_key_id IN (SELECT id FROM api_key WHERE user_id={user50}) AND r.bucket_start_ms>=0 AND r.bucket_start_ms<{end}"));
        assert!(
            rollup.iter().any(|step| step.contains("idx_api_key_user")),
            "User rollup owner lookup must use its Key index: {rollup:?}"
        );
    }
    let user = StatisticsFilters {
        user_id: Some(user50),
        ..Default::default()
    };
    let key = StatisticsFilters {
        api_key_id: Some(50),
        ..Default::default()
    };
    let cross = StatisticsFilters {
        user_id: Some(user50),
        api_key_id: Some(60),
        ..Default::default()
    };
    let user_requests =
        StatisticsRepository::request_exact_totals(database, range.start, range.end, user)
            .await
            .unwrap();
    assert_eq!(
        user_requests,
        StatisticsRepository::request_exact_totals(database, range.start, range.end, key)
            .await
            .unwrap()
    );
    assert!(user_requests.total_count().unwrap() > 0);
    assert_eq!(
        StatisticsRepository::request_exact_totals(database, range.start, range.end, cross)
            .await
            .unwrap()
            .total_count()
            .unwrap(),
        0
    );
    let listed = QueryV2Repository::list_requests_numbered(
        database,
        RequestListFiltersV2 {
            user_id: Some(user50),
            ..Default::default()
        },
        i64::MAX,
        1,
        100,
    )
    .await
    .unwrap();
    let attributions = UserRepository::request_attributions(
        database,
        &listed
            .items
            .iter()
            .map(|item| item.record_id)
            .collect::<Vec<_>>(),
    )
    .await
    .unwrap();
    assert_eq!(attributions.len(), listed.items.len());
    assert!(attributions.iter().all(|item| item.user_id == user50));
    assert!(!listed.items.is_empty());
    assert!(listed.items.iter().all(|item| item.api_key_id == 50));
    let crossed = QueryV2Repository::list_requests_numbered(
        database,
        RequestListFiltersV2 {
            user_id: Some(user50),
            api_key_id: Some(60),
            ..Default::default()
        },
        i64::MAX,
        1,
        100,
    )
    .await
    .unwrap();
    assert!(crossed.items.is_empty());
    assert_eq!(
        StatisticsRepository::request_exact_totals(
            database,
            range.start,
            range.end,
            StatisticsFilters {
                user_id: Some(user60),
                ..Default::default()
            }
        )
        .await
        .unwrap(),
        StatisticsRepository::request_exact_totals(
            database,
            range.start,
            range.end,
            StatisticsFilters {
                api_key_id: Some(60),
                ..Default::default()
            }
        )
        .await
        .unwrap()
    );
    assert_eq!(
        StatisticsRepository::usage_exact_totals(database, range.start, range.end, user)
            .await
            .unwrap(),
        StatisticsRepository::usage_exact_totals(database, range.start, range.end, key)
            .await
            .unwrap()
    );
    for metric in [MoneyMetric::Valuation, MoneyMetric::WalletDebit] {
        assert_eq!(
            StatisticsRepository::money_exact_totals(
                database,
                range.start,
                range.end,
                user,
                metric
            )
            .await
            .unwrap(),
            StatisticsRepository::money_exact_totals(database, range.start, range.end, key, metric)
                .await
                .unwrap()
        );
    }
    let snapshot = StatisticsRepository::request_user_snapshot(
        database,
        range.start,
        range.end,
        user,
        MoneyMetric::Valuation,
        vec![StatisticsBucketRange {
            start_ms: range.start,
            end_ms: range.end,
        }],
        10,
    )
    .await
    .unwrap();
    assert_eq!(snapshot.requests, user_requests);
    let user_view = snapshot.user.as_ref().unwrap();
    assert_eq!(user_view.resources.users, 3);
    assert_eq!(user_view.resources.enabled_users, 2);
    let counts = UserRepository::resource_counts(database).await.unwrap();
    assert_eq!(counts.users, 3);
    assert_eq!(counts.enabled_users, 2);
    assert_eq!(user_view.ranks.request_count.len(), 1);
    assert_eq!(user_view.ranks.request_count[0].user_id, user50);
    assert_eq!(user_view.ranks.request_count[0].totals, user_requests);
    let options = StatisticsRepository::entity_options(
        database,
        StatisticsEntityKind::User,
        String::new(),
        0,
        10,
    )
    .await
    .unwrap();
    assert_eq!(options.items.len(), 3);
    assert!(options.items.iter().any(|option| option.id == user50));
    assert_eq!(snapshot.request_trend, [user_requests]);
    assert_eq!(
        snapshot.usage,
        StatisticsRepository::usage_exact_totals(database, range.start, range.end, user)
            .await
            .unwrap()
    );
    assert!(
        snapshot
            .request_ranks
            .api_key_count
            .iter()
            .all(|rank| rank.stable_id == 50)
    );
    assert!(
        snapshot
            .token_ranks
            .api_key
            .iter()
            .all(|rank| rank.stable_id == 50)
    );
    assert!(
        snapshot
            .money_ranks
            .api_key
            .iter()
            .all(|rank| rank.stable_id == 50)
    );
    database.runtime().close_and_drain().await;
}

async fn assert_multi_key_user_rank_and_recovery(database: &TestDatabase) {
    let sources = baseline::seed(database).await;
    transition::v19::seed(database, &sources).await;
    assert!(transition::apply(database, false).unwrap());
    transition::install_key_policy_for_test(database, 100).await;
    transition::install_sensitive_content_for_test(database).await;
    let user_id = owner(database, 50);
    let issuance = ApiKeyIssuance::new(
        database.runtime().id_generator().generate_id(),
        "cyder-statistics-child-secret",
        None,
    );
    let child = UserKeyRepository::issue(
        database.runtime().as_ref(),
        CreateUserKeyInput {
            user_id,
            name: "statistics_child".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: 1,
        },
        &issuance,
    )
    .await
    .unwrap();
    assert_eq!(child.account_id, 70);
    let profile = CatalogV2Repository::get_accounting_profile(database, 42)
        .await
        .unwrap();
    let source = sources
        .iter()
        .find(|source| source.record_id == 1004)
        .unwrap();
    let mut graph = transition::v19::input(source, &profile, 2204);
    let old = &graph.envelope;
    let mut record = old.request_record().clone();
    record.api_key_id = child.id;
    record
        .execution
        .as_mut()
        .unwrap()
        .credit
        .as_mut()
        .unwrap()
        .api_key_id = child.id;
    let context = old.rating_context().unwrap().clone();
    let settlement = TerminalCreditSettlementDraftV3::from_cost_fact(
        old.cost_fact().unwrap(),
        &context,
        Some(CreditSettlementAccountV3 {
            api_key_id: child.id,
            credit_account_id: 70,
            account_currency: cyder_domain::credit::AccountCurrency::Usd,
        }),
    )
    .unwrap();
    graph.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: record,
        usage_fact: old.usage_fact().clone(),
        rating_context: Some(context),
        cost_fact: old.cost_fact().cloned(),
        terminal_credit: settlement,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    graph.api_key_version_id = child.current_version_id;
    graph.api_key_credential_id = child.credential_id;
    let old = &graph.envelope;
    let name = rows(
        database,
        &format!("SELECT username AS value FROM users WHERE id={user_id}"),
    )[0]
    .clone();
    let identity = UserIdentity::try_new(user_id, &name).unwrap();
    let envelope = EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
        user_identity: identity,
        graph: EvidenceEnvelopeV19Input {
            request_record: old.request_record().clone(),
            usage_fact: old.usage_fact().clone(),
            rating_context: old.rating_context().cloned(),
            cost_fact: old.cost_fact().cloned(),
            terminal_credit: old.terminal_credit().cloned(),
            diagnostics: old.diagnostics().to_vec(),
            artifact_initial_manifests: old.artifact_initial_manifests().to_vec(),
        },
    })
    .unwrap();
    let terminal = TerminalRequestInputV20 {
        graph,
        envelope,
        sensitive_content_summary: None,
    };
    assert_eq!(
        TerminalStoreV20::persist(database.runtime().as_ref(), terminal.clone())
            .await
            .unwrap(),
        TerminalPersistOutcomeV20::Inserted
    );
    assert_eq!(
        TerminalStoreV20::persist(database.runtime().as_ref(), terminal)
            .await
            .unwrap(),
        TerminalPersistOutcomeV20::Existing
    );
    let runtime = database.runtime();
    assert_eq!(
        StatisticsRepository::ingest_request_participation(
            runtime.as_ref(),
            2204,
            1_700_000_000_000
        )
        .await
        .unwrap(),
        cyder_database::statistics::StatisticsIngestOutcome::Inserted
    );
    StatisticsRepository::ingest_usage(runtime.as_ref(), 2204, 1_700_000_000_000)
        .await
        .unwrap();
    for kind in [
        StatisticsMoneyKind::Valuation,
        StatisticsMoneyKind::WalletDebit,
    ] {
        StatisticsRepository::ingest_money_source(runtime.as_ref(), 2204, kind, 1_700_000_000_000)
            .await
            .unwrap();
    }
    let end = rows(
        database,
        "SELECT CAST(MAX(received_at)+1 AS TEXT) AS value FROM request_record",
    )[0]
    .parse::<i64>()
    .unwrap();
    let start = rows(
        database,
        "SELECT CAST(received_at AS TEXT) AS value FROM request_record WHERE record_id=2204",
    )[0]
    .parse::<i64>()
    .unwrap();
    let consumption = CreditAccountRepository::load_user_consumption_batch(
        runtime.as_ref(),
        &[user_id],
        CostAnalysisTimeRange::try_new(start, start + 1).unwrap(),
        DatabaseWorkload::Foreground,
    )
    .await
    .unwrap();
    assert_eq!(consumption.accounts.len(), 1);
    assert_eq!(consumption.accounts[0].account_id, 70);
    assert!(
        consumption
            .settlements
            .iter()
            .any(|row| row.api_key_id == 50)
    );
    assert!(
        consumption
            .settlements
            .iter()
            .any(|row| row.api_key_id == child.id && row.request_record_id == 2204)
    );
    assert!(
        consumption
            .debits
            .iter()
            .any(|row| row.api_key_id == child.id && row.request_record_id == 2204)
    );
    let user = StatisticsFilters {
        user_id: Some(user_id),
        ..Default::default()
    };
    let child_filter = StatisticsFilters {
        api_key_id: Some(child.id),
        ..Default::default()
    };
    let key50 = StatisticsFilters {
        api_key_id: Some(50),
        ..Default::default()
    };
    let child_total =
        StatisticsRepository::request_exact_totals(runtime.as_ref(), 0, end, child_filter)
            .await
            .unwrap();
    assert_eq!(child_total.total_count().unwrap(), 1);
    let parent_total = StatisticsRepository::request_exact_totals(runtime.as_ref(), 0, end, key50)
        .await
        .unwrap();
    let user_total = StatisticsRepository::request_exact_totals(runtime.as_ref(), 0, end, user)
        .await
        .unwrap();
    assert_eq!(
        user_total.total_count().unwrap(),
        parent_total.total_count().unwrap() + child_total.total_count().unwrap()
    );
    let mut key_usage = StatisticsRepository::usage_exact_totals(runtime.as_ref(), 0, end, key50)
        .await
        .unwrap();
    key_usage
        .merge(
            StatisticsRepository::usage_exact_totals(runtime.as_ref(), 0, end, child_filter)
                .await
                .unwrap(),
        )
        .unwrap();
    assert_eq!(
        StatisticsRepository::usage_exact_totals(runtime.as_ref(), 0, end, user)
            .await
            .unwrap(),
        key_usage
    );
    for metric in [MoneyMetric::Valuation, MoneyMetric::WalletDebit] {
        let mut keys =
            StatisticsRepository::money_exact_totals(runtime.as_ref(), 0, end, key50, metric)
                .await
                .unwrap();
        for (currency, total) in
            StatisticsRepository::money_exact_totals(runtime.as_ref(), 0, end, child_filter, metric)
                .await
                .unwrap()
        {
            keys.entry(currency).or_default().add(total).unwrap();
        }
        assert_eq!(
            StatisticsRepository::money_exact_totals(runtime.as_ref(), 0, end, user, metric)
                .await
                .unwrap(),
            keys
        );
    }
    assert_eq!(
        StatisticsRepository::request_exact_totals(
            runtime.as_ref(),
            0,
            end,
            StatisticsFilters {
                user_id: Some(user_id),
                api_key_id: Some(60),
                ..Default::default()
            }
        )
        .await
        .unwrap()
        .total_count()
        .unwrap(),
        0
    );
    let snapshot = StatisticsRepository::request_user_snapshot(
        runtime.as_ref(),
        0,
        end,
        StatisticsFilters::default(),
        MoneyMetric::Valuation,
        vec![StatisticsBucketRange {
            start_ms: 0,
            end_ms: end,
        }],
        10,
    )
    .await
    .unwrap();
    let rank = snapshot
        .user
        .as_ref()
        .unwrap()
        .ranks
        .request_count
        .iter()
        .find(|rank| rank.user_id == user_id)
        .unwrap();
    assert_eq!(rank.totals, user_total);
    assert_eq!(
        StatisticsRepository::ingest_request_participation(
            runtime.as_ref(),
            2204,
            1_700_000_000_001
        )
        .await
        .unwrap(),
        cyder_database::statistics::StatisticsIngestOutcome::Existing
    );
    UserKeyRepository::revoke(
        runtime.as_ref(),
        child.id,
        child.revision,
        1_700_000_000_005,
    )
    .await
    .unwrap();
    let after = StatisticsRepository::request_exact_totals(runtime.as_ref(), 0, end, user)
        .await
        .unwrap();
    assert_eq!(after, user_total);
    let before_usage = StatisticsRepository::usage_exact_totals(runtime.as_ref(), 0, end, user)
        .await
        .unwrap();
    let before_money = StatisticsRepository::money_exact_totals(
        runtime.as_ref(),
        0,
        end,
        user,
        MoneyMetric::WalletDebit,
    )
    .await
    .unwrap();
    StatisticsRepository::start_full_rebuild(runtime.as_ref(), 1_700_000_000_010)
        .await
        .unwrap();
    for _ in 0..16 {
        let progress =
            StatisticsRepository::scan_rebuild_batch(runtime.as_ref(), 2, 1_700_000_000_011)
                .await
                .unwrap();
        if progress.reached_upper_bound {
            break;
        }
    }
    for _ in 0..16 {
        let pending = StatisticsRepository::pending_items(runtime.as_ref(), 500)
            .await
            .unwrap();
        if pending.is_empty() {
            break;
        }
        for item in pending {
            assert_ne!(
                StatisticsRepository::ingest_pending_item(
                    runtime.as_ref(),
                    &item,
                    1_700_000_000_012
                )
                .await
                .unwrap(),
                cyder_database::statistics::StatisticsIngestOutcome::Pending
            );
        }
    }
    assert!(
        StatisticsRepository::complete_rebuild_if_drained(runtime.as_ref(), 1_700_000_000_013)
            .await
            .unwrap()
    );
    assert_eq!(
        StatisticsRepository::request_exact_totals(runtime.as_ref(), 0, end, user)
            .await
            .unwrap(),
        user_total
    );
    assert_eq!(
        StatisticsRepository::usage_exact_totals(runtime.as_ref(), 0, end, user)
            .await
            .unwrap(),
        before_usage
    );
    assert_eq!(
        StatisticsRepository::money_exact_totals(
            runtime.as_ref(),
            0,
            end,
            user,
            MoneyMetric::WalletDebit
        )
        .await
        .unwrap(),
        before_money
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_user_and_key_filters_intersect_on_retained_facts() {
    let database = TestDatabase::new_sqlite_default("user-foundation-statistics.sqlite").await;
    assert_user_key_filters_share_retained_facts(&database).await;
}

#[tokio::test]
async fn sqlite_multi_key_user_rank_and_recovery() {
    let database =
        TestDatabase::new_sqlite_default("user-foundation-statistics-multi.sqlite").await;
    assert_multi_key_user_rank_and_recovery(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_multi_key_user_rank_and_recovery() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_multi_key_user_rank_and_recovery(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_user_and_key_filters_intersect_on_retained_facts() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_user_key_filters_share_retained_facts(&database).await;
}
