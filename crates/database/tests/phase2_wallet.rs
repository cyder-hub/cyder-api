use cyder_database::{
    TestDatabase,
    credit_account::v2::{
        WalletAdjustmentInputV2 as Input, WalletRepositoryErrorV2 as Error,
        WalletRepositoryV2 as Wallets,
    },
    test_support::phase2_source28_postgres as pg,
};
use cyder_domain::credit::{
    AccountCurrency, CreditAdjustmentOperation as Op, ManagerAmountMicros, v2::CreditErrorV2,
};
use std::sync::Arc;
use tokio::sync::Barrier;
use uuid::Uuid;
const NOW: i64 = 1_900_000_000_000;
async fn fresh_pg() -> TestDatabase {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated phase2 PG17 URL");
    pg::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
    TestDatabase::new_postgres(&url).await
}
async fn seed(db: &TestDatabase, user: i64, opening: i64) {
    seed_currency(db, user, opening, "USD").await;
}
async fn seed_currency(db: &TestDatabase, user: i64, opening: i64, currency: &str) {
    db.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({user},'wallet-{user}','Wallet',TRUE,0,{NOW},{NOW},'user',NULL,'00000000-0000-4000-8000-000000000001',0); INSERT INTO credit_account VALUES({user},'{currency}',{opening},0,0,0,{NOW});")).await.unwrap();
    if opening > 0 {
        db.execute_batch(format!("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES({}, {user},'OPENING_GRANT',{opening},{NOW})",user+1000)).await.unwrap();
    }
}
fn input(user_id: i64, id: u128, operation: Op, amount: i64) -> Input {
    Input {
        user_id,
        operation_id: Uuid::from_u128(id),
        operation,
        amount: ManagerAmountMicros::try_new(amount).unwrap(),
        reason: "  调整说明  ".into(),
        created_at: NOW + 1,
    }
}
async fn retry_history_and_zero(db: TestDatabase) {
    seed(&db, 101, 7_000_000).await;
    seed_currency(&db, 102, 0, "CNY").await;
    let add = input(101, 1, Op::Add, 3);
    let first = Wallets::adjust(&db, add.clone()).await.unwrap();
    assert_eq!(first.applied_delta_picos, 3_000_000);
    assert!(first.transaction_id.is_some_and(|id| id > 0));
    assert_eq!(first.receipt.resulting_available_amount_picos(), 10_000_000);
    assert_eq!(first.receipt.input().reason(), "调整说明");
    let deduct = Wallets::adjust(&db, input(101, 2, Op::Deduct, 12))
        .await
        .unwrap();
    assert_eq!(
        deduct.receipt.resulting_available_amount_picos(),
        -2_000_000
    );
    let retry = Wallets::adjust(
        &db,
        Input {
            created_at: NOW + 999,
            ..add.clone()
        },
    )
    .await
    .unwrap();
    assert!(!retry.created);
    assert_eq!(retry.receipt, first.receipt);
    assert_eq!(retry.applied_delta_picos, first.applied_delta_picos);
    assert_eq!(retry.transaction_id, first.transaction_id);
    for bad in [
        Input {
            user_id: 102,
            ..add.clone()
        },
        Input {
            user_id: 999,
            ..add.clone()
        },
        Input {
            operation: Op::Deduct,
            ..add.clone()
        },
        Input {
            amount: ManagerAmountMicros::try_new(4).unwrap(),
            ..add.clone()
        },
        Input {
            reason: "different".into(),
            ..add.clone()
        },
    ] {
        assert!(matches!(
            Wallets::adjust(&db, bad).await,
            Err(Error::Domain(CreditErrorV2::Conflict))
        ));
    }
    let set = input(101, 3, Op::SetTo, 0);
    let changed = Wallets::adjust(&db, set).await.unwrap();
    assert_eq!(changed.applied_delta_picos, 2_000_000);
    let no_op = input(101, 4, Op::SetTo, 0);
    let before = Wallets::get(&db, 101).await.unwrap();
    let zero = Wallets::adjust(&db, no_op.clone()).await.unwrap();
    assert!(zero.created);
    assert_eq!(zero.applied_delta_picos, 0);
    assert_eq!(zero.transaction_id, None);
    assert_eq!(zero.receipt.balance_revision(), before.revision());
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), before);
    Wallets::adjust(&db, input(101, 5, Op::Add, 8))
        .await
        .unwrap();
    let replay = Wallets::adjust(&db, no_op).await.unwrap();
    assert_eq!(replay.receipt, zero.receipt);
    assert_eq!(replay.applied_delta_picos, 0);
    assert_eq!(replay.transaction_id, None);
    assert_eq!(
        Wallets::get(&db, 101).await.unwrap().amounts().available(),
        8_000_000
    );
    Wallets::adjust(&db, input(102, 6, Op::Add, 1))
        .await
        .unwrap();
    assert_eq!(
        Wallets::get(&db, 102).await.unwrap().currency(),
        AccountCurrency::Cny
    );
    let rebuilt = Wallets::audit(&db, 101, NOW + 2).await.unwrap();
    assert!(!rebuilt.changed);
    assert_eq!(rebuilt.transaction_count, 5);
    assert_eq!(rebuilt.authoritative.amounts().consumed(), 0);
    db.runtime().close_and_drain().await;
}
async fn concurrency(db: TestDatabase) {
    seed(&db, 101, 0).await;
    seed(&db, 102, 0).await;
    let db = Arc::new(db);
    for (id, other, same) in [(10, 101, true), (11, 101, false), (20, 102, true)] {
        let barrier = Arc::new(Barrier::new(3));
        let mut tasks = Vec::new();
        for worker in 0..2 {
            let db = db.clone();
            let barrier = barrier.clone();
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                Wallets::adjust(
                    &db,
                    input(
                        if worker == 0 { 101 } else { other },
                        if same { id } else { id + worker },
                        Op::Add,
                        1,
                    ),
                )
                .await
            }));
        }
        barrier.wait().await;
        let a = tasks.remove(0).await.unwrap();
        let b = tasks.remove(0).await.unwrap();
        if other != 101 {
            assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
            assert!(matches!(
                a.as_ref().err().or(b.as_ref().err()),
                Some(Error::Domain(CreditErrorV2::Conflict))
            ));
        } else if same {
            assert_eq!(
                usize::from(a.unwrap().created) + usize::from(b.unwrap().created),
                1
            );
        } else {
            assert!(a.unwrap().created && b.unwrap().created);
        }
    }
    let a = Wallets::get(&db, 101).await.unwrap();
    let b = Wallets::get(&db, 102).await.unwrap();
    assert_eq!(a.amounts().available() + b.amounts().available(), 4_000_000);
    assert!(!Wallets::audit(&db, 101, NOW + 2).await.unwrap().changed);
    assert!(!Wallets::audit(&db, 102, NOW + 2).await.unwrap().changed);
    db.runtime().close_and_drain().await;
}
async fn audit_atomicity(db: TestDatabase) {
    use cyder_database::operation_audit::{
        OperationRecordRepository as Records, OperationRecordWriteError,
    };
    use cyder_domain::operation_audit::records::*;
    seed(&db, 101, 7_000_000).await;
    let pg = db.database_url().starts_with("postgres");
    db.execute_batch(if pg {
        "CREATE FUNCTION phase3_wallet_log_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic log failure'; END $$; CREATE TRIGGER phase3_wallet_log_fault BEFORE INSERT ON operation_audit FOR EACH ROW EXECUTE FUNCTION phase3_wallet_log_fault();"
    } else {
        "CREATE TRIGGER phase3_wallet_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic log failure'); END;"
    }).await.unwrap();
    let add = input(101, 30, Op::Add, 2);
    let first = Wallets::adjust(&db, add.clone()).await.unwrap();
    assert!(first.created);
    assert_eq!(first.applied_delta_picos, 2_000_000);
    let record = RecordContext {
        id: EntityId::new(5001).unwrap(),
        occurred_at: NOW + 1,
        actor_user_id: EntityId::new(7).unwrap(),
        operation_kind: OperationKind::UserWalletAdjust,
        target: RecordTarget {
            kind: TargetKind::UserWallet,
            id: Some(EntityId::new(101).unwrap()),
        },
    }
    .finish(SingleOutcome::Applied {
        changes: Changes {
            financial: vec![FinancialReference::WalletAdjustment {
                adjustment_receipt_id: first.receipt.input().operation_id(),
                transaction_id: first.transaction_id.map(EntityId::new).transpose().unwrap(),
            }],
            ..Default::default()
        },
        post_commit_failure: None,
    })
    .unwrap()
    .unwrap();
    assert_eq!(
        Records::insert(&db, record).await,
        Err(OperationRecordWriteError::Storage)
    );
    let before = Wallets::get(&db, 101).await.unwrap();
    assert_eq!(before.amounts().available(), 9_000_000);
    assert_eq!(before.revision(), 1);
    let replay = Wallets::adjust(&db, add).await.unwrap();
    assert!(!replay.created);
    assert_eq!(replay.applied_delta_picos, 2_000_000);
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), before);
    assert!(!Wallets::audit(&db, 101, NOW + 2).await.unwrap().changed);

    // A genuine financial failure still rolls back the receipt, ledger and
    // wallet together, and does not poison the operation ID for a later retry.
    db.execute_batch(if pg {
        "CREATE FUNCTION phase3_wallet_ledger_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic financial failure'; END $$; CREATE TRIGGER phase3_wallet_ledger_fault BEFORE INSERT ON credit_transaction FOR EACH ROW EXECUTE FUNCTION phase3_wallet_ledger_fault();"
    } else {
        "CREATE TRIGGER phase3_wallet_ledger_fault BEFORE INSERT ON credit_transaction BEGIN SELECT RAISE(ABORT,'synthetic financial failure'); END;"
    }).await.unwrap();
    let set = input(101, 31, Op::SetTo, 1);
    assert!(Wallets::adjust(&db, set.clone()).await.is_err());
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), before);
    assert!(!Wallets::audit(&db, 101, NOW + 2).await.unwrap().changed);
    db.execute_batch(if pg {
        "DROP TRIGGER phase3_wallet_ledger_fault ON credit_transaction; DROP FUNCTION phase3_wallet_ledger_fault();"
    } else {"DROP TRIGGER phase3_wallet_ledger_fault;"}).await.unwrap();
    let saved = Wallets::adjust(&db, set.clone()).await.unwrap();
    assert!(saved.created);
    assert_eq!(saved.applied_delta_picos, -8_000_000);
    let replay = Wallets::adjust(&db, set).await.unwrap();
    assert!(!replay.created);
    assert_eq!(replay.applied_delta_picos, -8_000_000);
    let no_delta = Wallets::adjust(&db, input(101, 32, Op::SetTo, 1))
        .await
        .unwrap();
    assert!(no_delta.created);
    assert_eq!(no_delta.applied_delta_picos, 0);
    assert_eq!(Wallets::get(&db, 101).await.unwrap().revision(), 2);
    assert!(!Wallets::audit(&db, 101, NOW + 2).await.unwrap().changed);
    db.runtime().close_and_drain().await;
}
async fn boundaries(db: TestDatabase) {
    seed(&db, 101, 0).await;
    db.execute_batch(format!(
        "UPDATE credit_account SET available_amount_picos={} WHERE user_id=101",
        i64::MAX - 1_000_000
    ))
    .await
    .unwrap();
    Wallets::adjust(&db, input(101, 40, Op::Add, 1))
        .await
        .unwrap();
    let max = Wallets::get(&db, 101).await.unwrap();
    assert_eq!(max.amounts().available(), i64::MAX);
    assert!(matches!(
        Wallets::adjust(&db, input(101, 41, Op::Add, 1)).await,
        Err(Error::Domain(CreditErrorV2::Overflow))
    ));
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), max);
    db.execute_batch(format!(
        "UPDATE credit_account SET available_amount_picos={} WHERE user_id=101",
        i64::MIN
    ))
    .await
    .unwrap();
    for op in [Op::Deduct, Op::SetTo] {
        assert!(matches!(
            Wallets::adjust(&db, input(101, 42, op, if op == Op::SetTo { 0 } else { 1 })).await,
            Err(Error::Domain(CreditErrorV2::Overflow))
        ));
    }
    db.execute_batch(format!(
        "UPDATE credit_account SET available_amount_picos=0,revision={} WHERE user_id=101",
        i64::MAX
    ))
    .await
    .unwrap();
    let before = Wallets::get(&db, 101).await.unwrap();
    assert_eq!(
        Wallets::adjust(&db, input(101, 43, Op::SetTo, 0))
            .await
            .unwrap()
            .receipt
            .balance_revision(),
        i64::MAX
    );
    assert!(matches!(
        Wallets::adjust(&db, input(101, 44, Op::Add, 1)).await,
        Err(Error::Domain(CreditErrorV2::Overflow))
    ));
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), before);
    for bad in [
        Input {
            reason: String::new(),
            ..input(101, 50, Op::Add, 1)
        },
        Input {
            reason: "中".repeat(501),
            ..input(101, 50, Op::Add, 1)
        },
        input(101, 50, Op::Add, 0),
        input(101, 50, Op::Deduct, 0),
    ] {
        assert!(Wallets::adjust(&db, bad).await.is_err());
    }
    seed(&db, 102, i64::MAX).await;
    db.execute_batch(format!("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES(500,102,'OPENING_GRANT',1,{NOW})")).await.unwrap();
    let overflow_before = Wallets::get(&db, 102).await.unwrap();
    assert!(matches!(
        Wallets::rebuild(&db, 102, NOW + 2).await,
        Err(Error::Domain(CreditErrorV2::Overflow))
    ));
    assert_eq!(Wallets::get(&db, 102).await.unwrap(), overflow_before);
    db.runtime().close_and_drain().await;
}
async fn missing_ledger(db: TestDatabase) {
    seed(&db, 101, 0).await;
    db.execute_batch(format!("INSERT INTO credit_adjustment_receipt VALUES('00000000-0000-0000-0000-000000000060',101,'ADD',1000000,1000000,0,'调整说明',{})",NOW+1)).await.unwrap();
    assert!(matches!(
        Wallets::adjust(&db, input(101, 0x60, Op::Add, 1)).await,
        Err(Error::Domain(CreditErrorV2::Integrity(_)))
    ));
    let before = Wallets::get(&db, 101).await.unwrap();
    assert!(matches!(
        Wallets::rebuild(&db, 101, NOW + 2).await,
        Err(Error::Domain(CreditErrorV2::Integrity(_)))
    ));
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), before);
    db.runtime().close_and_drain().await;
}
async fn rebuild_pages_and_race(db: TestDatabase) {
    seed(&db, 101, 0).await;
    let sql=(0..270).map(|n|format!("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES({},101,'OPENING_GRANT',1000000,{NOW});",n+10000)).collect::<String>();
    db.execute_transactional_fixture_batch(sql).await.unwrap();
    db.execute_batch("UPDATE credit_account SET available_amount_picos=-1,consumed_amount_picos=17,unknown_exposure_count=9,revision=1000 WHERE user_id=101").await.unwrap();
    let audit = Wallets::audit(&db, 101, NOW + 1).await.unwrap();
    assert!(audit.changed);
    assert_eq!(audit.transaction_count, 270);
    assert_eq!(Wallets::get(&db, 101).await.unwrap().revision(), 1000);
    let fixed = Wallets::rebuild(&db, 101, NOW + 1).await.unwrap();
    assert_eq!(fixed.authoritative.revision(), 1001);
    assert_eq!(fixed.authoritative.amounts().available(), 270_000_000);
    assert_eq!(fixed.authoritative.amounts().consumed(), 0);
    assert_eq!(fixed.authoritative.amounts().unknown_exposure_count(), 0);
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), fixed.authoritative);
    assert!(!Wallets::rebuild(&db, 101, NOW + 2).await.unwrap().changed);
    db.execute_batch("UPDATE credit_account SET available_amount_picos=0 WHERE user_id=101")
        .await
        .unwrap();
    let db = Arc::new(db);
    let barrier = Arc::new(Barrier::new(3));
    let a = {
        let db = db.clone();
        let barrier = barrier.clone();
        tokio::spawn(async move {
            barrier.wait().await;
            Wallets::adjust(
                &db,
                Input {
                    created_at: NOW + 3,
                    ..input(101, 70, Op::Add, 1)
                },
            )
            .await
        })
    };
    let b = {
        let db = db.clone();
        let barrier = barrier.clone();
        tokio::spawn(async move {
            barrier.wait().await;
            Wallets::rebuild(&db, 101, NOW + 3).await
        })
    };
    barrier.wait().await;
    a.await.unwrap().unwrap();
    b.await.unwrap().unwrap();
    assert_eq!(
        Wallets::get(&db, 101).await.unwrap().amounts().available(),
        271_000_000
    );
    assert_eq!(Wallets::get(&db, 101).await.unwrap().revision(), 1003);
    db.runtime().close_and_drain().await;
}

