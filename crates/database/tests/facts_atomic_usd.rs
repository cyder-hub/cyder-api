//! Finite native terminal receipts; no repair scan or production connection.
#[path = "fixtures/operations_statistics/mod.rs"]
mod fixture;

use cyder_database::{
    TestDatabase,
    catalog_v2::CatalogV2Repository,
    runtime::DatabaseBackendKind,
    terminal_v19::TerminalRequestInputV19,
    terminal_v20::{TerminalPersistOutcomeV20, TerminalStoreV20},
};
use cyder_domain::{
    cost::{
        accounting::AccountingMode,
        rate_card::{
            ChargeTrigger, CurrencyCode,
            v2::{
                PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2, PricingPayloadV2,
                UnitPriceV2, ValidatedPricingPayloadV2,
            },
        },
        rating::{
            v4::{FrozenFxConversionV2, FrozenRateCardV2},
            v5::FrozenRateCardAny,
            v6::{
                ComponentRatingContextV5, FrozenAccountingProfileV1, FrozenComponentPricingV1,
                FrozenValuationPrice, PricingUnavailableReason, RatingContextV5, rate_cost_fact_v6,
            },
        },
    },
    credit::{
        AccountCurrency,
        settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
    },
    request_evidence::{
        RequestRecordId,
        v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
    },
};
use fixture::baseline::accounting::snapshot::rows;

const PG_NAME: &str = "cyder_facts_atomic_usd_test";

