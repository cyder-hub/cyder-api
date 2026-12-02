use super::*;
use crate::user::UserIdentity;
use records::OperationKind as Kind;

fn actor(id: i64, role: UserRole) -> OperationActor {
    OperationActor::from_verified_identity(UserIdentity::try_new(id, "operator").unwrap(), role)
        .unwrap()
}

#[test]
fn actor_requires_a_verified_management_identity_and_checked_username() {
    assert!(UserIdentity::try_new(0, "operator").is_err());
    assert!(UserIdentity::try_new(7, "https://secret.invalid").is_err());
    assert_eq!(
        OperationActor::from_verified_identity(
            UserIdentity::try_new(7, "operator").unwrap(),
            UserRole::User
        ),
        Err(OperationAuditError::Forbidden)
    );
    for role in [UserRole::Admin, UserRole::Manager] {
        let proof = actor(7, role);
        assert_eq!(proof.user_id(), 7);
        assert_eq!(proof.role(), role);
        assert_eq!(proof.identity().username().as_str(), "operator");
    }
}

#[test]
fn manager_read_scope_uses_current_permissions_and_allows_other_actors_business_work() {
    let manager = OperationReadScope::from_verified_actor(actor(7, UserRole::Manager));
    for kind in [
        Kind::ProviderUpdate,
        Kind::ProviderCredentialReveal,
        Kind::ModelImport,
        Kind::ModelBatchUpdate,
        Kind::RateCardCreate,
        Kind::UserGroupMembersReplace,
    ] {
        assert!(manager.allows_record_kind(kind), "{kind:?}");
    }
    for kind in [
        Kind::UserCreate,
        Kind::UserRoleChange,
        Kind::UserTotpClear,
        Kind::UserKeyReveal,
        Kind::UserWalletAdjust,
        Kind::UserPlanReplace,
        Kind::KeyPolicyUpdate,
        Kind::DiagnosticSettingsUpdate,
    ] {
        assert!(!manager.allows_record_kind(kind), "{kind:?}");
    }
    assert_eq!(manager.reader().user_id(), 7);
    assert!(
        manager
            .permitted_record_kinds()
            .all(|kind| kind.readable_by(UserRole::Manager))
    );
    let admin = OperationReadScope::from_verified_actor(actor(8, UserRole::Admin));
    assert_eq!(admin.permitted_record_kinds().count(), Kind::ALL.len());
}

#[test]
fn closed_registry_has_no_phases_personal_security_or_retired_execution_commands() {
    for name in [
        "SELF_PASSWORD_CHANGE",
        "SELF_TOTP_RECOVERY",
        "SELF_LOGOUT_ALL",
        "ARTIFACT_READ",
        "DIAGNOSTIC_EXECUTE",
        "PROVIDER_CHECK",
        "FX_REFRESH",
        "NOTIFICATION_TEST",
        "NOTIFICATION_SETTINGS_UPDATE",
        "OPERATIONS_EVENT_RESEND",
        "MODEL_IMPORT_COMMAND",
    ] {
        assert!(
            serde_json::from_value::<Kind>(serde_json::json!(name)).is_err(),
            "{name}"
        );
    }
    for kind in Kind::ALL {
        assert_eq!(
            serde_json::from_value::<Kind>(serde_json::to_value(kind).unwrap()).unwrap(),
            *kind
        );
    }
}
