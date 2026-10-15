//! Fixed pre-accounting financial graph. V17/V4 comes from the retained
//! periodic fixture; V18/V5 samples use the real rating, evidence and atomic
//! persistence path. Keep these inputs and golden bytes frozen across upgrades.

#[path = "../periodic_pricing/mod.rs"]
#[allow(dead_code)]
mod periodic;

pub mod snapshot;

use cyder_database::{
    TestDatabase,
    catalog_v2::CatalogV2Repository,
    pricing_schedule::historical::PricingScheduleRepository,
    runtime::DatabaseBackendKind,
    terminal_v18::{
        BillingProfileSnapshotV17, ChannelSnapshotInputV17, TerminalPersistOutcomeV18,
        TerminalRequestInputV18, TerminalStoreV18,
    },
};
use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiId, ChannelApiIdentity, ChannelType},
    cost::{
        pricing_schedule::{
            BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PricingScheduleAggregateV1,
            PricingSchedulePayloadV1, PricingScheduleRootV1, PricingScheduleVersionV1,
            ValidatedPricingScheduleV1,
        },
        rate_card::{
            ChargeTrigger, CurrencyCode,
            v2::{
                PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2, PricingPayloadV2,
                RateCardAggregateV2, RateCardRootV2, RateCardVersionV2, UnitPriceV2,
                ValidatedPricingPayloadV2,
            },
            v3::{
                PricingPayloadV3, RateCardAggregateMixed, RateCardVersionAny, RateCardVersionV3,
                ScheduledPricingV3, ValidatedPricingPayloadV3,
            },
        },
        rating::{
            v4::{FrozenFxConversionV2, FrozenRateCardV2},
            v5::{
                ComponentBillingContextV4, ComponentRatingContextV4, FrozenRateCardAny,
                FrozenRateCardV3, RatingContextV4, rate_cost_fact_v5,
            },
        },
    },
    credit::{AccountCurrency, settlement_v2::TerminalCreditSettlementDraftV2},
    enums::{DownstreamProtocol, RequestOperation},
    fx::FxRatio,
    model::BillingScene,
    request_evidence::{
        RequestRecordId,
        v17::{
            CreditAccountSnapshotV17, EvidenceTerminalStageV17, EvidenceTerminalStatusV17,
            EvidenceTerminalV17, ExecutionSnapshotV17, RequestRecordV17,
        },
        v18::{EvidenceEnvelopeV18, EvidenceEnvelopeV18Input},
    },
    usage::v2::{
        IMAGE_OUTPUT_FINAL, RequestUsageObservation, TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD,
        UsageAccountingRole, UsageComponentIdentity, UsageComponentObservation, UsageComponentRole,
        UsageFactFinality, UsageObservationSemantics, UsageProducerProfileV2, UsageQuantitySource,
    },
};
use serde_json::{Value, json};

pub const POSTGRES_DATABASE: &str = "cyder_home_usage_accounting_test";

pub fn dedicated_postgres_url(expected_database: &str) -> String {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
    let rest = url
        .strip_prefix("postgres://")
        .expect("test URL must use postgres://");
    let (authority, database) = rest.split_once('/').expect("test URL needs a database");
    assert_eq!(database, expected_database);
    assert!(!rest.contains('?') && !rest.contains('#'));
    let (host, port) = authority
        .rsplit('@')
        .next()
        .unwrap()
        .split_once(':')
        .expect("test URL needs a loopback port");
    assert!(host == "127.0.0.1" || host == "localhost");
    assert!(port.parse::<u16>().is_ok_and(|value| value > 0));
    url
}

fn currency(code: &str) -> CurrencyCode {
    CurrencyCode::parse(code).unwrap()
}

fn price(amount: i64) -> PriceProfileV2 {
    PriceProfileV2 {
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
    }
}

fn tool_pricing() -> ValidatedPricingPayloadV2 {
    let mut profile = price(20);
    profile.base.items[0].selector = PriceSelectorV2::Usage {
        key: TOKEN_INPUT_STANDARD,
    };
    profile.base.items[0].charge_trigger = None;
    // The image quantity is unknown: retain a known input-token fee and an
    // independently unknown image charge, producing a partial settlement.
    profile.base.items.push(PriceItemV2 {
        selector: PriceSelectorV2::Usage {
            key: IMAGE_OUTPUT_FINAL,
        },
        unit_price: UnitPriceV2::Flat {
            amount_picos: 10,
            pricing_quantity: 1,
        },
        charge_trigger: None,
    });
    ValidatedPricingPayloadV2::try_new(
        BillingScene::HostedImageTool,
        PricingPayloadV2 {
            standard: Some(profile),
            scheduled: None,
        },
    )
    .unwrap()
}

