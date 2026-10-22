use super::*;
use cyder_database::{
    api_key::ApiKeyIssuance,
    credit_replenishment::v2::{PlanRepositoryV2 as Plans, PlanSaveV2, PlanToggleV2},
    operation_audit::{DatabaseMutationAudit, DatabaseWalletAdjustmentAudit, UserKeyAudit},
    user::{
        CreateUserKeyInput, UpdateUserKeyInput, UserKeyRepository as Keys, UserRepository,
        UserWalletAdjustmentInput, UserWalletRepository as Wallets,
    },
    user_auth::{
        CreateAuthenticatedUserInput, NewUserSession, UserAuthRepository as Auth,
        UserSessionRepository as Sessions,
    },
    user_key_policy::UserKeyPolicyRepository as Policy,
};
use cyder_domain::credit::{CreditAdjustmentOperation, ManagerAmountMicros};
use cyder_domain::enums::{CreditReplenishmentInterval, CreditReplenishmentMode};
use provider::{count, fail_audit};

const NOW: i64 = 1_800_000_000_000;
const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";

fn root(
    id: i64,
    kind: OperationKind,
    target: OperationTarget,
    revision: Option<i64>,
    summary: AuditSummary,
) -> AuditedOperation {
    AuditedOperation::new(
        OperationId::new(id).unwrap(),
        actor(7, UserRole::Admin),
        kind,
        target,
        summary,
        NOW,
        revision,
        OperationLinks::default(),
    )
    .unwrap()
}
fn key_audit(
    id: i64,
    kind: OperationKind,
    user_id: i64,
    key_id: i64,
    revision: i64,
    enabled: Option<bool>,
    changed: bool,
) -> UserKeyAudit {
    UserKeyAudit::Management(
        DatabaseMutationAudit::new(root(
            id,
            kind,
            OperationTarget::UserKey {
                user_id,
                id: key_id,
            },
            Some(revision),
            AuditSummary::Key {
                is_enabled: enabled,
                credential_changed: changed,
            },
        ))
        .unwrap(),
    )
}
fn wallet_audit(
    id: i64,
    user_id: i64,
    _account_id: i64,
    input: &UserWalletAdjustmentInput,
) -> DatabaseWalletAdjustmentAudit {
    DatabaseWalletAdjustmentAudit::new(root(
        id,
        OperationKind::UserWalletAdjust,
        OperationTarget::UserWallet { user_id, id: None },
        None,
        AuditSummary::Wallet {
            operation_id: input.operation_id,
            operation: input.operation,
            requested_amount_picos: input.amount.to_picos().unwrap(),
            amount_picos: 0,
            currency: AccountCurrency::Usd,
        },
    ))
    .unwrap()
}
fn plan_audit(
    id: i64,
    kind: OperationKind,
    user_id: i64,
    now: i64,
    enabled: bool,
) -> DatabaseMutationAudit {
    DatabaseMutationAudit::new(
        AuditedOperation::new(
            OperationId::new(id).unwrap(),
            actor(7, UserRole::Admin),
            kind,
            OperationTarget::UserPlan { user_id, id: None },
            AuditSummary::Plan {
                is_enabled: enabled,
            },
            now,
            None,
            OperationLinks::default(),
        )
        .unwrap(),
    )
    .unwrap()
}

