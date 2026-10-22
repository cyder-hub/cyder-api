use cyder_database::catalog_v2::Source28AdjustmentRepository;
#[path = "fixtures/database_refactor_phase1/mod.rs"]
mod fixture;
use cyder_database::{Phase1MigrationFailure, TestDatabase, runtime::DatabaseBackendKind};
const NOW: i64 = 1_800_000_000_000;
async fn raw_overlap(db: TestDatabase) {
    fixture::seed_source27(&db).await;
    match db.backend() {
        DatabaseBackendKind::Sqlite => db
            .apply_phase1_sqlite_for_test(NOW, Phase1MigrationFailure::None)
            .unwrap(),
        DatabaseBackendKind::Postgres => db
            .apply_phase1_postgres_for_test(NOW, Phase1MigrationFailure::None)
            .unwrap(),
    };
    db.execute_batch(format!("INSERT INTO pricing_adjustment(id,model_id,name,factor_ppm,starts_at,ends_at,created_at) VALUES(24000,22,'First',0,{NOW}+100,{NOW}+200,{NOW})")).await.unwrap();
    let overlap=db.execute_batch(format!("INSERT INTO pricing_adjustment(id,model_id,name,factor_ppm,starts_at,ends_at,created_at) VALUES(24001,22,'Overlap',10000000,{NOW}+150,{NOW}+250,{NOW})")).await;
    assert!(
        overlap.is_err(),
        "Current database must reject overlapping intervals through raw SQL"
    );
    let make = |id| cyder_domain::cost::rate_card::v2::PricingAdjustmentV2 {
        id,
        model_id: 22,
        name: format!("Concurrent {id}"),
        description: None,
        factor_ppm: 1_000_000,
        starts_at: NOW + 300,
        ends_at: NOW + 500,
        stopped_at: None,
        created_at: NOW,
    };
    let (a, b) = tokio::join!(
        cyder_database::catalog_v2::CatalogV2Repository::insert_adjustment(&db, make(24002)),
        cyder_database::catalog_v2::CatalogV2Repository::insert_adjustment(&db, make(24003))
    );
    let results = [a, b];
    assert_eq!(
        results.iter().filter(|r| r.is_ok()).count(),
        1,
        "{results:?}"
    );
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(
                r,
                Err(cyder_database::catalog_v2::CatalogV2PersistenceError::InvalidBinding)
            ))
            .count(),
        1,
        "{results:?}"
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_phase1_adjustment_raw_overlap() {
    raw_overlap(
        TestDatabase::new_sqlite_source16_default("phase1-adjustment-overlap.sqlite").await,
    )
    .await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
async fn postgres17_phase1_adjustment_raw_overlap() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::validate_phase1_postgres_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_database_refactor_phase1_test",
        "postgres",
    );
    raw_overlap(TestDatabase::new_postgres_source16(&url).await).await;
}