macro_rules! both {
    ($sqlite:ident,$postgres:ident,$scenario:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            $scenario(
                TestDatabase::new_sqlite_default(concat!(stringify!($sqlite), ".sqlite")).await,
            )
            .await;
        }
        #[tokio::test]
        #[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
        async fn $postgres() {
            $scenario(fresh_pg().await).await;
        }
    };
}

async fn key(db: &TestDatabase) {
    db.execute_batch(format!("INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(201,101,'wallet-requests',TRUE,0,{NOW},{NOW}); INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(202,201,'{}','test-key',{NOW});", "a".repeat(64))).await.unwrap();
}
async fn request(db: &TestDatabase, id: i64, status: &str, amount: i64, debit: bool) {
    let flags = if status == "NOT_REQUIRED" { 0 } else { 2 } | if amount > 0 { 4 } else { 0 };
    let mut sql = format!(
        "INSERT INTO request_record(record_id,request_id,user_id,api_key_id,api_key_credential_id,operation,downstream_protocol,status,visibility,upstream_outcome,actual_response_mode,received_at,persisted_at,total_duration_ms,request_source,upstream_request_sent_after_ms) VALUES({id},'00000000-0000-0000-0000-{id:012}',101,201,202,'CONVERSATION','OPENAI','ERROR','not_visible','FAILED','NON_STREAMING',{NOW},{},{NOW}-{NOW},'STANDARD',0); INSERT INTO request_record_data(request_record_id,record_format_version,wallet_currency_code,primary_wallet_amount_picos,primary_pricing_status,primary_cost_status,primary_wallet_settlement_status,accounting_flags,pricing_flags,detail_json,billing_json,request_transform_status,response_transform_status,diagnostic_json) VALUES({id},24,'USD',{amount},'UNRATED','UNRATED','{status}',{flags},0,'{{}}','{{}}','UNKNOWN','UNKNOWN',NULL);",
        NOW + 1
    );
    if debit {
        sql += &format!(
            "INSERT INTO credit_transaction(id,user_id,kind,amount_picos,request_record_id,created_at) VALUES({},101,'COST_DEBIT',-{amount},{id},{});",
            id + 1000,
            NOW + 1
        );
    }
    db.execute_transactional_fixture_batch(sql).await.unwrap();
}
async fn sources_and_request_summaries(db: TestDatabase) {
    seed(&db, 101, 10_000_000).await;
    seed(&db, 102, 0).await;
    key(&db).await;
    db.execute_transactional_fixture_batch(format!("INSERT INTO credit_replenishment_plan VALUES(101,301,0,FALSE,NULL,NULL,{NOW},{NOW}); INSERT INTO credit_replenishment_plan_version VALUES(301,101,'FIXED_GRANT',5000000,NULL,'DAILY','UTC',{NOW}); INSERT INTO credit_replenishment_cycle VALUES(302,101,301,'DAILY:2030-03-17',10000000,'SCHEDULED',{}); INSERT INTO credit_transaction(id,user_id,kind,amount_picos,replenishment_cycle_id,created_at) VALUES(303,101,'PERIODIC_GRANT',5000000,302,{});",NOW+1,NOW+1)).await.unwrap();
    request(&db, 401, "SETTLED", 4_000_000, true).await;
    request(&db, 402, "PARTIALLY_SETTLED", 3_000_000, true).await;
    request(&db, 403, "UNSETTLED", 0, false).await;
    request(&db, 404, "NOT_REQUIRED", 0, false).await;
    let first = Wallets::rebuild(&db, 101, NOW + 2).await.unwrap();
    assert_eq!(first.authoritative.amounts().available(), 8_000_000);
    assert_eq!(first.authoritative.amounts().consumed(), 7_000_000);
    assert_eq!(first.authoritative.amounts().unknown_exposure_count(), 2);
    assert_eq!(first.request_count, 4);
    assert_eq!(first.transaction_count, 4);
    for (id, op, amount) in [(80, Op::Add, 2), (81, Op::Deduct, 12), (82, Op::SetTo, 20)] {
        Wallets::adjust(
            &db,
            Input {
                created_at: NOW + 3,
                ..input(101, id, op, amount)
            },
        )
        .await
        .unwrap();
    }
    let latest = Wallets::audit(&db, 101, NOW + 4).await.unwrap();
    assert!(!latest.changed);
    assert_eq!(latest.transaction_count, 7);
    assert_eq!(latest.authoritative.amounts().available(), 20_000_000);
    assert_eq!(latest.authoritative.amounts().consumed(), 7_000_000);
    assert_eq!(latest.authoritative.amounts().unknown_exposure_count(), 2);
    // Each non-null source is unique; kind, source and User must agree.
    for sql in [
        format!(
            "INSERT INTO credit_transaction(id,user_id,kind,amount_picos,request_record_id,created_at) VALUES(501,102,'COST_DEBIT',-4000000,401,{NOW})"
        ),
        format!(
            "INSERT INTO credit_transaction(id,user_id,kind,amount_picos,replenishment_cycle_id,created_at) VALUES(501,102,'PERIODIC_GRANT',1,302,{NOW})"
        ),
        format!(
            "INSERT INTO credit_transaction(id,user_id,kind,amount_picos,adjustment_operation_id,created_at) VALUES(501,102,'MANUAL_ADD',2000000,'00000000-0000-0000-0000-000000000050',{NOW})"
        ),
        format!(
            "INSERT INTO credit_transaction(id,user_id,kind,amount_picos,request_record_id,created_at) VALUES(501,101,'COST_DEBIT',-1,401,{NOW})"
        ),
        format!(
            "INSERT INTO credit_transaction(id,user_id,kind,amount_picos,replenishment_cycle_id,created_at) VALUES(501,101,'PERIODIC_GRANT',1,302,{NOW})"
        ),
        format!(
            "INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES(501,101,'MANUAL_SET',1,{NOW})"
        ),
        format!(
            "INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES(501,101,'OPENING_GRANT',0,{NOW})"
        ),
    ] {
        assert!(db.execute_batch(sql).await.is_err());
    }
    assert!(!Wallets::audit(&db, 101, NOW + 4).await.unwrap().changed);
    db.runtime().close_and_drain().await;
}
async fn missing_request_debit(db: TestDatabase) {
    seed(&db, 101, 10_000_000).await;
    key(&db).await;
    request(&db, 401, "PARTIALLY_SETTLED", 4_000_000, false).await;
    let before = Wallets::get(&db, 101).await.unwrap();
    assert!(matches!(
        Wallets::rebuild(&db, 101, NOW + 2).await,
        Err(Error::Domain(CreditErrorV2::Integrity(_)))
    ));
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), before);
    db.runtime().close_and_drain().await;
}
both!(
    sqlite_sources_and_request_summaries,
    postgres17_sources_and_request_summaries,
    sources_and_request_summaries
);
both!(
    sqlite_missing_request_debit,
    postgres17_missing_request_debit,
    missing_request_debit
);
both!(
    sqlite_retry_history_and_zero,
    postgres17_retry_history_and_zero,
    retry_history_and_zero
);
both!(sqlite_concurrency, postgres17_concurrency, concurrency);
both!(
    sqlite_log_failure_is_independent_and_financial_failure_rolls_back,
    postgres17_log_failure_is_independent_and_financial_failure_rolls_back,
    audit_atomicity
);
both!(sqlite_boundaries, postgres17_boundaries, boundaries);
both!(
    sqlite_missing_ledger,
    postgres17_missing_ledger,
    missing_ledger
);
both!(
    sqlite_rebuild_pages_and_race,
    postgres17_rebuild_pages_and_race,
    rebuild_pages_and_race
);

