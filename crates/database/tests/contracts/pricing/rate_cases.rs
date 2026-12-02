use crate::support as fixture;
use cyder_database::{
    TestDatabase,
    catalog::{CatalogPersistenceError as Error, rate_card::RateCardPricingRepository as Repo},
    runtime::DatabaseBackendKind,
};
use cyder_domain::{cost::rate_card::*, model::BillingScene};
const NOW: i64 = 1_700_000_000_000;
fn profile(amount: i64) -> PriceProfile {
    PriceProfile {
        tier_mode: TierMode::None,
        base: PriceBand {
            min_basis_quantity: 0,
            items: vec![PriceItem {
                selector: PriceSelector::RequestCount,
                unit_price: UnitPrice::Flat {
                    amount_picos: amount,
                },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: vec![],
    }
}
fn pricing(schedule: Option<i64>) -> ValidatedPricingPayload {
    ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        schedule,
        PricingPayload {
            standard: schedule.is_none().then(|| profile(9_007_199_254_740_993)),
            scheduled: schedule.map(|_| ScheduledPricing {
                default_profile: profile(20),
                alternate_profile: profile(30),
            }),
        },
    )
    .unwrap()
}
fn card(id: i64, name: &str, vid: i64, effective: i64, schedule: Option<i64>) -> RateCardAggregate {
    let (name, name_key) = normalize_rate_card_name(name).unwrap();
    let price = pricing(schedule);
    RateCardAggregate {
        root: RateCardRoot {
            id,
            name_key,
            name,
            description: Some("Native synthetic".into()),
            scene: BillingScene::Conversation,
            currency_code: CurrencyCode::parse("USD").unwrap(),
            revision: 0,
            created_at: NOW,
            updated_at: NOW,
        },
        versions: vec![RateCardVersion {
            id: vid,
            rate_card_id: id,
            effective_from: effective,

            pricing_payload: price.canonical().into(),
            schedule_id: schedule,

            cancelled_at: None,
            cancellation_reason: None,
            created_at: NOW,
        }],
    }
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
    root.revision = 4;
    root.updated_at = NOW + 400;
    root.description = Some("Metadata changed".into());
    Repo::update_root(&rt, root, 3, NOW + 400).await.unwrap();
    let archived = Repo::get(&rt, 10, NOW + 400).await.unwrap();
    assert_eq!(archived.effective_version(NOW + 1000).unwrap().id, 500);
    assert!(matches!(
        archived.plan_version(4, 501, NOW + 2000, pricing(None), NOW + 500),
        Err(RateCardLifecycleError::FutureVersionExists)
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
        .plan_cancel(4, 500, NOW + 500, "cancel remaining future".into())
        .unwrap();
    Repo::cancel_version(&rt, 10, cancel).await.unwrap();
    let stopped = Repo::get(&rt, 10, NOW + 500).await.unwrap();
    assert!(
        serde_json::to_value(&stopped.root)
            .unwrap()
            .get("archived_at")
            .is_none()
    );
    assert_eq!(stopped.root.revision, 5);
    assert_eq!(stopped.effective_version(NOW + 1000).unwrap().id, 9000);
    assert_eq!(
        archived.versions[0].pricing_payload,
        initial.versions[0].pricing_payload
    );
    assert_eq!(
        stopped.versions[0].pricing_payload,
        initial.versions[0].pricing_payload
    );
    rt.close_and_drain().await;
}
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
    archived.description = Some("Changed metadata".into());
    Repo::update_root(&rt, archived.clone(), 0, NOW + 1)
        .await
        .unwrap();
    assert!(
        Repo::insert_with_initial_version(&rt, card(11, "card", 101, NOW, None), NOW)
            .await
            .is_err()
    );
    archived.revision = 1;
    archived.updated_at = NOW + 2;

    assert!(matches!(
        Repo::update_root(&rt, archived, 0, NOW + 2).await,
        Err(Error::RevisionConflict)
    ));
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
        Err(RateCardLifecycleError::Overflow)
    );
    rt.close_and_drain().await;
}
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
        "UPDATE rate_card_version SET pricing_payload=pricing_payload WHERE id=100",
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
    // Valid typed content has no independent digest; immutable rows remain protected.
    db.execute_batch("INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_payload,schedule_id,created_at) SELECT 124,10,effective_from+1000,replace(pricing_payload,'9007199254740993','9007199254740994'),NULL,created_at FROM rate_card_version WHERE id=100").await.unwrap();
    let retained = Repo::get(&rt, 10, NOW).await.unwrap();
    assert_eq!(retained.versions.len(), 2);
    assert_eq!(
        Repo::get_for_pricing(&rt, 10, NOW)
            .await
            .unwrap()
            .effective_version
            .unwrap()
            .id,
        100
    );
    let selected = Repo::get_for_pricing(&rt, 10, NOW + 1000)
        .await
        .unwrap()
        .effective_version
        .unwrap();
    assert_eq!(selected.id, 124);
    assert_ne!(
        selected.pricing_payload,
        initial.versions[0].pricing_payload
    );
    selected.validated_pricing(&initial.root).unwrap();
    assert_eq!(
        Repo::get_version(&rt, 100, NOW).await.unwrap().1,
        initial.versions[0]
    );
    assert_eq!(Repo::get_version(&rt, 124, NOW).await.unwrap().1, selected);
    rt.close_and_drain().await;
}
async fn scheduled_binding(db: TestDatabase) {
    use cyder_database::pricing_schedule::PricingScheduleRepository as SRepo;
    use cyder_domain::cost::pricing_schedule::*;
    let rt = db.runtime();
    let payload = ValidatedPricingSchedule::try_new(PricingSchedulePayload {
        timezone: "UTC".into(),
        rules: vec![BaseRule {
            rule_key: "day".into(),
            name: "Day".into(),
            day_kind: BaseDayKind::EveryDay,
            intervals: vec![MinuteInterval {
                start_minute: 0,
                end_minute: 1440,
            }],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    })
    .unwrap();
    let schedule = PricingScheduleAggregate {
        root: PricingScheduleRoot {
            id: 50,
            name: "Calendar".into(),
            description: None,
            revision: 0,
            created_at: NOW,
            updated_at: NOW,
            archived_at: None,
        },
        versions: vec![PricingScheduleVersion {
            id: 51,
            schedule_id: 50,
            effective_from: NOW + 1000,
            created_at: NOW,
            cancelled_at: None,
            cancellation_reason: None,

            canonical_payload: payload.canonical().into(),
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
    // A nonexistent external calendar remains a rejected binding.
    let mut forged = card(11, "Forged", 110, NOW + 1000, Some(50));
    forged.versions[0].schedule_id = Some(999);
    assert!(matches!(
        Repo::insert_with_initial_version(&rt, forged, NOW).await,
        Err(Error::InvalidBinding)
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
async fn rate_business_fault(db: &TestDatabase, version: bool, enabled: bool) {
    let (table, event, condition) = if version {
        ("rate_card_version", "INSERT", "1=1")
    } else {
        ("rate_card", "UPDATE", "NEW.revision <> OLD.revision")
    };
    let sql = match (db.backend(), enabled) {
        (DatabaseBackendKind::Sqlite, true) => format!(
            "CREATE TRIGGER rate_business_fault BEFORE {event} ON {table} WHEN {condition} BEGIN SELECT RAISE(ABORT, 'synthetic rate failure'); END;"
        ),
        (DatabaseBackendKind::Sqlite, false) => "DROP TRIGGER rate_business_fault;".into(),
        (DatabaseBackendKind::Postgres, true) => format!(
            "CREATE FUNCTION rate_business_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic rate failure'; END $$; CREATE TRIGGER rate_business_fault BEFORE {event} ON {table} FOR EACH ROW WHEN ({condition}) EXECUTE FUNCTION rate_business_fault();"
        ),
        (DatabaseBackendKind::Postgres, false) => format!(
            "DROP TRIGGER rate_business_fault ON {table}; DROP FUNCTION rate_business_fault();"
        ),
    };
    db.execute_batch(&sql).await.unwrap();
}
async fn independent_log_and_atomic_business(db: TestDatabase) {
    let rt = db.runtime();
    let initial = card(10, "Independent card", 100, NOW, None);
    let fault = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER rate_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION rate_log_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic log failure'; END $$; CREATE TRIGGER rate_log_fault BEFORE INSERT ON operation_audit FOR EACH ROW EXECUTE FUNCTION rate_log_fault();"
        }
    };
    db.execute_batch(fault).await.unwrap();
    rate_business_fault(&db, true, true).await;
    assert!(
        Repo::insert_with_initial_version(&rt, initial.clone(), NOW)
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
    rate_business_fault(&db, true, false).await;
    Repo::insert_with_initial_version(&rt, initial.clone(), NOW)
        .await
        .unwrap();
    assert_eq!(Repo::get(&rt, 10, NOW).await.unwrap(), initial);
    let plan = initial
        .plan_version(0, 101, NOW + 1000, pricing(None), NOW + 1)
        .unwrap();
    rate_business_fault(&db, true, true).await;
    assert!(
        Repo::commit_version(&rt, 10, plan.clone(), NOW + 1)
            .await
            .is_err()
    );
    assert_eq!(Repo::get(&rt, 10, NOW + 1).await.unwrap(), initial);
    rate_business_fault(&db, true, false).await;
    Repo::commit_version(&rt, 10, plan.clone(), NOW + 1)
        .await
        .unwrap();
    assert!(matches!(
        Repo::commit_version(&rt, 10, plan, NOW + 1).await,
        Err(Error::RevisionConflict)
    ));
    let published = Repo::get(&rt, 10, NOW + 1).await.unwrap();
    let cancel = published
        .plan_cancel(1, 101, NOW + 2, "stop".into())
        .unwrap();
    rate_business_fault(&db, false, true).await;
    assert!(Repo::cancel_version(&rt, 10, cancel.clone()).await.is_err());
    assert_eq!(Repo::get(&rt, 10, NOW + 2).await.unwrap(), published);
    rate_business_fault(&db, false, false).await;
    Repo::cancel_version(&rt, 10, cancel).await.unwrap();
    let cancelled = Repo::get(&rt, 10, NOW + 2).await.unwrap();
    assert_eq!(cancelled.root.revision, 2);
    assert_eq!(cancelled.versions[0], initial.versions[0]);
    assert_eq!(cancelled.versions[1].cancelled_at, Some(NOW + 2));
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        vec!["0"]
    );
    rt.close_and_drain().await;
}
#[tokio::test]
async fn sqlite_rate_timeline() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    timeline(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_rate_timeline() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    timeline(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_rate_names_identity() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    names_identity(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_rate_names_identity() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    names_identity(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_rate_protection() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    json_protection(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_rate_protection() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    json_protection(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_rate_schedule() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    scheduled_binding(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_rate_schedule() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    scheduled_binding(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_rate_logging_failure_and_business_rollback() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    independent_log_and_atomic_business(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_rate_logging_failure_and_business_rollback() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    independent_log_and_atomic_business(resource.repository().await).await;
}
