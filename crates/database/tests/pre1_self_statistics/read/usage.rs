use super::*;
use cyder_domain::{
    cost::rating::v6::rate_cost_fact_v6,
    credit::settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
    usage::v2::{
        RequestUsageObservation, TOKEN_INPUT_STANDARD, TOKEN_INPUT_TOTAL, TOKEN_OUTPUT_STANDARD,
        UsageAccountingRole, UsageCache, UsageComponentObservation, UsageFactFinality,
        UsageObservationSemantics, UsageProducerProfileV2, UsagePurpose, UsageQuantitySource,
        UsageUnknownReason,
    },
};

fn cache_and_tool(mut graph: TerminalRequestInputV19) -> TerminalRequestInputV19 {
    let rating = graph.envelope.rating_context().unwrap().clone();
    let mut primary = UsageComponentObservation::new(
        rating.components()[0].identity.clone(),
        UsageProducerProfileV2::OpenAiConversation,
    )
    .unwrap();
    for (cache, value) in [
        (UsageCache::Uncached, 5),
        (UsageCache::Write, 0),
        (UsageCache::Read, 10),
    ] {
        let mut key = TOKEN_INPUT_STANDARD;
        key.cache = cache;
        primary
            .observe_quantity(
                key,
                value,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
    }
    primary
        .observe_quantity(
            TOKEN_INPUT_TOTAL,
            15,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Detail,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
    primary
        .mark_unknown(
            TOKEN_OUTPUT_STANDARD,
            UsageAccountingRole::Chargeable,
            UsageUnknownReason::NotObserved,
        )
        .unwrap();
    let mut reasoning = TOKEN_OUTPUT_STANDARD;
    reasoning.purpose = UsagePurpose::Reasoning;
    primary
        .observe_quantity(
            reasoning,
            9,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Detail,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
    primary.observe_terminal();
    let mut tool = UsageComponentObservation::new(
        rating.components()[1].identity.clone(),
        UsageProducerProfileV2::HostedImageTool,
    )
    .unwrap();
    tool.observe_quantity(
        TOKEN_INPUT_STANDARD,
        2,
        UsageQuantitySource::ProviderReported,
        UsageAccountingRole::Chargeable,
        UsageObservationSemantics::TerminalAbsolute,
    )
    .unwrap();
    tool.mark_unknown(
        cyder_domain::usage::v2::IMAGE_OUTPUT_FINAL,
        UsageAccountingRole::Chargeable,
        UsageUnknownReason::NotObserved,
    )
    .unwrap();
    tool.observe_terminal();
    let mut observation = RequestUsageObservation::default();
    observation.add_component(primary).unwrap();
    observation.add_component(tool).unwrap();
    let usage = observation.freeze(UsageFactFinality::Final).unwrap();
    let cost = rate_cost_fact_v6(&usage, &rating).unwrap();
    let settlement = TerminalCreditSettlementDraftV3::from_cost_fact(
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
        request_record: graph.envelope.request_record().clone(),
        usage_fact: usage,
        rating_context: Some(rating),
        cost_fact: Some(cost),
        terminal_credit: settlement,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    graph
}

async fn assert_usage_states(database: &TestDatabase) {
    let (_, sources) = current(database).await;
    install_mixed_profiles(database).await;
    let scheduled = sources
        .iter()
        .find(|source| source.record_id == 1004)
        .unwrap();
    let mixed = sources
        .iter()
        .find(|source| source.record_id == 1003)
        .unwrap();
    let mut query = usage_query(database, mixed.received_at - 1, mixed.received_at + 1);
    query.filters.model = Some(SelfStatisticsModelFilter::Physical { id: 10 });
    let before = StatisticsRepository::self_usage_snapshot(database, query.clone())
        .await
        .unwrap();
    let graph =
        cache_and_tool(transition::v19::mixed_input(database, mixed, scheduled, 4700).await);
    TerminalStoreV20::persist(database, native(graph, database))
        .await
        .unwrap();
    drain(database, 2).await;
    let edge = StatisticsRepository::self_usage_snapshot(database, query.clone())
        .await
        .unwrap();
    assert_eq!(
        edge.totals.requests.total_count().unwrap() - before.totals.requests.total_count().unwrap(),
        1
    );
    assert_eq!(
        edge.totals.tokens.uncached_input.known_sum - before.totals.tokens.uncached_input.known_sum,
        7
    );
    assert_eq!(edge.totals.tokens.cache_write_input.known_samples, 1);
    assert_eq!(edge.totals.tokens.cache_write_input.known_sum, 0);
    assert_eq!(edge.totals.tokens.cache_read_input.known_sum, 10);
    assert_eq!(
        edge.totals.tokens.output.known_sum,
        before.totals.tokens.output.known_sum
    );
    assert_eq!(edge.totals.tokens.output.unknown_samples, 1);
    assert_eq!(
        (
            edge.totals.tokens.cache_ratio.read_tokens,
            edge.totals.tokens.cache_ratio.total_input_tokens,
            edge.totals.tokens.cache_ratio.valid_components
        ),
        (10, 15, 1)
    );
    assert_eq!(
        edge.totals.wallet.known_debit_picos - before.totals.wallet.known_debit_picos,
        140
    );
    assert_conservation(&edge);
    query.from_ms = mixed.received_at - mixed.received_at % 60_000;
    query.to_ms = query.from_ms + 60_000;
    query.buckets = vec![StatisticsBucketRange {
        start_ms: query.from_ms,
        end_ms: query.to_ms,
    }];
    let minute = StatisticsRepository::self_usage_snapshot(database, query)
        .await
        .unwrap();
    // Retained V17 is exactly at the next minute boundary and remains outside
    // this half-open minute, just as it is outside the millisecond edge.
    assert_eq!(minute.totals, edge.totals);
    assert_conservation(&minute);

    let profile = CatalogV2Repository::get_accounting_profile(database, 42)
        .await
        .unwrap();
    let card = token_priced_card(database).await;
    let mut query = usage_query(
        database,
        scheduled.received_at - 1,
        scheduled.received_at + 1,
    );
    query.filters.model = Some(SelfStatisticsModelFilter::Physical { id: 22 });
    let before = StatisticsRepository::self_usage_snapshot(database, query.clone())
        .await
        .unwrap();
    for (id, input, output) in [
        (4701, Some(0), Some(0)),
        (4702, Some(0), None),
        (4703, Some(10), None),
        (4704, None, None),
    ] {
        let graph = rerate_usage(
            transition::v19::input(scheduled, &profile, id),
            &card,
            input,
            output,
        );
        TerminalStoreV20::persist(database, native(graph, database))
            .await
            .unwrap();
    }
    drain(database, 2).await;
    let after = StatisticsRepository::self_usage_snapshot(database, query)
        .await
        .unwrap();
    assert_eq!(
        after.totals.requests.total_count().unwrap()
            - before.totals.requests.total_count().unwrap(),
        4
    );
    assert_eq!(
        after.totals.wallet.known_debit_picos - before.totals.wallet.known_debit_picos,
        10
    );
    assert_eq!(
        after.totals.wallet.known_requests - before.totals.wallet.known_requests,
        2
    );
    assert_eq!(
        after.totals.wallet.unknown_requests - before.totals.wallet.unknown_requests,
        2
    );
    assert_eq!(
        after.totals.wallet.partial_requests - before.totals.wallet.partial_requests,
        1
    );
    assert_eq!(
        after.totals.tokens.output.unknown_samples - before.totals.tokens.output.unknown_samples,
        3
    );
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction WHERE kind='COST_DEBIT' AND request_record_id IN (4701,4702,4704)"
        ),
        0
    );
    assert_conservation(&after);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_personal_edges_preserve_cache_tool_zero_and_unknown_evidence() {
    let database = TestDatabase::new_sqlite_default("pre1-self-read-usage.sqlite").await;
    assert_usage_states(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_personal_edges_preserve_cache_tool_zero_and_unknown_evidence() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_usage_states(&database).await;
}
