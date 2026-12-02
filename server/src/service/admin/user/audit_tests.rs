use super::*;
use cyder_database::{
    TestDatabase,
    user_auth::{AuthRequestContext, CreateAuthenticatedUserInput, UserAuthRepository},
};
use cyder_domain::{
    credit::{CreditReplenishmentInterval, CreditReplenishmentMode},
    user::{UserOperation, UserRole, Username},
};
use std::time::Duration;

async fn cancellation_contract(plan: bool) {
    let db = TestDatabase::new_sqlite_default("native-financial-command-cancellation.sqlite").await;
    let runtime = db.runtime();
    let now = chrono::Utc::now().timestamp_millis();
    let uid=UserAuthRepository::create_user(&runtime,CreateAuthenticatedUserInput {
        username:"financial_owned_user".into(),nickname:"Owner".into(),currency:AccountCurrency::Usd,
        opening_balance:ManagerAmountMicros::try_new(0).unwrap(),
        password_verifier:"$argon2id$v=19$m=65536,t=3,p=4$bmF0aXZlLXRlc3Qtc2FsdA$ETyl98CcwkAYt4F1haz4yUN5NUBFwgb56FGx4dpdKmQ".into(),
        credential_epoch:uuid::Uuid::new_v4().to_string(),now_ms:now,
    }).await.unwrap().user_id;
    let actor = VerifiedOperationActor::from_test_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: "Operator".into(),
            role: UserRole::Admin,
            session_id: 8,
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        UserOperation::WalletManagement,
    )
    .unwrap();
    let service = UserAdminService::new_for_test(
        runtime.clone(),
        Arc::new(CatalogService::new(runtime.clone(), true).await),
        Arc::new(UserGovernanceService::new_memory(runtime.clone())),
        Arc::new(SecretEncryptionService::from_config(
            &crate::config::SecretEncryptionConfig::default(),
        )),
        chrono_tz::UTC,
    );
    db.execute_batch("CREATE TRIGGER unavailable_operation_log BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic log failure'); END;").await.unwrap();
    let mut held =
        cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url()).unwrap();
    held.batch_execute("BEGIN IMMEDIATE;").unwrap();
    let response = tokio::spawn(async move {
        if plan {
            service
                .save_plan_audited(
                    actor,
                    uid,
                    SaveUserPlanRequest {
                        expected_revision: None,
                        initial_enabled: Some(true),
                        plan: cyder_domain::credit::wallet::CreditPlanInput {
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
    // The owned mutation has entered the database while the caller remains blocked.
    tokio::time::timeout(Duration::from_secs(5), async {
        while runtime.snapshot().active == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!response.is_finished());
    response.abort();
    assert!(response.await.unwrap_err().is_cancelled());
    held.batch_execute("COMMIT;").unwrap();
    drop(held);
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let wallet = cyder_database::credit_account::WalletRepository::get(&runtime, uid)
                .await
                .unwrap();
            if wallet.amounts().available() == 10_000_000 {
                assert_eq!(wallet.revision(), 1);
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    use diesel::{QueryableByName, sql_types::BigInt};
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type=BigInt)]
        value: i64,
    }
    let mut connection =
        cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url()).unwrap();
    for (table, expected) in [
        ("credit_transaction", 1),
        ("credit_adjustment_receipt", if plan { 0 } else { 1 }),
        ("credit_replenishment_cycle", if plan { 1 } else { 0 }),
        ("operation_audit", 0),
    ] {
        let row = connection
            .get_result::<Count>(&format!("SELECT COUNT(*) AS value FROM {table}"))
            .unwrap();
        assert_eq!(row.value, expected, "{table}");
    }
    runtime.close_and_drain().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_wallet_response_keeps_owned_commit_when_logging_is_unavailable() {
    cancellation_contract(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_plan_response_keeps_owned_enable_grant_when_logging_is_unavailable() {
    cancellation_contract(true).await;
}