fn root(id: i64, scene: BillingScene, code: &str) -> RateCardRootV2 {
    RateCardRootV2 {
        id,
        name_key: format!("accounting-fixture-{id}"),
        name: format!("Fixture {id}"),
        description: None,
        scene,
        currency_code: currency(code),
        archived_at: None,
        revision: 0,
        created_at: 1,
        updated_at: 1,
    }
}

fn schedule() -> PricingScheduleVersionV1 {
    let payload = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "Asia/Shanghai".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "workday".into(),
            name: "Workday".into(),
            day_kind: BaseDayKindV1::MondayToFriday,
            intervals: vec![MinuteIntervalV1 {
                start_minute: 540,
                end_minute: 720,
            }],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    })
    .unwrap();
    PricingScheduleVersionV1 {
        id: 501,
        schedule_id: 500,
        version_no: 1,
        effective_from: 1,
        created_at: 1,
        cancelled_at: None,
        cancellation_reason: None,
        schema_version: 1,
        canonical_payload: payload.canonical().into(),
        payload_digest: payload.digest(),
    }
}

fn scheduled_pricing() -> ValidatedPricingPayloadV3 {
    let profile = |amount| {
        let mut profile = price(amount);
        for key in [TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD] {
            profile.base.items.push(PriceItemV2 {
                selector: PriceSelectorV2::Usage { key },
                unit_price: UnitPriceV2::Flat {
                    amount_picos: 0,
                    pricing_quantity: 1,
                },
                charge_trigger: None,
            });
        }
        profile
    };
    ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile: profile(100),
                alternate_profile: profile(60),
                schedule_id: 500,
            }),
        },
    )
    .unwrap()
}

pub async fn seed(database: &TestDatabase) -> Vec<TerminalRequestInputV18> {
    periodic::seed_cards(database).await;
    let retained_sql = if database.backend() == DatabaseBackendKind::Postgres {
        include_str!("../periodic_pricing/retained_finance_postgres.sql")
    } else {
        include_str!("../periodic_pricing/retained_finance.sql")
    };
    database.execute_batch(retained_sql).await.unwrap();
    let tool = tool_pricing();
    CatalogV2Repository::insert_rate_card(
        database,
        RateCardAggregateV2 {
            root: root(600, BillingScene::HostedImageTool, "EUR"),
            versions: vec![RateCardVersionV2 {
                id: 601,
                rate_card_id: 600,
                version_no: 1,
                effective_from: 1,
                pricing_schema_version: 2,
                pricing_payload: tool.canonical().into(),
                payload_hash: tool.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            }],
        },
        1,
    )
    .await
    .unwrap();
    PricingScheduleRepository::insert_with_initial_version(
        database,
        PricingScheduleAggregateV1 {
            root: PricingScheduleRootV1 {
                id: 500,
                name_key: "accounting-fixture".into(),
                name: "Fixture schedule".into(),
                description: None,
                current_version_id: Some(501),
                revision: 0,
                created_at: 1,
                updated_at: 1,
                archived_at: None,
            },
            versions: vec![schedule()],
        },
        1,
    )
    .await
    .unwrap();
    let pricing = scheduled_pricing();
    CatalogV2Repository::insert_rate_card_v3(
        database,
        RateCardAggregateMixed {
            root: root(400, BillingScene::Conversation, "USD"),
            current_version_id: 401,
            versions: vec![RateCardVersionAny::V3(RateCardVersionV3 {
                id: 401,
                rate_card_id: 400,
                version_no: 1,
                effective_from: 1,
                pricing_schema_version: 3,
                pricing_payload: pricing.canonical().into(),
                payload_hash: pricing.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            })],
        },
        1,
    )
    .await
    .unwrap();
    let catalog = if database.backend() == DatabaseBackendKind::Postgres {
        include_str!("catalog.sql").replace("X'", "'\\x")
    } else {
        include_str!("catalog.sql").into()
    };
    database.execute_batch(catalog).await.unwrap();
    let inputs = vec![
        request(1002, "2026-09-23T02:00:00Z", Kind::Free),
        request(1003, "2026-09-23T02:00:00Z", Kind::Mixed),
        request(1004, "2026-09-23T04:00:00Z", Kind::Scheduled),
        request(1005, "2026-09-23T02:00:00Z", Kind::Scheduled),
    ];
    for input in &inputs {
        assert_eq!(
            TerminalStoreV18::persist(database, input.clone())
                .await
                .unwrap(),
            TerminalPersistOutcomeV18::Inserted
        );
    }
    // Deletion changes only the mutable root; immutable component identities
    // and financial rows must continue to refer to the original model.
    database.execute_batch("UPDATE model SET deleted_at=1790208000000,updated_at=1790208000000,revision=revision+1 WHERE id=20").await.unwrap();
    inputs
}

