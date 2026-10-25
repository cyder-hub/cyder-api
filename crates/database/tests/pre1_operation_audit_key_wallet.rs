use super::*;
use cyder_database::{
    api_key::ApiKeyIssuance,
    credit_replenishment::v2::{PlanRepositoryV2 as Plans, PlanSaveV2, PlanToggleV2},
    user::{
        CreateUserKeyInput, PersonalKeySession, UpdateUserKeyInput, UserKeyRepository as Keys,
        UserWalletAdjustmentInput, UserWalletRepository as Wallets,
    },
    user_auth::{
        CreateAuthenticatedUserInput, NewUserSession, UserAuthRepository as Auth,
        UserSessionRepository as Sessions,
    },
    user_key_policy::UserKeyPolicyRepository as Policy,
};
use cyder_domain::{
    credit::{CreditAdjustmentOperation, ManagerAmountMicros},
    enums::{CreditReplenishmentInterval, CreditReplenishmentMode},
};
use provider::{count, fail_audit};
const NOW: i64 = 1_800_000_000_000;
const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";
fn state(db: &TestDatabase) -> Vec<Vec<String>> {
    [
        "SELECT CAST(id AS TEXT)||':'||CAST(user_id AS TEXT)||':'||CAST(revision AS TEXT)||':'||COALESCE(CAST(revoked_at AS TEXT),'ACTIVE') AS value FROM api_key ORDER BY id",
        "SELECT CAST(id AS TEXT)||':'||CAST(is_enabled AS TEXT)||':'||name AS value FROM api_key ORDER BY id",
        "SELECT CAST(id AS TEXT)||':'||COALESCE(api_key_hash,'REVOKED')||':'||COALESCE(CAST(revoked_at AS TEXT),'ACTIVE')||':'||COALESCE(CAST(secret_ciphertext AS TEXT),'NONE') AS value FROM api_key_credential ORDER BY id",
        "SELECT value_json||':'||CAST(revision AS TEXT) AS value FROM system_setting WHERE setting_key='user.max_keys_per_user'",
        "SELECT operation_id||':'||CAST(requested_amount_picos AS TEXT)||':'||CAST(resulting_available_amount_picos AS TEXT)||':'||CAST(balance_revision AS TEXT) AS value FROM credit_adjustment_receipt ORDER BY operation_id",
        "SELECT CAST(id AS TEXT)||':'||CAST(amount_picos AS TEXT) AS value FROM credit_transaction ORDER BY id",
        "SELECT CAST(user_id AS TEXT)||':'||CAST(available_amount_picos AS TEXT)||':'||CAST(revision AS TEXT) AS value FROM credit_account ORDER BY user_id",
        "SELECT CAST(user_id AS TEXT)||':'||CAST(enabled AS TEXT)||':'||CAST(revision AS TEXT) AS value FROM credit_replenishment_plan ORDER BY user_id",
        "SELECT CAST(id AS TEXT) AS value FROM operation_audit ORDER BY id",
    ].into_iter().map(|sql| previous::rows(db, sql)).collect()
}
async fn contract(db: &TestDatabase) {
    current(db).await;
    fail_audit(db, true).await;
    let user = Auth::create_user(
        db,
        CreateAuthenticatedUserInput {
            username: "key_wallet_owner".into(),
            nickname: "private-nickname".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier: VERIFIER.into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
            now_ms: NOW,
        },
    )
    .await
    .unwrap();
    let uid = user.user_id;
    let epoch = Auth::load(db, uid)
        .await
        .unwrap()
        .credential_epoch()
        .to_owned();
    let create = CreateUserKeyInput {
        user_id: uid,
        name: "private-key-name".into(),
        description: Some("private-key-description".into()),
        is_enabled: true,
        expires_at: None,
        created_at: NOW,
    };
    let first = ApiKeyIssuance::new(
        98101,
        "private-initial-credential",
        Some(cyder_database::StoredSecretEnvelope::new(
            b"private-envelope-ciphertext".to_vec(),
            vec![9; 24],
            1,
            "a".repeat(64),
        )),
    );
    let key = Keys::issue(db, create.clone(), &first).await.unwrap();
    assert!(key.secret_tuple_complete);
    let first_hash = cyder_database::api_key::ApiKeyRepository::get_by_id(db, key.id)
        .await
        .unwrap()
        .api_key_hash;
    let metadata = UpdateUserKeyInput {
        expected_revision: 0,
        name: "private-new-name".into(),
        description: None,
        is_enabled: false,
        expires_at: None,
        updated_at: NOW + 1,
    };
    let changed = Keys::update_metadata_for_user(db, uid, key.id, metadata.clone())
        .await
        .unwrap();
    let before = state(db);
    assert!(
        Keys::update_metadata_for_user(db, uid, key.id, metadata)
            .await
            .is_err()
    );
    assert_eq!(state(db), before);
    let rotation = ApiKeyIssuance::new(98102, "private-rotated-credential", None);
    let rotated =
        Keys::rotate_credential_for_user(db, uid, key.id, changed.revision, &rotation, NOW + 2)
            .await
            .unwrap();
    assert!(Keys::get_by_hash(db, &first_hash).await.unwrap().is_none());
    let replacement = ApiKeyIssuance::new(98103, "private-replacement-credential", None);
    let replaced =
        Keys::rotate_credential_for_user(db, uid, key.id, rotated.revision, &replacement, NOW + 3)
            .await
            .unwrap();
    let replacement_hash = cyder_database::api_key::ApiKeyRepository::get_by_id(db, key.id)
        .await
        .unwrap()
        .api_key_hash;
    Keys::revoke(db, key.id, replaced.revision, NOW + 4)
        .await
        .unwrap();
    assert!(
        Keys::get_by_hash(db, &replacement_hash)
            .await
            .unwrap()
            .is_none()
    );
    Policy::update(db, 0, 2, NOW + 5).await.unwrap();
    assert_eq!(Policy::get(db).await.unwrap().max_keys_per_user(), 2);
    let before = state(db);
    assert!(
        Keys::issue_personal(
            db,
            create.clone(),
            &ApiKeyIssuance::new(98104, "private-guessed-key", None),
            PersonalKeySession {
                user_id: uid,
                session_id: 1,
                credential_epoch: epoch.clone(),
            }
        )
        .await
        .is_err()
    );
    assert_eq!(state(db), before);
    let session = Sessions::create(
        db,
        uid,
        epoch.clone(),
        NOW,
        NewUserSession {
            refresh_jti: uuid::Uuid::new_v4().to_string(),
            signing_key_id: "key-wallet-test".into(),
            idle_expires_at: NOW + 3_600_000,
            absolute_expires_at: NOW + 7_200_000,
        },
    )
    .await
    .unwrap()
    .unwrap();
    let personal = || PersonalKeySession {
        user_id: uid,
        session_id: session.id,
        credential_epoch: epoch.clone(),
    };
    Keys::issue_personal(
        db,
        create.clone(),
        &ApiKeyIssuance::new(98104, "private-personal-key", None),
        personal(),
    )
    .await
    .unwrap();
    Sessions::revoke_one(db, uid, session.id, &epoch, NOW + 1, "LOGOUT")
        .await
        .unwrap();
    let before = state(db);
    assert!(
        Keys::issue_personal(
            db,
            create,
            &ApiKeyIssuance::new(98105, "private-revoked-session-key", None),
            personal()
        )
        .await
        .is_err()
    );
    assert_eq!(state(db), before);
    let adjustment = UserWalletAdjustmentInput {
        user_id: uid,
        operation_id: uuid::Uuid::new_v4(),
        operation: CreditAdjustmentOperation::Add,
        amount: ManagerAmountMicros::try_new(10).unwrap(),
        reason: "private-adjustment-reason".into(),
        created_at: NOW + 10,
    };
    let write = Wallets::adjust(db, adjustment.clone()).await.unwrap();
    assert!(write.created);
    assert_eq!(write.applied_delta_picos, 10_000_000);
    let before = state(db);
    let replay = Wallets::adjust(db, adjustment.clone()).await.unwrap();
    assert!(!replay.created);
    assert_eq!(replay.receipt, write.receipt);
    assert_eq!(state(db), before);
    let mut conflict = adjustment.clone();
    conflict.reason = "different-private-reason".into();
    assert!(Wallets::adjust(db, conflict).await.is_err());
    assert_eq!(state(db), before);
    let zero = UserWalletAdjustmentInput {
        operation_id: uuid::Uuid::new_v4(),
        operation: CreditAdjustmentOperation::SetTo,
        created_at: NOW + 11,
        ..adjustment
    };
    let no_delta = Wallets::adjust(db, zero).await.unwrap();
    assert!(no_delta.created);
    assert_eq!(no_delta.applied_delta_picos, 0);
    assert_eq!(
        no_delta.receipt.balance_revision(),
        write.receipt.balance_revision()
    );
    assert_eq!(
        count(
            db,
            "credit_transaction",
            &format!("user_id={uid} AND adjustment_operation_id IS NOT NULL")
        ),
        1
    );
    let configured = Plans::save(
        db,
        PlanSaveV2 {
            user_id: uid,
            expected_revision: None,
            initial_enabled: Some(true),
            rules: cyder_domain::credit::v2::CreditPlanRulesV2::new(
                cyder_domain::credit::v2::CreditTermsV2::try_new(
                    CreditReplenishmentMode::TopUpTo,
                    100_000_000,
                    None,
                )
                .unwrap(),
                CreditReplenishmentInterval::Daily,
                chrono_tz::UTC,
            ),
            now: NOW + 12,
        },
    )
    .await
    .unwrap();
    assert!(configured.cycle.is_some());
    assert_eq!(configured.granted_amount_picos, 90_000_000);
    let disabled = Plans::set_enabled(
        db,
        PlanToggleV2 {
            user_id: uid,
            expected_revision: 0,
            enabled: false,
            server_timezone: chrono_tz::UTC,
            now: NOW + 13,
        },
    )
    .await
    .unwrap();
    assert!(!disabled.snapshot.plan.enabled());
    assert_eq!(disabled.wallet.amounts().available(), 100_000_000);
    assert_eq!(
        count(
            db,
            "credit_transaction",
            &format!("user_id={uid} AND replenishment_cycle_id IS NOT NULL")
        ),
        1
    );
    assert_eq!(count(db, "operation_audit", "1=1"), 0);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_key_wallet_and_plan_preserve_business_results_with_logging_unavailable() {
    contract(&TestDatabase::new_sqlite_source16_default("key-wallet-independent.sqlite").await)
        .await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_key_wallet_and_plan_preserve_business_results_with_logging_unavailable() {
    contract(&TestDatabase::new_postgres_source16(&pg_url()).await).await;
}
