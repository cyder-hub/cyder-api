use super::*;
use crate::service::operation_audit::VerifiedOperationActor;
use cyder_domain::user::UserOperation;
use tokio::sync::Notify;

async fn setup(
    database: &TestDatabase,
) -> (AuthService, UserAuthTokenPair, VerifiedOperationActor) {
    seed_options(
        database,
        fixture::Seed {
            totp: fixture::TotpSeed::Disabled,
            ..fixture::Seed::default()
        },
    )
    .await;
    let service = service(database);
    let PasswordLoginResult::Authenticated(admin) = service
        .login_user_password(SOURCE, "admin", "synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("admin login")
    };
    let context = service.validate_access(&admin.access_token).await.unwrap();
    let actor =
        VerifiedOperationActor::from_test_context(&context, UserOperation::UserManagement).unwrap();
    database.execute_batch("CREATE TRIGGER owned_user_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;").await.unwrap();
    (service, admin, actor)
}
fn assert_no_logs(database: &TestDatabase) {
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        ["0"]
    );
}
fn create(name: &str) -> CreateLoginUser {
    CreateLoginUser {
        username: name.into(),
        nickname: name.into(),
        currency: Some(AccountCurrency::Usd),
        opening_balance_micros: 25,
    }
}
#[tokio::test]
async fn create_finishes_owned_publication_after_cancellation_with_logging_unavailable() {
    let database = TestDatabase::new_sqlite_default("owned-user-create-audit.sqlite").await;
    let (mut service, _admin, actor) = setup(&database).await;
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let completed = Arc::new(Notify::new());
    service.publish_user = Arc::new({
        let entered = entered.clone();
        let release = release.clone();
        let completed = completed.clone();
        move |_| {
            let entered = entered.clone();
            let release = release.clone();
            let completed = completed.clone();
            Box::pin(async move {
                entered.notify_one();
                release.notified().await;
                completed.notify_one();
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
    assert_no_logs(&database);
    response.abort();
    assert!(response.await.unwrap_err().is_cancelled());
    release.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(10), completed.notified())
        .await
        .unwrap();
    assert_no_logs(&database);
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
    let database = TestDatabase::new_sqlite_default("user-create-saved-audit.sqlite").await;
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
    assert_no_logs(&database);
    let saved = cyder_database::user::UserRepository::get(&database, user_id)
        .await
        .unwrap();
    assert_eq!(
        saved.user.identity().username().as_str(),
        "saved_audited_user"
    );
    assert_eq!(saved.wallet.amounts().available(), 25_000_000);
    database.runtime().close_and_drain().await;
}

pub(super) fn selected_records(database: &TestDatabase) -> Vec<serde_json::Value> {
    rows(database,"SELECT json_object('kind',operation_kind,'result',result,'target',CAST(target_id AS TEXT),'detail',json(detail_json)) AS value FROM operation_audit ORDER BY id").into_iter().map(|row| {let value:serde_json::Value=serde_json::from_str(&row).unwrap();cyder_domain::operation_audit::records::RecordDetail::decode(value["detail"].to_string().as_bytes()).unwrap();value}).collect()
}
#[tokio::test]
async fn management_user_creation_and_password_reset_record_once_without_one_time_secret_or_log_dependency()
 {
    let database = TestDatabase::new_sqlite_default("selected-auth-credentials.sqlite").await;
    let (mut service, _admin, actor) = setup(&database).await;
    database
        .execute_batch("DROP TRIGGER owned_user_log_fault;")
        .await
        .unwrap();
    let issued = service
        .create_user_audited(&actor, create("selected_auth_owner"))
        .await
        .unwrap();
    let records = selected_records(&database);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["kind"], "USER_CREATE");
    assert_eq!(records[0]["target"], issued.user_id.to_string());
    let reset = service
        .reset_user_password_audited(
            &actor,
            ResetUserPassword {
                user_id: issued.user_id,
                expected_credential_revision: issued.credential_revision,
            },
        )
        .await
        .unwrap();
    assert_eq!(reset.credential_revision, 2);
    let records = selected_records(&database);
    assert_eq!(records.len(), 2);
    assert_eq!(records[1]["kind"], "USER_PASSWORD_RESET");
    assert_eq!(
        records[1]["detail"]["content"]["changes"]["lifecycle"],
        serde_json::json!(["SESSIONS_INVALIDATED"])
    );
    let rendered = serde_json::to_string(&records).unwrap();
    assert!(!rendered.contains(issued.password.expose()));
    assert!(!rendered.contains(reset.password.expose()));
    assert!(!rendered.contains("argon2"));
    assert!(
        service
            .reset_user_password_audited(
                &actor,
                ResetUserPassword {
                    user_id: issued.user_id,
                    expected_credential_revision: 1
                }
            )
            .await
            .is_err()
    );
    assert_eq!(
        selected_records(&database)[2]["detail"]["content"]["reason"],
        "CONFLICT"
    );
    service.publish_user = Arc::new(|_| Box::pin(async { Err("private publish detail".into()) }));
    assert!(matches!(
        service
            .create_user_audited(&actor, create("selected_auth_saved"))
            .await,
        Err(CredentialMutationError::CommittedButUnpublished { .. })
    ));
    let records = selected_records(&database);
    assert_eq!(records.len(), 4);
    assert_eq!(records[3]["result"], "SUCCESS");
    assert_eq!(
        records[3]["detail"]["content"]["post_commit_failure"],
        "CACHE_SYNCHRONIZATION_FAILED"
    );
    assert!(
        !serde_json::to_string(&records)
            .unwrap()
            .contains("private publish detail")
    );
    database.execute_batch("CREATE TRIGGER selected_auth_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic log fault'); END;").await.unwrap();
    service
        .reset_user_password_audited(
            &actor,
            ResetUserPassword {
                user_id: issued.user_id,
                expected_credential_revision: 2,
            },
        )
        .await
        .unwrap();
    assert_eq!(selected_records(&database).len(), 4);
    assert_eq!(
        UserAuthRepository::summary(&database, issued.user_id)
            .await
            .unwrap()
            .credential_revision,
        3
    );
    database
        .execute_batch("DROP TRIGGER selected_auth_fault;")
        .await
        .unwrap();
    let reset_owner = cyder_database::user_auth::UserAuthRepository::create_user(
        &database,
        cyder_database::user_auth::CreateAuthenticatedUserInput {
            username: "selected_reset_owner".into(),
            nickname: "Passwordless".into(),
            currency: AccountCurrency::Usd,
            opening_balance: cyder_domain::credit::ManagerAmountMicros::try_new(0).unwrap(),
            now_ms: NOW * 1000,

            password_verifier: crate::native_test_support::PASSWORD_VERIFIER.into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
    )
    .await
    .unwrap();
    service
        .reset_user_password_audited(
            &actor,
            ResetUserPassword {
                user_id: reset_owner.user.id(),
                expected_credential_revision: reset_owner.credential_revision,
            },
        )
        .await
        .unwrap();
    let records = selected_records(&database);
    assert_eq!(records.len(), 5);
    assert_eq!(
        records[4]["detail"]["content"]["changes"]["secrets"][0]["action"],
        "REPLACED"
    );
    database.runtime().close_and_drain().await;
}
