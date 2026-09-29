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
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            AccountCurrency::Usd,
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
    assert_eq!(before.access_revision(), 0);
    let target = ModelAccessTarget::Direct(PhysicalModelIdentity::try_new(11, 22).unwrap());
    assert_eq!(before.evaluate(7, target).physical, LayerDecision::Deny);

    let pending = {
        let access = Arc::clone(&access);
        let runtime = Arc::clone(&runtime);
        tokio::spawn(async move {
            let fence = access.begin_mutation().await.unwrap();
            let group = UserGroupRepository::create(&runtime, allow_group("operators"), 100)
                .await
                .unwrap();
            let revision = access.finish_committed(fence).await.unwrap();
            (group, revision)
        })
    };
    tokio::task::yield_now().await;
    assert!(
        !pending.is_finished(),
        "admission lease must hold the mutation fence"
    );
    drop(before);
    let (group, revision) = pending.await.unwrap();
    assert_eq!(revision, 1);
    let after = access.trusted_lease().await.unwrap();
    assert_eq!(after.access_revision(), 1);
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
    assert_eq!(access.recover().await.unwrap(), 1);
    assert_eq!(access.trusted_lease().await.unwrap().access_revision(), 1);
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
        Err(UserGroupRepositoryError::AccessRevisionConflict)
    ));
    assert_eq!(access.finish_uncommitted(fence).await.unwrap(), 0);
    assert_eq!(access.trusted_lease().await.unwrap().access_revision(), 0);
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
        .set_default(1, Some(group.state.id), 101)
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
    assert_eq!(app.user_group_admin().recover().await.unwrap(), 3);
    database.runtime().close_and_drain().await;
}
