use super::*;
use cyder_domain::{enums::RequestOperation, statistics::self_statistics::SelfStatisticsGroup};

fn logical_call(
    mut graph: TerminalRequestInputV19,
    name: &str,
    version: i64,
    suffix: bool,
) -> TerminalRequestInputV19 {
    graph.logical_model_id = Some(9001);
    graph.logical_model_version_id = Some(version);
    graph.requested_model_namespace = "LOGICAL".into();
    graph.base_requested_model_name = Some(name.into());
    graph.requested_model_name = if suffix {
        format!("{name}:debug")
    } else {
        name.into()
    };
    graph.requested_model_variant = if suffix { "SUFFIX" } else { "BASE" }.into();
    graph.resolved_patch_suffix = suffix.then(|| "debug".into());
    graph
}

async fn assert_frozen_reads(database: &TestDatabase) {
    let (_, sources) = current(database).await;
    install_mixed_profiles(database).await;
    database.execute_batch("BEGIN; INSERT INTO logical_model(id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(9001,9002,'old-100%_alias',0,1,1); INSERT INTO logical_model_version(id,logical_model_id,version_no,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(9002,9001,1,'old-100%_alias',10,TRUE,'FOLLOW_TARGET',1); COMMIT;").await.unwrap();
    let profile = CatalogV2Repository::get_accounting_profile(database, 42)
        .await
        .unwrap();
    let source = sources
        .iter()
        .find(|source| source.record_id == 1004)
        .unwrap();
    let mixed = sources
        .iter()
        .find(|source| source.record_id == 1003)
        .unwrap();
    let old = logical_call(
        transition::v19::mixed_input(database, mixed, source, 4601).await,
        "old-100%_alias",
        9002,
        false,
    );
    database.execute_batch("BEGIN; INSERT INTO logical_model_version(id,logical_model_id,version_no,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(9003,9001,2,'frozen-new',22,TRUE,'FOLLOW_TARGET',2); UPDATE logical_model SET current_version_id=9003,current_public_name='frozen-new',revision=revision+1,updated_at=2 WHERE id=9001; COMMIT;").await.unwrap();
    let new = logical_call(
        transition::v19::input(source, &profile, 4602),
        "frozen-new",
        9003,
        true,
    );
    let missing = logical_call(
        undispatched_logical(
            transition::v19::input(source, &profile, 4603),
            "frozen-new",
            9003,
        ),
        "frozen-new",
        9003,
        true,
    );
    let mut unknown = undispatched_logical(
        transition::v19::input(source, &profile, 4604),
        "unidentified",
        9003,
    );
    unknown.logical_model_id = None;
    unknown.logical_model_version_id = None;
    unknown.requested_model_namespace = "PHYSICAL".into();
    for graph in [new, missing, unknown, old] {
        TerminalStoreV20::persist(database, native(graph, database))
            .await
            .unwrap();
    }
    drain(database, 2).await;
    database.execute_batch("BEGIN; INSERT INTO logical_model_version(id,logical_model_id,version_no,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(9004,9001,3,'live-directory-name',12,FALSE,'FOLLOW_TARGET',3); UPDATE logical_model SET current_version_id=9004,current_public_name='live-directory-name',revision=revision+1,updated_at=3 WHERE id=9001; COMMIT;").await.unwrap();
    let facts = source_snapshot(database);
    let from = at("2026-09-23T00:00:00Z");
    let to = at("2026-09-24T00:00:00Z");
    let query = usage_query(database, from, to);
    let all = StatisticsRepository::self_usage_snapshot(database, query.clone())
        .await
        .unwrap();
    assert_eq!(all.totals.requests.total_count().unwrap(), 10);
    assert_eq!(all.totals.requests.cancelled_count, 2);
    assert_eq!(all.totals.wallet.known_debit_picos, 700);
    assert_eq!((all.physical.total, all.logical.total), (4, 3));
    assert_conservation(&all);
    let mut logical = query.clone();
    logical.filters = SelfStatisticsFilters {
        model: Some(SelfStatisticsModelFilter::Logical { id: 9001 }),
        api_key_id: Some(50),
        operation: Some(RequestOperation::Conversation),
    };
    let logical_result = StatisticsRepository::self_usage_snapshot(database, logical.clone())
        .await
        .unwrap();
    assert_eq!(logical_result.totals.requests.total_count().unwrap(), 3);
    assert_eq!(logical_result.totals.wallet.known_debit_picos, 240);
    assert_eq!(logical_result.logical.total, 1);
    assert_eq!(
        logical_result.logical.items[0].group,
        SelfStatisticsGroup::Logical(9001)
    );
    assert_eq!(
        logical_result.logical.items[0].name.as_deref(),
        Some("frozen-new")
    );
    assert_eq!(logical_result.physical.total, 3);
    assert_conservation(&logical_result);
    let mut physical = query.clone();
    physical.filters = SelfStatisticsFilters {
        model: Some(SelfStatisticsModelFilter::Physical { id: 10 }),
        api_key_id: Some(50),
        operation: Some(RequestOperation::Conversation),
    };
    let old_target = StatisticsRepository::self_usage_snapshot(database, physical)
        .await
        .unwrap();
    let old_label = old_target
        .logical
        .items
        .iter()
        .find(|row| row.group == SelfStatisticsGroup::Logical(9001))
        .unwrap();
    assert_eq!(old_label.name.as_deref(), Some("old-100%_alias"));
    assert_eq!(old_label.totals.requests.total_count().unwrap(), 1);
    assert_eq!(old_label.totals.wallet.known_debit_picos, 140);
    let center = source.received_at;
    let mut edge = usage_query(database, center - 1, center + 1);
    edge.filters = logical.filters;
    let edge = StatisticsRepository::self_usage_snapshot(database, edge)
        .await
        .unwrap();
    assert_eq!(edge.totals.requests.total_count().unwrap(), 2);
    assert_eq!(edge.logical.items[0].name.as_deref(), Some("frozen-new"));
    assert_conservation(&edge);
    let options_query = StatisticsSelfHistoryOptionsQuery {
        user_id: query.user_id,
        from_ms: from,
        to_ms: to,
        kind: StatisticsSelfOptionKind::Logical,
        search: String::new(),
        page: StatisticsSelfPage::default(),
    };
    let options = StatisticsRepository::self_history_options(database, options_query.clone())
        .await
        .unwrap();
    assert_eq!(options.total, 1);
    assert_eq!(options.items[0].name, "frozen-new");
    let mut historical = options_query.clone();
    historical.to_ms = at("2026-09-23T03:00:00Z");
    historical.search = "%_".into();
    let old_option = StatisticsRepository::self_history_options(database, historical)
        .await
        .unwrap();
    assert_eq!(old_option.total, 1);
    assert_eq!(old_option.items[0].name, "old-100%_alias");
    let mut literal = options_query.clone();
    literal.search = "%".into();
    assert_eq!(
        StatisticsRepository::self_history_options(database, literal)
            .await
            .unwrap()
            .total,
        0,
        "search wildcard characters are literal"
    );
    let mut key_options = options_query;
    key_options.kind = StatisticsSelfOptionKind::ApiKey;
    let keys_before = StatisticsRepository::self_history_options(database, key_options.clone())
        .await
        .unwrap();
    assert_eq!(keys_before.total, 1);
    assert_eq!(source_snapshot(database), facts);
    let revision = scalar(
        database,
        "SELECT CAST(revision AS TEXT) AS value FROM api_key WHERE id=50",
    );
    cyder_database::user::UserKeyRepository::revoke(database, 50, revision, NOW + 1000)
        .await
        .unwrap();
    let keys_after = StatisticsRepository::self_history_options(database, key_options)
        .await
        .unwrap();
    assert_eq!(
        keys_after, keys_before,
        "revoked Keys remain selectable from owned history"
    );
    let retained_after_revoke = StatisticsRepository::self_usage_snapshot(database, logical)
        .await
        .unwrap();
    assert_eq!(retained_after_revoke.totals, logical_result.totals);
    assert_eq!(retained_after_revoke.physical, logical_result.physical);
    assert_eq!(retained_after_revoke.logical, logical_result.logical);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_personal_filters_use_frozen_targets_names_and_unknown_groups() {
    let database = TestDatabase::new_sqlite_default("pre1-self-read-labels.sqlite").await;
    assert_frozen_reads(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_personal_filters_use_frozen_targets_names_and_unknown_groups() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_frozen_reads(&database).await;
}
