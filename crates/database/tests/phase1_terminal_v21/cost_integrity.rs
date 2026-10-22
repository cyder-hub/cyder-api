use super::*;
use cyder_database::catalog_v2::CatalogV2Repository as Catalog;
use cyder_domain::{
    cost::{
        accounting::AccountingMode,
        rate_card::v2::PricingAdjustmentV2,
        rating::{v4::FrozenPricingAdjustmentV2, v7::*},
    },
    credit::settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
    usage::v2::RequestUsageFact,
};

fn freeze_input(
    original: &TerminalRequestInputV21,
    context: RatingContextV6,
    usage: RequestUsageFact,
    record_id: i64,
    key_id: i64,
    credential_id: i64,
) -> TerminalRequestInputV21 {
    let old = &original.envelope;
    let cost = rate_cost_fact_v7(&usage, &context).unwrap();
    let mut record = old.request_record().clone();
    record.request_id =
        cyder_domain::request_evidence::RequestRecordId::parse(context.request_id()).unwrap();
    record.api_key_id = key_id;
    let execution = record.execution.as_mut().unwrap();
    execution.components = context
        .components()
        .iter()
        .map(|c| c.identity.clone())
        .collect();
    if let Some(account) = &mut execution.credit {
        account.api_key_id = key_id;
    }
    let terminal_credit = TerminalCreditSettlementDraftV3::from_cost_fact_v7(
        &cost,
        &context,
        execution
            .credit
            .as_ref()
            .map(|account| CreditSettlementAccountV3 {
                api_key_id: key_id,
                credit_account_id: account.credit_account_id,
                account_currency: account.account_currency,
            }),
    )
    .unwrap();
    let mut credentials = old.credentials().clone();
    credentials.api_key_credential_id = credential_id;
    let mut input = original.clone();
    input.record_id = record_id;
    input.billing_profiles = context
        .components()
        .iter()
        .map(|c| BillingProfileSnapshotV17 {
            component_id: c.identity.component_id,
            profile_id: c.profile.profile_id,
            profile_version_id: c.profile.profile_version_id,
        })
        .collect();
    input.envelope = EvidenceEnvelopeV21::try_new(EvidenceEnvelopeV21Input {
        user_identity: old.user_identity().clone(),
        credentials,
        request_record: record,
        usage_fact: usage,
        rating_context: Some(context),
        cost_fact: Some(cost),
        terminal_credit,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    input
}

fn with_adjustment(
    original: &TerminalRequestInputV21,
    id: i64,
    factor: i64,
) -> TerminalRequestInputV21 {
    let prior = original.envelope.rating_context().unwrap();
    let mut components = prior.components().to_vec();
    let FrozenComponentPricingV2::Ready(price) = &mut components[0].pricing else {
        panic!("ready price fixture")
    };
    price.adjustment = Some(FrozenPricingAdjustmentV2::try_new(id, 22, factor).unwrap());
    let context = RatingContextV6::try_new(
        prior.request_id(),
        AT,
        prior.account_currency().cloned(),
        components,
    )
    .unwrap();
    let usage = fixture::usage(&context, false);
    freeze_input(original, context, usage, original.record_id, 90, 92)
}

fn adjustment(id: i64, model_id: i64, start: i64, end: i64) -> PricingAdjustmentV2 {
    PricingAdjustmentV2 {
        id,
        model_id,
        name: format!("Frozen adjustment {id}"),
        description: None,
        factor_ppm: 500_000,
        starts_at: start,
        ends_at: end,
        stopped_at: None,
        created_at: NOW,
    }
}

fn wallet_balance(db: &TestDatabase) -> Vec<i64> {
    balance(db)[0]
        .split(':')
        .map(|v| v.parse().unwrap())
        .collect()
}

async fn frozen_adjustment_survives_same_millisecond_stop(db: TestDatabase) {
    let original = setup_mode(&db, AccountingMode::WalletAndCost).await;
    Catalog::insert_adjustment(&db, adjustment(29800, 22, AT, AT + 100))
        .await
        .unwrap();
    // Freeze first, then stop; the millisecond timestamps cannot encode this ordering.
    let input = with_adjustment(&original, 29800, 500_000);
    assert_eq!(
        input.envelope.cost_fact().unwrap().components()[0].adjusted_amount_picos,
        Some(88)
    );
    Catalog::stop_adjustment(&db, 29800, AT).await.unwrap();
    let before = wallet_balance(&db);
    assert_eq!(
        TerminalStoreV21::persist(&db, input.clone()).await.unwrap(),
        TerminalPersistOutcomeV21::Inserted
    );
    let summary = TerminalStoreV21::load_summary(&db, input.envelope.request_id().as_str().into())
        .await
        .unwrap();
    assert_eq!(
        (
            summary.evidence_schema_version,
            summary.cost_schema_version,
            summary.settlement_schema_version
        ),
        (21, Some(7), Some(3))
    );
    assert_eq!(
        (
            summary.execution_components,
            summary.cost_components,
            summary.settlement_components,
            summary.debit_count
        ),
        (1, 1, 1, 1)
    );
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(adjusted_subtotal_picos AS TEXT)||':'||CAST(pricing_adjustment_id AS TEXT)||':'||CAST(adjustment_factor_ppm AS TEXT) AS value FROM cost_component WHERE request_record_id=23000"
        ),
        ["88:29800:500000"]
    );
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(amount_picos AS TEXT) AS value FROM credit_transaction WHERE request_record_id=23000 AND kind='COST_DEBIT'"
        ),
        ["-88"]
    );
    assert_eq!(
        wallet_balance(&db),
        [before[0] - 88, before[1] + 88, before[2], before[3] + 1]
    );
    let committed = current_fixture::fingerprints(&db);
    assert_eq!(
        TerminalStoreV21::persist(&db, input).await.unwrap(),
        TerminalPersistOutcomeV21::Existing
    );
    assert_eq!(current_fixture::fingerprints(&db), committed);
    db.runtime().close_and_drain().await;
}

