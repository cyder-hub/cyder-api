use cyder_database::{
    TestDatabase,
    user_auth::{
        BootstrapAdminInput, CreateAuthenticatedUserInput as Input, CreateFailurePoint,
        NewUserSession, UserAuthRepository as Users,
    },
};
use cyder_domain::{
    credit::{AccountCurrency, MAX_MANAGER_AMOUNT_MICROS, ManagerAmountMicros},
    user::UserRole,
};
use diesel::{Connection, QueryableByName, RunQueryDsl, sql_types::BigInt};
use std::sync::Arc;
use tokio::sync::Barrier;
const NOW: i64 = 1_900_000_000_000;
const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$bmF0aXZlLXRlc3Qtc2FsdA$ETyl98CcwkAYt4F1haz4yUN5NUBFwgb56FGx4dpdKmQ";
fn input(username: &str, currency: AccountCurrency, micros: i64) -> Input {
    Input {
        username: username.into(),
        nickname: "Native User".into(),
        currency,
        opening_balance: ManagerAmountMicros::try_new(micros).unwrap(),
        password_verifier: VERIFIER.into(),
        credential_epoch: uuid::Uuid::new_v4().to_string(),
        now_ms: NOW,
    }
}

fn number(db: &TestDatabase, sql: &str) -> i64 {
    #[derive(QueryableByName)]
    struct Number {
        #[diesel(sql_type=BigInt)]
        value: i64,
    }
    match db.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => {
            diesel::sql_query(sql)
                .get_result::<Number>(
                    &mut diesel::SqliteConnection::establish(db.database_url()).unwrap(),
                )
                .unwrap()
                .value
        }
        cyder_database::runtime::DatabaseBackendKind::Postgres => {
            diesel::sql_query(sql)
                .get_result::<Number>(
                    &mut diesel::PgConnection::establish(db.database_url()).unwrap(),
                )
                .unwrap()
                .value
        }
    }
}

