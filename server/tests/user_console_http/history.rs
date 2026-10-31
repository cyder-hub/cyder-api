//! Valid native historical facts, committed by the same Store as the gateway.
use cyder_database::{
    catalog_v2::rate_card_json::v5::RateCardPricingRepositoryV5 as Cards, runtime::DatabaseRuntime,
    terminal_v24::TerminalStoreV24, test_support::v24_terminal,
};
use cyder_domain::{
    cost::{
        accounting::AccountingMode,
        rate_card::{CurrencyCode, v2::PriceSelectorV2, v5::*},
        rating::{v22::*, v24::*},
    },
    enums::{RequestRecordStatus, UpstreamOutcome},
    fx::FxRatio,
    model::BillingScene,
    request_evidence::{RequestRecordId, v22::*},
    usage::{v2::*, v24::*},
};
use diesel::{Connection, connection::SimpleConnection};
use serde_json::json;

pub async fn insert(
    database: &DatabaseRuntime,
    url: &str,
    _now: i64,
    owners: [(i64, i64, i64); 2],
) {
    let now = chrono::Utc::now().timestamp_millis();
    let pricing = ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items: [TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD]
                        .into_iter()
                        .map(|key| PriceItemV5 {
                            selector: PriceSelectorV2::Usage { key },
                            unit_price: UnitPriceV5::Flat {
                                amount_picos: 1_000_000_000_000,
                            },
                            charge_trigger: None,
                        })
                        .collect(),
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
                id: 8008,
                name_key: "historical console".into(),
                name: "Historical console".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                revision: 0,
                archived_at: None,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersionV5 {
                id: 8009,
                rate_card_id: 8008,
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
        1,
    )
    .await
    .unwrap();
    let mut conn = diesel::SqliteConnection::establish(url).unwrap();
    // Current configuration stays at version11. The records bind two retained
    // immutable historical names, plus a wallet-participating profile version.
    conn.batch_execute(&format!("BEGIN;
        INSERT INTO model_version_capability(model_version_id,capability) VALUES(8003,'CONVERSATION'),(8004,'CONVERSATION');
        INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
        VALUES(8003,10,1,'historical-physical','SECRET_UPSTREAM_SELF_CHAT',TRUE,TRUE,1),
              (8004,10,1,'other-private-physical','SECRET_OTHER_UPSTREAM',TRUE,TRUE,1);
        INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at)
        VALUES(8006,30,10,'WALLET_AND_COST',8008,1);
        INSERT INTO provider_credential(id,provider_id,credential_form,key_mask,is_enabled,deleted_at,created_at,updated_at,revision)
        VALUES(3,1,'API_KEY','historical-provider',FALSE,{},1,{},1);
        INSERT INTO fx_rate_fact VALUES(500,'USD','CNY',7,1,'MANUAL',NULL,NULL,1);
        COMMIT;",now-500,now-500)).unwrap();
    drop(conn);
    for (index, (user, key, credential)) in owners.into_iter().enumerate() {
        let record = 8001 + index as i64;
        let version = 8003 + index as i64;
        let at = now - 1000;
        let name = if index == 0 {
            "historical-physical"
        } else {
            "other-private-physical"
        };
        let upstream = if index == 0 {
            "SECRET_UPSTREAM_SELF_CHAT"
        } else {
            "SECRET_OTHER_UPSTREAM"
        };
        let identity = UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            1,
            10,
            version,
            name,
            upstream,
        )
        .unwrap();
        let mut component =
            UsageComponentObservation::new(identity, UsageProducerProfileV2::OpenAiConversation)
                .unwrap();
        for key in [TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD] {
            component
                .mark_unknown(
                    key,
                    UsageAccountingRole::Chargeable,
                    UsageUnknownReason::NotObserved,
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
            model_version_id: FactIdV22::try_new(version).unwrap(),
            billing_profile_version_id: FactIdV22::try_new(8006).unwrap(),
            scene: BillingScene::Conversation,
            mode: AccountingMode::WalletAndCost,
            card: Some(
                FrozenRateCardV5::try_new(
                    FactIdV22::try_new(8009).unwrap(),
                    MoneyCurrencyV22::Usd,
                    pricing.clone(),
                    1,
                    None,
                    at,
                )
                .unwrap(),
            ),
            adjustment: None,
            token_contract: TokenPriceContractV22::WireTotals,
            image_namespaces: ImageSpecNamespacesV22::default(),
            dispatch_issues: vec![],
        })
        .unwrap();
        let context = FrozenRequestPricingV24::try_new(
            at,
            owner,
            Default::default(),
            Some(MoneyCurrencyV22::Usd),
            FrozenRequestFxV22::try_new(
                FactIdV22::try_new(500).unwrap(),
                FxRatio::try_new(7, 1).unwrap(),
                1,
            )
            .unwrap(),
        )
        .unwrap();
        let mut graph = v24_terminal::input(record, AccountingMode::WalletAndCost, None)
            .terminal()
            .input()
            .clone();
        graph.artifacts.clear();
        graph.record.request_id =
            RequestRecordId::parse(format!("00000000-0000-0000-0000-{record:012}")).unwrap();
        graph.record.user_id = FactIdV22::try_new(user).unwrap();
        graph.record.api_key_id = FactIdV22::try_new(key).unwrap();
        graph.record.api_key_credential_id = FactIdV22::try_new(credential).unwrap();
        graph.record.model_version_id = Some(FactIdV22::try_new(version).unwrap());
        graph.record.requested_model_name = Some(
            if index == 0 {
                "historical-public"
            } else {
                "other-private-public"
            }
            .into(),
        );
        graph.record.status = RequestRecordStatus::Error;
        graph.record.upstream_outcome = UpstreamOutcome::Failed;
        graph.record.visibility = serde_json::from_value(json!("not_visible")).unwrap();
        graph.record.error_code =
            Some(serde_json::from_value(json!("upstream_response_error")).unwrap());
        graph.record.upstream_http_status = Some(503);
        graph.record.received_at = at;
        graph.record.persisted_at = at + 15;
        graph.record.total_duration_ms = 15;
        graph.data.detail_json.terminal_stage = serde_json::from_value(json!("UPSTREAM")).unwrap();
        graph.data.detail_json.upstream_request_sent_at = Some(at);
        graph.data.detail_json.error_summary = Some(
            if index == 0 {
                "SECRET_OWN_UPSTREAM_ERROR"
            } else {
                "SECRET_OTHER_UPSTREAM_ERROR"
            }
            .into(),
        );
        TerminalStoreV24::persist(
            database,
            v24_terminal::rated_input(graph, usage, Some(context)),
        )
        .await
        .unwrap();
    }
}