async fn wallet_pk_pages(db: TestDatabase) {
    let ids = (1_i64..=501).chain(std::iter::once(i64::MAX));
    let mut sql = String::new();
    for id in ids {
        sql.push_str(&format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({id},'page-{id}','Page',TRUE,0,{NOW},{NOW},'user',NULL,'00000000-0000-4000-8000-000000000001',0); INSERT INTO credit_account VALUES({id},'USD',0,0,0,0,{NOW});"));
    }
    db.execute_transactional_fixture_batch(sql).await.unwrap();
    let first = Wallets::list_after(&db, None, 500).await.unwrap();
    assert_eq!(first.len(), 500);
    assert_eq!(first.first().unwrap().user_id(), 1);
    assert_eq!(first.last().unwrap().user_id(), 500);
    let second = Wallets::list_after(&db, Some(500), 500).await.unwrap();
    assert_eq!(
        second
            .iter()
            .map(|wallet| wallet.user_id())
            .collect::<Vec<_>>(),
        vec![501, i64::MAX]
    );
    assert!(
        Wallets::list_after(&db, Some(i64::MAX), 500)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(Wallets::list_after(&db, None, 0).await.is_err());
    assert!(Wallets::list_after(&db, None, 501).await.is_err());
    assert!(Wallets::list_after(&db, Some(-1), 1).await.is_err());
    if db.backend() == cyder_database::runtime::DatabaseBackendKind::Sqlite {
        let plan=db.sqlite_query_plan("SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at FROM credit_account WHERE user_id>500 ORDER BY user_id LIMIT 500");
        assert!(
            plan.iter()
                .any(|line| line.contains("SEARCH") && line.contains("PRIMARY KEY")),
            "{plan:?}"
        );
        assert!(
            !plan.iter().any(|line| line.contains("TEMP B-TREE")),
            "{plan:?}"
        );
    }
    db.runtime().close_and_drain().await;
}
both!(
    sqlite_wallet_pk_pages,
    postgres17_wallet_pk_pages,
    wallet_pk_pages
);
