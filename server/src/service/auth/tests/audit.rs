use super::*;
use crate::service::operation_audit::VerifiedOperationActor;
use cyder_domain::user::UserOperation;
use tokio::sync::Notify;

async fn setup(
    database: &TestDatabase,
) -> (AuthService, UserAuthTokenPair, VerifiedOperationActor) {
    candidate_with_case(
        database,
        fixture::Case {
            totp: fixture::TotpCase::Disabled,
            ..fixture::Case::retained()
        },
    )
    .await;
    let service = service(database);
    let PasswordLoginResult::Authenticated(admin) = service
        .login_user_password(SOURCE, "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("admin login")
    };
    let context = service.validate_access(&admin.access_token).await.unwrap();
    let actor =
        VerifiedOperationActor::from_test_context(&context, UserOperation::UserManagement).unwrap();
    (service, admin, actor)
}
fn phases(database: &TestDatabase, kind: &str) -> Vec<String> {
    rows(
        database,
        &format!(
            "SELECT s.phase AS value FROM operation_audit a JOIN operation_audit_stage s ON s.operation_id=a.id WHERE a.operation_kind='{kind}' ORDER BY a.id,s.sequence"
        ),
    )
}
fn create(name: &str) -> CreateLoginUser {
    CreateLoginUser {
        username: name.into(),
        nickname: name.into(),
        currency: Some(AccountCurrency::Usd),
        opening_balance_micros: 25,
    }
}
async fn await_phases(database: &TestDatabase, kind: &str, expected: &[&str]) {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if phases(database, kind) == expected {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn create_audit_and_publication_finish_after_the_http_caller_is_cancelled() {
    let database =
        TestDatabase::new_sqlite_source16_default("owned-user-create-audit.sqlite").await;
    let (mut service, _admin, actor) = setup(&database).await;
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    service.publish_user = Arc::new({
        let entered = entered.clone();
        let release = release.clone();
        move |_| {
            let entered = entered.clone();
            let release = release.clone();
            Box::pin(async move {
                entered.notify_one();
                release.notified().await;
                Ok(())
            })
        }
    });
    let response = tokio::spawn(async move {
        service
            .create_user_audited(&actor, create("owned_audited_user"))
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(20), entered.notified())
        .await
        .unwrap();
    assert_eq!(phases(&database, "USER_CREATE"), ["COMMITTED"]);
    response.abort();
    assert!(response.await.unwrap_err().is_cancelled());
    release.notify_one();
    await_phases(
        &database,
        "USER_CREATE",
        &["COMMITTED", "RUNTIME_SYNCHRONIZED"],
    )
    .await;
    assert_eq!(
        rows(
            &database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM users WHERE username='owned_audited_user'"
        ),
        ["1"]
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn user_create_reports_saved_identity_and_keeps_commit_when_publication_fails() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-create-saved-audit.sqlite").await;
    let (mut service, _admin, actor) = setup(&database).await;
    service.publish_user =
        Arc::new(|_| Box::pin(async { Err("synthetic publication failure".into()) }));
    let error = service
        .create_user_audited(&actor, create("saved_audited_user"))
        .await
        .unwrap_err();
    let CredentialMutationError::CommittedButUnpublished { user_id } = error else {
        panic!("expected saved result")
    };
    assert!(user_id > 0);
    assert_eq!(
        phases(&database, "USER_CREATE"),
        ["COMMITTED", "COMMITTED_SYNC_FAILED"]
    );
    database.runtime().close_and_drain().await;
}
