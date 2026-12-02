use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use cyder_database::{
    TestDatabase,
    user::UserRepository,
    user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    user::{UserGovernanceAdmissionError, UserKeyOwnership, UserRequestLease, UserUpdateDraft},
};

use crate::service::app_state::AppStoreError;

use super::{
    memory_store::MemoryUserRuntimeStore,
    service::{UserGovernanceClock, UserGovernanceService, UserPolicyUpdateError},
    types::{UserRuntimePolicy, UserRuntimeSnapshot, UserRuntimeStore},
};

struct FixedClock(i64);

impl UserGovernanceClock for FixedClock {
    fn now_ms(&self) -> i64 {
        self.0
    }
}

struct FailOnceStore {
    inner: Arc<dyn UserRuntimeStore>,
    fail_next_publish: AtomicBool,
}

#[async_trait]
impl UserRuntimeStore for FailOnceStore {
    fn lease_renewal_interval(&self) -> Duration {
        self.inner.lease_renewal_interval()
    }

    async fn publish_policy(&self, policy: UserRuntimePolicy) -> Result<(), AppStoreError> {
        if self.fail_next_publish.swap(false, Ordering::SeqCst) {
            Err(AppStoreError::CacheError(
                "injected User policy publish failure".into(),
            ))
        } else {
            self.inner.publish_policy(policy).await
        }
    }

    async fn snapshot(&self, user_id: i64) -> Result<UserRuntimeSnapshot, AppStoreError> {
        self.inner.snapshot(user_id).await
    }

    async fn try_begin(
        &self,
        user_id: i64,
        expected_revision: cyder_domain::user::UserGovernanceRevision,
        now_ms: i64,
    ) -> Result<UserRequestLease, UserGovernanceAdmissionError> {
        self.inner
            .try_begin(user_id, expected_revision, now_ms)
            .await
    }

    async fn release(&self, lease: &UserRequestLease) -> Result<(), AppStoreError> {
        self.inner.release(lease).await
    }

    async fn renew(&self, lease: &UserRequestLease) -> Result<bool, AppStoreError> {
        self.inner.renew(lease).await
    }
}

