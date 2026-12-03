use std::{sync::Arc, time::Duration};

use cyder_database::{
    TestDatabase,
    startup::StartupDatabaseConnection,
    user_group::{GroupDraft, UserGroupRepository, UserGroupRepositoryError},
};
use cyder_domain::{
    credit::AccountCurrency,
    user_group::{GroupAction, LayerDecision, ModelAccessTarget, PhysicalModelIdentity},
};

use super::*;
use crate::service::{
    app_state::create_test_app_state,
    auth::{CreateLoginUser, CredentialMutationError},
};

async fn current_database() -> TestDatabase {
    let database = TestDatabase::new_sqlite_default("user-model-access-service.sqlite").await;
    drop(
        StartupDatabaseConnection::establish_for_test(
            database.database_url(),
            Duration::from_secs(5),
        )
        .unwrap(),
    );
    database
}

fn allow_group(name: &str) -> GroupDraft {
    GroupDraft {
        name: name.into(),
        description: None,
        default_action: GroupAction::Allow,
        is_enabled: true,
        rules: vec![],
    }
}

#[tokio::test]
async fn trusted_lease_holds_one_snapshot_until_mutation_commits() {
    let database = current_database().await;
    let runtime = database.runtime();
    let access = Arc::new(
        UserModelAccessService::new(Arc::clone(&runtime))
            .await
            .unwrap(),
    );
    let before = access.trusted_lease().await.unwrap();
    let before_id = before.access_state_id();
    let target = ModelAccessTarget::Direct(PhysicalModelIdentity::try_new(11, 22).unwrap());
    assert_eq!(before.evaluate(7, target).physical, LayerDecision::Deny);

    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let pending = {
        let access = Arc::clone(&access);
        let runtime = Arc::clone(&runtime);
        tokio::spawn(async move {
            started_tx.send(()).unwrap();
            let fence = access.begin_mutation().await.unwrap();
            let group = UserGroupRepository::create(&runtime, allow_group("operators"), 100)
                .await
                .unwrap();
            let revision = access.finish_committed(fence).await.unwrap();
            (group, revision)
        })
    };
    started_rx.await.unwrap();
    assert!(
        !pending.is_finished(),
        "admission lease must hold the mutation fence"
    );
    drop(before);
    let (group, revision) = pending.await.unwrap();
    assert_ne!(revision, before_id);
    let after = access.trusted_lease().await.unwrap();
    assert_eq!(after.access_state_id(), revision);
    assert_eq!(after.snapshot().groups[0].state.id, group.state.id);
    drop(after);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn committed_publication_failure_stays_closed_until_explicit_recovery() {
    let database = current_database().await;
    let runtime = database.runtime();
    let access = UserModelAccessService::new(Arc::clone(&runtime))
        .await
        .unwrap();
    let fence = access.begin_mutation().await.unwrap();
    UserGroupRepository::create(&runtime, allow_group("operators"), 100)
        .await
        .unwrap();
    access.fail_next_publication_for_test();
    assert!(matches!(
        access.finish_committed(fence).await,
        Err(UserModelAccessError::CommittedButUnpublished)
    ));
    assert!(matches!(
        access.trusted_lease().await,
        Err(UserModelAccessError::Unavailable("stale"))
    ));
    let target = ModelAccessTarget::Direct(PhysicalModelIdentity::try_new(11, 22).unwrap());
    assert!(matches!(
        access.explain(7, target).await,
        Err(UserModelAccessError::Unavailable("stale"))
    ));
    assert!(matches!(
        access.begin_mutation().await,
        Err(UserModelAccessError::Unavailable("stale"))
    ));
    let recovered = access.recover().await.unwrap();
    assert_eq!(
        access.trusted_lease().await.unwrap().access_state_id(),
        recovered
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn failed_write_reloads_authoritative_snapshot_before_reopening() {
    let database = current_database().await;
    let runtime = database.runtime();
    let access = UserModelAccessService::new(Arc::clone(&runtime))
        .await
        .unwrap();
    let fence = access.begin_mutation().await.unwrap();
    assert!(matches!(
        UserGroupRepository::set_default(&runtime, 99, None, 100).await,
        Err(UserGroupRepositoryError::DefaultRevisionConflict)
    ));
    let recovered = access.finish_uncommitted(fence).await.unwrap();
    assert_eq!(
        access.trusted_lease().await.unwrap().access_state_id(),
        recovered
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn new_user_commit_without_publication_never_returns_a_successful_secret() {
    let database = current_database().await;
    let app = create_test_app_state(database.clone()).await;
    let group = app
        .user_group_admin()
        .create(allow_group("default users"), 100)
        .await
        .unwrap();
    app.user_group_admin()
        .set_default(
            0,
            Some(group.state.id),
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
    app.user_model_access().fail_next_publication_for_test();
    let error = app
        .auth()
        .create_user(CreateLoginUser {
            username: "publication_failure_user".into(),
            nickname: "Publication Failure".into(),
            currency: None,
            opening_balance_micros: 0,
        })
        .await
        .unwrap_err();
    let user_id = match error {
        CredentialMutationError::CommittedButUnpublished { user_id } => user_id,
        error => panic!("unexpected creation error: {error}"),
    };
    let runtime = database.runtime();
    let membership = UserGroupRepository::membership(runtime.as_ref(), user_id)
        .await
        .unwrap();
    assert_eq!(membership.group_ids, [group.state.id]);
    assert!(matches!(
        app.user_model_access().trusted_lease().await,
        Err(UserModelAccessError::Unavailable("stale"))
    ));
    let recovered = app.user_group_admin().recover().await.unwrap();
    assert_eq!(
        app.user_model_access()
            .trusted_lease()
            .await
            .unwrap()
            .access_state_id(),
        recovered
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn access_publish_revoke_failure_recovery_and_restart_are_distinct() {
    use cyder_domain::{credit::ManagerAmountMicros, user_group::MembershipDelta};
    let database = current_database().await;
    let runtime = database.runtime();
    let owner = cyder_database::user_auth::UserAuthRepository::create_user(
        &runtime,
        cyder_database::user_auth::CreateAuthenticatedUserInput {
            username: "access_owner".into(),
            nickname: "Access Owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            now_ms: 100,

            password_verifier: crate::native_test_support::PASSWORD_VERIFIER.into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
    )
    .await
    .unwrap()
    .user
    .id();
    let access = UserModelAccessService::new(Arc::clone(&runtime))
        .await
        .unwrap();
    let fence = access.begin_mutation().await.unwrap();
    let group = UserGroupRepository::create(&runtime, allow_group("Only grant"), 100)
        .await
        .unwrap();
    UserGroupRepository::patch_members(
        &runtime,
        owner,
        MembershipDelta {
            add_group_ids: vec![group.state.id],
            remove_group_ids: vec![],
        },
        101,
    )
    .await
    .unwrap();
    let granted_id = access.finish_committed(fence).await.unwrap();
    let target = ModelAccessTarget::Direct(PhysicalModelIdentity::try_new(11, 22).unwrap());
    let admitted = access
        .trusted_lease()
        .await
        .unwrap()
        .evaluate(owner, target);
    assert_eq!(admitted.physical, LayerDecision::DefaultAllow);
    let fence = access.begin_mutation().await.unwrap();
    UserGroupRepository::patch_members(
        &runtime,
        owner,
        MembershipDelta {
            add_group_ids: vec![],
            remove_group_ids: vec![group.state.id],
        },
        102,
    )
    .await
    .unwrap();
    access.fail_next_publication_for_test();
    assert!(matches!(
        access.finish_committed(fence).await,
        Err(UserModelAccessError::CommittedButUnpublished)
    ));
    assert!(matches!(
        access.trusted_lease().await,
        Err(UserModelAccessError::Unavailable("stale"))
    ));
    assert_eq!(
        admitted.physical,
        LayerDecision::DefaultAllow,
        "an earlier completed authorization decision is not cancelled"
    );
    let recovered = access.recover().await.unwrap();
    assert_ne!(recovered, granted_id);
    assert_eq!(
        access
            .trusted_lease()
            .await
            .unwrap()
            .evaluate(owner, target)
            .physical,
        LayerDecision::Deny
    );
    let restart = UserModelAccessService::new(Arc::clone(&runtime))
        .await
        .unwrap();
    assert_ne!(
        restart.trusted_lease().await.unwrap().access_state_id(),
        recovered
    );
    assert!(
        UserGroupRepository::membership(&runtime, owner)
            .await
            .unwrap()
            .group_ids
            .is_empty()
    );
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn access_publish_read_waits_for_the_complete_transaction_and_snapshot() {
    use std::{future::Future, task::Poll};
    let database = current_database().await;
    let runtime = database.runtime();
    let access = UserModelAccessService::new(Arc::clone(&runtime))
        .await
        .unwrap();
    let before = access.trusted_lease().await.unwrap().access_state_id();
    let fence = access.begin_mutation().await.unwrap();
    let group = UserGroupRepository::create(&runtime, allow_group("Published together"), 100)
        .await
        .unwrap();
    let pending = access.trusted_lease();
    tokio::pin!(pending);
    let observed = std::future::poll_fn(|cx| Poll::Ready(pending.as_mut().poll(cx))).await;
    assert!(matches!(observed, Poll::Pending));
    let published = access.finish_committed(fence).await.unwrap();
    assert_ne!(published, before);
    let lease = pending.await.unwrap();
    assert_eq!(lease.access_state_id(), published);
    assert_eq!(lease.snapshot().groups[0].state.id, group.state.id);
    drop(lease);
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn access_publish_failed_rollback_reload_and_generation_overflow_stay_closed() {
    let database = current_database().await;
    let runtime = database.runtime();
    let access = UserModelAccessService::new(Arc::clone(&runtime))
        .await
        .unwrap();
    let before = access.trusted_lease().await.unwrap().access_state_id();
    let fence = access.begin_mutation().await.unwrap();
    access.fail_next_publication_for_test();
    assert!(access.finish_uncommitted(fence).await.is_err());
    assert!(matches!(
        access.trusted_lease().await,
        Err(UserModelAccessError::Unavailable("stale"))
    ));
    let stored = UserGroupRepository::load_snapshot(&runtime).await.unwrap();
    let recovered = access.recover().await.unwrap();
    assert_ne!(before, recovered);
    let again = access.recover().await.unwrap();
    assert_ne!(again, recovered);
    assert_eq!(
        UserGroupRepository::load_snapshot(&runtime).await.unwrap(),
        stored,
        "reload publication does not mutate membership facts"
    );
    access.generation.store(u64::MAX, Ordering::Relaxed);
    let fence = access.begin_mutation().await.unwrap();
    assert!(matches!(
        access.finish_committed(fence).await,
        Err(UserModelAccessError::CommittedButUnpublished)
    ));
    assert!(matches!(
        access.trusted_lease().await,
        Err(UserModelAccessError::Unavailable("stale"))
    ));
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn access_publish_bootstrap_default_membership_before_releasing_tokens() {
    let database = current_database().await;
    let app = create_test_app_state(database.clone()).await;
    let group = app
        .user_group_admin()
        .create(allow_group("Bootstrap default"), 100)
        .await
        .unwrap();
    app.user_group_admin()
        .set_default(
            0,
            Some(group.state.id),
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
    app.user_model_access().fail_next_publication_for_test();
    assert!(matches!(
        app.auth()
            .bootstrap_admin("a sufficiently long bootstrap password 123")
            .await,
        Err(crate::service::auth::BootstrapError::OutcomeUnknown)
    ));
    let admin = cyder_database::user_auth::UserAuthRepository::load_by_username(
        &database.runtime(),
        "admin",
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        UserGroupRepository::membership(&database.runtime(), admin.user_id())
            .await
            .unwrap()
            .group_ids,
        [group.state.id]
    );
    assert!(matches!(
        app.user_model_access().trusted_lease().await,
        Err(UserModelAccessError::Unavailable("stale"))
    ));
    let recovered = app.user_model_access().recover().await.unwrap();
    assert_eq!(
        app.user_model_access()
            .trusted_lease()
            .await
            .unwrap()
            .access_state_id(),
        recovered
    );
    database.runtime().close_and_drain().await;
}
