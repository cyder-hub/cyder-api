use cyder_database::user::Source28UserRepository;
use cyder_database::{
    TestDatabase,
    user_admission_policy::{
        UserAdmissionPolicyRepository as Policy, UserAdmissionPolicyRepositoryError as Error,
    },
};
use cyder_domain::user::UserAdmissionPolicyDraft;

#[path = "fixtures/database_refactor_phase1/mod.rs"]
mod fixture;

const USER: i64 = 42;
const NOW: i64 = 1_800_000_000_000;

async fn initialize(db: &TestDatabase) {
    db.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({USER},'admission_fixture','Admission',TRUE,0,{NOW},{NOW},'user',NULL,'00000000-0000-4000-8000-000000000142',0); INSERT INTO user_admission_policy(user_id,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at) VALUES({USER},10,2,1,{NOW},{NOW});")).await.unwrap();
}

fn limits(rpm: Option<i32>, concurrency: Option<i32>) -> UserAdmissionPolicyDraft {
    UserAdmissionPolicyDraft {
        rate_limit_rpm: rpm,
        max_concurrent_requests: concurrency,
    }
}

async fn policy_cas_and_noop(db: TestDatabase) {
    initialize(&db).await;
    let runtime = db.runtime();
    let initial = Policy::get(&runtime, USER).await.unwrap();
    let (one, two) = tokio::join!(
        Policy::update(&runtime, USER, 1, NOW + 123, limits(Some(20), Some(2))),
        Policy::update(&runtime, USER, 1, NOW + 123, limits(Some(30), None)),
    );
    assert_eq!(usize::from(one.is_ok()) + usize::from(two.is_ok()), 1);
    assert!(matches!(
        one.as_ref().err().or(two.as_ref().err()),
        Some(Error::RevisionConflict)
    ));
    let current = Policy::get(&runtime, USER).await.unwrap();
    assert_eq!(current.revision(), 2);
    assert_eq!(current.state().created_at, initial.state().created_at);
    assert_eq!(current.state().updated_at, NOW + 123);
    let state = current.state();
    let unchanged = Policy::update(
        &runtime,
        USER,
        2,
        NOW + 456,
        limits(state.rate_limit_rpm, state.max_concurrent_requests),
    )
    .await
    .unwrap();
    assert_eq!(unchanged, current);
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(revision AS TEXT) AS value FROM users WHERE id=42"
        ),
        ["0"]
    );
    assert!(matches!(
        Policy::update(
            &runtime,
            USER,
            1,
            NOW + 456,
            limits(state.rate_limit_rpm, state.max_concurrent_requests)
        )
        .await,
        Err(Error::RevisionConflict)
    ));
    db.execute_batch("DELETE FROM user_admission_policy WHERE user_id=42")
        .await
        .unwrap();
    assert!(matches!(
        Policy::get(&runtime, USER).await,
        Err(Error::Inconsistent(USER))
    ));
    assert!(matches!(
        Policy::update(&runtime, USER, 2, NOW + 456, limits(None, None)).await,
        Err(Error::Inconsistent(USER))
    ));
    runtime.close_and_drain().await;
}

async fn policy_validation_and_overflow(db: TestDatabase) {
    initialize(&db).await;
    let runtime = db.runtime();
    let initial = Policy::get(&runtime, USER).await.unwrap();
    assert!(matches!(
        Policy::update(&runtime, USER, 1, NOW + 1, limits(Some(0), None)).await,
        Err(Error::Invalid(_))
    ));
    assert_eq!(Policy::get(&runtime, USER).await.unwrap(), initial);
    assert!(matches!(
        Policy::update(&runtime, USER, 1, NOW - 1, limits(None, None)).await,
        Err(Error::Invalid(_))
    ));
    db.execute_batch(format!(
        "UPDATE user_admission_policy SET revision={} WHERE user_id={USER}",
        i64::MAX
    ))
    .await
    .unwrap();
    assert!(matches!(
        Policy::update(&runtime, USER, i64::MAX, NOW + 1, limits(None, None)).await,
        Err(Error::Invalid(cyder_domain::user::UserError::Overflow))
    ));
    assert_eq!(
        Policy::get(&runtime, USER).await.unwrap().revision(),
        i64::MAX
    );
    runtime.close_and_drain().await;
}