pub(super) async fn publication_and_load_failures_preserve_state(inner: Arc<dyn UserRuntimeStore>) {
    let database = TestDatabase::new_sqlite_default("user_governance_service.sqlite").await;
    let now = 1_744_000_000_000;
    let created = UserAuthRepository::create_user(
        database.runtime().as_ref(),
        CreateAuthenticatedUserInput {
            username: "policy_user".into(),
            nickname: "Policy User".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture".into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
            now_ms: now,
        },
    )
    .await
    .unwrap();
    let user_id = created.user.id();
    let ownership = UserKeyOwnership::try_new(user_id, 101).unwrap();
    let store = Arc::new(FailOnceStore {
        inner,
        fail_next_publish: AtomicBool::new(false),
    });
    let service = UserGovernanceService::new_with_clock(
        database.runtime(),
        store.clone(),
        Arc::new(FixedClock(now)),
    );
    let first = service.try_begin_for_key(ownership).await.unwrap();
    assert_eq!(
        service.snapshot(user_id).await.unwrap().current_concurrency,
        1,
        "unlimited admission still tracks a lease"
    );
    store.fail_next_publish.store(true, Ordering::SeqCst);
    let error = service
        .update_user(
            user_id,
            0,
            now + 1,
            UserUpdateDraft {
                expected_policy_revision: 1,
                nickname: "Policy User".into(),
                is_enabled: false,
                rate_limit_rpm: Some(1),
                max_concurrent_requests: Some(1),
            },
        )
        .await
        .unwrap_err();
    assert!(
        matches!(
            &error,
            UserPolicyUpdateError::CommittedButUnpublished { revision, .. } if *revision == cyder_domain::user::UserGovernanceRevision::try_new(1, 2).unwrap()
        ),
        "unexpected mutation result: {error:?}"
    );
    assert_eq!(
        UserRepository::get(database.runtime().as_ref(), user_id)
            .await
            .unwrap()
            .user
            .revision(),
        1,
        "database commit must survive a failed cache publish"
    );
    assert_eq!(
        service.try_begin_for_key(ownership).await.unwrap_err(),
        UserGovernanceAdmissionError::PolicyStale {
            expected_revision: cyder_domain::user::UserGovernanceRevision::try_new(1, 2).unwrap(),
            cached_revision: Some(
                cyder_domain::user::UserGovernanceRevision::try_new(0, 1).unwrap()
            )
        }
    );
    service.reconcile_user(user_id).await.unwrap();
    assert_eq!(
        service.try_begin_for_key(ownership).await.unwrap_err(),
        UserGovernanceAdmissionError::Disabled
    );
    service.release(&first).await.unwrap();
    service.release(&first).await.unwrap();
    assert_eq!(
        service.snapshot(user_id).await.unwrap().current_concurrency,
        0
    );
    let enabled = service
        .update_user(
            user_id,
            1,
            now + 2,
            UserUpdateDraft {
                expected_policy_revision: 2,
                nickname: "Policy User".into(),
                is_enabled: true,
                rate_limit_rpm: Some(1),
                max_concurrent_requests: Some(1),
            },
        )
        .await
        .unwrap();
    assert!(enabled.reenabled);
    assert_eq!(
        service.try_begin_for_key(ownership).await.unwrap_err(),
        UserGovernanceAdmissionError::RateLimited {
            limit: 1,
            current: 1,
            retry_after: super::types::retry_after_to_next_minute(now)
        }
    );
    let retained = service.snapshot(user_id).await.unwrap();
    database
        .execute_batch(format!(
            "DELETE FROM user_admission_policy WHERE user_id={user_id}"
        ))
        .await
        .unwrap();
    assert!(matches!(
        service.try_begin_for_key(ownership).await,
        Err(UserGovernanceAdmissionError::Internal(_))
    ));
    assert_eq!(service.snapshot(user_id).await.unwrap(), retained);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn committed_user_policy_publish_failure_fences_admission_until_reconciled() {
    publication_and_load_failures_preserve_state(Arc::new(MemoryUserRuntimeStore::default())).await;
}

#[tokio::test]
async fn policy_update_fence_orders_existing_lease_and_new_limit() {
    let database = TestDatabase::new_sqlite_default("user_governance_order.sqlite").await;
    let now = 1_744_000_000_000;
    let created = UserAuthRepository::create_user(
        database.runtime().as_ref(),
        CreateAuthenticatedUserInput {
            username: "ordered_user".into(),
            nickname: "Ordered User".into(),
            currency: AccountCurrency::Cny,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture".into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
            now_ms: now,
        },
    )
    .await
    .unwrap();
    let user_id = created.user.id();
    let service = UserGovernanceService::new_with_clock(
        database.runtime(),
        Arc::new(MemoryUserRuntimeStore::with_lease_ttl(Duration::from_secs(
            60,
        ))),
        Arc::new(FixedClock(now)),
    );
    let first_key = UserKeyOwnership::try_new(user_id, 101).unwrap();
    let second_key = UserKeyOwnership::try_new(user_id, 102).unwrap();
    let first = service.try_begin_for_key(first_key).await.unwrap();
    let second = service.try_begin_for_key(second_key).await.unwrap();
    service
        .update_user(
            user_id,
            0,
            now + 1,
            UserUpdateDraft {
                expected_policy_revision: 1,
                nickname: "Ordered User".into(),
                is_enabled: true,
                rate_limit_rpm: None,
                max_concurrent_requests: Some(1),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        service.try_begin_for_key(first_key).await.unwrap_err(),
        UserGovernanceAdmissionError::ConcurrencyLimited {
            limit: 1,
            current: 2
        }
    );
    service.release(&first).await.unwrap();
    assert_eq!(
        service.try_begin_for_key(second_key).await.unwrap_err(),
        UserGovernanceAdmissionError::ConcurrencyLimited {
            limit: 1,
            current: 1
        }
    );
    service.release(&second).await.unwrap();
    let third = service.try_begin_for_key(second_key).await.unwrap();
    service.release(&third).await.unwrap();
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn lease_guard_covers_long_stream_and_releases_on_finish_or_cancellation() {
    let database = TestDatabase::new_sqlite_default("user_governance_stream_guard.sqlite").await;
    let now = 1_744_000_000_000;
    let created = UserAuthRepository::create_user(
        database.runtime().as_ref(),
        CreateAuthenticatedUserInput {
            username: "stream_user".into(),
            nickname: "Stream User".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture".into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
            now_ms: now,
        },
    )
    .await
    .unwrap();
    let user_id = created.user.id();
    let service = Arc::new(UserGovernanceService::new_with_clock(
        database.runtime(),
        Arc::new(MemoryUserRuntimeStore::with_lease_ttl(
            Duration::from_millis(30),
        )),
        Arc::new(FixedClock(now)),
    ));
    let ownership = UserKeyOwnership::try_new(user_id, 101).unwrap();
    let stream = service.begin_guard(ownership).await.unwrap();
    tokio::time::sleep(Duration::from_millis(90)).await;
    assert_eq!(
        service.snapshot(user_id).await.unwrap().current_concurrency,
        1,
        "renewal must hold a slot beyond its cleanup TTL"
    );
    stream.finish().await.unwrap();
    assert_eq!(
        service.snapshot(user_id).await.unwrap().current_concurrency,
        0
    );

    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let task_service = Arc::clone(&service);
    let stream_task = tokio::spawn(async move {
        let _guard = task_service.begin_guard(ownership).await.unwrap();
        let _ = started_tx.send(());
        std::future::pending::<()>().await;
    });
    started_rx.await.unwrap();
    assert_eq!(
        service.snapshot(user_id).await.unwrap().current_concurrency,
        1
    );
    stream_task.abort();
    let _ = stream_task.await;
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if service.snapshot(user_id).await.unwrap().current_concurrency == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("cancelled stream lease should release promptly");
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn selected_user_update_keeps_committed_fields_when_policy_publication_fails() {
    use crate::service::{
        admin::user::{UpdateUserRequest, UserAdminError, UserAdminService, UserSavedFailure},
        catalog::CatalogService,
        operation_audit::VerifiedOperationActor,
        secret_encryption::SecretEncryptionService,
    };
    use cyder_database::user_auth::AuthRequestContext;
    use cyder_domain::user::{UserOperation, UserRole, Username};
    let db = TestDatabase::new_sqlite_default("selected-user-policy-publish.sqlite").await;
    let runtime = db.runtime();
    let store = Arc::new(FailOnceStore {
        inner: Arc::new(MemoryUserRuntimeStore::default()),
        fail_next_publish: AtomicBool::new(false),
    });
    let governance = Arc::new(UserGovernanceService::new_with_store(
        runtime.clone(),
        store.clone(),
    ));
    let service = UserAdminService::new_for_test(
        runtime.clone(),
        Arc::new(CatalogService::new(runtime.clone(), true).await),
        governance,
        Arc::new(SecretEncryptionService::from_config(
            &crate::config::SecretEncryptionConfig::default(),
        )),
        chrono_tz::UTC,
    );
    let created = UserAuthRepository::create_user(
        &runtime,
        CreateAuthenticatedUserInput {
            username: "selected_policy_commit".into(),
            nickname: "Before".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture".into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
            now_ms: chrono::Utc::now().timestamp_millis(),
        },
    )
    .await
    .unwrap();
    let user = service.get_user(created.user_id).await.unwrap();
    store.fail_next_publish.store(true, Ordering::SeqCst);
    let actor = VerifiedOperationActor::from_test_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: String::new(),
            role: UserRole::Admin,
            session_id: 8,
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        UserOperation::UserManagement,
    )
    .unwrap();
    assert!(matches!(
        service
            .update_user_audited(
                &actor,
                user.id,
                UpdateUserRequest {
                    expected_revision: user.revision,
                    expected_policy_revision: user.policy_revision,
                    nickname: "After".into(),
                    is_enabled: false,
                    rate_limit_rpm: Some(4),
                    max_concurrent_requests: Some(2)
                }
            )
            .await,
        Err(UserAdminError::SavedUser {
            failure: UserSavedFailure::Publication,
            ..
        })
    ));
    let saved = UserRepository::get(&runtime, user.id).await.unwrap();
    assert_eq!(saved.user.nickname(), "After");
    assert!(!saved.user.is_enabled());
    assert_eq!(
        saved.admission_policy.governance().rate_limit_rpm(),
        Some(4)
    );
    use diesel::{QueryableByName, sql_types::Text};
    #[derive(QueryableByName)]
    struct Row {
        #[diesel(sql_type=Text)]
        value: String,
    }
    let rows=cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url()).unwrap().load::<Row>("SELECT json_object('result',result,'detail',json(detail_json)) AS value FROM operation_audit").unwrap();
    assert_eq!(rows.len(), 1);
    let value: serde_json::Value = serde_json::from_str(&rows[0].value).unwrap();
    cyder_domain::operation_audit::records::RecordDetail::decode(
        value["detail"].to_string().as_bytes(),
    )
    .unwrap();
    assert_eq!(value["result"], "SUCCESS");
    assert_eq!(
        value["detail"]["content"]["post_commit_failure"],
        "CACHE_SYNCHRONIZATION_FAILED"
    );
    assert_eq!(
        value["detail"]["content"]["changes"]["fields"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    runtime.close_and_drain().await;
}
