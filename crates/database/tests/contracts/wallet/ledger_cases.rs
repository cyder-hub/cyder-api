use cyder_database::{
    TestDatabase,
    credit_account::{
        WalletAdjustmentInput as Input, WalletRepository as Wallets, WalletRepositoryError as Error,
    },
};
use cyder_domain::credit::{
    AccountCurrency, CreditAdjustmentOperation as Op, ManagerAmountMicros, wallet::CreditError,
};
use std::sync::Arc;
use tokio::sync::Barrier;
use uuid::Uuid;
const NOW: i64 = 1_900_000_000_000;

async fn seed(db: &TestDatabase, user: i64, opening: i64) {
    seed_currency(db, user, opening, "USD").await;
}

async fn seed_currency(db: &TestDatabase, user: i64, opening: i64, currency: &str) {
    db.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({user},'wallet-{user}','Wallet',TRUE,0,{NOW},{NOW},'user','$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture','00000000-0000-4000-8000-000000000001',1); INSERT INTO credit_account VALUES({user},'{currency}',{opening},0,0,{NOW});")).await.unwrap();
    if opening > 0 {
        db.execute_batch(format!("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES({}, {user},'OPENING_GRANT',{opening},{NOW})",user+1000)).await.unwrap();
    }
}

pub(super) fn input(user_id: i64, id: u128, operation: Op, amount: i64) -> Input {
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
            Err(Error::Domain(CreditError::Conflict))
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
    assert_eq!(
        Wallets::get(&db, 101).await.unwrap().amounts().consumed(),
        0
    );
    assert_eq!(
        crate::support::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"
        )[0],
        "6"
    );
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
                Some(Error::Domain(CreditError::Conflict))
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
        "CREATE FUNCTION wallet_log_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic log failure'; END $$; CREATE TRIGGER wallet_log_fault BEFORE INSERT ON operation_audit FOR EACH ROW EXECUTE FUNCTION wallet_log_fault();"
    } else {
        "CREATE TRIGGER wallet_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic log failure'); END;"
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

    // A genuine financial failure still rolls back the receipt, ledger and
    // wallet together, and does not poison the operation ID for a later retry.
    db.execute_batch(if pg {
        "CREATE FUNCTION wallet_ledger_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic financial failure'; END $$; CREATE TRIGGER wallet_ledger_fault BEFORE INSERT ON credit_transaction FOR EACH ROW EXECUTE FUNCTION wallet_ledger_fault();"
    } else {
        "CREATE TRIGGER wallet_ledger_fault BEFORE INSERT ON credit_transaction BEGIN SELECT RAISE(ABORT,'synthetic financial failure'); END;"
    }).await.unwrap();
    let set = input(101, 31, Op::SetTo, 1);
    assert!(Wallets::adjust(&db, set.clone()).await.is_err());
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), before);
    db.execute_batch(if pg {
        "DROP TRIGGER wallet_ledger_fault ON credit_transaction; DROP FUNCTION wallet_ledger_fault();"
    } else {"DROP TRIGGER wallet_ledger_fault;"}).await.unwrap();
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
        Err(Error::Domain(CreditError::Overflow))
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
            Err(Error::Domain(CreditError::Overflow))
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
        Err(Error::Domain(CreditError::Overflow))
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
    db.runtime().close_and_drain().await;
}

async fn missing_ledger(db: TestDatabase) {
    seed(&db, 101, 0).await;
    db.execute_batch(format!("INSERT INTO credit_adjustment_receipt VALUES('00000000-0000-0000-0000-000000000060',101,'ADD',1000000,1000000,0,'调整说明',{})",NOW+1)).await.unwrap();
    assert!(matches!(
        Wallets::adjust(&db, input(101, 0x60, Op::Add, 1)).await,
        Err(Error::Domain(CreditError::Integrity(_)))
    ));
    assert_eq!(
        Wallets::get(&db, 101).await.unwrap().amounts().available(),
        0
    );
    assert_eq!(
        crate::support::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"
        )[0],
        "0"
    );
    db.runtime().close_and_drain().await;
}

async fn wallet_pk_pages(db: TestDatabase) {
    let ids = (1_i64..=501).chain(std::iter::once(i64::MAX));
    let mut sql = String::new();
    for id in ids {
        sql.push_str(&format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({id},'page-{id}','Page',TRUE,0,{NOW},{NOW},'user','$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture','00000000-0000-4000-8000-000000000001',1); INSERT INTO credit_account VALUES({id},'USD',0,0,0,{NOW});"));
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
        let plan=db.sqlite_query_plan("SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,revision,updated_at FROM credit_account WHERE user_id>500 ORDER BY user_id LIMIT 500");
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
    sqlite_retry_history_and_zero,
    postgres_retry_history_and_zero,
    retry_history_and_zero
);
both!(sqlite_concurrency, postgres_concurrency, concurrency);
both!(
    sqlite_audit_atomicity,
    postgres_audit_atomicity,
    audit_atomicity
);
both!(sqlite_boundaries, postgres_boundaries, boundaries);
both!(
    sqlite_missing_ledger,
    postgres_missing_ledger,
    missing_ledger
);
both!(
    sqlite_wallet_pk_pages,
    postgres_wallet_pk_pages,
    wallet_pk_pages
);