async fn frozen_adjustment_rejects_forged_terms(db: TestDatabase) {
    let original = setup_mode(&db, AccountingMode::WalletAndCost).await;
    for value in [
        adjustment(29800, 22, AT, AT + 100),
        adjustment(29801, 22, AT + 100, AT + 200),
        adjustment(29802, 22, NOW, AT),
        adjustment(29803, 12, AT, AT + 100),
    ] {
        Catalog::insert_adjustment(&db, value).await.unwrap();
    }
    let before = current_fixture::fingerprints(&db);
    for (id, factor) in [
        (29800, 600_000),
        (29801, 500_000),
        (29802, 500_000),
        (29803, 500_000),
        (29804, 500_000),
    ] {
        let input = with_adjustment(&original, id, factor);
        assert!(
            matches!(
                TerminalStoreV21::persist(&db, input).await,
                Err(TerminalStoreV21Error::HistoricalShared(
                    cyder_database::terminal_v19::TerminalStoreV19Error::InvalidInput
                ))
            ),
            "adjustment {id}, factor {factor}"
        );
        assert_eq!(
            current_fixture::fingerprints(&db),
            before,
            "forged terms must not save evidence or debit the wallet"
        );
    }
    db.runtime().close_and_drain().await;
}

macro_rules! paired_integrity {
    ($sq:ident, $pg:ident, $case:ident) => {
        #[tokio::test]
        async fn $sq() {
            $case(
                TestDatabase::new_sqlite_source16_default(concat!(stringify!($sq), ".sqlite"))
                    .await,
            )
            .await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
        async fn $pg() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
            TestDatabase::validate_phase1_postgres_url(&url).unwrap();
            TestDatabase::reset_dedicated_postgres17_schema(
                &url,
                "cyder_database_refactor_phase1_test",
                "postgres",
            );
            $case(TestDatabase::new_postgres_source16(&url).await).await;
        }
    };
}
paired_integrity!(
    sqlite_frozen_adjustment_same_millisecond_stop,
    postgres17_frozen_adjustment_same_millisecond_stop,
    frozen_adjustment_survives_same_millisecond_stop
);
paired_integrity!(
    sqlite_frozen_adjustment_forged_terms,
    postgres17_frozen_adjustment_forged_terms,
    frozen_adjustment_rejects_forged_terms
);

