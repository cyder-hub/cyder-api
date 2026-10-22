#[path = "fixtures/operations_statistics/mod.rs"]
mod fixture;
use cyder_database::{
    TestDatabase, source27_query_v2::QueryV2Repository, terminal_v20::TerminalStoreV20,
};
use cyder_domain::{
    cost::rating::v6::rate_cost_fact_v6,
    credit::{
        AccountCurrency,
        settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
    },
    request_evidence::v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
    usage::v2::*,
};
async fn verify(db: &TestDatabase) {
    let (_, sources) = fixture::install_21(db).await;
    fixture::start(db).unwrap();
    db.execute_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(8002,30,10,2,'WALLET_AND_COST',100,2),(8003,40,20,2,'WALLET_AND_COST',600,2)").await.unwrap();
    let mixed = sources.iter().find(|s| s.record_id == 1003).unwrap();
    let scheduled = sources.iter().find(|s| s.record_id == 1004).unwrap();
    let mut graph = fixture::transition::v19::mixed_input(db, mixed, scheduled, 4900).await;
    let original = &graph.envelope;
    assert_eq!(original.usage_fact().components().len(), 2);
    let mut observation = RequestUsageObservation::default();
    let key = UsageQuantityKey {
        measure: UsageMeasure::Image,
        direction: UsageDirection::Input,
        modality: UsageModality::Image,
        cache: UsageCache::NotApplicable,
        purpose: UsagePurpose::ReferenceImage,
        scope: UsageObservationScope::Component,
    };
    for old in original.usage_fact().components() {
        let mut component =
            UsageComponentObservation::new(old.identity().clone(), old.producer_profile()).unwrap();
        component
            .observe_quantity(
                key,
                i64::MAX as u64 / 2 + 1,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        component.observe_terminal();
        observation.add_component(component).unwrap();
    }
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
    let native = fixture::native(graph, db);
    let request_id = native.envelope.request_id().as_str().to_owned();
    TerminalStoreV20::persist(db, native).await.unwrap();
    let before = fixture::login::source_graph(db);
    let leaves = QueryV2Repository::load_usage_quantities(db, 4900)
        .await
        .unwrap();
    assert_eq!(
        leaves
            .iter()
            .filter(|q| q.measure == "IMAGE" && q.direction == "INPUT")
            .map(|q| q.quantity.as_deref().unwrap().parse::<u128>().unwrap())
            .sum::<u128>(),
        9223372036854775808_u128
    );
    let value = QueryV2Repository::get_request(db, request_id.clone())
        .await
        .unwrap();
    let json = serde_json::to_value(&value).unwrap();
    assert_eq!(
        json["known_input_images"].as_str(),
        Some("9223372036854775808")
    );
    let boundary = QueryV2Repository::capture_request_boundary(db)
        .await
        .unwrap()
        .unwrap();
    let page = QueryV2Repository::list_requests(
        db,
        cyder_database::source27_query_v2::RequestReadBoundaryV2 {
            cutoff: boundary,
            after: None,
        },
        100,
    )
    .await
    .unwrap();
    assert!(page.items.iter().any(|r| r.request_id == request_id));
    let snapshot = fixture::baseline::accounting::snapshot::rows(
        db,
        "SELECT CAST(MAX(persisted_at) AS TEXT) AS value FROM request_record",
    )[0]
    .parse::<i64>()
    .unwrap();
    let numbered = QueryV2Repository::list_requests_numbered(
        db,
        cyder_database::source27_query_v2::RequestListFiltersV2 {
            request_id: Some(request_id.clone()),
            ..Default::default()
        },
        snapshot,
        1,
        100,
    )
    .await
    .unwrap();
    assert_eq!(numbered.total, 1);
    assert_eq!(
        numbered.items[0].known_input_images.as_deref(),
        Some("9223372036854775808")
    );
    assert_eq!(fixture::login::source_graph(db), before);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_native_wide_records_are_exact_bounded_and_read_only() {
    verify(&TestDatabase::new_sqlite_source16_default("facts-wide-records.sqlite").await).await;
}
#[tokio::test]
#[ignore = "requires guarded named loopback PostgreSQL 17 database"]
async fn postgres17_native_wide_records_are_exact_bounded_and_read_only() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_facts_records_test", "postgres");
    verify(&TestDatabase::new_postgres_source16(&url).await).await;
}
