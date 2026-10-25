use super::*;
use crate::service::runtime::credit::{
    CreditRuntimeAdmissionOutcome, CreditRuntimeFacts, CreditRuntimeMutationOutcome,
    CreditRuntimeReplaceOutcome, CreditRuntimeSnapshot, CreditRuntimeStore,
    CreditRuntimeStoreError, MemoryCreditRuntimeStore,
};
use async_trait::async_trait;
use cyder_database::{
    TestDatabase, startup::StartupDatabaseConnection, user_auth::AuthRequestContext,
};
use cyder_domain::{
    enums::{CreditReplenishmentInterval, CreditReplenishmentMode},
    user::{UserRole, Username},
};
use std::time::Duration;
use tokio::sync::Notify;

struct PublicationBarrier {
    inner: MemoryCreditRuntimeStore,
    entered: Notify,
    release: Notify,
    fail_publication: bool,
}
#[async_trait]
impl CreditRuntimeStore for PublicationBarrier {
    fn backend_name(&self) -> &'static str {
        "memory"
    }
    async fn replace_if_newer(
        &self,
        facts: CreditRuntimeFacts,
        verified_at: i64,
    ) -> Result<CreditRuntimeReplaceOutcome, CreditRuntimeStoreError> {
        self.entered.notify_one();
        self.release.notified().await;
        if self.fail_publication {
            return Err(CreditRuntimeStoreError::Integrity(
                "controlled publication integrity failure".into(),
            ));
        }
        self.inner.replace_if_newer(facts, verified_at).await
    }
    async fn admit(
        &self,
        account: i64,
        lease: &str,
        now: i64,
    ) -> Result<CreditRuntimeAdmissionOutcome, CreditRuntimeStoreError> {
        self.inner.admit(account, lease, now).await
    }
    async fn release(
        &self,
        account: i64,
        lease: &str,
        now: i64,
    ) -> Result<(), CreditRuntimeStoreError> {
        self.inner.release(account, lease, now).await
    }
    async fn begin_mutation(
        &self,
        account: i64,
        mutation: &str,
        now: i64,
    ) -> Result<CreditRuntimeMutationOutcome, CreditRuntimeStoreError> {
        self.inner.begin_mutation(account, mutation, now).await
    }
    async fn end_mutation(
        &self,
        account: i64,
        mutation: &str,
    ) -> Result<(), CreditRuntimeStoreError> {
        self.inner.end_mutation(account, mutation).await
    }
    async fn snapshot(
        &self,
        account: i64,
        now: i64,
    ) -> Result<Option<CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        self.inner.snapshot(account, now).await
    }
    async fn list(
        &self,
        after: Option<i64>,
        limit: usize,
        now: i64,
    ) -> Result<Vec<CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        self.inner.list(after, limit, now).await
    }
}

async fn cancellation_contract(plan: bool) {
    let db = TestDatabase::new_sqlite_default(if plan {
        "plan-audit-owned.sqlite"
    } else {
        "wallet-audit-owned.sqlite"
    })
    .await;
    let runtime = db.runtime();
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            db.database_url(),
            Duration::from_secs(5),
            runtime.id_generator().as_ref(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    let now = chrono::Utc::now().timestamp_millis();
    let (uid, publication_user) = if plan {
        db.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(101,'plan-owned','Plan',TRUE,0,{now},{now},'user',NULL,'00000000-0000-4000-8000-000000000001',0); INSERT INTO user_admission_policy VALUES(101,NULL,NULL,0,{now},{now}); INSERT INTO credit_account VALUES(101,'USD',0,0,0,0,{now});")).await.unwrap();
        (101, 101)
    } else {
        let created = cyder_database::user_auth::UserAuthRepository::create_user(&runtime,
        cyder_database::user_auth::CreateAuthenticatedUserInput {
            username: "financial_owned_user".into(), nickname: "Owner".into(), currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(), now_ms: now,
        }).await.unwrap();
        let user = UserRepository::get(&runtime, created.user_id)
            .await
            .unwrap();
        (user.user.id(), user.wallet.user_id())
    };
    let publication = Arc::new(PublicationBarrier {
        inner: MemoryCreditRuntimeStore::default(),
        entered: Notify::new(),
        release: Notify::new(),
        fail_publication: false,
    });
    let actor = VerifiedOperationActor::from_test_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: "Operator".into(),
            role: UserRole::Admin,
            session_id: 8,

            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        cyder_domain::user::UserOperation::WalletManagement,
    )
    .unwrap();
    let service = UserAdminService::new(
        Arc::clone(&runtime),
        Arc::new(CatalogService::new(Arc::clone(&runtime), true).await),
        Arc::new(UserGovernanceService::new_memory(Arc::clone(&runtime))),
        Arc::new(CreditRuntimeService::new(
            Arc::clone(&runtime),
            publication.clone(),
        )),
        Arc::new(SecretEncryptionService::from_config(
            &crate::config::SecretEncryptionConfig::default(),
        )),
        chrono_tz::UTC,
    );
    db.execute_batch("CREATE TRIGGER unavailable_operation_log BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;").await.unwrap();
    let response = tokio::spawn(async move {
        if plan {
            service
                .save_plan_audited(
                    actor,
                    uid,
                    super::SaveUserPlanRequestV2 {
                        expected_revision: None,
                        initial_enabled: Some(true),
                        plan: cyder_domain::credit::v2::CreditPlanInputV2 {
                            mode: CreditReplenishmentMode::TopUpTo,
                            interval: CreditReplenishmentInterval::Daily,
                            grant_amount_micros: None,
                            cap_amount_micros: None,
                            target_amount_micros: Some(10),
                        },
                    },
                )
                .await
                .map(|_| ())
        } else {
            service
                .adjust_wallet_audited(
                    actor,
                    uid,
                    AdjustUserWalletRequest {
                        operation_id: uuid::Uuid::new_v4().to_string(),
                        operation: CreditAdjustmentOperation::Add,
                        amount_micros: 10,
                        reason: "private-owned-reason".into(),
                    },
                )
                .await
                .map(|_| ())
        }
    });
    tokio::time::timeout(Duration::from_secs(10), publication.entered.notified())
        .await
        .unwrap();
    let committed = cyder_database::credit_account::v2::WalletRepositoryV2::get(&runtime, uid)
        .await
        .unwrap();
    assert_eq!(committed.amounts().available(), 10_000_000);
    assert_eq!(committed.revision(), 1);
    let rows = |sql| baseline::accounting::snapshot::rows(&db, sql);
    assert_eq!(
        rows("SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"),
        ["1"]
    );
    assert_eq!(
        rows("SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_adjustment_receipt"),
        [if plan { "0" } else { "1" }]
    );
    assert_eq!(
        rows("SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_cycle"),
        [if plan { "1" } else { "0" }]
    );
    assert!(rows("SELECT CAST(id AS TEXT) AS value FROM operation_audit").is_empty());
    response.abort();
    assert!(response.await.unwrap_err().is_cancelled());
    publication.release.notify_one();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if publication
                .snapshot(publication_user, chrono::Utc::now().timestamp_millis())
                .await
                .unwrap()
                .is_some()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        cyder_database::credit_account::v2::WalletRepositoryV2::get(&runtime, uid)
            .await
            .unwrap()
            .amounts()
            .available(),
        10_000_000
    );
    assert!(
        publication
            .snapshot(publication_user, chrono::Utc::now().timestamp_millis())
            .await
            .unwrap()
            .is_some()
    );
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn cancelled_wallet_response_retains_commit_and_publication_with_logging_unavailable() {
    cancellation_contract(false).await;
}
#[tokio::test]
async fn cancelled_plan_response_retains_enable_grant_and_publication_with_logging_unavailable() {
    cancellation_contract(true).await;
}