#[path = "fixtures/phase1_cost_v7.rs"]
mod cost_fixture;
use cyder_database::catalog_v2::{CatalogV2PersistenceError as Error, CatalogV2Repository as Repo};
use cyder_domain::cost::rate_card::v2::PricingAdjustmentV2;
macro_rules! paired {
    ($sq:ident,$pg:ident,$case:ident) => {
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
fn adjustment(id: i64, start: i64, end: i64) -> PricingAdjustmentV2 {
    PricingAdjustmentV2 {
        id,
        model_id: 22,
        name: format!("Adjustment {id}"),
        description: Some("Synthetic".into()),
        factor_ppm: 500_000,
        starts_at: start,
        ends_at: end,
        stopped_at: None,
        created_at: NOW,
    }
}
async fn lifecycle(db: TestDatabase) {
    cost_fixture::upgrade(&db).await;
    let original_revision = fixture::rows(
        &db,
        "SELECT CAST(revision AS TEXT) AS value FROM model WHERE id=22",
    );
    Repo::insert_adjustment(&db, adjustment(24100, NOW + 100, NOW + 200))
        .await
        .unwrap();
    for at in [NOW + 99, NOW + 200, NOW + 201] {
        assert!(matches!(
            Repo::stop_adjustment(&db, 24100, at).await,
            Err(Error::InvalidBinding)
        ));
    }
    assert!(matches!(
        Source28AdjustmentRepository::delete_adjustment(&db, 24100, NOW + 100).await,
        Err(Error::InvalidBinding)
    ));
    for update in [
        "id=24101",
        "model_id=999999",
        "name='Changed'",
        "description='Changed'",
        "factor_ppm=0",
        "starts_at=starts_at+1",
        "ends_at=ends_at+1",
        "created_at=created_at-1",
    ] {
        assert!(
            db.execute_batch(format!(
                "UPDATE pricing_adjustment SET {update} WHERE id=24100"
            ))
            .await
            .is_err(),
            "{update}"
        );
    }
    Repo::stop_adjustment(&db, 24100, NOW + 100).await.unwrap();
    assert!(matches!(
        Repo::stop_adjustment(&db, 24100, NOW + 101).await,
        Err(Error::InvalidBinding)
    ));
    // Even a clock rollback cannot erase a stopped historical configuration.
    assert!(matches!(
        Source28AdjustmentRepository::delete_adjustment(&db, 24100, NOW).await,
        Err(Error::InvalidBinding)
    ));
    for update in ["stopped_at=NULL", "stopped_at=stopped_at+1"] {
        assert!(
            db.execute_batch(format!(
                "UPDATE pricing_adjustment SET {update} WHERE id=24100"
            ))
            .await
            .is_err()
        );
    }
    Repo::insert_adjustment(&db, adjustment(24102, NOW + 300, NOW + 400))
        .await
        .unwrap();
    Source28AdjustmentRepository::delete_adjustment(&db, 24102, NOW + 299)
        .await
        .unwrap();
    for (id, factor, start, end, stopped) in [
        (24110, -1, NOW + 500, NOW + 600, "NULL"),
        (24111, 10_000_001, NOW + 500, NOW + 600, "NULL"),
        (24112, 1_000_000, NOW - 1, NOW + 600, "NULL"),
        (24113, 1_000_000, NOW + 500, NOW + 500, "NULL"),
        (24114, 1_000_000, NOW + 500, NOW + 600, "1800000000500"),
    ] {
        assert!(db.execute_batch(format!("INSERT INTO pricing_adjustment(id,model_id,name,factor_ppm,starts_at,ends_at,stopped_at,created_at) VALUES({id},22,'Invalid {id}',{factor},{start},{end},{stopped},{NOW})")).await.is_err(),"{id}");
    }
    Repo::insert_adjustment(&db, adjustment(24120, NOW + 700, NOW + 800))
        .await
        .unwrap();
    let (a, b, read) = tokio::join!(
        Repo::stop_adjustment(&db, 24120, NOW + 750),
        Repo::stop_adjustment(&db, 24120, NOW + 751),
        Repo::list_adjustments(&db, Some(22))
    );
    assert_eq!(
        [&a, &b].iter().filter(|r| r.is_ok()).count(),
        1,
        "{a:?} {b:?}"
    );
    assert_eq!(
        [&a, &b]
            .iter()
            .filter(|r| matches!(r, Err(Error::InvalidBinding)))
            .count(),
        1,
        "{a:?} {b:?}"
    );
    read.unwrap();
    Repo::insert_adjustment(&db, adjustment(24121, NOW + 900, NOW + 1000))
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        Source28AdjustmentRepository::delete_adjustment(&db, 24121, NOW),
        Source28AdjustmentRepository::delete_adjustment(&db, 24121, NOW)
    );
    assert_eq!(
        [&a, &b].iter().filter(|r| r.is_ok()).count(),
        1,
        "{a:?} {b:?}"
    );
    assert_eq!(
        [&a, &b]
            .iter()
            .filter(|r| matches!(r, Err(Error::InvalidBinding)))
            .count(),
        1,
        "{a:?} {b:?}"
    );
    let sql = |id| {
        format!(
            "INSERT INTO pricing_adjustment(id,model_id,name,factor_ppm,starts_at,ends_at,created_at) VALUES({id},22,'Raw {id}',1000000,{NOW}+1100,{NOW}+1200,{NOW})"
        )
    };
    let (a, b) = tokio::join!(db.execute_batch(sql(24122)), db.execute_batch(sql(24123)));
    assert_eq!(
        [&a, &b].iter().filter(|r| r.is_ok()).count(),
        1,
        "{a:?} {b:?}"
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(revision AS TEXT) AS value FROM model WHERE id=22"
        ),
        original_revision
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_adjustment_lifecycle,
    postgres17_phase1_adjustment_lifecycle,
    lifecycle
);

async fn referenced_and_audit_rollback(db: TestDatabase) {
    use cyder_database::{cost_v7::PreparedCostFactV7, operation_audit::DatabaseMutationAudit};
    use cyder_domain::{
        cost::rating::{v4::FrozenPricingAdjustmentV2, v7::*},
        operation_audit::*,
    };
    let initial = cost_fixture::setup(&db, false).await;
    let mut component = initial.components()[0].clone();
    if let FrozenComponentPricingV2::Ready(price) = &mut component.pricing {
        price.adjustment = Some(FrozenPricingAdjustmentV2::try_new(24200, 22, 500_000).unwrap());
    } else {
        panic!("ready fixture");
    }
    let context = RatingContextV6::try_new(
        initial.request_id(),
        cost_fixture::AT,
        None,
        vec![component],
    )
    .unwrap();
    Repo::insert_adjustment(
        &db,
        adjustment(24200, cost_fixture::AT - 100, cost_fixture::AT + 100),
    )
    .await
    .unwrap();
    let usage = cost_fixture::usage(&context, false);
    let cost = rate_cost_fact_v7(&usage, &context).unwrap();
    cost_fixture::parent(&db, &context, 23000).await;
    PreparedCostFactV7::try_new(23000, cost_fixture::AT + 1, &usage, context, cost)
        .unwrap()
        .persist_for_test(&db)
        .await
        .unwrap();
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM cost_component WHERE pricing_adjustment_id=24200"
        ),
        vec!["1"]
    );
    assert!(matches!(
        Source28AdjustmentRepository::delete_adjustment(&db, 24200, cost_fixture::AT - 200).await,
        Err(Error::InvalidBinding)
    ));
    Repo::insert_adjustment(&db, adjustment(24201, NOW + 2000, NOW + 3000))
        .await
        .unwrap();
    let audit = |id, kind, target, factor, time| {
        DatabaseMutationAudit::new(
            AuditedOperation::new(
                OperationId::new(id).unwrap(),
                OperationActor::from_verified_identity(
                    cyder_domain::user::UserIdentity::try_new(91, "synthetic_manager").unwrap(),
                    cyder_domain::user::UserRole::Manager,
                )
                .unwrap(),
                kind,
                OperationTarget::PricingAdjustment {
                    model_id: 22,
                    id: target,
                },
                AuditSummary::Pricing {
                    version_id: None,
                    factor_ppm: Some(factor),
                    currency: None,
                    effective_from: Some(time),
                },
                NOW,
                None,
                OperationLinks::default(),
            )
            .unwrap(),
        )
        .unwrap()
    };
    let fault = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER adjustment_audit_fault BEFORE INSERT ON operation_audit_stage BEGIN SELECT RAISE(ABORT,'synthetic audit failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION adjustment_audit_fault_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic audit failure'; END $$; CREATE TRIGGER adjustment_audit_fault BEFORE INSERT ON operation_audit_stage FOR EACH ROW EXECUTE FUNCTION adjustment_audit_fault_fn();"
        }
    };
    db.execute_batch(fault).await.unwrap();
    let failure = Repo::stop_adjustment_audited(
        &db,
        24200,
        cost_fixture::AT,
        audit(
            24900,
            OperationKind::PricingAdjustmentStop,
            24200,
            500_000,
            cost_fixture::AT,
        ),
    )
    .await
    .unwrap_err();
    assert!(
        format!("{failure:?}").contains("synthetic audit failure"),
        "{failure:?}"
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT COALESCE(CAST(stopped_at AS TEXT),'NULL') AS value FROM pricing_adjustment WHERE id=24200"
        ),
        vec!["NULL"]
    );
    let failure = Source28AdjustmentRepository::delete_adjustment_audited(
        &db,
        24201,
        NOW,
        audit(
            24901,
            OperationKind::PricingAdjustmentDelete,
            24201,
            500_000,
            NOW + 2000,
        ),
    )
    .await
    .unwrap_err();
    assert!(
        format!("{failure:?}").contains("synthetic audit failure"),
        "{failure:?}"
    );
    let new = adjustment(24202, NOW + 4000, NOW + 5000);
    let failure = Repo::insert_adjustment_audited(
        &db,
        new,
        audit(
            24902,
            OperationKind::PricingAdjustmentCreate,
            24202,
            500_000,
            NOW + 4000,
        ),
    )
    .await
    .unwrap_err();
    assert!(
        format!("{failure:?}").contains("synthetic audit failure"),
        "{failure:?}"
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM pricing_adjustment WHERE id IN (24201,24202) ORDER BY id"
        ),
        vec!["24201"]
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit WHERE id BETWEEN 24900 AND 24902"
        ),
        vec!["0"]
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_adjustment_references_audit,
    postgres17_phase1_adjustment_references_audit,
    referenced_and_audit_rollback
);
