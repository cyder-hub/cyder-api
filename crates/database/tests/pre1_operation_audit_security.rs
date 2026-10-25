use super::*;
use cyder_database::{
    credit_replenishment::v2::{PlanRepositoryV2 as Plans, PlanSaveV2},
    user::UserRepository,
    user_auth::{
        CompleteTotpSetupInput, CreateAuthenticatedUserInput, DisableTotpInput, NewRecoveryCode,
        NewUserSession, UserAuthRepository as Auth, UserRecoveryRepository as Recovery,
        UserSecurityMutationInput, UserSessionRepository as Sessions, UserTotpRepository as Totp,
    },
    user_group::{GroupDraft, UserGroupRepository as Groups},
};
use cyder_domain::{
    credit::ManagerAmountMicros,
    enums::{CreditReplenishmentInterval, CreditReplenishmentMode},
    user::{ExpectedUserRevisions, UserUpdateDraft},
    user_group::{GroupAction, GroupModelRule, GroupRuleTarget},
};
use provider::{count, fail_audit};

const NOW: i64 = 1_800_000_000;
const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";

fn input() -> CreateAuthenticatedUserInput {
    CreateAuthenticatedUserInput {
        username: "audit_security_user".into(),
        nickname: "private-user-nickname".into(),
        currency: AccountCurrency::Usd,
        opening_balance: ManagerAmountMicros::try_new(25).unwrap(),
        password_verifier: VERIFIER.into(),
        credential_epoch: uuid::Uuid::new_v4().to_string(),
        now_ms: NOW * 1000,
    }
}
fn session() -> NewUserSession {
    NewUserSession {
        refresh_jti: uuid::Uuid::new_v4().to_string(),
        signing_key_id: "audit-security".into(),
        idle_expires_at: (NOW + 3600) * 1000,
        absolute_expires_at: (NOW + 7200) * 1000,
    }
}
async fn current_session(db: &TestDatabase, user_id: i64) -> (i64, String) {
    let current = Auth::load(db, user_id).await.unwrap();
    let epoch = current.credential_epoch().to_owned();
    let now = previous::rows(
        db,
        &format!("SELECT CAST(updated_at AS TEXT) AS value FROM users WHERE id={user_id}"),
    )[0]
    .parse::<i64>()
    .unwrap();
    let session = Sessions::create(db, user_id, epoch.clone(), now, session())
        .await
        .unwrap()
        .unwrap();
    (session.id, epoch)
}
fn mutation(user_id: i64, revision: i64, credential_revision: i64) -> UserSecurityMutationInput {
    UserSecurityMutationInput {
        user_id: user_id,
        expected: ExpectedUserRevisions {
            revision,
            credential_revision,
        },
        new_epoch: uuid::Uuid::new_v4().to_string(),
        now_ms: (NOW + if credential_revision >= 9 { 103 } else { 10 }) * 1000,
    }
}
fn draft(enabled: bool) -> UserUpdateDraft {
    UserUpdateDraft {
        expected_policy_revision: 1,
        nickname: "private-user-nickname".into(),
        is_enabled: enabled,
        rate_limit_rpm: None,
        max_concurrent_requests: None,
    }
}
fn group() -> GroupDraft {
    GroupDraft {
        name: "private-group-name".into(),
        description: Some("private-group-description".into()),
        default_action: GroupAction::Allow,
        is_enabled: true,
        rules: vec![
            GroupModelRule::try_new(GroupAction::Deny, GroupRuleTarget::Provider(10001)).unwrap(),
        ],
    }
}
fn state(db: &TestDatabase) -> Vec<Vec<String>> {
    [
        "SELECT CAST(id AS TEXT)||':'||CAST(revision AS TEXT)||':'||role||':'||CAST(is_enabled AS TEXT)||':'||CAST(credential_revision AS TEXT)||':'||credential_epoch AS value FROM users ORDER BY id",
        "SELECT CAST(id AS TEXT)||':'||CAST(user_id AS TEXT)||':'||COALESCE(revoked_reason,'ACTIVE') AS value FROM user_auth_session ORDER BY id",
        "SELECT CAST(user_id AS TEXT)||':'||CAST(last_accepted_step AS TEXT) AS value FROM user_totp ORDER BY user_id",
        "SELECT CAST(user_id AS TEXT)||':'||code_id AS value FROM user_totp_recovery_code ORDER BY user_id,code_id",
        "SELECT CAST(id AS TEXT)||':'||CAST(revision AS TEXT)||':'||CAST(is_enabled AS TEXT)||':'||COALESCE(CAST(deleted_at AS TEXT),'ACTIVE') AS value FROM user_group ORDER BY id",
        "SELECT CAST(group_id AS TEXT)||':'||effect||':'||target_kind AS value FROM user_group_model_rule ORDER BY id",
        "SELECT CAST(user_id AS TEXT)||':'||CAST(group_id AS TEXT) AS value FROM user_group_member ORDER BY user_id,group_id",
        "SELECT setting_key||':'||value_json||':'||CAST(revision AS TEXT) AS value FROM system_setting WHERE setting_key='user.default_group_id'",
        "SELECT CAST(user_id AS TEXT)||':'||CAST(revision AS TEXT) AS value FROM credit_account ORDER BY user_id",
        "SELECT CAST(id AS TEXT)||':'||CAST(amount_picos AS TEXT) AS value FROM credit_transaction ORDER BY id",
        "SELECT CAST(user_id AS TEXT)||':'||CAST(available_amount_picos AS TEXT)||':'||CAST(revision AS TEXT) AS value FROM credit_account ORDER BY user_id",
        "SELECT CAST(user_id AS TEXT)||':'||COALESCE(CAST(next_scheduled_at AS TEXT),'NONE') AS value FROM credit_replenishment_plan ORDER BY user_id",
        "SELECT CAST(id AS TEXT)||':'||local_cycle_key AS value FROM credit_replenishment_cycle ORDER BY id",
        "SELECT CAST(id AS TEXT) AS value FROM operation_audit ORDER BY id",
    ].into_iter().map(|sql| previous::rows(db, sql)).collect()
}
fn setup(
    user_id: i64,
    epoch: &str,
    session_id: Option<i64>,
    expected_step: Option<i64>,
) -> CompleteTotpSetupInput {
    CompleteTotpSetupInput {
        user_id: user_id,
        expected_epoch: epoch.into(),
        expected_step,
        current_session_id: session_id,
        new_epoch: uuid::Uuid::new_v4().to_string(),
        secret_ciphertext: vec![1; 20],
        secret_nonce: vec![2; 24],
        secret_format_version: 1,
        secret_key_fingerprint: "a".repeat(64),
        accepted_step: 11,
        recovery_codes: (0..10)
            .map(|index| NewRecoveryCode {
                code_id: format!("AAA{index}"),
                code_verifier: VERIFIER.into(),
            })
            .collect(),
        now_ms: (NOW + 101) * 1000,
        session: session(),
    }
}