#[tokio::test]
async fn manual_wallet_publication_failure_records_the_real_commit_and_safe_failure_kind() {
    let db = crate::service::admin::model::audit_tests::current_database(
        "wallet-selected-publication.sqlite",
    )
    .await;
    let runtime = db.runtime();
    let owner = UserRepository::create_with_account(
        &runtime,
        CreateUserInput {
            username: "selected_publication_owner".into(),
            nickname: "Owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at: 100,
        },
    )
    .await
    .unwrap()
    .user
    .id();
    let publication = Arc::new(PublicationBarrier {
        inner: MemoryCreditRuntimeStore::default(),
        entered: Notify::new(),
        release: Notify::new(),
        fail_publication: true,
    });
    let service = UserAdminService::new(
        Arc::clone(&runtime),
        Arc::new(CatalogService::new(Arc::clone(&runtime), true).await),
        Arc::new(UserGovernanceService::new_memory(Arc::clone(&runtime))),
        Arc::new(CreditRuntimeService::new(
            Arc::clone(&runtime),
            publication.clone(),
        )),
        Arc::new(SecretEncryptionService::from_config(
            &crate::config::SecretEncryptionConfig::default(),
        )),
        chrono_tz::UTC,
    );
    let actor = VerifiedOperationActor::from_test_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: String::new(),
            role: UserRole::Admin,
            session_id: 8,
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        cyder_domain::user::UserOperation::WalletManagement,
    )
    .unwrap();
    let response = tokio::spawn(async move {
        service
            .adjust_wallet_audited(
                actor,
                owner,
                AdjustUserWalletRequest {
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    operation: CreditAdjustmentOperation::Add,
                    amount_micros: 10,
                    reason: "private publication failure reason".into(),
                },
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(10), publication.entered.notified())
        .await
        .unwrap();
    let rows = |sql| baseline::accounting::snapshot::rows(&db, sql);
    assert_eq!(
        rows("SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"),
        ["1"]
    );
    assert!(rows("SELECT CAST(id AS TEXT) AS value FROM operation_audit").is_empty());
    publication.release.notify_one();
    assert!(matches!(
        response.await.unwrap(),
        Err(UserAdminError::SavedCommand {
            failure: UserSavedFailure::Publication,
            ..
        })
    ));
    let records = rows(
        "SELECT json_object('result',result,'detail',json(detail_json)) AS value FROM operation_audit",
    );
    assert_eq!(records.len(), 1);
    let value: serde_json::Value = serde_json::from_str(&records[0]).unwrap();
    assert_eq!(value["result"], "SUCCESS");
    assert_eq!(
        value["detail"]["content"]["post_commit_failure"],
        "CACHE_SYNCHRONIZATION_FAILED"
    );
    let transaction = rows("SELECT CAST(id AS TEXT) AS value FROM credit_transaction");
    assert_eq!(
        value["detail"]["content"]["changes"]["financial"][0]["transaction_id"],
        transaction[0]
    );
    assert!(!records[0].contains("private publication failure reason"));
    assert_eq!(
        cyder_database::credit_account::v2::WalletRepositoryV2::get(&runtime, owner)
            .await
            .unwrap()
            .amounts()
            .available(),
        10_000_000
    );
    runtime.close_and_drain().await;
}
