#[path = "fixtures/database_refactor_phase1/mod.rs"]
mod fixture;
use cyder_database::{
    TestDatabase,
    catalog_v2::{
        CatalogV2PersistenceError as Error, rate_card_json::RateCardJsonRepository as Repo,
    },
    runtime::DatabaseBackendKind,
};
use cyder_domain::{
    cost::rate_card::{
        ChargeTrigger, CurrencyCode,
        v2::{PriceBandV2, PriceItemV2, PriceSelectorV2, UnitPriceV2},
        v4::*,
    },
    model::BillingScene,
};
const NOW: i64 = 1_700_000_000_000;
fn profile(amount: i64) -> PriceProfileV4 {
    PriceProfileV4 {
        tier_mode: TierModeV4::None,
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
fn pricing(schedule: Option<i64>) -> ValidatedPricingPayloadV4 {
    ValidatedPricingPayloadV4::try_new(
        BillingScene::Conversation,
        schedule,
        PricingPayloadV4 {
            standard: schedule.is_none().then(|| profile(9_007_199_254_740_993)),
            scheduled: schedule.map(|_| ScheduledPricingV4 {
                default_profile: profile(20),
                alternate_profile: profile(30),
            }),
        },
    )
    .unwrap()
}
fn card(
    id: i64,
    name: &str,
    vid: i64,
    effective: i64,
    schedule: Option<i64>,
) -> RateCardAggregateV4 {
    let (name, name_key) = normalize_rate_card_name(name).unwrap();
    let price = pricing(schedule);
    RateCardAggregateV4 {
        root: RateCardRootV4 {
            id,
            name_key,
            name,
            description: Some("Synthetic V4".into()),
            scene: BillingScene::Conversation,
            currency_code: CurrencyCode::parse("USD").unwrap(),
            revision: 0,
            archived_at: None,
            created_at: NOW,
            updated_at: NOW,
        },
        versions: vec![RateCardVersionV4 {
            id: vid,
            rate_card_id: id,
            effective_from: effective,
            pricing_schema_version: 4,
            pricing_payload: price.canonical().into(),
            schedule_id: schedule,
            payload_hash: price.digest(),
            cancelled_at: None,
            cancellation_reason: None,
            created_at: NOW,
        }],
    }
}
macro_rules! paired {
    ($sq:ident,$pg:ident,$case:ident) => {
        #[tokio::test]
        async fn $sq() {
            $case(
                TestDatabase::new_sqlite_phase1_for_test(concat!(stringify!($sq), ".sqlite"), NOW)
                    .await,
            )
            .await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
        async fn $pg() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
            $case(TestDatabase::new_postgres_phase1_for_test(&url, NOW).await).await;
        }
    };
}
async fn timeline(db: TestDatabase) {
    let rt = db.runtime();
    let initial = card(10, " Card ", 9000, NOW, None);
    Repo::insert_with_initial_version(&rt, initial.clone(), NOW)
        .await
        .unwrap();
    assert_eq!(Repo::get(&rt, 10, NOW).await.unwrap(), initial);
    let a = initial
        .plan_version(0, 1000, NOW + 1000, pricing(None), NOW + 100)
        .unwrap();
    let b = initial
        .plan_version(0, 2000, NOW + 1000, pricing(None), NOW + 100)
        .unwrap();
    let (a, b) = tokio::join!(
        Repo::commit_version(&rt, 10, a, NOW + 100),
        Repo::commit_version(&rt, 10, b, NOW + 100)
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let loser = if a.is_ok() {
        b.unwrap_err()
    } else {
        a.unwrap_err()
    };
    assert!(matches!(loser, Error::RevisionConflict), "{loser:?}");
    let current = Repo::get(&rt, 10, NOW + 100).await.unwrap();
    assert_eq!(current.root.revision, 1);
    let future = current.future_version(NOW + 100).unwrap().id;
    let before = Repo::get_for_pricing(&rt, 10, NOW - 1).await.unwrap();
    assert!(before.effective_version.is_none());
    assert_eq!(before.next_effective_from, Some(NOW));
    let before = Repo::get_for_pricing(&rt, 10, NOW + 999).await.unwrap();
    assert_eq!(before.effective_version.unwrap().id, 9000);
    assert_eq!(before.next_effective_from, Some(NOW + 1000));
    assert_eq!(
        Repo::get_for_pricing(&rt, 10, NOW + 1000)
            .await
            .unwrap()
            .effective_version
            .unwrap()
            .id,
        future
    );
    let cancel = current
        .plan_cancel(1, future, NOW + 200, " superseded ".into())
        .unwrap();
    let (a, b) = tokio::join!(
        Repo::cancel_version(&rt, 10, cancel.clone()),
        Repo::cancel_version(&rt, 10, cancel)
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let loser = if a.is_ok() {
        b.unwrap_err()
    } else {
        a.unwrap_err()
    };
    assert!(matches!(loser, Error::RevisionConflict), "{loser:?}");
    let current = Repo::get(&rt, 10, NOW + 200).await.unwrap();
    assert_eq!(current.root.revision, 2);
    assert_eq!(
        Repo::get_for_pricing(&rt, 10, NOW + 5000)
            .await
            .unwrap()
            .effective_version
            .unwrap()
            .id,
        9000
    );
    let plan = current
        .plan_version(2, 500, NOW + 1000, pricing(None), NOW + 300)
        .unwrap();
    Repo::commit_version(&rt, 10, plan, NOW + 300)
        .await
        .unwrap();
    let current = Repo::get(&rt, 10, NOW + 300).await.unwrap();
    let mut root = current.root.clone();
    root.revision = current.validate_archive(3, NOW + 400).unwrap();
    root.updated_at = NOW + 400;
    root.archived_at = Some(NOW + 400);
    Repo::update_root(&rt, root, 3, NOW + 400).await.unwrap();
    let archived = Repo::get(&rt, 10, NOW + 400).await.unwrap();
    assert_eq!(archived.effective_version(NOW + 1000).unwrap().id, 500);
    assert!(matches!(
        archived.plan_version(4, 501, NOW + 2000, pricing(None), NOW + 500),
        Err(RateCardLifecycleErrorV4::Archived)
    ));
    assert_eq!(
        Repo::get_for_pricing(&rt, 10, NOW + 1000)
            .await
            .unwrap()
            .effective_version
            .unwrap()
            .id,
        500
    );
    let cancel = archived
        .plan_cancel(4, 500, NOW + 500, "stop future after archive".into())
        .unwrap();
    Repo::cancel_version(&rt, 10, cancel).await.unwrap();
    let stopped = Repo::get(&rt, 10, NOW + 500).await.unwrap();
    assert_eq!(stopped.root.archived_at, archived.root.archived_at);
    assert_eq!(stopped.root.revision, 5);
    assert_eq!(stopped.effective_version(NOW + 1000).unwrap().id, 9000);
    assert_eq!(
        archived.versions[0].pricing_payload,
        initial.versions[0].pricing_payload
    );
    assert_eq!(
        archived.versions[0].payload_hash,
        initial.versions[0].payload_hash
    );
    rt.close_and_drain().await;
}
paired!(
    sqlite_phase1_rate_timeline,
    postgres17_phase1_rate_timeline,
    timeline
);
async fn names_identity(db: TestDatabase) {
    let rt = db.runtime();
    let initial = card(10, " Card ", 100, NOW, None);
    Repo::insert_with_initial_version(&rt, initial.clone(), NOW)
        .await
        .unwrap();
    assert!(
        Repo::insert_with_initial_version(&rt, card(11, "cArD", 101, NOW, None), NOW)
            .await
            .is_err()
    );
    let mut archived = initial.root.clone();
    archived.revision = 1;
    archived.updated_at = NOW + 1;
    archived.archived_at = Some(NOW + 1);
    Repo::update_root(&rt, archived.clone(), 0, NOW + 1)
        .await
        .unwrap();
    assert!(
        Repo::insert_with_initial_version(&rt, card(11, "card", 101, NOW, None), NOW)
            .await
            .is_err()
    );
    archived.revision = 2;
    archived.updated_at = NOW + 2;
    archived.archived_at = None;
    assert!(Repo::update_root(&rt, archived, 1, NOW + 2).await.is_err());
    for sql in [
        "UPDATE rate_card SET currency_code='CNY' WHERE id=10",
        "UPDATE rate_card SET billing_scene='EMBEDDING' WHERE id=10",
        "UPDATE rate_card SET created_at=created_at-1 WHERE id=10",
    ] {
        assert!(
            db.execute_batch(sql).await.is_err(),
            "immutable identity accepted: {sql}"
        );
    }
    let max = card(20, "Maximum", 200, NOW, None);
    Repo::insert_with_initial_version(&rt, max, NOW)
        .await
        .unwrap();
    db.execute_batch("UPDATE rate_card SET revision=9223372036854775806 WHERE id=20")
        .await
        .unwrap();
    let current = Repo::get(&rt, 20, NOW).await.unwrap();
    let plan = current
        .plan_version(i64::MAX - 1, 201, NOW + 1000, pricing(None), NOW + 1)
        .unwrap();
    Repo::commit_version(&rt, 20, plan, NOW + 1).await.unwrap();
    let current = Repo::get(&rt, 20, NOW + 1).await.unwrap();
    assert_eq!(current.root.revision, i64::MAX);
    assert_eq!(
        current.plan_cancel(i64::MAX, 201, NOW + 2, "stop".into()),
        Err(RateCardLifecycleErrorV4::Overflow)
    );
    rt.close_and_drain().await;
}
paired!(
    sqlite_phase1_rate_names_identity,
    postgres17_phase1_rate_names_identity,
    names_identity
);
async fn json_protection(db: TestDatabase) {
    let rt = db.runtime();
    let initial = card(10, "Card", 100, NOW, None);
    Repo::insert_with_initial_version(&rt, initial.clone(), NOW)
        .await
        .unwrap();
    assert_eq!(
        Repo::get_version(&rt, 100, NOW).await.unwrap(),
        (initial.root.clone(), initial.versions[0].clone())
    );
    for sql in [
        "UPDATE rate_card_version SET pricing_payload='{}' WHERE id=100",
        "UPDATE rate_card_version SET canonical_sha256=canonical_sha256 WHERE id=100",
        "UPDATE rate_card_version SET pricing_schema_version=3 WHERE id=100",
        "UPDATE rate_card_version SET rate_card_id=11 WHERE id=100",
        "DELETE FROM rate_card_version WHERE id=100",
    ] {
        assert!(db.execute_batch(sql).await.is_err(), "{sql}");
    }
    let fault = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER rate_fault BEFORE INSERT ON rate_card_version WHEN NEW.id=123 BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION rate_fault_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.id=123 THEN RAISE EXCEPTION 'synthetic failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER rate_fault BEFORE INSERT ON rate_card_version FOR EACH ROW EXECUTE FUNCTION rate_fault_fn();"
        }
    };
    db.execute_batch(fault).await.unwrap();
    let plan = initial
        .plan_version(0, 123, NOW + 1000, pricing(None), NOW + 1)
        .unwrap();
    assert!(Repo::commit_version(&rt, 10, plan, NOW + 1).await.is_err());
    assert_eq!(Repo::get(&rt, 10, NOW + 1).await.unwrap(), initial);
    // A valid-shaped forged payload is persisted only through a synthetic direct SQL fixture.
    db.execute_batch("INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,created_at) SELECT 124,10,effective_from+1000,4,replace(pricing_payload,'9007199254740993','9007199254740994'),NULL,canonical_sha256,created_at FROM rate_card_version WHERE id=100").await.unwrap();
    assert!(matches!(
        Repo::get(&rt, 10, NOW).await,
        Err(Error::Inconsistent)
    ));
    assert!(matches!(
        Repo::get_for_pricing(&rt, 10, NOW + 1000).await,
        Err(Error::Inconsistent)
    ));
    assert_eq!(
        Repo::get_for_pricing(&rt, 10, NOW)
            .await
            .unwrap()
            .effective_version
            .unwrap()
            .id,
        100
    );
    assert_eq!(
        Repo::get_version(&rt, 100, NOW).await.unwrap().1,
        initial.versions[0]
    );
    assert!(matches!(
        Repo::get_version(&rt, 124, NOW).await,
        Err(Error::Inconsistent)
    ));

    rt.close_and_drain().await;
}
paired!(
    sqlite_phase1_rate_protection,
    postgres17_phase1_rate_protection,
    json_protection
);

async fn scheduled_binding(db: TestDatabase) {
    use cyder_database::pricing_schedule::PricingScheduleRepository as SRepo;
    use cyder_domain::cost::pricing_schedule::{v2::*, *};
    let rt = db.runtime();
    let payload = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "UTC".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "day".into(),
            name: "Day".into(),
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
    let schedule = PricingScheduleAggregateV2 {
        root: PricingScheduleRootV2 {
            id: 50,
            name: "Calendar".into(),
            description: None,
            revision: 0,
            created_at: NOW,
            updated_at: NOW,
            archived_at: None,
        },
        versions: vec![PricingScheduleVersionV2 {
            id: 51,
            schedule_id: 50,
            effective_from: NOW + 1000,
            created_at: NOW,
            cancelled_at: None,
            cancellation_reason: None,
            schema_version: 1,
            canonical_payload: payload.canonical().into(),
            payload_digest: payload.digest(),
        }],
    };
    SRepo::insert_with_initial_version(&rt, schedule.clone(), NOW)
        .await
        .unwrap();
    assert!(matches!(
        Repo::insert_with_initial_version(
            &rt,
            card(10, "Missing calendar", 100, NOW + 1000, Some(999)),
            NOW
        )
        .await,
        Err(Error::InvalidBinding)
    ));
    assert!(matches!(
        Repo::insert_with_initial_version(&rt, card(10, "Too early", 100, NOW, Some(50)), NOW)
            .await,
        Err(Error::InvalidBinding)
    ));
    assert!(
        fixture::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM rate_card WHERE id=10"
        )
        .is_empty()
    );
    let valid = card(10, "Scheduled", 100, NOW + 1000, Some(50));
    Repo::insert_with_initial_version(&rt, valid.clone(), NOW)
        .await
        .unwrap();
    assert_eq!(Repo::get(&rt, 10, NOW).await.unwrap(), valid);
    let cancel = schedule
        .plan_cancel(0, 51, NOW + 100, "stop".into())
        .unwrap();
    assert!(SRepo::cancel_version(&rt, 50, cancel).await.is_err());
    // Changing the external FK while retaining the old canonical envelope digest is rejected.
    let mut forged = card(11, "Forged", 110, NOW + 1000, Some(50));
    forged.versions[0].schedule_id = Some(999);
    assert!(matches!(
        Repo::insert_with_initial_version(&rt, forged, NOW).await,
        Err(Error::Inconsistent)
    ));
    let mut archived = schedule.root.clone();
    archived.revision = 1;
    archived.updated_at = NOW + 200;
    archived.archived_at = Some(NOW + 200);
    SRepo::update_root(&rt, archived, 0, NOW + 200)
        .await
        .unwrap();
    assert_eq!(
        Repo::get_for_pricing(&rt, 10, NOW + 1000)
            .await
            .unwrap()
            .effective_version
            .unwrap()
            .id,
        100
    );
    assert!(matches!(
        Repo::insert_with_initial_version(
            &rt,
            card(11, "Archived calendar", 110, NOW + 2000, Some(50)),
            NOW + 200
        )
        .await,
        Err(Error::InvalidBinding)
    ));
    rt.close_and_drain().await;
}
paired!(
    sqlite_phase1_rate_schedule,
    postgres17_phase1_rate_schedule,
    scheduled_binding
);
async fn migration_preservation(db: TestDatabase) {
    fixture::seed_source27(&db).await;
    fixture::seed_conversion_timeline(&db).await;
    {
        use cyder_domain::cost::rate_card::v2::*;
        let profile = profile(100);
        let payload = ValidatedPricingPayloadV2::try_new(
            BillingScene::Conversation,
            PricingPayloadV2 {
                standard: Some(PriceProfileV2 {
                    tier_basis: None,
                    base: profile.base,
                    tiers: vec![],
                }),
                scheduled: None,
            },
        )
        .unwrap();
        cyder_database::catalog_v2::CatalogV2Repository::insert_rate_card(
            &db.runtime(),
            RateCardAggregateV2 {
                root: RateCardRootV2 {
                    id: 9700,
                    name_key: "historical-v2".into(),
                    name: "Historical V2".into(),
                    description: None,
                    scene: BillingScene::Conversation,
                    currency_code: CurrencyCode::parse("USD").unwrap(),
                    revision: 0,
                    archived_at: None,
                    created_at: 1,
                    updated_at: 1,
                },
                versions: vec![RateCardVersionV2 {
                    id: 9701,
                    rate_card_id: 9700,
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
    let before = fixture::rows(
        &db,
        "SELECT name_key || ':' || name AS value FROM rate_card WHERE id=9800",
    );
    match db.backend() {
        DatabaseBackendKind::Sqlite => db
            .apply_phase1_sqlite_for_test(
                1_800_000_000_000,
                cyder_database::Phase1MigrationFailure::None,
            )
            .unwrap(),
        DatabaseBackendKind::Postgres => db
            .apply_phase1_postgres_for_test(
                1_800_000_000_000,
                cyder_database::Phase1MigrationFailure::None,
            )
            .unwrap(),
    };
    let rt = db.runtime();
    let current = Repo::get(&rt, 9800, 1_800_000_000_000).await.unwrap();
    assert_eq!(
        format!("{}:{}", current.root.name_key, current.root.name),
        before[0]
    );
    assert_eq!(current.root.revision, 3);
    assert_eq!(
        current.versions.iter().map(|v| v.id).collect::<Vec<_>>(),
        vec![9801, 9803, 9804]
    );
    assert_eq!(
        current.effective_version(1_800_000_000_000).unwrap().id,
        9801
    );
    assert_eq!(current.future_version(1_800_000_000_000).unwrap().id, 9804);
    assert!(
        current
            .versions
            .iter()
            .all(|v| v.pricing_schema_version == 4)
    );
    assert!(fixture::rows(&db,"SELECT CAST(id AS TEXT) AS value FROM model_billing_profile_version WHERE rate_card_id IS NOT NULL").is_empty());
    assert!(matches!(
        Repo::get(&rt, 9700, 1_800_000_000_000).await,
        Err(Error::Persistence(
            cyder_database::error::PersistenceError::NotFound(_)
        ))
    ));
    let future_only = Repo::get(&rt, 9900, 1_800_000_000_000).await.unwrap();
    assert_eq!(future_only.versions.len(), 1);
    assert!(
        Repo::get_for_pricing(&rt, 9900, 1_800_000_000_000)
            .await
            .unwrap()
            .effective_version
            .is_none()
    );
    // A valid Current SQL graph probe verifies the financial-reference guard.
    // This does not substitute for the later Evidence V21/CostFact V7 Writer tests.
    // The earlier cancellation clock simulates clock rollback after an applied future selection.
    let applied_at = 1_800_000_001_000_i64;
    let current = Repo::get(&rt, 400, 1_800_000_000_000).await.unwrap();
    let pricing = current.versions[0]
        .validated_pricing(&current.root)
        .unwrap();
    let plan = current
        .plan_version(
            current.root.revision,
            402,
            applied_at,
            pricing,
            1_800_000_000_000,
        )
        .unwrap();
    Repo::commit_version(&rt, 400, plan, 1_800_000_000_000)
        .await
        .unwrap();
    let sql=format!("INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(11001,42,22,'COST_ONLY',400,1800000000000);
INSERT INTO request_record(record_id,request_id,user_id,username_snapshot,api_key_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256) SELECT 11000,'phase1-rate-applied-probe',u.id,u.username,k.id,92,'CONVERSATION','OPENAI','scheduled-model','PHYSICAL','BASE','SUCCESS','UPSTREAM','body_started',{applied_at},{applied_at}+1,1,21,zeroblob(32),zeroblob(32) FROM api_key k JOIN users u ON u.id=k.user_id WHERE k.id=90;
INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality) SELECT 11000,0,'PRIMARY','CONVERSATION',m.provider_id,p.current_version_id,m.id,m.current_version_id,m.current_public_name,mv.upstream_model_name,42,11001,'GENERIC','FINAL' FROM model m JOIN model_version mv ON mv.id=m.current_version_id JOIN provider p ON p.id=m.provider_id WHERE m.id=22;
INSERT INTO cost_fact VALUES(11000,7,'RATED',{applied_at},zeroblob(32),zeroblob(32),{applied_at}+1);
INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos,rate_card_id,rate_card_version_id,price_profile) VALUES(11000,0,'RATED','COST_ONLY','CONVERSATION','USD',100,100,400,402,'PERIODIC_DEFAULT');");
    let sql = if db.backend() == DatabaseBackendKind::Postgres {
        sql.replace("zeroblob(32)", "decode(repeat('00',32),'hex')")
    } else {
        sql
    };
    db.execute_transactional_fixture_batch(sql).await.unwrap();
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM cost_component WHERE rate_card_id=400 AND rate_card_version_id=402"
        ),
        vec!["1"]
    );
    let before = Repo::get(&rt, 400, 1_800_000_000_100).await.unwrap();
    let cancel = before
        .plan_cancel(
            before.root.revision,
            402,
            1_800_000_000_100,
            "clock rollback cancellation".into(),
        )
        .unwrap();
    assert!(matches!(
        Repo::cancel_version(&rt, 400, cancel).await,
        Err(Error::InvalidBinding)
    ));
    assert_eq!(
        Repo::get(&rt, 400, 1_800_000_000_100).await.unwrap(),
        before
    );
    let legacy_insert = "INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,created_at) SELECT 99999,9800,effective_from+1,2,pricing_payload,schedule_id,canonical_sha256,created_at FROM rate_card_version WHERE id=9801";
    assert!(db.execute_batch(legacy_insert).await.is_err());
    rt.close_and_drain().await;
}
#[tokio::test]
async fn sqlite_phase1_rate_migration() {
    migration_preservation(
        TestDatabase::new_sqlite_source16_default("rate-json-source.sqlite").await,
    )
    .await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
async fn postgres17_phase1_rate_migration() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::validate_phase1_postgres_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_database_refactor_phase1_test",
        "postgres",
    );
    migration_preservation(TestDatabase::new_postgres_source16(&url).await).await;
}

async fn atomic_audit(db: TestDatabase) {
    use cyder_database::operation_audit::DatabaseMutationAudit;
    use cyder_domain::operation_audit::*;
    let rt = db.runtime();
    let initial = card(10, "Audited card", 100, NOW, None);
    let audit = |op: i64, kind: OperationKind, vid: i64, rev: i64, eff: i64, currency: &str| {
        DatabaseMutationAudit::new(
            AuditedOperation::new(
                OperationId::new(op).unwrap(),
                OperationActor::from_verified_identity(
                    cyder_domain::user::UserIdentity::try_new(91, "synthetic_manager").unwrap(),
                    cyder_domain::user::UserRole::Manager,
                )
                .unwrap(),
                kind,
                OperationTarget::RateCard { id: 10 },
                AuditSummary::Pricing {
                    version_id: Some(OperationId::new(vid).unwrap()),
                    factor_ppm: None,
                    currency: Some(CurrencyCode::parse(currency).unwrap()),
                    effective_from: Some(eff),
                },
                NOW,
                Some(rev),
                OperationLinks::default(),
            )
            .unwrap(),
        )
        .unwrap()
    };
    let fault = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER rate_audit_fault BEFORE INSERT ON operation_audit_stage BEGIN SELECT RAISE(ABORT,'synthetic audit failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION rate_audit_fault_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic audit failure'; END $$; CREATE TRIGGER rate_audit_fault BEFORE INSERT ON operation_audit_stage FOR EACH ROW EXECUTE FUNCTION rate_audit_fault_fn();"
        }
    };
    db.execute_batch(fault).await.unwrap();
    assert!(
        Repo::insert_with_initial_version_audited(
            &rt,
            initial.clone(),
            NOW,
            audit(900, OperationKind::RateCardCreate, 100, 0, NOW, "USD")
        )
        .await
        .is_err()
    );
    assert!(
        fixture::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM rate_card WHERE id=10"
        )
        .is_empty()
    );
    assert!(
        fixture::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM operation_audit WHERE id=900"
        )
        .is_empty()
    );
    let drop = match db.backend() {
        DatabaseBackendKind::Sqlite => "DROP TRIGGER rate_audit_fault;",
        DatabaseBackendKind::Postgres => {
            "DROP TRIGGER rate_audit_fault ON operation_audit_stage; DROP FUNCTION rate_audit_fault_fn();"
        }
    };
    db.execute_batch(drop).await.unwrap();
    assert!(
        Repo::insert_with_initial_version_audited(
            &rt,
            initial.clone(),
            NOW,
            audit(900, OperationKind::RateCardCreate, 100, 0, NOW, "CNY")
        )
        .await
        .is_err()
    );
    assert!(
        fixture::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM rate_card WHERE id=10"
        )
        .is_empty()
    );
    Repo::insert_with_initial_version_audited(
        &rt,
        initial.clone(),
        NOW,
        audit(900, OperationKind::RateCardCreate, 100, 0, NOW, "USD"),
    )
    .await
    .unwrap();
    let plan = initial
        .plan_version(0, 101, NOW + 1000, pricing(None), NOW + 1)
        .unwrap();
    assert!(
        Repo::commit_version_audited(
            &rt,
            10,
            plan.clone(),
            NOW + 1,
            audit(
                901,
                OperationKind::RateCardVersionCreate,
                999,
                1,
                NOW + 1000,
                "USD"
            )
        )
        .await
        .is_err()
    );
    assert_eq!(Repo::get(&rt, 10, NOW + 1).await.unwrap(), initial);
    Repo::commit_version_audited(
        &rt,
        10,
        plan,
        NOW + 1,
        audit(
            901,
            OperationKind::RateCardVersionCreate,
            101,
            1,
            NOW + 1000,
            "USD",
        ),
    )
    .await
    .unwrap();
    let current = Repo::get(&rt, 10, NOW + 1).await.unwrap();
    let plan = current.plan_cancel(1, 101, NOW + 2, "stop".into()).unwrap();
    Repo::cancel_version_audited(
        &rt,
        10,
        plan,
        audit(
            902,
            OperationKind::RateCardVersionCancel,
            101,
            2,
            NOW + 1000,
            "USD",
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit WHERE id IN (900,901,902)"
        ),
        vec!["3"]
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit_stage WHERE operation_id IN (900,901,902)"
        ),
        vec!["3"]
    );
    assert_eq!(Repo::get(&rt, 10, NOW + 2).await.unwrap().root.revision, 2);
    rt.close_and_drain().await;
}
paired!(
    sqlite_phase1_rate_atomic_audit,
    postgres17_phase1_rate_atomic_audit,
    atomic_audit
);
