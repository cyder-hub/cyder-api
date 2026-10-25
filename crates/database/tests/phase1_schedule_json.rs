#[path = "fixtures/database_refactor_phase1/mod.rs"]
mod fixture;
use cyder_database::{
    Phase1MigrationFailure, TestDatabase,
    pricing_schedule::{
        PricingSchedulePersistenceError as Error, PricingScheduleRepository as Repo,
    },
    runtime::DatabaseBackendKind,
};
use cyder_domain::cost::pricing_schedule::{v2::*, *};
const NOW: i64 = 1_700_000_000_000;
fn payload() -> ValidatedPricingScheduleV1 {
    ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "America/New_York".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "hours".into(),
            name: "Hours".into(),
            day_kind: BaseDayKindV1::EveryDay,
            intervals: vec![MinuteIntervalV1 {
                start_minute: 60,
                end_minute: 120,
            }],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    })
    .unwrap()
}
fn schedule(id: i64, name: &str, version_id: i64, effective: i64) -> PricingScheduleAggregateV2 {
    let payload = payload();
    PricingScheduleAggregateV2 {
        root: PricingScheduleRootV2 {
            id,
            name: normalize_schedule_name(name).unwrap(),
            description: Some("canonical fixture".into()),
            revision: 0,
            created_at: NOW,
            updated_at: NOW,
            archived_at: None,
        },
        versions: vec![PricingScheduleVersionV2 {
            id: version_id,
            schedule_id: id,
            effective_from: effective,
            created_at: NOW,
            cancelled_at: None,
            cancellation_reason: None,
            schema_version: 1,
            canonical_payload: payload.canonical().into(),
            payload_digest: payload.digest(),
        }],
    }
}
macro_rules! paired {
    ($sqlite:ident,$postgres:ident,$case:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            $case(
                TestDatabase::new_sqlite_phase1_for_test(
                    concat!(stringify!($sqlite), ".sqlite"),
                    NOW,
                )
                .await,
            )
            .await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
        async fn $postgres() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
            let db = TestDatabase::new_postgres_phase1_for_test(&url, NOW).await;
            assert_eq!(db.backend(), DatabaseBackendKind::Postgres);
            $case(db).await;
        }
    };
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
        Repo::references(&runtime, 10)
            .await
            .unwrap()
            .rate_card_count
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
        archived.versions[0].payload_digest,
        first.versions[0].payload_digest
    );
    let sql = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "SELECT CAST((SELECT COUNT(*) FROM pragma_table_info('pricing_schedule'))+(SELECT COUNT(*) FROM pragma_table_info('pricing_schedule_version')) AS TEXT) AS value"
        }
        DatabaseBackendKind::Postgres => {
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM information_schema.columns WHERE table_schema=current_schema() AND table_name IN ('pricing_schedule','pricing_schedule_version')"
        }
    };
    assert_eq!(fixture::rows(&db, sql), vec!["16"]);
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
paired!(
    sqlite_phase1_schedule_timeline,
    postgres17_phase1_schedule_timeline,
    timeline_cas_and_archive
);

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
paired!(
    sqlite_phase1_schedule_names,
    postgres17_phase1_schedule_names,
    exact_names_and_root_identity
);