async fn account_snapshot_requires_persisted_policy(db: TestDatabase) {
    use cyder_database::user::{CreateUserInput, UserRepository, UserRepositoryError};
    use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};
    let created = UserRepository::create_source28_with_account(
        &db.runtime(),
        CreateUserInput {
            username: "account_policy".into(),
            nickname: "Account policy".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at: NOW,
        },
    )
    .await
    .unwrap();
    let stored = UserRepository::get_retiring_source28(&db.runtime(), created.user.id())
        .await
        .unwrap();
    assert_eq!(stored, created);
    assert_eq!(
        stored.admission_policy,
        Policy::get(&db.runtime(), created.user.id()).await.unwrap()
    );
    assert_eq!(stored.admission_policy.revision(), 1);
    db.execute_batch(format!(
        "DELETE FROM user_admission_policy WHERE user_id={}",
        created.user.id()
    ))
    .await
    .unwrap();
    assert!(matches!(
        UserRepository::get_retiring_source28(&db.runtime(), created.user.id()).await,
        Err(UserRepositoryError::Inconsistent)
    ));
    db.runtime().close_and_drain().await;
}

async fn coordinated_updates_and_creation_rollback(db: TestDatabase) {
    use cyder_database::user::{CreateUserInput, UserRepository, UserRepositoryError};
    use cyder_domain::{
        credit::{AccountCurrency, ManagerAmountMicros},
        user::UserUpdateDraft,
    };
    let create = |name: &str| CreateUserInput {
        username: name.into(),
        nickname: name.into(),
        currency: AccountCurrency::Usd,
        opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
        created_at: NOW,
    };
    let runtime = db.runtime();
    let initial = UserRepository::create_source28_with_account(&runtime, create("coordinated"))
        .await
        .unwrap();
    let user = initial.user.id();
    let draft = |nickname: &str, expected_policy_revision, rpm| UserUpdateDraft {
        nickname: nickname.into(),
        is_enabled: true,
        rate_limit_rpm: rpm,
        max_concurrent_requests: None,
        expected_policy_revision,
    };
    let limits_changed = Source28UserRepository::update(
        &runtime,
        user,
        0,
        NOW + 1,
        draft("coordinated", 1, Some(2)),
    )
    .await
    .unwrap();
    assert_eq!(limits_changed.user, initial.user);
    assert!(limits_changed.changed);
    assert_eq!(limits_changed.admission_policy.revision(), 2);
    let (one, two) = tokio::join!(
        Source28UserRepository::update(&runtime, user, 0, NOW + 2, draft("One", 2, Some(5))),
        Source28UserRepository::update(&runtime, user, 0, NOW + 2, draft("Two", 2, Some(10))),
    );
    assert_eq!(usize::from(one.is_ok()) + usize::from(two.is_ok()), 1);
    let current = UserRepository::get_retiring_source28(&runtime, user)
        .await
        .unwrap();
    assert_eq!(current.user.revision(), 1);
    assert_eq!(current.admission_policy.revision(), 3);
    assert!(matches!(
        Source28UserRepository::update(
            &runtime,
            user,
            1,
            NOW + 3,
            draft("Must roll back", 2, None)
        )
        .await,
        Err(UserRepositoryError::Admission(Error::RevisionConflict))
    ));
    assert_eq!(
        UserRepository::get_retiring_source28(&runtime, user)
            .await
            .unwrap(),
        current
    );
    let noop = Source28UserRepository::update(
        &runtime,
        user,
        1,
        NOW + 4,
        draft(
            current.user.nickname(),
            3,
            current.admission_policy.governance().rate_limit_rpm(),
        ),
    )
    .await
    .unwrap();
    assert!(!noop.changed);
    assert_eq!(noop.admission_policy, current.admission_policy);
    let disabled = Source28UserRepository::update(
        &runtime,
        user,
        1,
        NOW + 5,
        UserUpdateDraft {
            is_enabled: false,
            ..draft(
                current.user.nickname(),
                3,
                current.admission_policy.governance().rate_limit_rpm(),
            )
        },
    )
    .await
    .unwrap();
    assert!(!disabled.user.is_enabled());
    assert_eq!(disabled.user.revision(), 2);
    assert_eq!(disabled.admission_policy, current.admission_policy);
    assert_eq!(
        UserRepository::get_retiring_source28(&runtime, user)
            .await
            .unwrap()
            .available_amount_picos,
        current.available_amount_picos
    );
    let counts = "SELECT CAST((SELECT COUNT(*) FROM users) AS TEXT)||':'||CAST((SELECT COUNT(*) FROM user_admission_policy) AS TEXT)||':'||CAST((SELECT COUNT(*) FROM credit_account) AS TEXT)||':'||CAST((SELECT COUNT(*) FROM credit_balance_projection) AS TEXT)||':'||CAST((SELECT COUNT(*) FROM user_group_member) AS TEXT) AS value";
    let before = fixture::rows(&db, counts);
    let abort = match db.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER phase1_creation_abort BEFORE INSERT ON credit_account WHEN EXISTS(SELECT 1 FROM users WHERE id=NEW.user_id AND username='rollback_policy') BEGIN SELECT RAISE(ABORT,'synthetic creation rollback'); END;"
        }
        cyder_database::runtime::DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION phase1_creation_abort_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF EXISTS(SELECT 1 FROM users WHERE id=NEW.user_id AND username='rollback_policy') THEN RAISE EXCEPTION 'synthetic creation rollback'; END IF; RETURN NEW; END $$; CREATE TRIGGER phase1_creation_abort BEFORE INSERT ON credit_account FOR EACH ROW EXECUTE FUNCTION phase1_creation_abort_fn();"
        }
    };
    db.execute_batch(abort).await.unwrap();
    assert!(
        UserRepository::create_source28_with_account(&runtime, create("rollback_policy"))
            .await
            .is_err()
    );
    assert_eq!(fixture::rows(&db, counts), before);
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn sqlite_policy_cas_and_noop_keep_identity_revision() {
    policy_cas_and_noop(
        TestDatabase::new_sqlite_phase1_for_test("admission-cas.sqlite", NOW).await,
    )
    .await;
}

