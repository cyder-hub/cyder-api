use super::*;
use cyder_database::{
    catalog_v2::{CatalogV2Repository, rate_card_json::v5::RateCardPricingRepositoryV5 as Cards},
    query_v2::v24::RequestQueryRepositoryV24,
    terminal_v24::TerminalStoreV24,
    test_support::v24_terminal,
};
use cyder_domain::{
    cost::{
        accounting::AccountingMode,
        rate_card::{ChargeTrigger, CurrencyCode, v2::*, v5::*},
        rating::{v22::*, v24::*},
    },
    fx::FxRatio,
    model::BillingScene,
    request_evidence::{RequestRecordId, v22::*},
    usage::{v2::*, v24::*},
};
use diesel::RunQueryDsl;

pub(super) async fn verify(
    router: &Router,
    database: &DatabaseRuntime,
    db_url: &str,
    access: &str,
    user: i64,
    (key, credential): (i64, i64),
) {
    let mut items = vec![PriceItemV5 {
        selector: PriceSelectorV2::RequestCount,
        unit_price: UnitPriceV5::Flat { amount_picos: 1000 },
        charge_trigger: Some(ChargeTrigger::UpstreamSuccess),
    }];
    items.extend(
        [TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD].map(|key| PriceItemV5 {
            selector: PriceSelectorV2::Usage { key },
            unit_price: UnitPriceV5::Flat { amount_picos: 0 },
            charge_trigger: None,
        }),
    );
    let pricing = ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items,
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    Cards::insert_with_initial_version(
        database,
        RateCardAggregateV5 {
            root: RateCardRootV5 {
                id: 4000,
                name_key: "http frozen wallet".into(),
                name: "HTTP frozen wallet".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                archived_at: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersionV5 {
                id: 4001,
                rate_card_id: 4000,
                effective_from: 1,
                pricing_schema_version: 5,
                pricing_payload: pricing.canonical().into(),
                schedule_id: None,
                payload_hash: pricing.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            }],
        },
        2,
    )
    .await
    .unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    CatalogV2Repository::insert_adjustment(
        database,
        PricingAdjustmentV2 {
            id: 6100,
            model_id: 10,
            name: "Frozen ten percent discount".into(),
            description: None,
            factor_ppm: 900_000,
            starts_at: 1,
            ends_at: now + 60_000,
            stopped_at: None,
            created_at: 1,
        },
    )
    .await
    .unwrap();
    for (i, mode) in [
        AccountingMode::CostOnly,
        AccountingMode::ValuationOnly,
        AccountingMode::WalletOnly,
        AccountingMode::WalletAndCost,
    ]
    .into_iter()
    .enumerate()
    {
        let record = 8100 + i as i64;
        let profile_version = 6000 + i as i64;
        let mut connection = diesel::SqliteConnection::establish(db_url).unwrap();
        connection.batch_execute(&format!("INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES({profile_version},30,10,'{mode}',4000,1)")).unwrap();
        drop(connection);
        let identity = UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            1,
            10,
            11,
            "self-chat",
            "SECRET_UPSTREAM_SELF_CHAT",
        )
        .unwrap();
        let mut component =
            UsageComponentObservation::new(identity, UsageProducerProfileV2::OpenAiConversation)
                .unwrap();
        for key in [TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD] {
            component
                .observe_quantity(
                    key,
                    0,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .unwrap();
        }
        component.observe_terminal();
        let mut observation = RequestUsageObservation::default();
        observation.add_component(component).unwrap();
        let usage =
            normalize_request_usage_v24(&observation.freeze(UsageFactFinality::Final).unwrap())
                .unwrap();
        let owner = FrozenOwnerPricingV22::try_new(OwnerPricingDraftV22 {
            model_version_id: FactIdV22::try_new(11).unwrap(),
            billing_profile_version_id: FactIdV22::try_new(profile_version).unwrap(),
            scene: BillingScene::Conversation,
            mode,
            card: Some(
                FrozenRateCardV5::try_new(
                    FactIdV22::try_new(4001).unwrap(),
                    MoneyCurrencyV22::Usd,
                    pricing.clone(),
                    1,
                    None,
                    now,
                )
                .unwrap(),
            ),
            adjustment: Some(
                FrozenAdjustmentV22::try_new(FactIdV22::try_new(6100).unwrap(), 900_000).unwrap(),
            ),
            token_contract: TokenPriceContractV22::WireTotals,
            image_namespaces: ImageSpecNamespacesV22::default(),
            dispatch_issues: vec![],
        })
        .unwrap();
        let context = FrozenRequestPricingV24::try_new(
            now,
            owner,
            Default::default(),
            mode.requires_wallet().then_some(MoneyCurrencyV22::Usd),
            FrozenRequestFxV22::try_new(
                FactIdV22::try_new(500).unwrap(),
                FxRatio::try_new(7, 1).unwrap(),
                1,
            )
            .unwrap(),
        )
        .unwrap();
        let request_id = format!("00000000-0000-0000-0000-{record:012}");
        let mut graph = v24_terminal::input(record, mode, None)
            .terminal()
            .input()
            .clone();
        graph.artifacts.clear();
        graph.record.request_id = RequestRecordId::parse(&request_id).unwrap();
        graph.record.user_id = FactIdV22::try_new(user).unwrap();
        graph.record.api_key_id = FactIdV22::try_new(key).unwrap();
        graph.record.api_key_credential_id = FactIdV22::try_new(credential).unwrap();
        graph.record.requested_model_name = Some("frozen-priced-chat".into());
        graph.record.received_at = now;
        graph.record.persisted_at = now + 10;
        graph.record.total_duration_ms = 10;
        graph.data.detail_json.upstream_request_sent_at = Some(now);
        TerminalStoreV24::persist(
            database,
            v24_terminal::rated_input(graph, usage, Some(context)),
        )
        .await
        .unwrap();
        let (status, detail, no_store) = send(
            router,
            request(
                Method::GET,
                &format!("/api/me/request-records/{request_id}"),
                Some(access),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        assert!(no_store);
        assert!(detail["data"].get("valuation_lines").is_none());
        assert!(detail["data"]["sensitive_content"].is_null());
        let billing = &detail["data"]["billing"];
        if mode.requires_wallet() {
            assert_eq!(billing["pricing"]["currency"], "USD");
            assert!(billing["pricing"]["subtotal_before_picos"].is_null());
            assert_eq!(billing["pricing"]["adjustment_factor_ppm"], 900_000);
            assert_eq!(billing["pricing"]["subtotal_after_picos"], "900");
            assert_eq!(billing["pricing"]["wallet_amount_picos"], "900");
            assert_eq!(billing["pricing"]["wallet_settlement_status"], "SETTLED");
            assert_eq!(billing["request_charge"]["amount_picos"], "1000");
            assert_eq!(detail["data"]["summary"]["consumption"]["state"], "DEBITED");
            assert_eq!(
                detail["data"]["summary"]["consumption"]["amount"],
                "0.0000000009"
            );
        } else {
            assert!(billing["pricing"].is_null());
            assert!(billing["request_charge"].is_null());
            assert_eq!(
                detail["data"]["summary"]["consumption"]["state"],
                "NOT_CHARGED"
            );
            assert!(
                billing["usage"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|row| row.get("price").is_none())
            );
        }
        for forbidden in [
            "SECRET_",
            "cost_attribution",
            "valuation_amount",
            "credit_account_id",
            "fx_rate_fact_id",
            "billing_mode",
        ] {
            assert!(
                !detail.to_string().contains(forbidden),
                "{forbidden}: {detail}"
            );
        }
        let manager = RequestQueryRepositoryV24::get_detail(database, request_id)
            .await
            .unwrap();
        assert_eq!(manager.summary.data.primary_amount_picos, 900);
        assert_eq!(
            manager
                .summary
                .totals
                .money
                .cost
                .first()
                .map(|row| row.amount_picos.as_str())
                .unwrap_or("0"),
            if mode.includes_cost() { "900" } else { "0" }
        );
        assert_eq!(
            manager.summary.data.primary_wallet_amount_picos,
            if mode.requires_wallet() { 900 } else { 0 }
        );
        assert_ne!(manager.summary.data.pricing_flags & 4, 0);
    }
    #[derive(diesel::QueryableByName)]
    struct Debits {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        count: i64,
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        amount: i64,
    }
    let mut connection = diesel::SqliteConnection::establish(db_url).unwrap();
    let debits: Debits = diesel::sql_query(format!("SELECT COUNT(*) AS count, SUM(amount_picos) AS amount FROM credit_transaction WHERE user_id={user} AND kind='COST_DEBIT' AND request_record_id BETWEEN 8100 AND 8103")).get_result(&mut connection).unwrap();
    assert_eq!((debits.count, debits.amount), (2, -1800));
}