async fn immutable_json_and_fault_rollback(db: TestDatabase) {
    let runtime = db.runtime();
    let first = schedule(10, "Calendar", 100, NOW);
    Repo::insert_with_initial_version(&runtime, first.clone(), NOW)
        .await
        .unwrap();
    for sql in [
        "UPDATE pricing_schedule_version SET schedule_payload='{}' WHERE id=100",
        "UPDATE pricing_schedule_version SET canonical_sha256=canonical_sha256 WHERE id=100",
        "UPDATE pricing_schedule_version SET schedule_id=11 WHERE id=100",
        "UPDATE pricing_schedule_version SET schema_version=2 WHERE id=100",
        "DELETE FROM pricing_schedule_version WHERE id=100",
    ] {
        assert!(db.execute_batch(sql).await.is_err(), "{sql}");
    }
    assert!(db.execute_batch("INSERT INTO pricing_schedule_version(id,schedule_id,effective_from,schema_version,schedule_payload,canonical_sha256,created_at) SELECT 101,999,effective_from,schema_version,schedule_payload,canonical_sha256,created_at FROM pricing_schedule_version WHERE id=100").await.is_err());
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
    // Valid-shaped but noncanonical JSON is never normalized into a fresh accepted digest on read.
    db.execute_batch("INSERT INTO pricing_schedule_version(id,schedule_id,effective_from,schema_version,schedule_payload,canonical_sha256,created_at) SELECT 124,10,effective_from+1000,1,'{}',canonical_sha256,created_at FROM pricing_schedule_version WHERE id=100").await.unwrap();
    assert!(matches!(
        Repo::get(&runtime, 10, NOW).await,
        Err(Error::Inconsistent)
    ));
    runtime.close_and_drain().await;
}
paired!(
    sqlite_phase1_schedule_protection,
    postgres17_phase1_schedule_protection,
    immutable_json_and_fault_rollback
);