fn state(db: &TestDatabase) -> Vec<Vec<String>> {
    [
        "SELECT CAST(id AS TEXT)||':'||CAST(user_id AS TEXT)||':'||CAST(revision AS TEXT)||':'||COALESCE(CAST(revoked_at AS TEXT),'ACTIVE') AS value FROM api_key ORDER BY id",
        "SELECT CAST(id AS TEXT)||':'||CAST(is_enabled AS TEXT)||':'||name AS value FROM api_key ORDER BY id",
        "SELECT CAST(id AS TEXT)||':'||COALESCE(api_key_hash,'REVOKED')||':'||COALESCE(CAST(revoked_at AS TEXT),'ACTIVE')||':'||COALESCE(CAST(secret_ciphertext AS TEXT),'NONE')||':'||COALESCE(CAST(secret_nonce AS TEXT),'NONE')||':'||COALESCE(CAST(secret_format_version AS TEXT),'NONE')||':'||COALESCE(secret_key_fingerprint,'NONE') AS value FROM api_key_credential ORDER BY id",
        "SELECT value_json||':'||CAST(revision AS TEXT) AS value FROM system_setting WHERE setting_key='user.max_keys_per_user'",
        "SELECT CAST(user_id AS TEXT)||':'||CAST(revision AS TEXT) AS value FROM credit_account ORDER BY user_id",
        "SELECT operation_id||':'||CAST(requested_amount_picos AS TEXT)||':'||CAST(resulting_available_amount_picos AS TEXT)||':'||CAST(balance_revision AS TEXT) AS value FROM credit_adjustment_receipt ORDER BY operation_id",
        "SELECT CAST(id AS TEXT)||':'||CAST(amount_picos AS TEXT)||':'||COALESCE(adjustment_operation_id,'NONE') AS value FROM credit_transaction ORDER BY id",
        "SELECT CAST(user_id AS TEXT)||':'||CAST(available_amount_picos AS TEXT)||':'||CAST(revision AS TEXT) AS value FROM credit_account ORDER BY user_id",
        "SELECT CAST(user_id AS TEXT)||':'||CAST(enabled AS TEXT)||':'||CAST(revision AS TEXT)||':'||COALESCE(CAST(next_scheduled_at AS TEXT),'NONE') AS value FROM credit_replenishment_plan ORDER BY user_id",
        "SELECT CAST(id AS TEXT)||':'||CAST(amount_picos AS TEXT) AS value FROM credit_replenishment_plan_version ORDER BY id",
        "SELECT CAST(id AS TEXT)||':'||local_cycle_key||':'||CAST(balance_before_picos AS TEXT)||':'||execution_reason AS value FROM credit_replenishment_cycle ORDER BY id",
        "SELECT CAST(id AS TEXT) AS value FROM operation_audit ORDER BY id",
    ].into_iter().map(|sql| previous::rows(db, sql)).collect()
}
macro_rules! atomic {
    ($db:expr, $command:expr) => {{
        let before = state($db);
        fail_audit($db, true).await;
        assert!($command.await.is_err());
        fail_audit($db, false).await;
        assert_eq!(
            state($db),
            before,
            "audit failure must roll back all business and financial effects"
        );
        $command.await.unwrap()
    }};
}
async fn contract(db: &TestDatabase) {
    current(db).await;
    let user = Auth::create_user(
        db,
        CreateAuthenticatedUserInput {
            username: "key_wallet_audit_owner".into(),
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
    let account = UserRepository::get(db, uid).await.unwrap().wallet.user_id();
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
    let key = atomic!(
        db,
        Keys::issue_with_audit_source(
            db,
            create.clone(),
            &first,
            key_audit(
                98501,
                OperationKind::UserKeyCreate,
                uid,
                98101,
                0,
                Some(true),
                true
            )
        )
    );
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
    let changed = atomic!(
        db,
        Keys::update_metadata_for_user_with_audit_source(
            db,
            uid,
            key.id,
            metadata.clone(),
            key_audit(
                98502,
                OperationKind::UserKeyUpdate,
                uid,
                key.id,
                1,
                Some(false),
                false
            )
        )
    );
    assert!(
        Keys::update_metadata_for_user_with_audit_source(
            db,
            uid,
            key.id,
            metadata,
            key_audit(
                98600,
                OperationKind::UserKeyUpdate,
                uid,
                key.id,
                1,
                Some(false),
                false
            )
        )
        .await
        .is_err()
    );
    assert_eq!(count(db, "operation_audit", "id=98600"), 0);
    let rotation = ApiKeyIssuance::new(98102, "private-rotated-credential", None);
    let rotated = atomic!(
        db,
        Keys::rotate_credential_for_user_with_audit_source(
            db,
            uid,
            key.id,
            changed.revision,
            &rotation,
            NOW + 2,
            key_audit(
                98503,
                OperationKind::UserKeyRotate,
                uid,
                key.id,
                2,
                None,
                true
            )
        )
    );
    assert!(Keys::get_by_hash(db, &first_hash).await.unwrap().is_none());
    let replacement = ApiKeyIssuance::new(98103, "private-replacement-credential", None);
    let replaced = atomic!(
        db,
        Keys::rotate_credential_for_user_with_audit_source(
            db,
            uid,
            key.id,
            rotated.revision,
            &replacement,
            NOW + 3,
            key_audit(
                98504,
                OperationKind::UserKeySecretReplace,
                uid,
                key.id,
                3,
                None,
                true
            )
        )
    );
    let replacement_hash = cyder_database::api_key::ApiKeyRepository::get_by_id(db, key.id)
        .await
        .unwrap()
        .api_key_hash;
    atomic!(
        db,
        Keys::revoke_with_audit_source(
            db,
            key.id,
            replaced.revision,
            NOW + 4,
            key_audit(
                98505,
                OperationKind::UserKeyRevoke,
                uid,
                key.id,
                4,
                Some(false),
                true
            )
        )
    );
    assert!(
        Keys::get_by_hash(db, &replacement_hash)
            .await
            .unwrap()
            .is_none()
    );
    let policy = DatabaseMutationAudit::new(root(
        98506,
        OperationKind::KeyPolicyUpdate,
        OperationTarget::KeyPolicy {},
        Some(1),
        AuditSummary::KeyPolicy { max_keys: 2 },
    ))
    .unwrap();
    atomic!(
        db,
        Policy::update_audited(db, 0, 2, NOW + 5, policy.clone())
    );
    assert_eq!(Policy::get(db).await.unwrap().max_keys_per_user(), 2);
    // Misbound management evidence and guessed personal session cannot opt out.
    let before = state(db);
    assert!(
        Keys::issue_with_audit_source(
            db,
            create.clone(),
            &ApiKeyIssuance::new(98104, "private-misbound-key", None),
            key_audit(
                98601,
                OperationKind::UserKeyCreate,
                uid + 1,
                98104,
                0,
                Some(true),
                true
            )
        )
        .await
        .is_err()
    );
    assert!(
        Keys::issue_with_audit_source(
            db,
            create.clone(),
            &ApiKeyIssuance::new(98104, "private-guessed-key", None),
            UserKeyAudit::Personal {
                user_id: uid,
                session_id: 1,
                credential_epoch: epoch.clone()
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
    let personal = || UserKeyAudit::Personal {
        user_id: uid,
        session_id: session.id,
        credential_epoch: epoch.clone(),
    };
    Keys::issue_with_audit_source(
        db,
        create.clone(),
        &ApiKeyIssuance::new(98104, "private-personal-key", None),
        personal(),
    )
    .await
    .unwrap();
    assert_eq!(count(db, "operation_audit", "id>=98501"), 6);
    Sessions::revoke_one(db, uid, session.id, &epoch, NOW + 1, "LOGOUT")
        .await
        .unwrap();
    assert!(
        Keys::issue_with_audit_source(
            db,
            create,
            &ApiKeyIssuance::new(98105, "private-revoked-session-key", None),
            personal()
        )
        .await
        .is_err()
    );
    let adjustment = UserWalletAdjustmentInput {
        user_id: uid,
        operation_id: uuid::Uuid::new_v4(),
        operation: CreditAdjustmentOperation::Add,
        amount: ManagerAmountMicros::try_new(10).unwrap(),
        reason: "private-adjustment-reason".into(),
        created_at: NOW + 10,
    };
    let write = atomic!(
        db,
        Wallets::adjust_audited(
            db,
            adjustment.clone(),
            wallet_audit(98507, uid, account, &adjustment)
        )
    );
    assert!(write.adjustment.created && write.committed_audit.is_some());
    assert_eq!(write.adjustment.applied_delta_picos, 10_000_000);
    // A replay remains readable while audit is unavailable, and creates nothing.
    let before = state(db);
    fail_audit(db, true).await;
    let replay = Wallets::adjust_audited(
        db,
        adjustment.clone(),
        wallet_audit(98602, uid, account, &adjustment),
    )
    .await
    .unwrap();
    fail_audit(db, false).await;
    assert!(!replay.adjustment.created && replay.committed_audit.is_none());
    assert_eq!(replay.adjustment.receipt, write.adjustment.receipt);
    assert_eq!(state(db), before);
    let mut conflict = adjustment.clone();
    conflict.reason = "different-private-reason".into();
    assert!(
        Wallets::adjust_audited(
            db,
            conflict.clone(),
            wallet_audit(98603, uid, account, &conflict)
        )
        .await
        .is_err()
    );
    assert_eq!(state(db), before);
    let zero = UserWalletAdjustmentInput {
        operation_id: uuid::Uuid::new_v4(),
        operation: CreditAdjustmentOperation::SetTo,
        created_at: NOW + 11,
        ..adjustment
    };
    let no_delta = atomic!(
        db,
        Wallets::adjust_audited(db, zero.clone(), wallet_audit(98508, uid, account, &zero))
    );
    assert_eq!(no_delta.adjustment.applied_delta_picos, 0);
    assert_eq!(
        no_delta.adjustment.receipt.balance_revision(),
        write.adjustment.receipt.balance_revision()
    );
    assert!(no_delta.committed_audit.is_some());
    assert_eq!(
        count(
            db,
            "credit_transaction",
            &format!("user_id={account} AND adjustment_operation_id IS NOT NULL")
        ),
        1
    );
    let configured = atomic!(
        db,
        Plans::save_audited(
            db,
            PlanSaveV2 {
                user_id: uid,
                expected_revision: None,
                initial_enabled: Some(true),
                rules: cyder_domain::credit::v2::CreditPlanRulesV2::new(
                    cyder_domain::credit::v2::CreditTermsV2::try_new(
                        CreditReplenishmentMode::TopUpTo,
                        100_000_000,
                        None
                    )
                    .unwrap(),
                    CreditReplenishmentInterval::Daily,
                    chrono_tz::UTC
                ),
                now: NOW + 12
            },
            plan_audit(98509, OperationKind::UserPlanReplace, uid, NOW + 12, true)
        )
    );
    assert!(configured.cycle.is_some());
    assert_eq!(configured.granted_amount_picos, 90_000_000);
    atomic!(
        db,
        Plans::set_enabled_audited(
            db,
            PlanToggleV2 {
                user_id: uid,
                expected_revision: 0,
                enabled: false,
                server_timezone: chrono_tz::UTC,
                now: NOW + 13
            },
            plan_audit(98510, OperationKind::UserPlanDisable, uid, NOW + 13, false)
        )
    );
    assert_eq!(
        count(
            db,
            "credit_transaction",
            &format!("user_id={account} AND replenishment_cycle_id IS NOT NULL")
        ),
        1
    );

    for id in 98501..=98510 {
        let record = OperationAuditRepository::get(
            db,
            OperationId::new(id).unwrap(),
            OperationReadScope::from_verified_actor(actor(7, UserRole::Admin)),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(record.stages.len(), 1);
        assert_eq!(record.stages[0].phase(), OperationPhase::Committed);
        let serialized = serde_json::to_string(&record.operation).unwrap();
        assert!(!serialized.contains("private-") && !serialized.contains(VERIFIER));
        if id == 98508 {
            assert!(matches!(
                record.operation.summary(),
                AuditSummary::Wallet {
                    amount_picos: 0,
                    requested_amount_picos: 10_000_000,
                    ..
                }
            ));
        }
    }
    assert_eq!(count(db, "operation_audit", "id>=98501"), 10);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_key_wallet_and_plan_evidence_share_actual_commits_and_replays() {
    contract(&TestDatabase::new_sqlite_source16_default("key-wallet-audit.sqlite").await).await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_key_wallet_and_plan_evidence_share_actual_commits_and_replays() {
    contract(&TestDatabase::new_postgres_source16(&pg_url()).await).await;
}
