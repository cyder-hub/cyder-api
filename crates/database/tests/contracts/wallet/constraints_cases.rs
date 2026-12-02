use super::{
    ledger_cases::input,
    plan_cases::{create, rules, seed},
};
use crate::support::snapshot;
use cyder_database::{
    TestDatabase,
    credit_account::WalletRepository as Wallets,
    credit_replenishment::{PlanRepository as Plans, PlanSave},
};
use cyder_domain::credit::{
    CreditAdjustmentOperation as Op, CreditReplenishmentInterval as Interval,
    CreditReplenishmentMode as Mode,
};

async fn immutable_and_owned_adjustment_facts(db: TestDatabase) {
    seed(&db, 101, 0, true).await;
    seed(&db, 102, 0, true).await;
    let first = Wallets::adjust(&db, input(101, 0, Op::Add, 1))
        .await
        .unwrap();
    let operation = first.receipt.input().operation_id();
    let before = snapshot(&db);
    for sql in [
        "UPDATE credit_adjustment_receipt SET reason='changed'".to_owned(),
        "DELETE FROM credit_adjustment_receipt".to_owned(),
        "UPDATE credit_transaction SET amount_picos=2".to_owned(),
        "DELETE FROM credit_transaction".to_owned(),
        "UPDATE credit_account SET currency_code='CNY' WHERE user_id=101".to_owned(),
        "UPDATE credit_account SET consumed_amount_picos=-1 WHERE user_id=101".to_owned(),
        format!("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,adjustment_operation_id,created_at) VALUES(801,102,'MANUAL_ADD',1000000,'{operation}',1900000000001)"),
        format!("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,adjustment_operation_id,created_at) VALUES(802,101,'MANUAL_DEDUCT',-1000000,'{operation}',1900000000001)"),
        format!("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,adjustment_operation_id,created_at) VALUES(803,101,'MANUAL_ADD',1000000,'{operation}',1900000000001)"),
        "INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES(804,101,'OPENING_GRANT',0,1900000000001)".to_owned(),
    ] {
        assert!(db.execute_batch(sql).await.is_err());
        assert_eq!(snapshot(&db), before);
    }
    let wallet = Wallets::get(&db, 101).await.unwrap();
    assert_eq!(wallet.amounts().available(), 1_000_000);
    assert_eq!(wallet.amounts().consumed(), 0);
    db.runtime().close_and_drain().await;
}

async fn cycles_and_versions_keep_user_and_cycle_identity(db: TestDatabase) {
    seed(&db, 101, 0, true).await;
    seed(&db, 102, 0, true).await;
    let first = Plans::save(&db, create(101, Mode::FixedGrant, true))
        .await
        .unwrap();
    let other = Plans::save(&db, create(102, Mode::FixedGrant, true))
        .await
        .unwrap();
    let edited = Plans::save(
        &db,
        PlanSave {
            expected_revision: Some(0),
            initial_enabled: None,
            rules: rules(Mode::FixedGrant, 20_000_000, None, Interval::Daily),
            now: 1_900_000_000_002,
            ..create(101, Mode::FixedGrant, true)
        },
    )
    .await
    .unwrap();
    assert!(edited.cycle.is_none());
    let cycle = first.cycle.as_ref().unwrap();
    let before = snapshot(&db);
    for sql in [
        format!(
            "INSERT INTO credit_replenishment_cycle(id,user_id,plan_version_id,local_cycle_key,balance_before_picos,execution_reason,executed_at) VALUES(805,101,{},'{}',10000000,'SCHEDULED',1900000000002)",
            edited.snapshot.version.id(),
            cycle.local_cycle_key()
        ),
        format!(
            "INSERT INTO credit_replenishment_cycle(id,user_id,plan_version_id,local_cycle_key,balance_before_picos,execution_reason,executed_at) VALUES(806,101,{},'DAILY:2031-01-01',10000000,'SCHEDULED',1900000000002)",
            other.snapshot.version.id()
        ),
        format!(
            "INSERT INTO credit_transaction(id,user_id,kind,amount_picos,replenishment_cycle_id,created_at) VALUES(807,102,'PERIODIC_GRANT',10000000,{},1900000000001)",
            cycle.id()
        ),
        format!(
            "INSERT INTO credit_transaction(id,user_id,kind,amount_picos,replenishment_cycle_id,created_at) VALUES(808,101,'PERIODIC_GRANT',10000000,{},1900000000001)",
            cycle.id()
        ),
        format!(
            "UPDATE credit_replenishment_plan_version SET amount_picos=1 WHERE id={}",
            first.snapshot.version.id()
        ),
        format!(
            "DELETE FROM credit_replenishment_plan_version WHERE id={}",
            first.snapshot.version.id()
        ),
        format!(
            "UPDATE credit_replenishment_cycle SET balance_before_picos=1 WHERE id={}",
            cycle.id()
        ),
        format!(
            "DELETE FROM credit_replenishment_cycle WHERE id={}",
            cycle.id()
        ),
    ] {
        assert!(db.execute_batch(sql).await.is_err());
        assert_eq!(snapshot(&db), before);
    }
    db.runtime().close_and_drain().await;
}

both!(
    sqlite_immutable_owned_adjustments,
    postgres_immutable_owned_adjustments,
    immutable_and_owned_adjustment_facts
);
both!(
    sqlite_immutable_owned_cycles,
    postgres_immutable_owned_cycles,
    cycles_and_versions_keep_user_and_cycle_identity
);
