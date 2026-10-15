#![allow(dead_code)]
//! M10-only SQL parent fixtures exercise the actual Current cost writer/readers.
//! These are not V21 terminal-envelope or writer-owner acceptance tests (task24).
#[path = "database_refactor_phase1/mod.rs"]
pub(crate) mod fixture;
use cyder_database::{
    Phase1MigrationFailure, TestDatabase,
    catalog_v2::{CatalogV2Repository, rate_card_json::RateCardJsonRepository as Rates},
    pricing_schedule::PricingScheduleRepository as Schedules,
    runtime::DatabaseBackendKind,
};
use cyder_domain::{
    cost::{
        accounting::AccountingMode,
        pricing_schedule::{v2::*, *},
        rate_card::{
            CurrencyCode,
            v2::{PriceBandV2, PriceItemV2, PriceSelectorV2, UnitPriceV2},
            v4::*,
        },
        rating::{v6::FrozenAccountingProfileV1, v7::*},
    },
    model::{BillingScene, ModelAccountingProfileDraft},
    usage::v2::*,
};
use sha2::{Digest, Sha256};
pub(crate) const NOW: i64 = 1_800_000_000_000;
pub(crate) const AT: i64 = NOW + 1000;
pub(crate) async fn upgrade(db: &TestDatabase) {
    fixture::seed_source27(db).await;
    match db.backend() {
        DatabaseBackendKind::Sqlite => db
            .apply_phase1_sqlite_for_test(NOW, Phase1MigrationFailure::None)
            .unwrap(),
        DatabaseBackendKind::Postgres => db
            .apply_phase1_postgres_for_test(NOW, Phase1MigrationFailure::None)
            .unwrap(),
    };
}
pub(crate) fn profile(tiered: bool, multiplier: i64) -> PriceProfileV4 {
    let items = |factor: i64| {
        vec![
            PriceItemV2 {
                selector: PriceSelectorV2::Usage {
                    key: TOKEN_INPUT_STANDARD,
                },
                unit_price: UnitPriceV2::Flat {
                    amount_picos: 3 * factor,
                    pricing_quantity: 2,
                },
                charge_trigger: None,
            },
            PriceItemV2 {
                selector: PriceSelectorV2::Usage {
                    key: UsageQuantityKey {
                        cache: UsageCache::Read,
                        ..TOKEN_INPUT_TOTAL
                    },
                },
                unit_price: UnitPriceV2::Flat {
                    amount_picos: 5 * factor,
                    pricing_quantity: 2,
                },
                charge_trigger: None,
            },
            PriceItemV2 {
                selector: PriceSelectorV2::Usage {
                    key: TOKEN_OUTPUT_STANDARD,
                },
                unit_price: UnitPriceV2::Flat {
                    amount_picos: 0,
                    pricing_quantity: 1,
                },
                charge_trigger: None,
            },
            PriceItemV2 {
                selector: PriceSelectorV2::RequestCount,
                unit_price: UnitPriceV2::Flat {
                    amount_picos: 5 * factor,
                    pricing_quantity: 1,
                },
                charge_trigger: Some(
                    cyder_domain::cost::rate_card::ChargeTrigger::UpstreamDispatched,
                ),
            },
        ]
    };
    PriceProfileV4 {
        tier_mode: if tiered {
            TierModeV4::InputTotalTokens
        } else {
            TierModeV4::None
        },
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: items(2 * multiplier),
        },
        tiers: if tiered {
            vec![PriceBandV2 {
                min_basis_quantity: 100,
                items: items(multiplier),
            }]
        } else {
            vec![]
        },
    }
}
async fn calendar(db: &TestDatabase, id: i64) {
    let content = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "UTC".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "daily".into(),
            name: "Daily".into(),
            day_kind: BaseDayKindV1::EveryDay,
            intervals: vec![MinuteIntervalV1 {
                start_minute: 0,
                end_minute: 1440,
            }],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    })
    .unwrap();
    Schedules::insert_with_initial_version(
        db,
        PricingScheduleAggregateV2 {
            root: PricingScheduleRootV2 {
                id,
                name: format!("V7 calendar {id}"),
                description: None,
                revision: 0,
                created_at: NOW,
                updated_at: NOW,
                archived_at: None,
            },
            versions: vec![PricingScheduleVersionV2 {
                id: id + 1,
                schedule_id: id,
                effective_from: NOW,
                created_at: NOW,
                cancelled_at: None,
                cancellation_reason: None,
                schema_version: 1,
                canonical_payload: content.canonical().into(),
                payload_digest: content.digest(),
            }],
        },
        NOW,
    )
    .await
    .unwrap();
}
pub(crate) async fn setup(db: &TestDatabase, scheduled: bool) -> RatingContextV6 {
    upgrade(db).await;
    if scheduled {
        calendar(db, 22000).await;
        calendar(db, 22002).await;
    }
    let payload = PricingPayloadV4 {
        standard: (!scheduled).then(|| profile(true, 1)),
        scheduled: scheduled.then(|| ScheduledPricingV4 {
            default_profile: profile(false, 1),
            alternate_profile: profile(false, 2),
        }),
    };
    let pricing = ValidatedPricingPayloadV4::try_new(
        BillingScene::Conversation,
        scheduled.then_some(22000),
        payload,
    )
    .unwrap();
    let root = RateCardRootV4 {
        id: 22100,
        name_key: "v7 cost".into(),
        name: "V7 Cost".into(),
        description: None,
        scene: BillingScene::Conversation,
        currency_code: CurrencyCode::parse("USD").unwrap(),
        archived_at: None,
        revision: 0,
        created_at: NOW,
        updated_at: NOW,
    };
    Rates::insert_with_initial_version(
        db,
        RateCardAggregateV4 {
            root: root.clone(),
            versions: vec![RateCardVersionV4 {
                id: 22101,
                rate_card_id: 22100,
                effective_from: AT,
                pricing_schema_version: 4,
                pricing_payload: pricing.canonical().into(),
                schedule_id: pricing.schedule_id(),
                payload_hash: pricing.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: NOW,
            }],
        },
        NOW,
    )
    .await
    .unwrap();
    let existing = CatalogV2Repository::get_accounting_profile(db, 42)
        .await
        .unwrap();
    let plan = existing
        .plan_update(
            existing.root.revision,
            22501,
            NOW + 1,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::CostOnly,
                rate_card_id: Some(root.id),
            },
        )
        .unwrap();
    CatalogV2Repository::commit_accounting_profile(db, plan, NOW + 1)
        .await
        .unwrap();
    let model = CatalogV2Repository::get_model(db, 22).await.unwrap();
    let identity = UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::Conversation,
        model.root.provider_id,
        22,
        model.current.id,
        model.current.public_name.clone(),
        model.current.upstream_model_name.clone(),
    )
    .unwrap();
    let schedule = if scheduled {
        Some(
            Schedules::get(db, 22000, AT)
                .await
                .unwrap()
                .effective_version(AT)
                .unwrap()
                .clone(),
        )
    } else {
        None
    };
    let card = FrozenRateCardV4::try_new(
        root.id,
        22101,
        AT,
        root.currency_code,
        pricing,
        schedule.as_ref(),
        root.scene,
        AT,
    )
    .unwrap();
    RatingContextV6::try_new(
        "00000000-0000-0000-0000-000000023000",
        AT,
        None,
        vec![ComponentRatingContextV6 {
            identity,
            profile: FrozenAccountingProfileV1 {
                profile_id: 42,
                profile_version_id: 22501,
                model_id: 22,
                scene: BillingScene::Conversation,
                accounting_mode: AccountingMode::CostOnly,
                rate_card_id: Some(root.id),
            },
            pricing: FrozenComponentPricingV2::Ready(FrozenValuationPriceV2 {
                rate_card: card,
                adjustment: None,
                dispatch_price_issues: vec![],
            }),
            wallet_fx: None,
        }],
    )
    .unwrap()
}
pub(crate) fn usage(context: &RatingContextV6, unknown: bool) -> RequestUsageFact {
    let mut component = UsageComponentObservation::new(
        context.components()[0].identity.clone(),
        UsageProducerProfileV2::OpenAiConversation,
    )
    .unwrap();
    for (key, n, role) in [
        (TOKEN_INPUT_TOTAL, 100, UsageAccountingRole::Detail),
        (TOKEN_INPUT_STANDARD, 80, UsageAccountingRole::Chargeable),
        (
            UsageQuantityKey {
                cache: UsageCache::Read,
                ..TOKEN_INPUT_TOTAL
            },
            20,
            UsageAccountingRole::Chargeable,
        ),
        (TOKEN_OUTPUT_STANDARD, 0, UsageAccountingRole::Chargeable),
    ] {
        if unknown && key == TOKEN_INPUT_TOTAL {
            continue;
        }
        component
            .observe_quantity(
                key,
                n,
                UsageQuantitySource::ProviderReported,
                role,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
    }
    if unknown {
        component
            .mark_unknown(
                TOKEN_INPUT_TOTAL,
                UsageAccountingRole::Detail,
                UsageUnknownReason::NotObserved,
            )
            .unwrap();
    }
    component.observe_terminal();
    let mut observation = RequestUsageObservation::default();
    observation.add_component(component).unwrap();
    observation.freeze(UsageFactFinality::Final).unwrap()
}
pub(crate) async fn parent(db: &TestDatabase, context: &RatingContextV6, id: i64) {
    let c = &context.components()[0];
    let request = format!("00000000-0000-0000-0000-{id:012}");
    let marker = format!(
        "{:x}",
        Sha256::digest(format!("M10-only SQL parent {request}").as_bytes())
    );
    let hash_sql = if db.backend() == DatabaseBackendKind::Postgres {
        format!("decode('{marker}','hex')")
    } else {
        format!("X'{marker}'")
    };
    let sql=format!("INSERT INTO request_record(record_id,request_id,user_id,username_snapshot,api_key_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256) SELECT {id},'{request}',u.id,u.username,k.id,92,'CONVERSATION','OPENAI','cost-fixture','PHYSICAL','BASE','SUCCESS','UPSTREAM','body_started',{AT},{AT}+1,1,21,{hash_sql},{hash_sql} FROM api_key k JOIN users u ON u.id=k.user_id WHERE k.id=90;
 INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality) SELECT {id},1,'PRIMARY','CONVERSATION',m.provider_id,p.current_version_id,m.id,m.current_version_id,m.current_public_name,mv.upstream_model_name,{profile},{version},'GENERIC','FINAL' FROM model m JOIN model_version mv ON mv.id=m.current_version_id JOIN provider p ON p.id=m.provider_id WHERE m.id=22;",profile=c.profile.profile_id,version=c.profile.profile_version_id);
    let sql = if db.backend() == DatabaseBackendKind::Postgres {
        sql.replace("zeroblob(32)", "decode(repeat('00',32),'hex')")
    } else {
        sql
    };
    db.execute_transactional_fixture_batch(sql).await.unwrap();
}
pub(crate) fn assert_m10(db: &TestDatabase) {
    let names = "'cost_fact','cost_component','cost_component_schedule_ref','cost_line','cost_issue','cost_usd_component','cost_usd_fact','fx_rate_fact','fx_rate_observation','fx_rate_source_state'";
    let query = match db.backend() {
        DatabaseBackendKind::Sqlite => format!(
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM sqlite_master m JOIN pragma_table_info(m.name) p WHERE m.type='table' AND m.name IN ({names})"
        ),
        DatabaseBackendKind::Postgres => format!(
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM information_schema.columns WHERE table_schema='public' AND table_name IN ({names})"
        ),
    };
    assert_eq!(fixture::rows(db, &query), vec!["96"]);
    let cols = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "SELECT name AS value FROM pragma_table_info('cost_component') WHERE name IN ('billing_mode','accounting_mode')"
        }
        DatabaseBackendKind::Postgres => {
            "SELECT column_name AS value FROM information_schema.columns WHERE table_schema='public' AND table_name='cost_component' AND column_name IN ('billing_mode','accounting_mode')"
        }
    };
    assert_eq!(fixture::rows(db, cols), vec!["billing_mode"]);
}
