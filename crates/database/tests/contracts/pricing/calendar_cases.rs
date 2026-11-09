use crate::support as fixture;
use cyder_database::{
    TestDatabase,
    pricing_schedule::{
        PricingSchedulePersistenceError as Error, PricingScheduleRepository as Repo,
    },
    runtime::DatabaseBackendKind,
};
use cyder_domain::cost::pricing_schedule::*;
const NOW: i64 = 1_700_000_000_000;
fn payload() -> ValidatedPricingSchedule {
    ValidatedPricingSchedule::try_new(PricingSchedulePayload {
        timezone: "America/New_York".into(),
        rules: vec![BaseRule {
            rule_key: "hours".into(),
            name: "Hours".into(),
            day_kind: BaseDayKind::EveryDay,
            intervals: vec![MinuteInterval {
                start_minute: 60,
                end_minute: 120,
            }],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    })
    .unwrap()
}
fn schedule(id: i64, name: &str, version_id: i64, effective: i64) -> PricingScheduleAggregate {
    let payload = payload();
    PricingScheduleAggregate {
        root: PricingScheduleRoot {
            id,
            name: normalize_schedule_name(name).unwrap(),
            description: Some("canonical fixture".into()),
            revision: 0,
            created_at: NOW,
            updated_at: NOW,
            archived_at: None,
        },
        versions: vec![PricingScheduleVersion {
            id: version_id,
            schedule_id: id,
            effective_from: effective,
            created_at: NOW,
            cancelled_at: None,
            cancellation_reason: None,

            canonical_payload: payload.canonical().into(),
        }],
    }
}
async fn timeline_cas_and_archive(db: TestDatabase) {
    let runtime = db.runtime();
    let first = schedule(10, " Shared calendar ", 9000, NOW);
    Repo::insert_with_initial_version(&runtime, first.clone(), NOW)
        .await
        .unwrap();
    assert_eq!(Repo::get(&runtime, 10, NOW).await.unwrap(), first);
    let a = first
        .plan_version(0, 1000, NOW + 1000, payload(), NOW + 100)
        .unwrap();
    let b = first
        .plan_version(0, 2000, NOW + 1000, payload(), NOW + 100)
        .unwrap();
    let (a, b) = tokio::join!(
        Repo::commit_version(&runtime, 10, a, NOW + 100),
        Repo::commit_version(&runtime, 10, b, NOW + 100)
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let loser = if a.is_ok() {
        b.unwrap_err()
    } else {
        a.unwrap_err()
    };
    assert!(matches!(loser, Error::RevisionConflict), "{loser:?}");
    let current = Repo::get(&runtime, 10, NOW + 100).await.unwrap();
    assert_eq!(current.root.revision, 1);
    assert_eq!(current.effective_version(NOW + 999).unwrap().id, 9000);
    let future = current.future_version(NOW + 100).unwrap().id;
    assert_eq!(current.effective_version(NOW + 1000).unwrap().id, future);
    assert_ne!(future, 9000);
    let cancel = current
        .plan_cancel(1, future, NOW + 200, " superseded ".into())
        .unwrap();
    Repo::cancel_version(&runtime, 10, cancel).await.unwrap();
    let current = Repo::get(&runtime, 10, NOW + 200).await.unwrap();
    assert_eq!(current.root.revision, 2);
    assert_eq!(current.effective_version(NOW + 5000).unwrap().id, 9000);
    let next = current
        .plan_version(2, 500, NOW + 2000, payload(), NOW + 300)
        .unwrap();
    Repo::commit_version(&runtime, 10, next, NOW + 300)
        .await
        .unwrap();
    let current = Repo::get(&runtime, 10, NOW + 300).await.unwrap();
    let mut root = current.root.clone();
    root.revision = current.validate_archive(3, NOW + 400).unwrap();
    root.updated_at = NOW + 400;
    root.archived_at = Some(NOW + 400);
    Repo::update_root(&runtime, root, 3, NOW + 400)
        .await
        .unwrap();
    let archived = Repo::get(&runtime, 10, NOW + 400).await.unwrap();
    assert_eq!(archived.effective_version(NOW + 2000).unwrap().id, 500);
    assert_eq!(
        archived.plan_cancel(4, 500, NOW + 500, "stop".into()),
        Err(PricingScheduleError::Archived)
    );
    assert!(
        Repo::list_referencing_rate_cards(&runtime, 10, NOW)
            .await
            .unwrap()
            .len()
            == 0
    );
    assert_eq!(
        archived.versions.iter().map(|v| v.id).collect::<Vec<_>>(),
        vec![9000, future, 500]
    );
    assert_eq!(
        archived.versions[0].canonical_payload,
        first.versions[0].canonical_payload
    );
    assert_eq!(
        archived.versions[0]
            .validated_payload()
            .unwrap()
            .canonical(),
        first.versions[0].validated_payload().unwrap().canonical()
    );
    let sql = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "SELECT CAST((SELECT COUNT(*) FROM pragma_table_info('pricing_schedule'))+(SELECT COUNT(*) FROM pragma_table_info('pricing_schedule_version')) AS TEXT) AS value"
        }
        DatabaseBackendKind::Postgres => {
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM information_schema.columns WHERE table_schema=current_schema() AND table_name IN ('pricing_schedule','pricing_schedule_version')"
        }
    };
    assert_eq!(fixture::rows(&db, sql), vec!["14"]);
    let maximum = schedule(11, "Maximum revision", 110, NOW);
    Repo::insert_with_initial_version(&runtime, maximum, NOW)
        .await
        .unwrap();
    db.execute_batch("UPDATE pricing_schedule SET revision=9223372036854775806 WHERE id=11")
        .await
        .unwrap();
    let maximum = Repo::get(&runtime, 11, NOW).await.unwrap();
    let last = maximum
        .plan_version(i64::MAX - 1, 111, NOW + 10_000, payload(), NOW + 1)
        .unwrap();
    Repo::commit_version(&runtime, 11, last, NOW + 1)
        .await
        .unwrap();
    let maximum = Repo::get(&runtime, 11, NOW + 1).await.unwrap();
    assert_eq!(maximum.root.revision, i64::MAX);
    assert_eq!(
        maximum.plan_cancel(i64::MAX, 111, NOW + 2, "stop".into()),
        Err(PricingScheduleError::Overflow)
    );
    runtime.close_and_drain().await;
}
async fn exact_names_and_root_identity(db: TestDatabase) {
    let runtime = db.runtime();
    let first = schedule(10, " Calendar ", 100, NOW);
    Repo::insert_with_initial_version(&runtime, first.clone(), NOW)
        .await
        .unwrap();
    Repo::insert_with_initial_version(&runtime, schedule(11, "calendar", 101, NOW), NOW)
        .await
        .unwrap();
    assert!(
        Repo::insert_with_initial_version(&runtime, schedule(12, "Calendar", 102, NOW), NOW)
            .await
            .is_err()
    );
    let mut forged = first.root.clone();
    forged.revision = 1;
    forged.updated_at = NOW + 1;
    forged.created_at = NOW - 1;
    assert!(
        Repo::update_root(&runtime, forged, 0, NOW + 1)
            .await
            .is_err()
    );
    assert_eq!(Repo::get(&runtime, 10, NOW).await.unwrap(), first);
    let mut archived = first.root.clone();
    archived.revision = 1;
    archived.updated_at = NOW + 1;
    archived.archived_at = Some(NOW + 1);
    Repo::update_root(&runtime, archived.clone(), 0, NOW + 1)
        .await
        .unwrap();
    assert!(
        Repo::insert_with_initial_version(&runtime, schedule(12, " Calendar ", 102, NOW), NOW)
            .await
            .is_err()
    );
    archived.revision = 2;
    archived.updated_at = NOW + 2;
    archived.archived_at = None;
    assert!(
        Repo::update_root(&runtime, archived, 1, NOW + 2)
            .await
            .is_err()
    );
    assert_eq!(Repo::list(&runtime, NOW + 2).await.unwrap().len(), 2);
    runtime.close_and_drain().await;
}
async fn immutable_json_and_fault_rollback(db: TestDatabase) {
    let runtime = db.runtime();
    let first = schedule(10, "Calendar", 100, NOW);
    Repo::insert_with_initial_version(&runtime, first.clone(), NOW)
        .await
        .unwrap();
    for sql in [
        "UPDATE pricing_schedule_version SET schedule_payload='{}' WHERE id=100",
        "UPDATE pricing_schedule_version SET schedule_id=11 WHERE id=100",
        "UPDATE pricing_schedule_version SET schedule_payload=schedule_payload WHERE id=100",
        "DELETE FROM pricing_schedule_version WHERE id=100",
    ] {
        assert!(db.execute_batch(sql).await.is_err(), "{sql}");
    }
    assert!(db.execute_batch("INSERT INTO pricing_schedule_version(id,schedule_id,effective_from,schedule_payload,created_at) SELECT 101,999,effective_from,schedule_payload,created_at FROM pricing_schedule_version WHERE id=100").await.is_err());
    let trigger = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER schedule_fault BEFORE INSERT ON pricing_schedule_version WHEN NEW.id=123 BEGIN SELECT RAISE(ABORT,'synthetic schedule failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION schedule_fault_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.id=123 THEN RAISE EXCEPTION 'synthetic schedule failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER schedule_fault BEFORE INSERT ON pricing_schedule_version FOR EACH ROW EXECUTE FUNCTION schedule_fault_fn();"
        }
    };
    db.execute_batch(trigger).await.unwrap();
    let plan = first
        .plan_version(0, 123, NOW + 1000, payload(), NOW + 1)
        .unwrap();
    assert!(
        Repo::commit_version(&runtime, 10, plan, NOW + 1)
            .await
            .is_err()
    );
    assert_eq!(Repo::get(&runtime, 10, NOW + 1).await.unwrap(), first);
    assert!(
        fixture::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM pricing_schedule_version WHERE id=123"
        )
        .is_empty()
    );
    // SQL object shape alone cannot satisfy the complete typed calendar contract.
    db.execute_batch("INSERT INTO pricing_schedule_version(id,schedule_id,effective_from,schedule_payload,created_at) SELECT 124,10,effective_from+1000,'{}',created_at FROM pricing_schedule_version WHERE id=100").await.unwrap();
    assert!(matches!(
        Repo::get(&runtime, 10, NOW).await,
        Err(Error::Inconsistent)
    ));
    runtime.close_and_drain().await;
}
async fn referenced_calendar_cancellation(db: TestDatabase) {
    use cyder_domain::{cost::rate_card::*, model::BillingScene};
    let runtime = db.runtime();
    let first = schedule(10, "Future calendar", 100, NOW + 1000);
    Repo::insert_with_initial_version(&runtime, first.clone(), NOW)
        .await
        .unwrap();
    let profile = |amount| PriceProfile {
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
    };
    let price = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        Some(10),
        PricingPayload {
            standard: None,
            scheduled: Some(ScheduledPricing {
                default_profile: profile(20),
                alternate_profile: profile(30),
            }),
        },
    )
    .unwrap();
    db.execute_transactional_fixture_batch(format!("INSERT INTO rate_card(id,name_key,name,billing_scene,currency_code,revision,created_at,updated_at) VALUES(200,'calendar-price','Calendar price','CONVERSATION','USD',0,{NOW},{NOW}); INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_payload,schedule_id,created_at) VALUES(201,200,{},'{}',10,{NOW});",NOW+1000,price.canonical().replace("'","''"))).await.unwrap();
    let refs = Repo::list_referencing_rate_cards(&runtime, 10, NOW)
        .await
        .unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].version_id, 201);
    assert_eq!(
        refs[0].phase,
        cyder_database::pricing_schedule::RateCardReferencePhase::Future
    );
    assert_eq!(
        Repo::list_referencing_rate_cards(&runtime, 10, NOW)
            .await
            .unwrap()
            .len(),
        1
    );
    let cancel = first.plan_cancel(0, 100, NOW + 100, "stop".into()).unwrap();
    assert!(matches!(
        Repo::cancel_version(&runtime, 10, cancel).await,
        Err(Error::Referenced)
    ));
    assert_eq!(Repo::get(&runtime, 10, NOW + 100).await.unwrap(), first);
    // An immediate predecessor provides coverage for the saved future price, allowing the future calendar version to cancel.
    let prior = first
        .plan_version(0, 99, NOW + 200, payload(), NOW + 200)
        .unwrap();
    Repo::commit_version(&runtime, 10, prior, NOW + 200)
        .await
        .unwrap();
    let current = Repo::get(&runtime, 10, NOW + 200).await.unwrap();
    let cancel = current
        .plan_cancel(1, 100, NOW + 300, "covered by prior".into())
        .unwrap();
    Repo::cancel_version(&runtime, 10, cancel).await.unwrap();
    let current = Repo::get(&runtime, 10, NOW + 300).await.unwrap();
    assert_eq!(current.effective_version(NOW + 1000).unwrap().id, 99);
    assert_eq!(current.root.revision, 2);
    let mut root = current.root.clone();
    root.revision = 3;
    root.updated_at = NOW + 400;
    root.archived_at = Some(NOW + 400);
    Repo::update_root(&runtime, root, 2, NOW + 400)
        .await
        .unwrap();
    assert_eq!(
        Repo::get(&runtime, 10, NOW + 1000)
            .await
            .unwrap()
            .effective_version(NOW + 1000)
            .unwrap()
            .id,
        99
    );
    assert_eq!(
        Repo::list_referencing_rate_cards(&runtime, 10, NOW + 1000)
            .await
            .unwrap()[0]
            .phase,
        cyder_database::pricing_schedule::RateCardReferencePhase::Current
    );
    runtime.close_and_drain().await;
}
async fn schedule_write_fault(db: &TestDatabase, revision: bool, enabled: bool) {
    let (name, table, event, condition) = if revision {
        (
            "schedule_revision_fault",
            "pricing_schedule",
            "UPDATE",
            "NEW.revision <> OLD.revision",
        )
    } else {
        (
            "schedule_version_fault",
            "pricing_schedule_version",
            "INSERT",
            "1=1",
        )
    };
    let sql = match (db.backend(), enabled) {
        (DatabaseBackendKind::Sqlite, true) => format!(
            "CREATE TRIGGER {name} BEFORE {event} ON {table} WHEN {condition} BEGIN SELECT RAISE(ABORT, 'synthetic schedule failure'); END;"
        ),
        (DatabaseBackendKind::Sqlite, false) => format!("DROP TRIGGER {name};"),
        (DatabaseBackendKind::Postgres, true) => format!(
            "CREATE FUNCTION {name}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic schedule failure'; END $$; CREATE TRIGGER {name} BEFORE {event} ON {table} FOR EACH ROW WHEN ({condition}) EXECUTE FUNCTION {name}();"
        ),
        (DatabaseBackendKind::Postgres, false) => {
            format!("DROP TRIGGER {name} ON {table}; DROP FUNCTION {name}();")
        }
    };
    db.execute_batch(&sql).await.unwrap();
}
async fn log_failure_preserves_schedule_atomicity(db: TestDatabase) {
    let log_fault = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER schedule_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION schedule_log_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic log failure'; END $$; CREATE TRIGGER schedule_log_fault BEFORE INSERT ON operation_audit FOR EACH ROW EXECUTE FUNCTION schedule_log_fault();"
        }
    };
    db.execute_batch(log_fault).await.unwrap();
    let runtime = db.runtime();
    let first = schedule(9100, "Independent calendar", 9101, NOW);
    schedule_write_fault(&db, false, true).await;
    assert!(
        Repo::insert_with_initial_version(&runtime, first.clone(), NOW)
            .await
            .is_err()
    );
    assert!(Repo::list(&runtime, NOW).await.unwrap().is_empty());
    schedule_write_fault(&db, false, false).await;
    Repo::insert_with_initial_version(&runtime, first.clone(), NOW)
        .await
        .unwrap();
    assert_eq!(Repo::get(&runtime, 9100, NOW).await.unwrap(), first);

    let mut root = first.root.clone();
    root.name = "Renamed".into();
    root.revision = 1;
    root.updated_at = NOW + 1;
    schedule_write_fault(&db, true, true).await;
    assert!(
        Repo::update_root(&runtime, root.clone(), 0, NOW + 1)
            .await
            .is_err()
    );
    assert_eq!(Repo::get(&runtime, 9100, NOW).await.unwrap(), first);
    schedule_write_fault(&db, true, false).await;
    Repo::update_root(&runtime, root, 0, NOW + 1).await.unwrap();
    let updated = Repo::get(&runtime, 9100, NOW + 1).await.unwrap();
    assert_eq!(updated.root.revision, 1);
    assert_eq!(updated.versions, first.versions);

    let plan = updated
        .plan_version(1, 9102, NOW + 1000, payload(), NOW + 2)
        .unwrap();
    schedule_write_fault(&db, false, true).await;
    assert!(
        Repo::commit_version(&runtime, 9100, plan.clone(), NOW + 2)
            .await
            .is_err()
    );
    assert_eq!(Repo::get(&runtime, 9100, NOW + 2).await.unwrap(), updated);
    schedule_write_fault(&db, false, false).await;
    Repo::commit_version(&runtime, 9100, plan.clone(), NOW + 2)
        .await
        .unwrap();
    assert!(matches!(
        Repo::commit_version(&runtime, 9100, plan, NOW + 2).await,
        Err(Error::RevisionConflict)
    ));
    let published = Repo::get(&runtime, 9100, NOW + 2).await.unwrap();
    assert_eq!(published.root.revision, 2);
    assert_eq!(published.versions[0], first.versions[0]);

    let cancel = published
        .plan_cancel(2, 9102, NOW + 3, "Replacement".into())
        .unwrap();
    schedule_write_fault(&db, true, true).await;
    assert!(
        Repo::cancel_version(&runtime, 9100, cancel.clone())
            .await
            .is_err()
    );
    assert_eq!(Repo::get(&runtime, 9100, NOW + 3).await.unwrap(), published);
    schedule_write_fault(&db, true, false).await;
    Repo::cancel_version(&runtime, 9100, cancel).await.unwrap();
    let cancelled = Repo::get(&runtime, 9100, NOW + 3).await.unwrap();
    assert_eq!(cancelled.root.revision, 3);
    assert_eq!(cancelled.versions[0], first.versions[0]);
    assert_eq!(cancelled.versions[1].cancelled_at, Some(NOW + 3));
    runtime.close_and_drain().await;
}
fn at(value: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(value)
        .unwrap()
        .timestamp_millis()
}
async fn native_dst_and_overrides(db: TestDatabase) {
    let mut typed = payload().payload().clone();
    typed.include_dates.push(IncludedDate {
        date: "2026-10-15".into(),
        rule_key: "hours".into(),
    });
    typed.exclude_dates.push("2026-10-15".into());
    let body = ValidatedPricingSchedule::try_new(typed).unwrap();
    let mut value = schedule(10, "Native DST", 100, NOW);
    value.versions[0].canonical_payload = body.canonical().into();
    Repo::insert_with_initial_version(&db, value.clone(), NOW)
        .await
        .unwrap();
    let read = Repo::get(&db, 10, NOW).await.unwrap();
    assert_eq!(
        read.versions[0].canonical_payload,
        value.versions[0].canonical_payload
    );
    for (instant, expected) in [
        ("2026-03-08T06:59:59Z", true),
        ("2026-03-08T07:00:00Z", false),
        ("2026-11-01T05:00:00Z", true),
        ("2026-11-01T05:59:59Z", true),
        ("2026-11-01T06:00:00Z", true),
        ("2026-11-01T06:59:59Z", true),
        ("2026-11-01T07:00:00Z", false),
    ] {
        assert_eq!(
            read.preview_at(at(instant)).unwrap().matched,
            expected,
            "{instant}"
        );
    }
    let excluded = read.preview_at(at("2026-10-15T05:30:00Z")).unwrap();
    assert!(!excluded.matched);
    assert_eq!(excluded.reason, MatchReason::ExcludedDate);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_schedule_timeline() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    timeline_cas_and_archive(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_schedule_timeline() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    timeline_cas_and_archive(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_schedule_names() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    exact_names_and_root_identity(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_schedule_names() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    exact_names_and_root_identity(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_schedule_protection() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    immutable_json_and_fault_rollback(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_schedule_protection() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    immutable_json_and_fault_rollback(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_schedule_references() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    referenced_calendar_cancellation(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_schedule_references() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    referenced_calendar_cancellation(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_current_schedule_logging_failure_and_true_business_rollback() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    log_failure_preserves_schedule_atomicity(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_current_schedule_logging_failure_and_true_business_rollback() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    log_failure_preserves_schedule_atomicity(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_native_calendar_dst_and_overrides() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    native_dst_and_overrides(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres_native_calendar_dst_and_overrides() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    native_dst_and_overrides(resource.repository().await).await;
}
