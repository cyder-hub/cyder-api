use super::*;
use cyder_domain::user::{UserRole, Username};

#[test]
fn verified_actor_keeps_session_identity_and_current_closed_permission() {
    let context = AuthRequestContext {
        user_id: 7,
        username: Username::parse("operator").unwrap(),
        nickname: "not copied".into(),
        role: UserRole::Manager,
        session_id: 9,
        credential_epoch: uuid::Uuid::new_v4().to_string(),
    };
    let actor = VerifiedOperationActor::from_authorized_context(
        &context,
        UserOperation::ProviderManagement,
    )
    .unwrap();
    assert_eq!(actor.permission(), UserOperation::ProviderManagement);
    assert_eq!(actor.actor().user_id(), context.user_id);
    assert_eq!(actor.actor().identity().username(), &context.username);
    assert_eq!(actor.actor().role(), UserRole::Manager);
    assert!(matches!(
        VerifiedOperationActor::from_authorized_context(&context, UserOperation::UserManagement),
        Err(OperationAuditError::Forbidden)
    ));
    let ordinary = AuthRequestContext {
        role: UserRole::User,
        ..context.clone()
    };
    assert!(matches!(
        VerifiedOperationActor::from_authorized_context(
            &ordinary,
            UserOperation::ProviderManagement
        ),
        Err(OperationAuditError::Forbidden)
    ));
    let invalid = AuthRequestContext {
        user_id: 0,
        ..context
    };
    assert!(matches!(
        VerifiedOperationActor::from_authorized_context(
            &invalid,
            UserOperation::ProviderManagement
        ),
        Err(OperationAuditError::InvalidId)
    ));
}