async fn native_create_currency_and_no_implicit_plan(db: TestDatabase) {
    for (name, currency, micros) in [
        ("usd_zero", AccountCurrency::Usd, 0),
        ("cny_opening", AccountCurrency::Cny, 17),
        ("usd_max", AccountCurrency::Usd, MAX_MANAGER_AMOUNT_MICROS),
    ] {
        let created = Users::create_user(&db, input(name, currency, micros))
            .await
            .unwrap();
        let wallet = cyder_database::user::UserRepository::get(&db, created.user_id)
            .await
            .unwrap()
            .wallet;
        assert_eq!(wallet.user_id(), created.user_id);
        assert_eq!(wallet.currency(), currency);
        assert_eq!(wallet.amounts().available(), micros * 1_000_000);
        assert_eq!(wallet.amounts().consumed(), 0);
        assert_eq!(wallet.revision(), i64::from(micros > 0));
        assert_eq!(wallet.updated_at(), NOW);
        assert_eq!(
            number(
                &db,
                &format!(
                    "SELECT COUNT(*) AS value FROM credit_replenishment_plan WHERE user_id={}",
                    created.user_id
                )
            ),
            0
        );
        let credential = Users::load(&db, created.user_id).await.unwrap();
        assert!(credential.can_authenticate());
        assert_eq!(credential.role(), UserRole::User);
        assert_eq!(credential.credential_revision(), 1);
        assert_eq!(
            number(
                &db,
                &format!(
                    "SELECT COUNT(*) AS value FROM credit_transaction WHERE user_id={}",
                    created.user_id
                )
            ),
            i64::from(micros > 0)
        );
    }
    assert_eq!(
        number(
            &db,
            "SELECT COUNT(*) AS value FROM credit_replenishment_plan"
        ),
        0
    );
    assert_eq!(
        number(&db, "SELECT COUNT(*) AS value FROM credit_transaction"),
        2
    );
    db.runtime().close_and_drain().await;
}
async fn all_create_boundaries_rollback(db: TestDatabase) {
    let group = cyder_database::user_group::UserGroupRepository::create(
        &db,
        cyder_database::user_group::GroupDraft {
            name: "rollback default".into(),
            description: None,
            default_action: cyder_domain::user_group::GroupAction::Deny,
            is_enabled: true,
            rules: vec![],
        },
        NOW,
    )
    .await
    .unwrap();
    cyder_database::user_group::UserGroupRepository::set_default(&db, 0, Some(group.state.id), NOW)
        .await
        .unwrap();

    for (index, point) in [
        CreateFailurePoint::AfterUser,
        CreateFailurePoint::AfterWallet,
        CreateFailurePoint::AfterLedger,
        CreateFailurePoint::AfterDefaultMembership,
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("rollback_{index}");
        assert!(
            Users::create_user_with_failure(&db, input(&name, AccountCurrency::Usd, 23), point)
                .await
                .is_err()
        );
        for table in [
            "users",
            "user_admission_policy",
            "credit_account",
            "credit_transaction",
            "credit_replenishment_plan",
        ] {
            assert_eq!(
                number(&db, &format!("SELECT COUNT(*) AS value FROM {table}")),
                0,
                "{table} leaked at {point:?}"
            );
        }
    }
    let first = Users::create_user(&db, input("unique", AccountCurrency::Cny, 1))
        .await
        .unwrap();
    assert!(
        Users::create_user(&db, input("unique", AccountCurrency::Usd, 2))
            .await
            .is_err()
    );
    assert_eq!(
        number(&db, "SELECT COUNT(*) AS value FROM credit_account"),
        1
    );
    assert_eq!(
        cyder_database::user::UserRepository::get(&db, first.user_id)
            .await
            .unwrap()
            .wallet
            .currency(),
        AccountCurrency::Cny
    );
    db.runtime().close_and_drain().await;
}
async fn insert_fault(db: &TestDatabase, table: &str, enabled: bool) {
    assert!(matches!(table, "operation_audit" | "credit_transaction"));
    let name = format!("fail_{table}");
    let sql = match (db.backend(), enabled) {
        (cyder_database::runtime::DatabaseBackendKind::Sqlite, true) => format!(
            "CREATE TRIGGER {name} BEFORE INSERT ON {table} BEGIN SELECT RAISE(ABORT, 'synthetic insert failure'); END;"
        ),
        (cyder_database::runtime::DatabaseBackendKind::Sqlite, false) => {
            format!("DROP TRIGGER {name};")
        }
        (cyder_database::runtime::DatabaseBackendKind::Postgres, true) => format!(
            "CREATE FUNCTION {name}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic insert failure'; END $$; CREATE TRIGGER {name} BEFORE INSERT ON {table} FOR EACH ROW EXECUTE FUNCTION {name}();"
        ),
        (cyder_database::runtime::DatabaseBackendKind::Postgres, false) => {
            format!("DROP TRIGGER {name} ON {table}; DROP FUNCTION {name}();")
        }
    };
    db.execute_batch(sql).await.unwrap();
}
async fn create_ignores_log_failure_and_preserves_financial_atomicity(db: TestDatabase) {
    insert_fault(&db, "operation_audit", true).await;
    let first = Users::create_user(&db, input("independent_one", AccountCurrency::Usd, 13))
        .await
        .unwrap();
    assert_eq!(
        cyder_database::user::UserRepository::get(&db, first.user_id)
            .await
            .unwrap()
            .wallet
            .amounts()
            .available(),
        13_000_000
    );
    insert_fault(&db, "credit_transaction", true).await;
    assert!(
        Users::create_user(&db, input("rollback_two", AccountCurrency::Usd, 17))
            .await
            .is_err()
    );
    for table in [
        "users",
        "user_admission_policy",
        "credit_account",
        "credit_transaction",
    ] {
        assert_eq!(
            number(&db, &format!("SELECT COUNT(*) AS value FROM {table}")),
            1,
            "{table} must roll back on a real ledger failure"
        );
    }
    assert_eq!(
        cyder_database::user::UserRepository::get(&db, first.user_id)
            .await
            .unwrap()
            .wallet
            .amounts()
            .available(),
        13_000_000
    );
    insert_fault(&db, "credit_transaction", false).await;
    let second = Users::create_user(&db, input("rollback_two", AccountCurrency::Usd, 17))
        .await
        .unwrap();
    assert_eq!(
        cyder_database::user::UserRepository::get(&db, second.user_id)
            .await
            .unwrap()
            .wallet
            .amounts()
            .available(),
        17_000_000
    );
    assert_eq!(number(&db, "SELECT COUNT(*) AS value FROM users"), 2);
    assert_eq!(
        number(&db, "SELECT COUNT(*) AS value FROM credit_transaction"),
        2
    );
    assert_eq!(
        number(&db, "SELECT COUNT(*) AS value FROM operation_audit"),
        0
    );
    db.runtime().close_and_drain().await;
}
fn bootstrap() -> BootstrapAdminInput {
    BootstrapAdminInput {
        nickname: "Admin".into(),
        currency: AccountCurrency::Cny,
        password_verifier: VERIFIER.into(),
        credential_epoch: uuid::Uuid::new_v4().to_string(),
        now_ms: NOW,
        session: NewUserSession {
            refresh_jti: uuid::Uuid::new_v4().to_string(),
            signing_key_id: "synthetic-signing".into(),
            idle_expires_at: NOW + 10000,
            absolute_expires_at: NOW + 20000,
        },
    }
}
async fn bootstrap_is_unique_and_atomic(db: TestDatabase) {
    let gate = Arc::new(Barrier::new(3));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let db = db.clone();
        let gate = gate.clone();
        handles.push(tokio::spawn(async move {
            gate.wait().await;
            Users::bootstrap_admin(&db, bootstrap()).await
        }));
    }
    gate.wait().await;
    let mut success = Vec::new();
    let mut failure = 0;
    for handle in handles {
        match handle.await.unwrap() {
            Ok(admin) => success.push(admin),
            Err(cyder_database::user_auth::UserAuthRepositoryError::AlreadyInitialized) => {
                failure += 1
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!((success.len(), failure), (1, 1));
    let admin = success[0];
    let wallet = cyder_database::user::UserRepository::get(&db, admin.user_id)
        .await
        .unwrap()
        .wallet;
    assert_eq!(wallet.currency(), AccountCurrency::Cny);
    assert_eq!(wallet.revision(), 0);
    assert_eq!(wallet.amounts().available(), 0);
    assert_eq!(
        number(&db, "SELECT COUNT(*) AS value FROM user_auth_session"),
        1
    );
    assert_eq!(
        number(&db, "SELECT COUNT(*) AS value FROM credit_account"),
        1
    );
    assert_eq!(
        number(&db, "SELECT COUNT(*) AS value FROM credit_transaction"),
        0
    );
    assert_eq!(
        number(
            &db,
            "SELECT COUNT(*) AS value FROM credit_replenishment_plan"
        ),
        0
    );
    db.runtime().close_and_drain().await;
}
macro_rules! both {
    ($sqlite:ident,$postgres:ident,$case:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let mut resource = crate::bootstrap::Fixture::new(false);
            $case(resource.repository().await).await;
        }
        #[tokio::test]
        #[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
        async fn $postgres() {
            let mut resource = crate::bootstrap::Fixture::new(true);
            $case(resource.repository().await).await;
        }
    };
}
both!(
    sqlite_native_create,
    postgres_native_create,
    native_create_currency_and_no_implicit_plan
);
both!(
    sqlite_create_rollback,
    postgres_create_rollback,
    all_create_boundaries_rollback
);
both!(
    sqlite_create_log_failure_financial_atomicity,
    postgres_create_log_failure_financial_atomicity,
    create_ignores_log_failure_and_preserves_financial_atomicity
);
both!(
    sqlite_bootstrap_unique,
    postgres_bootstrap_unique,
    bootstrap_is_unique_and_atomic
);

async fn native_joined_reads_search_and_keyset(db: TestDatabase) {
    use cyder_database::user::{UserRepository as Reads, UserSearch};
    let a = Users::create_user(&db, input("read_alpha", AccountCurrency::Usd, 13))
        .await
        .unwrap();
    let mut b_input = input("read_beta", AccountCurrency::Cny, 0);
    b_input.nickname = "Needle_%!".into();
    let b = Users::create_user(&db, b_input).await.unwrap();
    db.execute_batch(format!("INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(201,{},'search-key',TRUE,0,{NOW},{NOW}); INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(202,201,'{}','visible-mask_42',{NOW});",b.user_id,"a".repeat(64))).await.unwrap();
    let read = Reads::get(&db, a.user_id).await.unwrap();
    assert_eq!(read.user.id(), read.wallet.user_id());
    assert_eq!(read.wallet.amounts().available(), 13_000_000);
    assert_eq!(read.wallet.currency(), AccountCurrency::Usd);
    assert_eq!(read.credential_revision, 1);
    assert_eq!(read.admission_policy.revision(), 1);
    let page = Reads::search(
        &db,
        UserSearch {
            limit: 1,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.users.len(), 1);
    assert_eq!(page.users[0].user.state().username, "read_alpha");
    let page = Reads::search(
        &db,
        UserSearch {
            limit: 1,
            offset: 1,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(page.users[0].user.id(), b.user_id);
    assert_eq!(page.users[0].wallet.currency(), AccountCurrency::Cny);
    let escaped = Reads::search(
        &db,
        UserSearch {
            name: Some("_%!".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(escaped.total, 1);
    assert_eq!(escaped.users[0].user.id(), b.user_id);
    let mask = Reads::search(
        &db,
        UserSearch {
            key_mask: Some("mask_42".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(mask.total, 1);
    assert_eq!(mask.users[0].user.id(), b.user_id);
    let first = Reads::list_after(&db, None, 1).await.unwrap();
    let second = Reads::list_after(&db, Some(first[0].user.id()), 1)
        .await
        .unwrap();
    assert_eq!(first.len() + second.len(), 2);
    assert_ne!(first[0].user.id(), second[0].user.id());
    assert!(
        Reads::list_after(&db, Some(second[0].user.id()), 1)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(Reads::list_after(&db, None, 501).await.is_err());
    assert!(
        Reads::search(
            &db,
            UserSearch {
                limit: 0,
                ..Default::default()
            }
        )
        .await
        .is_err()
    );
    db.runtime().close_and_drain().await;
}
async fn native_core_creation_and_negative_read(db: TestDatabase) {
    use cyder_database::{credit_account::WalletAdjustmentInput, user::UserRepository as Reads};
    let user = Users::create_user(&db, input("core_native", AccountCurrency::Cny, 1))
        .await
        .unwrap();
    let created = Reads::get(&db, user.user_id).await.unwrap();
    assert_eq!(created.credential_revision, 1);
    assert_eq!(created.wallet.revision(), 1);
    assert_eq!(
        number(
            &db,
            &format!(
                "SELECT COUNT(*) AS value FROM credit_replenishment_plan WHERE user_id={}",
                created.user.id()
            )
        ),
        0
    );
    cyder_database::credit_account::WalletRepository::adjust(
        &db,
        WalletAdjustmentInput {
            user_id: created.user.id(),
            operation_id: uuid::Uuid::new_v4(),
            operation: cyder_domain::credit::CreditAdjustmentOperation::Deduct,
            amount: ManagerAmountMicros::try_new(2).unwrap(),
            reason: "negative-read".into(),
            created_at: NOW + 1,
        },
    )
    .await
    .unwrap();
    let read = Reads::get(&db, created.user.id()).await.unwrap();
    assert_eq!(read.wallet.amounts().available(), -1_000_000);
    assert_eq!(read.wallet.amounts().consumed(), 0);
    assert_eq!(read.wallet.revision(), 2);
    assert_eq!(read.wallet.currency(), AccountCurrency::Cny);
    assert_eq!(
        number(&db, "SELECT COUNT(*) AS value FROM credit_transaction"),
        2
    );
    db.runtime().close_and_drain().await;
}
async fn native_role_and_disable_preserve_wallet_owner(db: TestDatabase) {
    use cyder_database::{
        user::{UserRepository, UserRepository as Reads},
        user_auth::UserSecurityMutationInput,
    };
    use cyder_domain::user::{ExpectedUserRevisions, UserUpdateDraft};
    let created = Users::create_user(&db, input("role_owner", AccountCurrency::Cny, 19))
        .await
        .unwrap();
    let before = Reads::get(&db, created.user_id).await.unwrap();
    Users::change_user_role(
        &db,
        UserSecurityMutationInput {
            user_id: created.user_id,
            expected: ExpectedUserRevisions {
                revision: 0,
                credential_revision: 1,
            },
            new_epoch: uuid::Uuid::new_v4().to_string(),
            now_ms: NOW + 1,
        },
        UserRole::Manager,
    )
    .await
    .unwrap();
    let manager = Reads::get(&db, created.user_id).await.unwrap();
    assert_eq!(manager.user.role(), UserRole::Manager);
    assert_eq!(manager.wallet, before.wallet);
    assert_eq!(manager.credential_revision, 2);
    UserRepository::update(
        &db,
        created.user_id,
        1,
        NOW + 2,
        UserUpdateDraft {
            nickname: "Native User".into(),
            is_enabled: false,
            expected_policy_revision: 1,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
        },
    )
    .await
    .unwrap();
    let disabled = Reads::get(&db, created.user_id).await.unwrap();
    assert!(!disabled.user.is_enabled());
    assert_eq!(disabled.wallet, before.wallet);
    assert_eq!(disabled.user.id(), created.user_id);
    assert_eq!(
        number(
            &db,
            &format!(
                "SELECT COUNT(*) AS value FROM credit_replenishment_plan WHERE user_id={}",
                created.user_id
            )
        ),
        0
    );
    db.runtime().close_and_drain().await;
}
async fn native_reads_reject_missing_financial_owner_state(db: TestDatabase) {
    use cyder_database::user::{UserRepository as Reads, UserRepositoryError};
    let created = Users::create_user(&db, input("orphan_wallet", AccountCurrency::Usd, 0))
        .await
        .unwrap();
    db.execute_batch(format!(
        "DELETE FROM credit_account WHERE user_id={}",
        created.user_id
    ))
    .await
    .unwrap();
    assert!(matches!(
        Reads::get(&db, created.user_id).await,
        Err(UserRepositoryError::Inconsistent)
    ));
    let other = Users::create_user(&db, input("orphan_policy", AccountCurrency::Usd, 0))
        .await
        .unwrap();
    db.execute_batch(format!(
        "DELETE FROM user_admission_policy WHERE user_id={}",
        other.user_id
    ))
    .await
    .unwrap();
    assert!(matches!(
        Reads::get(&db, other.user_id).await,
        Err(UserRepositoryError::Inconsistent)
    ));
    assert!(Reads::get(&db, 0).await.is_err());
    assert!(matches!(
        Reads::get(&db, 42).await,
        Err(UserRepositoryError::NotFound(42))
    ));
    db.runtime().close_and_drain().await;
}
both!(
    sqlite_joined_reads,
    postgres_joined_reads,
    native_joined_reads_search_and_keyset
);
both!(
    sqlite_core_negative,
    postgres_core_negative,
    native_core_creation_and_negative_read
);
both!(
    sqlite_role_disable_owner,
    postgres_role_disable_owner,
    native_role_and_disable_preserve_wallet_owner
);
both!(
    sqlite_orphan_read_fails_closed,
    postgres_orphan_read_fails_closed,
    native_reads_reject_missing_financial_owner_state
);
