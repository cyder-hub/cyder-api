use cyder_database::user_auth::{CreateAuthenticatedUserInput, UserAuthRepository};
use cyder_database::{
    TestDatabase,
    user_admission_policy::{
        UserAdmissionPolicyRepository as Policy, UserAdmissionPolicyRepositoryError as Error,
    },
};
use cyder_domain::user::UserAdmissionPolicyDraft;

use crate::support as fixture;

const USER: i64 = 42;
const NOW: i64 = 1_800_000_000_000;

async fn initialize(db: &TestDatabase) {
    db.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({USER},'admission_fixture','Admission',TRUE,0,{NOW},{NOW},'user','$argon2id$synthetic-admission-verifier','00000000-0000-4000-8000-000000000142',1); INSERT INTO user_admission_policy(user_id,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at) VALUES({USER},10,2,1,{NOW},{NOW});")).await.unwrap();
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
    use cyder_database::user::{UserRepository, UserRepositoryError};
    use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};
    let created = UserAuthRepository::create_user(
        &db.runtime(),
        CreateAuthenticatedUserInput {
            username: "account_policy".into(),
            nickname: "Account policy".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            now_ms: NOW,
            password_verifier: "$argon2id$synthetic-admission-verifier".into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
    )
    .await
    .unwrap();
    let stored = UserRepository::get(&db.runtime(), created.user.id())
        .await
        .unwrap();
    assert_eq!(stored.user, created.user);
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
        UserRepository::get(&db.runtime(), created.user.id()).await,
        Err(UserRepositoryError::Inconsistent)
    ));
    db.runtime().close_and_drain().await;
}

async fn coordinated_updates_and_creation_rollback(db: TestDatabase) {
    use cyder_database::user::{UserRepository, UserRepositoryError};
    use cyder_domain::{
        credit::{AccountCurrency, ManagerAmountMicros},
        user::UserUpdateDraft,
    };
    let create = |name: &str| CreateAuthenticatedUserInput {
        username: name.into(),
        nickname: name.into(),
        currency: AccountCurrency::Usd,
        opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
        now_ms: NOW,
        password_verifier: "$argon2id$synthetic-admission-verifier".into(),
        credential_epoch: uuid::Uuid::new_v4().to_string(),
    };
    let runtime = db.runtime();
    let initial = UserAuthRepository::create_user(&runtime, create("coordinated"))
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
    let limits_changed =
        UserRepository::update(&runtime, user, 0, NOW + 1, draft("coordinated", 1, Some(2)))
            .await
            .unwrap();
    assert_eq!(limits_changed.user, initial.user);
    assert!(limits_changed.changed);
    assert_eq!(limits_changed.admission_policy.revision(), 2);
    let (one, two) = tokio::join!(
        UserRepository::update(&runtime, user, 0, NOW + 2, draft("One", 2, Some(5))),
        UserRepository::update(&runtime, user, 0, NOW + 2, draft("Two", 2, Some(10))),
    );
    assert_eq!(usize::from(one.is_ok()) + usize::from(two.is_ok()), 1);
    let current = UserRepository::get(&runtime, user).await.unwrap();
    assert_eq!(current.user.revision(), 1);
    assert_eq!(current.admission_policy.revision(), 3);
    assert!(matches!(
        UserRepository::update(&runtime, user, 1, NOW + 3, draft("Must roll back", 2, None)).await,
        Err(UserRepositoryError::Admission(Error::RevisionConflict))
    ));
    assert_eq!(UserRepository::get(&runtime, user).await.unwrap(), current);
    let noop = UserRepository::update(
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
    let disabled = UserRepository::update(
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
        UserRepository::get(&runtime, user)
            .await
            .unwrap()
            .wallet
            .amounts()
            .available(),
        current.wallet.amounts().available()
    );
    let counts = "SELECT CAST((SELECT COUNT(*) FROM users) AS TEXT)||':'||CAST((SELECT COUNT(*) FROM user_admission_policy) AS TEXT)||':'||CAST((SELECT COUNT(*) FROM credit_account) AS TEXT)||':'||CAST((SELECT COUNT(*) FROM user_group_member) AS TEXT) AS value";
    let before = fixture::rows(&db, counts);
    let abort = match db.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER creation_abort BEFORE INSERT ON credit_account WHEN EXISTS(SELECT 1 FROM users WHERE id=NEW.user_id AND username='rollback_policy') BEGIN SELECT RAISE(ABORT,'synthetic creation rollback'); END;"
        }
        cyder_database::runtime::DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION creation_abort_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF EXISTS(SELECT 1 FROM users WHERE id=NEW.user_id AND username='rollback_policy') THEN RAISE EXCEPTION 'synthetic creation rollback'; END IF; RETURN NEW; END $$; CREATE TRIGGER creation_abort BEFORE INSERT ON credit_account FOR EACH ROW EXECUTE FUNCTION creation_abort_fn();"
        }
    };
    db.execute_batch(abort).await.unwrap();
    assert!(
        UserAuthRepository::create_user(&runtime, create("rollback_policy"))
            .await
            .is_err()
    );
    assert_eq!(fixture::rows(&db, counts), before);
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn sqlite_policy_cas_and_noop_keep_identity_revision() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    policy_cas_and_noop(resource.repository().await).await;
}

#[tokio::test]
async fn sqlite_policy_rejects_invalid_values_clock_and_overflow() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    policy_validation_and_overflow(resource.repository().await).await;
}

#[tokio::test]
async fn sqlite_account_snapshot_requires_persisted_policy() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    account_snapshot_requires_persisted_policy(resource.repository().await).await;
}

#[tokio::test]
async fn sqlite_coordinated_cas_and_creation_failure_are_atomic() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    coordinated_updates_and_creation_rollback(resource.repository().await).await;
}

#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_policy_cas_and_noop_keep_identity_revision() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    policy_cas_and_noop(resource.repository().await).await;
}

#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_policy_rejects_invalid_values_clock_and_overflow() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    policy_validation_and_overflow(resource.repository().await).await;
}

#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_account_snapshot_requires_persisted_policy() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    account_snapshot_requires_persisted_policy(resource.repository().await).await;
}

#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_coordinated_cas_and_creation_failure_are_atomic() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    coordinated_updates_and_creation_rollback(resource.repository().await).await;
}
