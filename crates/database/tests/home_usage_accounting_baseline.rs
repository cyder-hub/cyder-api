#[path = "fixtures/home_usage_accounting/mod.rs"]
mod fixture;

use cyder_database::{
    TestDatabase,
    source27_query_v2::QueryV2Repository,
    terminal_v18::{TerminalPersistOutcomeV18, TerminalStoreV18},
};
use cyder_domain::cost::accounting::CostAttribution;
use serde_json::{Value, json};

async fn assert_baseline(database: &TestDatabase) {
    let inputs = fixture::seed(database).await;
    let canonical = fixture::canonical_snapshot(&inputs);
    let snapshot = fixture::snapshot::finance(database);
    let ledger_ids = fixture::snapshot::ledger_ids(database);
    let expected_canonical: Value = serde_json::from_str(include_str!(
        "fixtures/home_usage_accounting/canonical.json"
    ))
    .unwrap();
    let expected_finance: Value =
        serde_json::from_str(include_str!("fixtures/home_usage_accounting/finance.json")).unwrap();
    assert_eq!(
        canonical, expected_canonical,
        "retained canonical bytes and digests"
    );
    assert_eq!(
        snapshot, expected_finance,
        "retained per-component financial graph"
    );
    assert_eq!(
        snapshot["totals"],
        json!(["amount:EUR:40", "amount:USD:280", "requests:5"])
    );
    assert_eq!(snapshot["accounts"], json!(["70:USD:OPEN:4:640:360:1"]));
    for input in inputs {
        assert_eq!(
            TerminalStoreV18::persist(database, input.clone())
                .await
                .unwrap(),
            TerminalPersistOutcomeV18::Existing
        );
        let record = QueryV2Repository::get_request(
            database,
            input
                .envelope
                .request_record()
                .request_id
                .as_str()
                .to_owned(),
        )
        .await
        .unwrap();
        let components = QueryV2Repository::load_cost_components(database, record.record_id)
            .await
            .unwrap();
        assert_eq!(
            components.len(),
            input.envelope.cost_fact().unwrap().components().len()
        );
        assert!(
            components
                .iter()
                .all(|component| { component.cost_attribution == CostAttribution::Unclassified })
        );
        let debit = QueryV2Repository::load_wallet_debit(database, record.record_id)
            .await
            .unwrap();
        if input.record_id == 1002 {
            assert_eq!(components[0].valuation_amount_picos, None);
            assert!(!components[0].wallet_debit_enabled);
            assert!(debit.is_none());
        } else {
            assert!(
                components
                    .iter()
                    .all(|component| component.wallet_debit_enabled)
            );
            let debit = debit.expect("retained wallet request has an actual debit ledger row");
            assert!(debit.breakdown_complete);
            assert_eq!(debit.account_currency_code, "USD");
            assert_eq!(
                debit
                    .components
                    .iter()
                    .map(|component| component.amount_picos.parse::<i64>().unwrap())
                    .sum::<i64>()
                    .to_string(),
                debit.amount_picos,
            );
        }
        if input.record_id == 1003 {
            assert_eq!(components[1].model_id, 20);
            assert_eq!(components[1].source_currency_code.as_deref(), Some("EUR"));
            let settlement = QueryV2Repository::load_credit_settlement(database, record.record_id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(settlement.status, "PARTIALLY_SETTLED");
            assert_eq!(settlement.converted_amount_picos, Some(140));
        }
        if input.record_id >= 1004 {
            assert_eq!(
                components[0].schedule.as_ref().unwrap().matched,
                input.record_id == 1005
            );
            assert_eq!(components[0].rate_card_schema_version, Some(3));
        }
    }
    assert_eq!(fixture::snapshot::finance(database), snapshot);
    assert_eq!(fixture::snapshot::ledger_ids(database), ledger_ids);
    // Reopening the startup path must not mutate either financial graph.
    database.runtime().close_and_drain().await;
    drop(database.startup_connection());
    assert_eq!(fixture::snapshot::finance(database), snapshot);
    assert_eq!(fixture::snapshot::ledger_ids(database), ledger_ids);
}

#[tokio::test]
async fn sqlite_retained_accounting_graph_preserves_money_and_evidence() {
    let database =
        TestDatabase::new_sqlite_source16_default("home-usage-accounting-baseline.sqlite").await;
    assert_baseline(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_home_usage_accounting_test"]
async fn postgres17_retained_accounting_graph_preserves_money_and_evidence() {
    let url = fixture::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_baseline(&database).await;
}