async fn opposite_model_requests(db: &TestDatabase) -> [TerminalRequestInputV21; 2] {
    use cyder_database::catalog_v2::rate_card_json::RateCardJsonRepository as Rates;
    use cyder_domain::{
        cost::rate_card::{
            CurrencyCode,
            v2::{PriceBandV2, PriceItemV2, PriceSelectorV2, UnitPriceV2},
            v4::*,
        },
        model::BillingScene,
        usage::v2::*,
    };
    let original = setup_mode(db, AccountingMode::WalletAndCost).await;
    let pricing = ValidatedPricingPayloadV4::try_new(
        BillingScene::HostedImageTool,
        None,
        PricingPayloadV4 {
            standard: Some(PriceProfileV4 {
                tier_mode: TierModeV4::None,
                base: PriceBandV2 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV2 {
                        selector: PriceSelectorV2::Usage {
                            key: IMAGE_OUTPUT_FINAL,
                        },
                        unit_price: UnitPriceV2::Flat {
                            amount_picos: 25,
                            pricing_quantity: 1,
                        },
                        charge_trigger: None,
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    Rates::insert_with_initial_version(
        db,
        RateCardAggregateV4 {
            root: RateCardRootV4 {
                id: 27400,
                name_key: "lock tool".into(),
                name: "Lock tool".into(),
                description: None,
                scene: BillingScene::HostedImageTool,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                archived_at: None,
                revision: 0,
                created_at: NOW,
                updated_at: NOW,
            },
            versions: vec![RateCardVersionV4 {
                id: 27401,
                rate_card_id: 27400,
                effective_from: AT,
                pricing_schema_version: 4,
                pricing_payload: pricing.canonical().into(),
                schedule_id: None,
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
    let tool_price = FrozenRateCardV4::try_new(
        27400,
        27401,
        AT,
        CurrencyCode::parse("USD").unwrap(),
        pricing,
        None,
        BillingScene::HostedImageTool,
        AT,
    )
    .unwrap();
    for id in [27100, 27110] {
        // Capability content is inserted before the immutable version seals it.
        db.execute_transactional_fixture_batch(format!(
            "INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES({id},1,{id}+1,'lock-model-{id}',0,{NOW},{NOW});
             INSERT INTO model_version_capability(model_version_id,capability) VALUES({id}+1,'CONVERSATION'),({id}+1,'HOSTED_IMAGE_TOOL');
             INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES({id}+1,{id},1,'lock-model-{id}','lock-upstream-{id}',TRUE,TRUE,{NOW});
             INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES({id}+100,{id},'CONVERSATION',{id}+101,0,{NOW},{NOW}),({id}+200,{id},'HOSTED_IMAGE_TOOL',{id}+201,0,{NOW},{NOW});
             INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES({id}+101,{id}+100,{id},'WALLET_AND_COST',22100,{NOW}),({id}+201,{id}+200,{id},'WALLET_AND_COST',27400,{NOW});"
        )).await.unwrap();
    }
    db.execute_batch(format!(
        "INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) SELECT 27500,user_id,'second financial key',TRUE,0,{NOW},{NOW} FROM api_key WHERE id=90;
         INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(27501,27500,'second-financial-fixture-hash','fixture****2750',{NOW});"
    )).await.unwrap();
    let make = |primary_id, tool_id, record_id, key, credential| {
        let mut primary = original.envelope.rating_context().unwrap().components()[0].clone();
        primary.identity = UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            1,
            primary_id,
            primary_id + 1,
            format!("lock-model-{primary_id}"),
            format!("lock-upstream-{primary_id}"),
        )
        .unwrap();
        primary.profile.profile_id = primary_id + 100;
        primary.profile.profile_version_id = primary_id + 101;
        primary.profile.model_id = primary_id;
        let mut tool = primary.clone();
        tool.identity = UsageComponentIdentity::new(
            2,
            UsageComponentRole::HostedImageTool,
            BillingScene::HostedImageTool,
            1,
            tool_id,
            tool_id + 1,
            format!("lock-model-{tool_id}"),
            format!("lock-upstream-{tool_id}"),
        )
        .unwrap();
        tool.profile.profile_id = tool_id + 200;
        tool.profile.profile_version_id = tool_id + 201;
        tool.profile.model_id = tool_id;
        tool.profile.scene = BillingScene::HostedImageTool;
        tool.profile.rate_card_id = Some(27400);
        tool.pricing = FrozenComponentPricingV2::Ready(FrozenValuationPriceV2 {
            rate_card: tool_price.clone(),
            adjustment: None,
            dispatch_price_issues: vec![],
        });
        let context = RatingContextV6::try_new(
            format!("00000000-0000-0000-0000-{record_id:012}"),
            AT,
            original
                .envelope
                .rating_context()
                .unwrap()
                .account_currency()
                .cloned(),
            vec![primary, tool],
        )
        .unwrap();
        let mut observed = RequestUsageObservation::default();
        for component in context.components() {
            let hosted = component.identity.role == UsageComponentRole::HostedImageTool;
            let mut usage = UsageComponentObservation::new(
                component.identity.clone(),
                if hosted {
                    UsageProducerProfileV2::HostedImageTool
                } else {
                    UsageProducerProfileV2::OpenAiConversation
                },
            )
            .unwrap();
            let quantities = if hosted {
                vec![(IMAGE_OUTPUT_FINAL, 1, UsageAccountingRole::Chargeable)]
            } else {
                vec![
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
                ]
            };
            for (quantity, value, role) in quantities {
                usage
                    .observe_quantity(
                        quantity,
                        value,
                        UsageQuantitySource::ProviderReported,
                        role,
                        UsageObservationSemantics::TerminalAbsolute,
                    )
                    .unwrap();
            }
            usage.observe_terminal();
            observed.add_component(usage).unwrap();
        }
        freeze_input(
            &original,
            context,
            observed.freeze(UsageFactFinality::Final).unwrap(),
            record_id,
            key,
            credential,
        )
    };
    [
        make(27100, 27110, 23000, 90, 92),
        make(27110, 27100, 23001, 27500, 27501),
    ]
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
async fn postgres17_opposite_component_models_preserve_both_financial_graphs() {
    use diesel::{
        Connection, PgConnection, QueryableByName, RunQueryDsl,
        connection::SimpleConnection,
        sql_types::{BigInt, Text},
    };
    use std::time::Duration;
    #[derive(QueryableByName)]
    struct Waiting {
        #[diesel(sql_type=BigInt)]
        matching: i64,
    }
    async fn wait_for_lock(conn: &mut PgConnection, record: i64) {
        tokio::time::timeout(Duration::from_secs(10), async {
            let mut polling = tokio::time::interval(Duration::from_millis(10));
            loop {
                polling.tick().await;
                let row = diesel::sql_query("SELECT COUNT(*) AS matching FROM pg_stat_activity WHERE application_name=$1 AND cardinality(pg_blocking_pids(pid))>0")
                    .bind::<Text,_>(format!("phase1-financial-{record}")).get_result::<Waiting>(conn).unwrap();
                if row.matching == 1 { break; }
            }
        }).await.expect("terminal transaction must reach a database lock wait");
    }
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::validate_phase1_postgres_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_database_refactor_phase1_test",
        "postgres",
    );
    let db = TestDatabase::new_postgres_source16(&url).await;
    let [forward, reverse] = opposite_model_requests(&db).await;
    let before = wallet_balance(&db);
    db.execute_batch("CREATE FUNCTION financial_request_tag() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN PERFORM set_config('application_name','phase1-financial-'||NEW.record_id::text,true); RETURN NEW; END $$; CREATE TRIGGER financial_request_tag BEFORE INSERT ON request_record FOR EACH ROW EXECUTE FUNCTION financial_request_tag();").await.unwrap();
    let mut blocker = PgConnection::establish(&url).unwrap();
    blocker
        .batch_execute("BEGIN; UPDATE model SET revision=revision WHERE id=27110;")
        .unwrap();
    let mut probe = PgConnection::establish(&url).unwrap();
    let first_db = db.clone();
    let first_input = reverse.clone();
    let first =
        tokio::spawn(async move { TerminalStoreV21::persist(&first_db, first_input).await });
    wait_for_lock(&mut probe, 23001).await;
    let second_db = db.clone();
    let second_input = forward.clone();
    let second =
        tokio::spawn(async move { TerminalStoreV21::persist(&second_db, second_input).await });
    wait_for_lock(&mut probe, 23000).await;
    // Both transactions are actually waiting before release. With component-order
    // locking the first takes B then waits for A, while the second holds A and waits for B.
    blocker.batch_execute("ROLLBACK").unwrap();
    let (first, second) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(first, second)
    })
    .await
    .unwrap();
    let results = [first.unwrap(), second.unwrap()];
    assert!(
        results
            .iter()
            .all(|v| matches!(v, Ok(TerminalPersistOutcomeV21::Inserted))),
        "both completed requests must commit: {results:?}"
    );
    for input in [forward, reverse] {
        let summary =
            TerminalStoreV21::load_summary(&db, input.envelope.request_id().as_str().into())
                .await
                .unwrap();
        assert_eq!(
            (
                summary.execution_components,
                summary.cost_components,
                summary.settlement_components,
                summary.debit_count
            ),
            (2, 2, 2, 1)
        );
        assert_eq!(
            (
                summary.evidence_schema_version,
                summary.cost_schema_version,
                summary.settlement_schema_version
            ),
            (21, Some(7), Some(3))
        );
        assert_eq!(
            TerminalStoreV21::persist(&db, input).await.unwrap(),
            TerminalPersistOutcomeV21::Existing
        );
    }
    assert_eq!(
        wallet_balance(&db),
        [before[0] - 400, before[1] + 400, before[2], before[3] + 2]
    );
    assert_eq!(
        fixture::fixture::rows(
            &db,
            "SELECT CAST(amount_picos AS TEXT) AS value FROM credit_transaction WHERE request_record_id IN (23000,23001) AND kind='COST_DEBIT' ORDER BY request_record_id"
        ),
        ["-200", "-200"]
    );
    db.runtime().close_and_drain().await;
}
