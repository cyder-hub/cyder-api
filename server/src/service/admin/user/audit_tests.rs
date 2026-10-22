use super::*;
use crate::service::runtime::credit::{
    CreditRuntimeAdmissionOutcome, CreditRuntimeFacts, CreditRuntimeMutationOutcome,
    CreditRuntimeReplaceOutcome, CreditRuntimeSnapshot, CreditRuntimeStore,
    CreditRuntimeStoreError, MemoryCreditRuntimeStore,
};
use async_trait::async_trait;
use cyder_database::{
    TestDatabase, operation_audit::OperationAuditRepository, startup::StartupDatabaseConnection,
    user_auth::AuthRequestContext,
};
use cyder_domain::{
    enums::{CreditReplenishmentInterval, CreditReplenishmentMode},
    operation_audit::{OperationId, OperationReadScope},
    user::{UserRole, Username},
};
use std::time::Duration;
use tokio::sync::Notify;

struct PublicationBarrier {
    inner: MemoryCreditRuntimeStore,
    entered: Notify,
    release: Notify,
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
    let scope = OperationReadScope::from_verified_actor(actor.actor().clone());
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
        Arc::new(OperationAuditService::new(Arc::clone(&runtime))),
    );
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
    let ids = baseline::accounting::snapshot::rows(
        &db,
        "SELECT CAST(id AS TEXT) AS value FROM operation_audit",
    );
    assert_eq!(ids.len(), 1);
    let id = OperationId::new(ids[0].parse().unwrap()).unwrap();
    let record = OperationAuditRepository::get(&runtime, id, scope.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.stages.len(), 1);
    assert_eq!(record.stages[0].phase(), OperationPhase::Committed);
    response.abort();
    assert!(response.await.unwrap_err().is_cancelled());
    publication.release.notify_one();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let record = OperationAuditRepository::get(&runtime, id, scope.clone())
                .await
                .unwrap()
                .unwrap();
            if record.stages.len() == 2 {
                assert_eq!(
                    record.stages[1].phase(),
                    OperationPhase::RuntimeSynchronized
                );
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
async fn cancelled_wallet_response_retains_actual_transaction_publication_and_audit_owner() {
    cancellation_contract(false).await;
}
#[tokio::test]
async fn cancelled_plan_response_retains_enable_grant_publication_and_audit_owner() {
    cancellation_contract(true).await;
}
