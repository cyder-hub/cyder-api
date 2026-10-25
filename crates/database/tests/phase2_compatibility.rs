#[path = "phase2_compatibility/retained_financial_facts.rs"]
mod retained_financial_facts;
use cyder_database::{
    TestDatabase,
    credit_account::v2::{WalletAdjustmentInputV2, WalletRepositoryV2 as Wallets},
    credit_replenishment::v2::{PlanRepositoryV2 as Plans, PlanSaveV2},
    test_support::phase2_source28_postgres as pg,
};
use cyder_domain::credit::{
    CreditAdjustmentOperation as Op, CreditReplenishmentInterval, CreditReplenishmentMode,
    ManagerAmountMicros,
    v2::{CreditPlanRulesV2, CreditTermsV2},
};
const NOW: i64 = 1_900_000_000_000;
async fn compatibility(db: TestDatabase) {
    db.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(101,'independent_owner','Owner',TRUE,0,{NOW},{NOW},'user',NULL,'00000000-0000-4000-8000-000000000001',0); INSERT INTO credit_account VALUES(101,'USD',0,0,0,0,{NOW});")).await.unwrap();
    let fault = match db.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER unavailable_log BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic log failure'); END;"
        }
        cyder_database::runtime::DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION unavailable_log() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic log failure'; END $$; CREATE TRIGGER unavailable_log BEFORE INSERT ON operation_audit FOR EACH ROW EXECUTE FUNCTION unavailable_log();"
        }
    };
    db.execute_batch(fault).await.unwrap();
    let input = WalletAdjustmentInputV2 {
        user_id: 101,
        operation_id: uuid::Uuid::from_u128(2001),
        operation: Op::Add,
        amount: ManagerAmountMicros::try_new(3).unwrap(),
        reason: "Actual adjustment".into(),
        created_at: NOW,
    };
    let first = Wallets::adjust(&db, input.clone()).await.unwrap();
    assert_eq!(first.applied_delta_picos, 3_000_000);
    let replay = Wallets::adjust(&db, input.clone()).await.unwrap();
    assert!(!replay.created);
    assert_eq!(replay.receipt, first.receipt);
    let zero = WalletAdjustmentInputV2 {
        operation_id: uuid::Uuid::from_u128(2003),
        operation: Op::SetTo,
        ..input.clone()
    };
    let result = Wallets::adjust(&db, zero.clone()).await.unwrap();
    assert!(result.created);
    assert_eq!(result.applied_delta_picos, 0);
    let replay = Wallets::adjust(&db, zero).await.unwrap();
    assert!(!replay.created);
    assert_eq!(replay.receipt, result.receipt);

    let before = Wallets::get(&db, 101).await.unwrap();
    let mut conflict = input.clone();
    conflict.reason = "Different intent for the same operation".into();
    assert!(Wallets::adjust(&db, conflict).await.is_err());
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), before);
    let saved = Wallets::adjust(
        &db,
        WalletAdjustmentInputV2 {
            operation_id: uuid::Uuid::from_u128(2999),
            ..input
        },
    )
    .await
    .unwrap();
    assert!(saved.created);
    assert_eq!(saved.applied_delta_picos, 3_000_000);
    let wallet_before_plan = Wallets::get(&db, 101).await.unwrap();
    let plan = PlanSaveV2 {
        user_id: 101,
        expected_revision: None,
        initial_enabled: Some(false),
        rules: CreditPlanRulesV2::new(
            CreditTermsV2::try_new(CreditReplenishmentMode::FixedGrant, 1_000_000, None).unwrap(),
            CreditReplenishmentInterval::Daily,
            chrono_tz::UTC,
        ),
        now: NOW,
    };
    for command in [
        plan.clone(),
        PlanSaveV2 {
            expected_revision: Some(0),
            initial_enabled: None,
            rules: CreditPlanRulesV2::new(
                CreditTermsV2::try_new(CreditReplenishmentMode::FixedGrant, 2_000_000, None)
                    .unwrap(),
                CreditReplenishmentInterval::Daily,
                chrono_tz::UTC,
            ),
            now: NOW + 1,
            ..plan
        },
    ] {
        let saved = Plans::save(&db, command).await.unwrap();
        assert!(!saved.snapshot.plan.enabled());
        assert!(saved.cycle.is_none());
        assert_eq!(saved.granted_amount_picos, 0);
    }
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), wallet_before_plan);
    assert_eq!(
        Plans::get(&db, 101).await.unwrap().unwrap().plan.revision(),
        1
    );
    assert!(!Plans::get(&db, 101).await.unwrap().unwrap().plan.enabled());
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_financial_replays_and_disabled_plans_are_independent_of_operation_log() {
    compatibility(TestDatabase::new_sqlite_default("phase3-independent-finance.sqlite").await)
        .await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL17 phase2 fixture"]
async fn postgres17_financial_replays_and_disabled_plans_are_independent_of_operation_log() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    pg::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
    compatibility(TestDatabase::new_postgres(&url).await).await;
}