async fn referenced_calendar_cancellation(db: TestDatabase) {
    use cyder_domain::{
        cost::rate_card::{
            ChargeTrigger,
            v2::{PriceBandV2, PriceItemV2, PriceSelectorV2, UnitPriceV2},
            v4::*,
        },
        model::BillingScene,
    };
    let runtime = db.runtime();
    let first = schedule(10, "Future calendar", 100, NOW + 1000);
    Repo::insert_with_initial_version(&runtime, first.clone(), NOW)
        .await
        .unwrap();
    let profile = |amount| PriceProfileV4 {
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
    };
    let price = ValidatedPricingPayloadV4::try_new(
        BillingScene::Conversation,
        Some(10),
        PricingPayloadV4 {
            standard: None,
            scheduled: Some(ScheduledPricingV4 {
                default_profile: profile(20),
                alternate_profile: profile(30),
            }),
        },
    )
    .unwrap();
    let hash = price.digest().to_hex();
    let hash = match db.backend() {
        DatabaseBackendKind::Sqlite => format!("X'{hash}'"),
        DatabaseBackendKind::Postgres => format!("decode('{hash}','hex')"),
    };
    db.execute_transactional_fixture_batch(format!("INSERT INTO rate_card(id,name_key,name,billing_scene,currency_code,revision,created_at,updated_at) VALUES(200,'calendar-price','Calendar price','CONVERSATION','USD',0,{NOW},{NOW}); INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,created_at) VALUES(201,200,{},4,'{}',10,{hash},{NOW});",NOW+1000,price.canonical().replace("'","''"))).await.unwrap();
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
        Repo::references(&runtime, 10)
            .await
            .unwrap()
            .rate_card_count,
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
paired!(
    sqlite_phase1_schedule_references,
    postgres17_phase1_schedule_references,
    referenced_calendar_cancellation
);

fn at(value: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(value)
        .unwrap()
        .timestamp_millis()
}
async fn migration_preserves_match_and_hash(db: TestDatabase) {
    fixture::seed_source27(&db).await;
    fixture::seed_conversion_timeline(&db).await;
    let before = cyder_database::pricing_schedule::historical::PricingScheduleRepository::get(
        &db.runtime(),
        10000,
        1_800_000_000_000,
    )
    .await
    .unwrap();
    let mut overlap_payload = before.versions[0]
        .validated_payload()
        .unwrap()
        .payload()
        .clone();
    overlap_payload.include_dates.push(IncludedDateV1 {
        date: "2026-10-15".into(),
        rule_key: "special".into(),
    });
    let overlap_payload = ValidatedPricingScheduleV1::try_new(overlap_payload).unwrap();
    cyder_database::pricing_schedule::historical::PricingScheduleRepository::insert_with_initial_version(
        &db.runtime(),
        PricingScheduleAggregateV1 {
            root: PricingScheduleRootV1 {
                id: 11000,
                name_key: "overlap".into(),
                name: "Overlap calendar".into(),
                description: None,
                current_version_id: Some(11001),
                revision: 0,
                created_at: 1,
                updated_at: 1,
                archived_at: None,
            },
            versions: vec![PricingScheduleVersionV1 {
                id: 11001,
                schedule_id: 11000,
                version_no: 1,
                effective_from: 1,
                created_at: 1,
                cancelled_at: None,
                cancellation_reason: None,
                schema_version: 1,
                canonical_payload: overlap_payload.canonical().into(),
                payload_digest: overlap_payload.digest(),
            }],
        },
        1,
    )
    .await
    .unwrap();
    let overlap_before = overlap_payload
        .preview_at(at("2026-10-15T14:30:00Z"), Some(11000), Some(11001))
        .unwrap();
    assert_eq!(overlap_before.reason, MatchReasonV1::ExcludedDate);
    let instants = [
        "2026-03-08T06:59:59Z",
        "2026-03-08T07:00:00Z",
        "2026-11-01T05:00:00Z",
        "2026-11-01T05:59:59Z",
        "2026-11-01T06:00:00Z",
        "2026-11-01T06:59:59Z",
        "2026-11-01T07:00:00Z",
        "2026-10-14T13:59:59Z",
        "2026-10-14T14:00:00Z",
        "2026-10-14T15:59:59Z",
        "2026-10-14T16:00:00Z",
        "2026-10-15T16:00:00Z",
    ];
    let expected = instants
        .iter()
        .map(|instant| before.preview_at(at(instant)).unwrap())
        .collect::<Vec<_>>();
    let bytes = before.versions[0].canonical_payload.clone();
    let digest = before.versions[0].payload_digest;
    match db.backend() {
        DatabaseBackendKind::Sqlite => db
            .apply_phase1_sqlite_for_test(1_800_000_000_000, Phase1MigrationFailure::None)
            .unwrap(),
        DatabaseBackendKind::Postgres => db
            .apply_phase1_postgres_for_test(1_800_000_000_000, Phase1MigrationFailure::None)
            .unwrap(),
    };
    let after = Repo::get(&db.runtime(), 10000, 1_800_000_000_000)
        .await
        .unwrap();
    let overlap_after = Repo::get(&db.runtime(), 11000, 1_800_000_000_000)
        .await
        .unwrap();
    assert_eq!(
        overlap_after.versions[0].canonical_payload,
        overlap_payload.canonical()
    );
    assert_eq!(
        overlap_after.versions[0].payload_digest,
        overlap_payload.digest()
    );
    assert_eq!(
        overlap_after
            .preview_at(at("2026-10-15T14:30:00Z"))
            .unwrap(),
        overlap_before
    );
    assert_eq!(after.versions[0].canonical_payload, bytes);
    assert_eq!(after.versions[0].payload_digest, digest);
    assert_eq!(
        instants
            .iter()
            .map(|instant| after.preview_at(at(instant)).unwrap())
            .collect::<Vec<_>>(),
        expected
    );
    assert_eq!(expected[1].matched, false);
    assert!(expected[2].matched && expected[4].matched);
    assert!(!expected[6].matched);
    assert!(!expected[7].matched);
    assert!(expected[8].matched);
    assert!(!expected[10].matched);
    assert_eq!(expected[11].reason, MatchReasonV1::ExcludedDate);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_phase1_schedule_migration_matches() {
    migration_preserves_match_and_hash(
        TestDatabase::new_sqlite_source16_default("schedule-match-source.sqlite").await,
    )
    .await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
async fn postgres17_phase1_schedule_migration_matches() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::validate_phase1_postgres_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_database_refactor_phase1_test",
        "postgres",
    );
    migration_preserves_match_and_hash(TestDatabase::new_postgres_source16(&url).await).await;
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

#[tokio::test]
async fn sqlite_current_schedule_logging_failure_and_true_business_rollback() {
    log_failure_preserves_schedule_atomicity(
        TestDatabase::new_sqlite_default("schedule-independent.sqlite").await,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase2_test"]
async fn postgres17_current_schedule_logging_failure_and_true_business_rollback() {
    use cyder_database::test_support::phase2_source28_postgres as pg;
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    pg::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
    log_failure_preserves_schedule_atomicity(TestDatabase::new_postgres(&url).await).await;
}