#[tokio::test]
async fn sqlite_policy_rejects_invalid_values_clock_and_overflow() {
    policy_validation_and_overflow(
        TestDatabase::new_sqlite_phase1_for_test("admission-invalid.sqlite", NOW).await,
    )
    .await;
}

#[tokio::test]
async fn sqlite_account_snapshot_requires_persisted_policy() {
    account_snapshot_requires_persisted_policy(
        TestDatabase::new_sqlite_phase1_for_test("admission-account.sqlite", NOW).await,
    )
    .await;
}

#[tokio::test]
async fn sqlite_coordinated_cas_and_creation_failure_are_atomic() {
    coordinated_updates_and_creation_rollback(
        TestDatabase::new_sqlite_phase1_for_test("admission-coordinated.sqlite", NOW).await,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
async fn postgres17_policy_cas_and_noop_keep_identity_revision() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("dedicated phase1 PostgreSQL URL is required");
    policy_cas_and_noop(TestDatabase::new_postgres_phase1_for_test(&url, NOW).await).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
async fn postgres17_policy_rejects_invalid_values_clock_and_overflow() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("dedicated phase1 PostgreSQL URL is required");
    policy_validation_and_overflow(TestDatabase::new_postgres_phase1_for_test(&url, NOW).await)
        .await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
async fn postgres17_account_snapshot_requires_persisted_policy() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("dedicated phase1 PostgreSQL URL is required");
    account_snapshot_requires_persisted_policy(
        TestDatabase::new_postgres_phase1_for_test(&url, NOW).await,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
async fn postgres17_coordinated_cas_and_creation_failure_are_atomic() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("dedicated phase1 PostgreSQL URL is required");
    coordinated_updates_and_creation_rollback(
        TestDatabase::new_postgres_phase1_for_test(&url, NOW).await,
    )
    .await;
}