fn price(amount: i64) -> ValidatedPricingPayloadV2 {
    ValidatedPricingPayloadV2::try_new(
        cyder_domain::model::BillingScene::Conversation,
        PricingPayloadV2 {
            standard: Some(PriceProfileV2 {
                tier_basis: None,
                base: PriceBandV2 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV2 {
                        selector: PriceSelectorV2::RequestCount,
                        unit_price: UnitPriceV2::Flat {
                            amount_picos: amount,
                            pricing_quantity: 1,
                        },
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap()
}

fn binding(currency: &str, amount: Option<i64>, wallet: bool) -> (i64, i64) {
    match (currency, amount, wallet) {
        ("USD", Some(0), true) => (9400, 9005),
        ("GBP", Some(0), false) => (9500, 9006),
        ("USD", Some(10), true) => (9600, 9007),
        ("EUR", _, false) => (9200, 9003),
        ("GBP", _, false) => (9300, 9004),
        ("AUD", _, false) => (9700, 9008),
        ("USD", _, true) => (9100, 9002),
        ("USD", _, false) => (9100, 9001),
        _ => panic!("unplanned fixture"),
    }
}

async fn receipt(
    db: &TestDatabase,
    source: &cyder_database::terminal_v18::TerminalRequestInputV18,
    id: i64,
    currency: &str,
    amount: Option<i64>,
    wallet: bool,
) -> TerminalRequestInputV19 {
    let profile = cyder_database::catalog_v2::accounting_historical::SourceAccountingRepository::get_accounting_profile(db, 42)
        .await
        .unwrap();
    let mut graph = fixture::transition::v19::input(source, &profile, id);
    let old = graph.envelope.rating_context().unwrap();
    let identity = old.components()[0].identity.clone();
    let mode = if wallet {
        AccountingMode::WalletAndCost
    } else {
        AccountingMode::CostOnly
    };
    let (card_id, profile_version_id) = binding(currency, amount, wallet);
    let pricing = match amount {
        Some(amount) => {
            let payload = price(amount);
            FrozenComponentPricingV1::Ready(FrozenValuationPrice {
                rate_card: FrozenRateCardAny::V2(
                    FrozenRateCardV2::try_new(
                        card_id,
                        card_id + 1,
                        1,
                        1,
                        CurrencyCode::parse(currency).unwrap(),
                        payload,
                        identity.scene,
                    )
                    .unwrap(),
                ),
                adjustment: None,
                dispatch_price_issues: vec![],
            })
        }
        None => FrozenComponentPricingV1::Unavailable(PricingUnavailableReason::LookupTimeout),
    };
    let mut record = graph.envelope.request_record().clone();
    record.request_id =
        RequestRecordId::parse(&format!("00000000-0000-0000-0000-{id:012}")).unwrap();
    if !wallet {
        record.execution.as_mut().unwrap().credit = None;
    }
    let rating = RatingContextV5::try_new(
        record.request_id.as_str(),
        old.pricing_at(),
        wallet.then(|| CurrencyCode::parse("USD").unwrap()),
        vec![ComponentRatingContextV5 {
            profile: FrozenAccountingProfileV1 {
                profile_id: 42,
                profile_version_id,
                model_id: identity.model_id,
                scene: identity.scene,
                accounting_mode: mode,
                rate_card_id: Some(card_id),
            },
            identity,
            pricing,
            wallet_fx: wallet
                .then(|| FrozenFxConversionV2::identity(CurrencyCode::parse("USD").unwrap())),
        }],
    )
    .unwrap();
    let usage = graph.envelope.usage_fact().clone();
    let cost = rate_cost_fact_v6(&usage, &rating).unwrap();
    let settlement = TerminalCreditSettlementDraftV3::from_cost_fact(
        &cost,
        &rating,
        wallet.then_some(CreditSettlementAccountV3 {
            api_key_id: 50,
            credit_account_id: 70,
            account_currency: AccountCurrency::Usd,
        }),
    )
    .unwrap();
    graph.billing_profiles[0].profile_version_id = profile_version_id;
    graph.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: record,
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

fn usd(db: &TestDatabase, id: i64) -> Vec<String> {
    rows(
        db,
        &format!(
            "SELECT amount_kind||':'||source_coverage||':'||COALESCE(CAST(usd_amount_picos AS TEXT),'~') AS value FROM cost_usd_fact WHERE request_record_id={id} ORDER BY amount_kind"
        ),
    )
}

async fn matrix(db: &TestDatabase) {
    let (_, sources) = fixture::install_21(db).await;
    fixture::start(db).unwrap();
    db.refresh_statistics_schema_boundary();
    use cyder_domain::cost::rate_card::v2::{
        RateCardAggregateV2, RateCardRootV2, RateCardVersionV2,
    };
    for (id, currency, amount) in [
        (9100, "USD", 100),
        (9200, "EUR", 100),
        (9300, "GBP", 100),
        (9400, "USD", 0),
        (9500, "GBP", 0),
        (9600, "USD", 10),
        (9700, "AUD", 100),
    ] {
        let payload = price(amount);
        CatalogV2Repository::insert_rate_card(
            db,
            RateCardAggregateV2 {
                root: RateCardRootV2 {
                    id,
                    name_key: format!("atomic-{id}"),
                    name: format!("Atomic {id}"),
                    description: None,
                    scene: cyder_domain::model::BillingScene::Conversation,
                    currency_code: CurrencyCode::parse(currency).unwrap(),
                    archived_at: None,
                    revision: 0,
                    created_at: 1,
                    updated_at: 1,
                },
                versions: vec![RateCardVersionV2 {
                    id: id + 1,
                    rate_card_id: id,
                    version_no: 1,
                    effective_from: 1,
                    pricing_schema_version: 2,
                    pricing_payload: payload.canonical().into(),
                    payload_hash: payload.digest(),
                    cancelled_at: None,
                    cancellation_reason: None,
                    created_at: 1,
                }],
            },
            1,
        )
        .await
        .unwrap();
    }
    db.execute_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(9001,42,22,3,'COST_ONLY',9100,3),(9002,42,22,4,'WALLET_AND_COST',9100,4),(9003,42,22,5,'COST_ONLY',9200,5),(9004,42,22,6,'COST_ONLY',9300,6),(9005,42,22,7,'WALLET_AND_COST',9400,7),(9006,42,22,8,'COST_ONLY',9500,8),(9007,42,22,9,'WALLET_AND_COST',9600,9),(9008,42,22,10,'COST_ONLY',9700,10),(8002,30,10,2,'WALLET_AND_COST',100,2),(8003,40,20,2,'WALLET_AND_COST',600,2)").await.unwrap();
    let scheduled = sources.iter().find(|s| s.record_id == 1004).unwrap();
    let historical = fixture::login::source_graph(db);
    let old_usd = historical["cost_usd_fact"].clone();
    let old_components = historical["cost_usd_component"].clone();

    for (id, currency, amount, wallet, expected) in [
        (
            4300,
            "USD",
            Some(100),
            true,
            vec!["VALUATION:COMPLETE:100", "WALLET_DEBIT:COMPLETE:100"],
        ),
        (
            4301,
            "EUR",
            Some(100),
            false,
            vec!["VALUATION:COMPLETE:200"],
        ),
        (
            4302,
            "GBP",
            Some(100),
            false,
            vec!["VALUATION:UNAVAILABLE:~"],
        ),
        (4303, "USD", Some(0), true, vec!["VALUATION:COMPLETE:0"]),
        (4304, "GBP", Some(0), false, vec!["VALUATION:COMPLETE:0"]),
        (4305, "USD", None, false, vec!["VALUATION:UNAVAILABLE:~"]),
        (
            4306,
            "AUD",
            Some(100),
            false,
            vec!["VALUATION:UNAVAILABLE:~"],
        ),
    ] {
        let graph = receipt(db, scheduled, id, currency, amount, wallet).await;
        let input = fixture::native(graph, db);
        assert_eq!(
            TerminalStoreV20::persist(db, input.clone()).await.unwrap(),
            TerminalPersistOutcomeV20::Inserted
        );
        assert_eq!(usd(db, id), expected);
        if id == 4302 || id == 4305 || id == 4306 {
            assert_eq!(
                rows(
                    db,
                    &format!(
                        "SELECT missing_reason AS value FROM cost_usd_component WHERE request_record_id={id}"
                    )
                ),
                [if id == 4305 {
                    "SOURCE_AMOUNT_UNKNOWN"
                } else {
                    "USD_FX_UNAVAILABLE"
                }]
            );
        }
        let committed = fixture::login::source_graph(db);
        assert_eq!(
            TerminalStoreV20::persist(db, input).await.unwrap(),
            TerminalPersistOutcomeV20::Existing
        );
        assert_eq!(
            fixture::login::source_graph(db),
            committed,
            "retry changes no facts or wallet"
        );
    }
    assert_eq!(
        rows(
            db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction WHERE request_record_id=4303"
        ),
        ["0"],
        "native non-billable zero creates no fabricated debit or wallet eligibility"
    );

    // Known partial subtotals retain their exact USD independently of the
    // request's incomplete cost rating and its actual wallet debit.
    let mixed = sources.iter().find(|s| s.record_id == 1003).unwrap();
    let input = fixture::native(
        fixture::transition::v19::mixed_input(db, mixed, scheduled, 4310).await,
        db,
    );
    TerminalStoreV20::persist(db, input).await.unwrap();
    assert_eq!(
        usd(db, 4310),
        ["VALUATION:COMPLETE:140", "WALLET_DEBIT:COMPLETE:140"]
    );
    assert_eq!(
        rows(
            db,
            "SELECT amount_kind||':'||CAST(component_ordinal AS TEXT)||':'||COALESCE(CAST(usd_amount_picos AS TEXT),'~') AS value FROM cost_usd_component WHERE request_record_id=4310 ORDER BY amount_kind,component_ordinal"
        ),
        [
            "VALUATION:1:60",
            "VALUATION:2:80",
            "WALLET_DEBIT:1:60",
            "WALLET_DEBIT:2:80"
        ]
    );

    // A genuinely unknown source component gives partial valuation coverage;
    // its cost-only policy cannot invent a wallet debit for that component.
    let mut graph = fixture::transition::v19::mixed_input(db, mixed, scheduled, 4311).await;
    db.execute_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(8004,40,20,3,'COST_ONLY',600,3)").await.unwrap();
    let source = &graph.envelope;
    let mut components = source.rating_context().unwrap().components().to_vec();
    components[1].profile.profile_version_id = 8004;
    components[1].profile.accounting_mode = AccountingMode::CostOnly;
    components[1].pricing =
        FrozenComponentPricingV1::Unavailable(PricingUnavailableReason::LookupTimeout);
    components[1].wallet_fx = None;
    let rating = RatingContextV5::try_new(
        source.request_id().as_str(),
        source.rating_context().unwrap().pricing_at(),
        Some(CurrencyCode::parse("USD").unwrap()),
        components,
    )
    .unwrap();
    let usage = source.usage_fact().clone();
    let cost = rate_cost_fact_v6(&usage, &rating).unwrap();
    let settlement = TerminalCreditSettlementDraftV3::from_cost_fact(
        &cost,
        &rating,
        Some(CreditSettlementAccountV3 {
            api_key_id: source.request_record().api_key_id,
            credit_account_id: 70,
            account_currency: AccountCurrency::Usd,
        }),
    )
    .unwrap();
    graph.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: source.request_record().clone(),
        usage_fact: usage,
        rating_context: Some(rating),
        cost_fact: Some(cost),
        terminal_credit: settlement,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    graph.billing_profiles[1].profile_version_id = 8004;
    TerminalStoreV20::persist(db, fixture::native(graph, db))
        .await
        .unwrap();
    assert_eq!(
        usd(db, 4311),
        ["VALUATION:PARTIAL:~", "WALLET_DEBIT:COMPLETE:60"]
    );
    assert_eq!(
        rows(
            db,
            "SELECT missing_reason AS value FROM cost_usd_component WHERE request_record_id=4311 AND amount_kind='VALUATION' AND component_ordinal=2"
        ),
        ["SOURCE_AMOUNT_UNKNOWN"]
    );

    // A later visible FX fact never repairs or reprices a committed terminal.
    let before_fx = fixture::login::source_graph(db);
    let frozen = before_fx["cost_usd_fact"].clone();
    let frozen_components = before_fx["cost_usd_component"].clone();
    db.execute_batch("INSERT INTO fx_rate_fact(id,observation_id,ordinal,base_currency,quote_currency,rate_numerator,rate_denominator,derivation,parent_fact_id_a,parent_fact_id_b,effective_at) SELECT 9090,observation_id,20,'EUR','USD',3,1,derivation,parent_fact_id_a,parent_fact_id_b,effective_at FROM fx_rate_fact WHERE id=81; INSERT INTO fx_rate_fact(id,observation_id,ordinal,base_currency,quote_currency,rate_numerator,rate_denominator,derivation,parent_fact_id_a,parent_fact_id_b,effective_at) SELECT 9091,observation_id,21,'GBP','USD',2,1,derivation,parent_fact_id_a,parent_fact_id_b,effective_at FROM fx_rate_fact WHERE id=81;").await.unwrap();
    for (id, currency) in [(4301, "EUR"), (4302, "GBP")] {
        let input = fixture::native(
            receipt(db, scheduled, id, currency, Some(100), false).await,
            db,
        );
        assert_eq!(
            TerminalStoreV20::persist(db, input).await.unwrap(),
            TerminalPersistOutcomeV20::Existing
        );
    }
    let after_fx = fixture::login::source_graph(db);
    assert_eq!(after_fx["cost_usd_fact"], frozen);
    assert_eq!(after_fx["cost_usd_component"], frozen_components);
    let fresh = fixture::native(
        receipt(db, scheduled, 4320, "EUR", Some(100), false).await,
        db,
    );
    TerminalStoreV20::persist(db, fresh).await.unwrap();
    assert_eq!(usd(db, 4320), ["VALUATION:COMPLETE:300"]);

    // Malformed persisted FX is an integrity failure, not missing coverage.
    db.execute_batch("INSERT INTO fx_rate_fact(id,observation_id,ordinal,base_currency,quote_currency,rate_numerator,rate_denominator,derivation,parent_fact_id_a,parent_fact_id_b,effective_at) SELECT 9092,observation_id,22,'GBP','USD',2,2,derivation,parent_fact_id_a,parent_fact_id_b,effective_at FROM fx_rate_fact WHERE id=81").await.unwrap();
    let before_bad_fx = fixture::login::source_graph(db);
    let invalid = fixture::native(
        receipt(db, scheduled, 4330, "GBP", Some(100), false).await,
        db,
    );
    assert!(TerminalStoreV20::persist(db, invalid).await.is_err());
    assert_eq!(
        fixture::login::source_graph(db),
        before_bad_fx,
        "FX integrity failure cannot commit a missing-USD substitute"
    );

    // Fail in either kind/header/component, including after the actual debit
    // and first USD kind. Every business table must be byte-for-byte unchanged.
    for (offset, (table, kind)) in [
        ("cost_usd_fact", "VALUATION"),
        ("cost_usd_component", "VALUATION"),
        ("cost_usd_fact", "WALLET_DEBIT"),
        ("cost_usd_component", "WALLET_DEBIT"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = 4400 + offset as i64;
        let (install, cleanup) = match db.backend() {
            DatabaseBackendKind::Sqlite => (
                format!(
                    "CREATE TRIGGER atomic_usd_fault BEFORE INSERT ON {table} WHEN NEW.request_record_id={id} AND NEW.amount_kind='{kind}' BEGIN SELECT RAISE(ABORT,'controlled USD persistence failure'); END"
                ),
                "DROP TRIGGER atomic_usd_fault".to_owned(),
            ),
            DatabaseBackendKind::Postgres => (
                format!(
                    "CREATE FUNCTION atomic_usd_fault_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.request_record_id={id} AND NEW.amount_kind='{kind}' THEN RAISE EXCEPTION 'controlled USD persistence failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER atomic_usd_fault BEFORE INSERT ON {table} FOR EACH ROW EXECUTE FUNCTION atomic_usd_fault_fn()"
                ),
                format!(
                    "DROP TRIGGER atomic_usd_fault ON {table}; DROP FUNCTION atomic_usd_fault_fn()"
                ),
            ),
        };
        db.execute_batch(install).await.unwrap();
        let before = fixture::login::source_graph(db);
        let input = fixture::native(receipt(db, scheduled, id, "USD", Some(10), true).await, db);
        assert!(TerminalStoreV20::persist(db, input.clone()).await.is_err());
        assert_eq!(
            fixture::login::source_graph(db),
            before,
            "{kind}/{table} rolls back the complete terminal"
        );
        db.execute_batch(cleanup).await.unwrap();
        assert_eq!(
            TerminalStoreV20::persist(db, input.clone()).await.unwrap(),
            TerminalPersistOutcomeV20::Inserted
        );
        assert_eq!(
            usd(db, id),
            ["VALUATION:COMPLETE:10", "WALLET_DEBIT:COMPLETE:10"]
        );
        let committed = fixture::login::source_graph(db);
        assert_eq!(
            TerminalStoreV20::persist(db, input).await.unwrap(),
            TerminalPersistOutcomeV20::Existing
        );
        assert_eq!(fixture::login::source_graph(db), committed);
    }
    let after = fixture::login::source_graph(db);
    for (table, retained) in [
        ("cost_usd_fact", &old_usd),
        ("cost_usd_component", &old_components),
    ] {
        assert_eq!(after[table].0, retained.0);
        for row in &retained.1 {
            assert!(after[table].1.contains(row), "old V2/V3 USD bytes changed");
        }
    }
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_native_terminal_usd_is_atomic_unknown_and_frozen() {
    let db = TestDatabase::new_sqlite_source16_default("facts-atomic-usd.sqlite").await;
    matrix(&db).await;
}

#[tokio::test]
#[ignore = "requires named loopback PostgreSQL 17 cyder_facts_atomic_usd_test"]
async fn postgres17_native_terminal_usd_is_atomic_unknown_and_frozen() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_NAME);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_NAME, "postgres");
    let db = TestDatabase::new_postgres_source16(&url).await;
    matrix(&db).await;
}
