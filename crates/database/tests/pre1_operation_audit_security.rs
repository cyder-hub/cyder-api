use super::*;
use cyder_database::{
    credit_replenishment::v2::{PlanRepositoryV2 as Plans, PlanSaveV2},
    operation_audit::{DatabaseMutationAudit, SelfSecurityAudit},
    user::UserRepository,
    user_auth::{
        CompleteTotpSetupInput, CreateAuthenticatedUserInput, DisableTotpInput, NewRecoveryCode,
        NewUserSession, UserAuthRepository as Auth, UserRecoveryRepository as Recovery,
        UserSecurityMutationInput, UserSessionRepository as Sessions, UserTotpRepository as Totp,
    },
    user_group::{GroupDraft, UserGroupRepository as Groups},
};
use cyder_domain::{
    credit::{CreditReplenishmentPlanPayload, ManagerAmountMicros},
    enums::{CreditReplenishmentInterval, CreditReplenishmentMode},
    user::{ExpectedUserRevisions, UserUpdateDraft},
    user_group::{GroupAction, GroupModelRule, GroupRuleTarget},
};
use provider::{count, fail_audit};

const NOW: i64 = 1_800_000_000;
const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";
const UID: i64 = 97001;
const GID: i64 = 97002;

fn audit(
    id: i64,
    kind: OperationKind,
    target: OperationTarget,
    revision: Option<i64>,
    summary: AuditSummary,
    subject: Option<(i64, UserRole)>,
) -> DatabaseMutationAudit {
    let (user_id, role) = subject.unwrap_or((7, UserRole::Admin));
    DatabaseMutationAudit::new(
        AuditedOperation::new(
            OperationId::new(id).unwrap(),
            actor(user_id, role),
            kind,
            target,
            summary,
            NOW * 1000,
            revision,
            OperationLinks::default(),
        )
        .unwrap(),
    )
    .unwrap()
}
fn user_audit(
    id: i64,
    kind: OperationKind,
    revision: i64,
    enabled: Option<bool>,
    role: Option<UserRole>,
    credential: Option<i64>,
) -> DatabaseMutationAudit {
    audit(
        id,
        kind,
        OperationTarget::User { id: UID },
        Some(revision),
        AuditSummary::User {
            is_enabled: enabled,
            role,
            limits_changed: false,
            credential_revision: credential,
        },
        None,
    )
}
fn security_audit(
    id: i64,
    kind: OperationKind,
    revision: i64,
    credential: i64,
    password: bool,
    totp: bool,
) -> DatabaseMutationAudit {
    audit(
        id,
        kind,
        OperationTarget::User { id: UID },
        Some(revision),
        AuditSummary::Security {
            password_changed: password,
            totp_changed: totp,
            sessions_invalidated: true,
            credential_revision: Some(credential),
        },
        None,
    )
}
fn self_audit(
    id: i64,
    kind: OperationKind,
    revision: Option<i64>,
    password: bool,
    totp: bool,
) -> SelfSecurityAudit {
    SelfSecurityAudit::Management(audit(
        id,
        kind,
        OperationTarget::User { id: UID },
        revision,
        AuditSummary::Security {
            password_changed: password,
            totp_changed: totp,
            sessions_invalidated: true,
            credential_revision: revision,
        },
        Some((UID, UserRole::Manager)),
    ))
}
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
async fn current_session(db: &TestDatabase) -> (i64, String) {
    let current = Auth::load(db, UID).await.unwrap();
    let epoch = current.credential_epoch().to_owned();
    let now = previous::rows(
        db,
        &format!("SELECT CAST(updated_at AS TEXT) AS value FROM users WHERE id={UID}"),
    )[0]
    .parse::<i64>()
    .unwrap();
    let session = Sessions::create(db, UID, epoch.clone(), now, session())
        .await
        .unwrap()
        .unwrap();
    (session.id, epoch)
}
fn mutation(revision: i64, credential_revision: i64) -> UserSecurityMutationInput {
    UserSecurityMutationInput {
        user_id: UID,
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
fn group_audit(id: i64, kind: OperationKind, revision: i64, rules: u32) -> DatabaseMutationAudit {
    audit(
        id,
        kind,
        OperationTarget::UserGroup { id: GID },
        Some(revision),
        AuditSummary::Group {
            member_count: 0,
            rule_count: rules,
        },
        Some((8, UserRole::Manager)),
    )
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
async fn committed(db: &TestDatabase, id: i64) {
    let scope = OperationReadScope::from_verified_actor(actor(7, UserRole::Admin));
    let record = OperationAuditRepository::get(db, OperationId::new(id).unwrap(), scope)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.stages.len(), 1);
    assert_eq!(record.stages[0].phase(), OperationPhase::Committed);
    let payload = serde_json::to_string(&record.operation).unwrap();
    for secret in [
        VERIFIER,
        "private-user-nickname",
        "private-group-name",
        "private-group-description",
        "credential_epoch",
        "AAAA",
    ] {
        assert!(!payload.contains(secret));
    }
}
macro_rules! atomic {
    ($db:expr, $id:expr, $command:expr) => {{
        let before = state($db);
        fail_audit($db, true).await;
        assert!(
            $command.await.is_err(),
            "initial audit failure must fail command {}",
            $id
        );
        fail_audit($db, false).await;
        assert_eq!(
            state($db),
            before,
            "command {} left business effects after audit rollback",
            $id
        );
        let value = $command.await.unwrap();
        committed($db, $id).await;
        value
    }};
}
fn setup(
    epoch: &str,
    session_id: Option<i64>,
    expected_step: Option<i64>,
) -> CompleteTotpSetupInput {
    CompleteTotpSetupInput {
        user_id: UID,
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
    cyder_database::provider::ProviderRepository::create(db, &provider::provider(10001))
        .await
        .unwrap();
    atomic!(
        db,
        98001,
        Auth::create_user_audited(
            db,
            UID,
            input(),
            user_audit(
                98001,
                OperationKind::UserCreate,
                0,
                Some(true),
                Some(UserRole::User),
                Some(1)
            )
        )
    );
    let created = UserRepository::get(db, UID).await.unwrap();
    assert_eq!(created.wallet.amounts().available(), 25_000_000);
    let (sid, _) = current_session(db).await;
    atomic!(
        db,
        98002,
        Auth::reset_user_password_audited(
            db,
            UID,
            1,
            VERIFIER.into(),
            uuid::Uuid::new_v4().to_string(),
            (NOW + 1) * 1000,
            security_audit(98002, OperationKind::UserPasswordReset, 2, 2, true, false)
        )
    );
    assert!(
        Sessions::get_owned(db, UID, sid)
            .await
            .unwrap()
            .unwrap()
            .revoked_at
            .is_some()
    );
    atomic!(
        db,
        98003,
        Auth::change_user_role_audited(
            db,
            mutation(0, 2),
            UserRole::Manager,
            user_audit(
                98003,
                OperationKind::UserRoleChange,
                1,
                None,
                Some(UserRole::Manager),
                Some(3)
            )
        )
    );
    let before = state(db);
    assert!(
        !Auth::change_user_role_audited(
            db,
            mutation(1, 3),
            UserRole::Manager,
            user_audit(
                98901,
                OperationKind::UserRoleChange,
                2,
                None,
                Some(UserRole::Manager),
                Some(4)
            )
        )
        .await
        .unwrap()
        .changed
    );
    assert_eq!(state(db), before);
    assert!(
        Auth::change_user_role_audited(
            db,
            mutation(1, 2),
            UserRole::User,
            user_audit(
                98902,
                OperationKind::UserRoleChange,
                2,
                None,
                Some(UserRole::User),
                Some(4)
            )
        )
        .await
        .is_err()
    );
    assert_eq!(state(db), before);

    atomic!(
        db,
        98004,
        Groups::create_audited(
            db,
            GID,
            group(),
            NOW * 1000,
            group_audit(98004, OperationKind::UserGroupCreate, 0, 1)
        )
    );
    let mut updated = group();
    updated.description = Some("private-group-replacement".into());
    atomic!(
        db,
        98005,
        Groups::update_audited(
            db,
            GID,
            0,
            updated.clone(),
            NOW * 1000 + 1,
            group_audit(98005, OperationKind::UserGroupUpdate, 1, 1)
        )
    );
    let rev = cyder_database::system_setting::SystemSettingRepository::get(
        db,
        cyder_domain::system_setting::SystemSettingKey::UserDefaultGroupId,
    )
    .await
    .unwrap()
    .revision();
    atomic!(
        db,
        98006,
        Groups::set_default_audited(
            db,
            rev,
            Some(GID),
            NOW * 1000 + 2,
            audit(
                98006,
                OperationKind::DefaultGroupSet,
                OperationTarget::GroupPolicy {},
                Some(rev + 1),
                AuditSummary::GroupPolicy {
                    default_group_id: Some(OperationId::new(GID).unwrap())
                },
                Some((8, UserRole::Manager))
            )
        )
    );
    let rev = cyder_database::system_setting::SystemSettingRepository::get(
        db,
        cyder_domain::system_setting::SystemSettingKey::UserDefaultGroupId,
    )
    .await
    .unwrap()
    .revision();
    atomic!(
        db,
        98007,
        Groups::patch_members_audited(
            db,
            UID,
            cyder_domain::user_group::MembershipDelta {
                add_group_ids: vec![GID, GID],
                remove_group_ids: vec![]
            },
            NOW * 1000 + 3,
            audit(
                98007,
                OperationKind::UserGroupMembersReplace,
                OperationTarget::User { id: UID },
                None,
                AuditSummary::Group {
                    member_count: 1,
                    rule_count: 0
                },
                Some((8, UserRole::Manager))
            )
        )
    );
    assert_eq!(
        count(
            db,
            "user_group_member",
            &format!("user_id={UID} AND group_id={GID}")
        ),
        1
    );
    atomic!(
        db,
        98008,
        Groups::delete_audited(
            db,
            GID,
            1,
            NOW * 1000 + 4,
            group_audit(98008, OperationKind::UserGroupDelete, 2, 0)
        )
    );

    let (_, epoch) = current_session(db).await;
    let (sid, _) = current_session(db).await;
    let before = state(db);
    assert!(
        Auth::change_own_password_with_audit_source(
            db,
            UID,
            sid,
            3,
            VERIFIER.into(),
            uuid::Uuid::new_v4().to_string(),
            (NOW + 100) * 1000,
            session(),
            SelfSecurityAudit::OrdinaryUser { user_id: UID }
        )
        .await
        .is_err()
    );
    assert_eq!(
        state(db),
        before,
        "manager cannot select ordinary User source"
    );
    atomic!(
        db,
        98009,
        Auth::change_own_password_with_audit_source(
            db,
            UID,
            sid,
            3,
            VERIFIER.into(),
            uuid::Uuid::new_v4().to_string(),
            (NOW + 100) * 1000,
            session(),
            self_audit(
                98009,
                OperationKind::SelfPasswordChange,
                Some(4),
                true,
                false
            )
        )
    );
    assert_ne!(Auth::load(db, UID).await.unwrap().credential_epoch(), epoch);
    let (sid, epoch) = current_session(db).await;
    atomic!(
        db,
        98010,
        Totp::complete_setup_with_audit_source(
            db,
            setup(&epoch, Some(sid), None),
            self_audit(98010, OperationKind::SelfTotpEnroll, Some(5), false, true)
        )
    );
    let (sid, epoch) = current_session(db).await;
    atomic!(
        db,
        98011,
        Totp::complete_setup_with_audit_source(
            db,
            setup(&epoch, Some(sid), Some(11)),
            self_audit(98011, OperationKind::SelfTotpReplace, Some(6), false, true)
        )
    );
    let (_, epoch) = current_session(db).await;
    atomic!(
        db,
        98012,
        Recovery::consume_and_revoke_with_audit_source(
            db,
            UID,
            &epoch,
            "AAA0",
            VERIFIER,
            (NOW + 102) * 1000,
            self_audit(
                98012,
                OperationKind::SelfTotpRecovery,
                Some(6),
                false,
                false
            )
        )
    );
    assert_eq!(
        count(db, "user_totp_recovery_code", &format!("user_id={UID}")),
        9
    );
    atomic!(
        db,
        98013,
        Totp::complete_setup_with_audit_source(
            db,
            setup(&epoch, None, Some(11)),
            self_audit(98013, OperationKind::SelfTotpRecovery, Some(7), false, true)
        )
    );
    let (sid, epoch) = current_session(db).await;
    atomic!(
        db,
        98014,
        Totp::disable_with_audit_source(
            db,
            DisableTotpInput {
                user_id: UID,
                expected_epoch: epoch.clone(),
                expected_step: 11,
                now_ms: (NOW + 102) * 1000,
                current_session_id: sid,
                new_epoch: uuid::Uuid::new_v4().to_string(),

                session: session()
            },
            self_audit(98014, OperationKind::SelfTotpDisable, Some(8), false, true)
        )
    );
    let (sid, epoch) = current_session(db).await;
    atomic!(
        db,
        98015,
        Sessions::revoke_self_sessions(
            db,
            UID,
            sid,
            epoch.clone(),
            (NOW + 102) * 1000,
            self_audit(98015, OperationKind::SelfLogoutAll, None, false, false)
        )
    );

    // Management TOTP clearing is its own two-revision transaction.
    let (sid, epoch) = current_session(db).await;
    let mut fresh_setup = setup(&epoch, Some(sid), None);
    fresh_setup.now_ms = (NOW + 103) * 1000;
    Totp::complete_setup(db, fresh_setup).await.unwrap();
    atomic!(
        db,
        98016,
        Auth::clear_user_totp_audited(
            db,
            mutation(1, 9),
            security_audit(98016, OperationKind::UserTotpClear, 2, 10, false, true)
        )
    );
    atomic!(
        db,
        98017,
        UserRepository::update_authenticated_audited(
            db,
            UID,
            2,
            (NOW + 110) * 1000,
            draft(false),
            chrono_tz::UTC,
            user_audit(98017, OperationKind::UserUpdate, 3, Some(false), None, None)
        )
    );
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
    let enabled = atomic!(
        db,
        98018,
        UserRepository::update_authenticated_audited(
            db,
            UID,
            3,
            (NOW + 120) * 1000,
            draft(true),
            chrono_tz::UTC,
            user_audit(98018, OperationKind::UserUpdate, 4, Some(true), None, None)
        )
    );
    assert!(enabled.reenabled);
    assert!(
        Plans::get(db, UID)
            .await
            .unwrap()
            .unwrap()
            .plan
            .next_scheduled_at()
            .is_some()
    );
    assert_eq!(count(db, "credit_transaction", "1=1"), ledger + 1);
    assert_eq!(
        UserRepository::get(db, UID)
            .await
            .unwrap()
            .wallet
            .amounts()
            .available(),
        100_000_000
    );
    let before = state(db);
    UserRepository::update_authenticated_audited(
        db,
        UID,
        4,
        (NOW + 120) * 1000,
        draft(true),
        chrono_tz::UTC,
        user_audit(98903, OperationKind::UserUpdate, 5, Some(true), None, None),
    )
    .await
    .unwrap();
    assert_eq!(
        state(db),
        before,
        "NOOP creates no audit or second enable grant"
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_security_group_and_reenable_evidence_share_each_business_transaction() {
    contract(&TestDatabase::new_sqlite_source16_default("security-audit.sqlite").await).await;
}
#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 fixture; run explicitly with --ignored --test-threads=1"]
async fn postgres17_security_group_and_reenable_evidence_share_each_business_transaction() {
    contract(&TestDatabase::new_postgres_source16(&pg_url()).await).await;
}