async fn contract(db: &TestDatabase) {
    current(db).await;
    fail_audit(db, true).await;
    cyder_database::provider::ProviderRepository::create(db, &provider::provider(10001))
        .await
        .unwrap();
    let issued = (Auth::create_user(db, input())).await.unwrap();
    let user_id = issued.user_id;
    let created = UserRepository::get(db, user_id).await.unwrap();
    assert_eq!(created.wallet.amounts().available(), 25_000_000);
    let (sid, _) = current_session(db, user_id).await;
    (Auth::reset_user_password(
        db,
        user_id,
        1,
        VERIFIER.into(),
        uuid::Uuid::new_v4().to_string(),
        (NOW + 1) * 1000,
    ))
    .await
    .unwrap();
    assert!(
        Sessions::get_owned(db, user_id, sid)
            .await
            .unwrap()
            .unwrap()
            .revoked_at
            .is_some()
    );
    let (role_session, _) = current_session(db, user_id).await;
    let before = state(db);
    assert!(
        Auth::change_user_role_with_failure(
            db,
            mutation(user_id, 0, 2),
            UserRole::Manager,
            cyder_database::user_auth::UserSecurityFailurePoint::AfterSessionRevocation
        )
        .await
        .is_err()
    );
    assert_eq!(state(db), before);
    assert!(
        Sessions::get_owned(db, user_id, role_session)
            .await
            .unwrap()
            .unwrap()
            .revoked_at
            .is_none()
    );
    (Auth::change_user_role(db, mutation(user_id, 0, 2), UserRole::Manager))
        .await
        .unwrap();
    let before = state(db);
    assert!(
        !Auth::change_user_role(db, mutation(user_id, 1, 3), UserRole::Manager)
            .await
            .unwrap()
            .changed
    );
    assert_eq!(state(db), before);
    assert!(
        Auth::change_user_role(db, mutation(user_id, 1, 2), UserRole::User)
            .await
            .is_err()
    );
    assert_eq!(state(db), before);

    let group_id = (Groups::create(db, group(), NOW * 1000))
        .await
        .unwrap()
        .state
        .id;
    let mut updated = group();
    updated.description = Some("private-group-replacement".into());
    (Groups::update(db, group_id, 0, updated.clone(), NOW * 1000 + 1))
        .await
        .unwrap();
    let rev = cyder_database::system_setting::SystemSettingRepository::get(
        db,
        cyder_domain::system_setting::SystemSettingKey::UserDefaultGroupId,
    )
    .await
    .unwrap()
    .revision();
    (Groups::set_default(db, rev, Some(group_id), NOW * 1000 + 2))
        .await
        .unwrap();
    (Groups::patch_members(
        db,
        user_id,
        cyder_domain::user_group::MembershipDelta {
            add_group_ids: vec![group_id, group_id],
            remove_group_ids: vec![],
        },
        NOW * 1000 + 3,
    ))
    .await
    .unwrap();
    assert_eq!(
        count(
            db,
            "user_group_member",
            &format!("user_id={user_id} AND group_id={group_id}")
        ),
        1
    );
    (Groups::delete(db, group_id, 1, NOW * 1000 + 4))
        .await
        .unwrap();

    let (_, epoch) = current_session(db, user_id).await;
    let (sid, _) = current_session(db, user_id).await;
    let before = state(db);
    assert!(
        Auth::change_own_password(
            db,
            user_id,
            sid + 1,
            3,
            VERIFIER.into(),
            uuid::Uuid::new_v4().to_string(),
            (NOW + 100) * 1000,
            session()
        )
        .await
        .is_err()
    );
    assert_eq!(
        state(db),
        before,
        "a different session cannot change the current password"
    );
    (Auth::change_own_password(
        db,
        user_id,
        sid,
        3,
        VERIFIER.into(),
        uuid::Uuid::new_v4().to_string(),
        (NOW + 100) * 1000,
        session(),
    ))
    .await
    .unwrap();
    assert_ne!(
        Auth::load(db, user_id).await.unwrap().credential_epoch(),
        epoch
    );
    let (sid, epoch) = current_session(db, user_id).await;
    (Totp::complete_setup(db, setup(user_id, &epoch, Some(sid), None)))
        .await
        .unwrap();
    let (sid, epoch) = current_session(db, user_id).await;
    (Totp::complete_setup(db, setup(user_id, &epoch, Some(sid), Some(11))))
        .await
        .unwrap();
    let (_, epoch) = current_session(db, user_id).await;
    (Recovery::consume_and_revoke(db, user_id, &epoch, "AAA0", VERIFIER, (NOW + 102) * 1000))
        .await
        .unwrap();
    assert_eq!(
        count(db, "user_totp_recovery_code", &format!("user_id={user_id}")),
        9
    );
    (Totp::complete_setup(db, setup(user_id, &epoch, None, Some(11))))
        .await
        .unwrap();
    let (sid, epoch) = current_session(db, user_id).await;
    (Totp::disable(
        db,
        DisableTotpInput {
            user_id: user_id,
            expected_epoch: epoch.clone(),
            expected_step: 11,
            now_ms: (NOW + 102) * 1000,
            current_session_id: sid,
            new_epoch: uuid::Uuid::new_v4().to_string(),

            session: session(),
        },
    ))
    .await
    .unwrap();
    let (sid, epoch) = current_session(db, user_id).await;
    (Sessions::revoke_self_sessions(db, user_id, sid, epoch.clone(), (NOW + 102) * 1000))
        .await
        .unwrap();

    // Management TOTP clearing is its own two-revision transaction.
    let (sid, epoch) = current_session(db, user_id).await;
    let mut fresh_setup = setup(user_id, &epoch, Some(sid), None);
    fresh_setup.now_ms = (NOW + 103) * 1000;
    Totp::complete_setup(db, fresh_setup).await.unwrap();
    (Auth::clear_user_totp(db, mutation(user_id, 1, 9)))
        .await
        .unwrap();
    (UserRepository::update_in_timezone(
        db,
        user_id,
        2,
        (NOW + 110) * 1000,
        draft(false),
        chrono_tz::UTC,
    ))
    .await
    .unwrap();
    Plans::save(
        db,
        PlanSaveV2 {
            user_id: created.user.id(),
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
            now: (NOW + 110) * 1000,
        },
    )
    .await
    .unwrap();
    let ledger = count(db, "credit_transaction", "1=1");
    let enabled = (UserRepository::update_in_timezone(
        db,
        user_id,
        3,
        (NOW + 120) * 1000,
        draft(true),
        chrono_tz::UTC,
    ))
    .await
    .unwrap();
    assert!(enabled.reenabled);
    assert!(
        Plans::get(db, user_id)
            .await
            .unwrap()
            .unwrap()
            .plan
            .next_scheduled_at()
            .is_some()
    );
    assert_eq!(count(db, "credit_transaction", "1=1"), ledger + 1);
    assert_eq!(
        UserRepository::get(db, user_id)
            .await
            .unwrap()
            .wallet
            .amounts()
            .available(),
        100_000_000
    );
    let before = state(db);
    UserRepository::update_in_timezone(
        db,
        user_id,
        4,
        (NOW + 120) * 1000,
        draft(true),
        chrono_tz::UTC,
    )
    .await
    .unwrap();
    assert_eq!(
        state(db),
        before,
        "no-op preserves the identity, wallet, plan and history"
    );
    assert_eq!(count(db, "operation_audit", "1=1"), 0);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_security_group_and_reenable_commit_with_logging_unavailable() {
    contract(&TestDatabase::new_sqlite_source16_default("security-audit.sqlite").await).await;
}
#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 fixture; run explicitly with --ignored --test-threads=1"]
async fn postgres17_security_group_and_reenable_commit_with_logging_unavailable() {
    contract(&TestDatabase::new_postgres_source16(&pg_url()).await).await;
}