#[derive(Clone, Copy)]
enum Kind {
    Free,
    Mixed,
    Scheduled,
}

fn identity(id: u16, model: i64, tool: bool, name: &str) -> UsageComponentIdentity {
    UsageComponentIdentity::new(
        id,
        if tool {
            UsageComponentRole::HostedImageTool
        } else {
            UsageComponentRole::Primary
        },
        if tool {
            BillingScene::HostedImageTool
        } else {
            BillingScene::Conversation
        },
        1,
        model,
        model + 1,
        name,
        format!("{name}-upstream"),
    )
    .unwrap()
}

fn request(record_id: i64, instant: &str, kind: Kind) -> TerminalRequestInputV18 {
    let pricing_at = periodic::at(instant);
    let request_id = format!("00000000-0000-0000-0000-{record_id:012}");
    let primary = match kind {
        Kind::Free => identity(1, 12, false, "free-model"),
        Kind::Mixed => identity(1, 10, false, "retained-model"),
        Kind::Scheduled => identity(1, 22, false, "scheduled-model"),
    };
    let mut identities = vec![primary.clone()];
    let primary_billing = match kind {
        Kind::Free => ComponentBillingContextV4::Free {
            retained_rate_card_id: None,
            retained_rate_card_version_id: None,
        },
        Kind::Mixed => {
            let old = periodic::retained_card();
            let version = &old.versions[1];
            ComponentBillingContextV4::Metered {
                rate_card: Some(FrozenRateCardAny::V2(
                    FrozenRateCardV2::try_new(
                        100,
                        102,
                        2,
                        version.effective_from,
                        currency("USD"),
                        ValidatedPricingPayloadV2::decode(
                            BillingScene::Conversation,
                            &version.pricing_payload,
                            version.payload_hash,
                        )
                        .unwrap(),
                        BillingScene::Conversation,
                    )
                    .unwrap(),
                )),
                adjustment: None,
            }
        }
        Kind::Scheduled => ComponentBillingContextV4::Metered {
            rate_card: Some(FrozenRateCardAny::V3(
                FrozenRateCardV3::try_new(
                    400,
                    401,
                    1,
                    1,
                    currency("USD"),
                    scheduled_pricing(),
                    Some(&schedule()),
                    BillingScene::Conversation,
                    pricing_at,
                )
                .unwrap(),
            )),
            adjustment: None,
        },
    };
    let mut components = vec![ComponentRatingContextV4 {
        identity: primary.clone(),
        billing: primary_billing,
        fx: (!matches!(kind, Kind::Free)).then(|| FrozenFxConversionV2::identity(currency("USD"))),
    }];
    let (profile_id, profile_version_id) = match kind {
        Kind::Free => (32, 33),
        Kind::Mixed => (30, 31),
        Kind::Scheduled => (42, 43),
    };
    let mut profiles = vec![BillingProfileSnapshotV17 {
        component_id: 1,
        profile_id,
        profile_version_id,
    }];
    if matches!(kind, Kind::Mixed) {
        let tool = identity(2, 20, true, "retained-tool");
        identities.push(tool.clone());
        components.push(ComponentRatingContextV4 {
            identity: tool,
            billing: ComponentBillingContextV4::Metered {
                rate_card: Some(FrozenRateCardAny::V2(
                    FrozenRateCardV2::try_new(
                        600,
                        601,
                        1,
                        1,
                        currency("EUR"),
                        tool_pricing(),
                        BillingScene::HostedImageTool,
                    )
                    .unwrap(),
                )),
                adjustment: None,
            },
            fx: Some(
                FrozenFxConversionV2::rate(
                    81,
                    currency("EUR"),
                    currency("USD"),
                    FxRatio::try_new(2, 1).unwrap(),
                    periodic::at("2026-09-22T00:00:00Z"),
                )
                .unwrap(),
            ),
        });
        profiles.push(BillingProfileSnapshotV17 {
            component_id: 2,
            profile_id: 40,
            profile_version_id: 41,
        });
    }
    let mut observations = RequestUsageObservation::default();
    for identity in &identities {
        let tool = identity.role == UsageComponentRole::HostedImageTool;
        let mut component = UsageComponentObservation::new(
            identity.clone(),
            if tool {
                UsageProducerProfileV2::HostedImageTool
            } else {
                UsageProducerProfileV2::OpenAiConversation
            },
        )
        .unwrap();
        if tool {
            component
                .observe_quantity(
                    TOKEN_INPUT_STANDARD,
                    2,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .unwrap();
        } else {
            for (key, amount) in [(TOKEN_INPUT_STANDARD, 10), (TOKEN_OUTPUT_STANDARD, 20)] {
                component
                    .observe_quantity(
                        key,
                        amount,
                        UsageQuantitySource::ProviderReported,
                        UsageAccountingRole::Chargeable,
                        UsageObservationSemantics::TerminalAbsolute,
                    )
                    .unwrap();
            }
        }
        component.observe_terminal();
        observations.add_component(component).unwrap();
    }
    let usage = observations.freeze(UsageFactFinality::Final).unwrap();
    let rating =
        RatingContextV4::try_new(&request_id, pricing_at, currency("USD"), components).unwrap();
    let cost = rate_cost_fact_v5(&usage, &rating).unwrap();
    let terminal_credit = TerminalCreditSettlementDraftV2::from_cost_fact(
        50,
        70,
        AccountCurrency::Usd,
        cost.calculation_fact(),
        rating.calculation_context(),
    )
    .unwrap();
    let record = RequestRecordV17::try_new(RequestRecordV17 {
        request_id: RequestRecordId::parse(&request_id).unwrap(),
        api_key_id: 50,
        operation: RequestOperation::Conversation,
        downstream_protocol: DownstreamProtocol::Openai,
        execution: Some(ExecutionSnapshotV17 {
            actual_api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ChatCompletions,
            },
            request_contract: ApiRequestContractId::ChatCompletions,
            components: identities,
            credit: terminal_credit.as_ref().map(|_| CreditAccountSnapshotV17 {
                api_key_id: 50,
                credit_account_id: 70,
                account_currency: AccountCurrency::Usd,
                verified_at: pricing_at,
            }),
            dispatched_at: pricing_at,
        }),
        terminal: EvidenceTerminalV17 {
            status: EvidenceTerminalStatusV17::Succeeded,
            stage: EvidenceTerminalStageV17::DownstreamDelivery,
            downstream_formed: true,
        },
    })
    .unwrap();
    let envelope = EvidenceEnvelopeV18::try_new(EvidenceEnvelopeV18Input {
        request_record: record,
        usage_fact: usage,
        rating_context: Some(rating),
        cost_fact: Some(cost),
        terminal_credit,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    TerminalRequestInputV18 {
        record_id,
        api_key_version_id: 51,
        api_key_credential_id: 52,
        client_request_id: None,
        client_ip: None,
        logical_model_id: None,
        logical_model_version_id: None,
        requested_model_name: primary.public_name.as_str().to_owned(),
        base_requested_model_name: None,
        resolved_patch_suffix: None,
        requested_model_namespace: "PHYSICAL".into(),
        requested_model_variant: "BASE".into(),
        visibility: "body_started".into(),
        upstream_outcome: "SUCCEEDED".into(),
        actual_response_mode: "NON_STREAMING".into(),
        error_code: None,
        received_at: pricing_at - 10,
        persisted_at: pricing_at + 10,
        total_duration_ms: 20,
        upstream_request_sent_after_ms: Some(10),
        first_response_body_after_ms: Some(12),
        first_token_after_ms: Some(13),
        upstream_request_sent_at: Some(pricing_at),
        upstream_response_headers_after_ms: Some(11),
        upstream_first_body_chunk_after_ms: Some(12),
        max_upstream_response_idle_ms: Some(1),
        downstream_route_id: "openai.chat".into(),
        upstream_http_status: Some(200),
        downstream_http_status: Some(200),
        error_http_status: None,
        timeout_phase: None,
        retry_after_seconds: None,
        error_summary: None,
        error_summary_truncated: None,
        error_summary_original_bytes: None,
        channel: Some(ChannelSnapshotInputV17 {
            provider_version_id: 2,
            provider_credential_id: 60,
            credential_form: "API_KEY".into(),
            credential_key_prefix: "fixture".into(),
            credential_key_last4: "0000".into(),
            selection_reason: "ONLY_LEGAL_API".into(),
            rules_version: 3,
            actual_upstream_method: "POST".into(),
            actual_upstream_url: "https://example.test/v1/chat/completions".into(),
            actual_upstream_url_truncated: false,
            actual_upstream_url_original_bytes: 40,
        }),
        diagnostic_context: None,
        billing_profiles: profiles,
        envelope,
    }
}

pub fn canonical_snapshot(inputs: &[TerminalRequestInputV18]) -> Value {
    Value::Array(inputs.iter().map(|input| json!({
        "record_id": input.record_id,
        "digest": input.envelope.content_digest(),
        "canonical": String::from_utf8(input.envelope.canonical_bytes().to_vec()).unwrap(),
    })).collect())
}
