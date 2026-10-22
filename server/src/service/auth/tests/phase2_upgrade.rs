use super::*;
use cyder_database::test_support::SqliteFixtureConnection;

#[tokio::test]
async fn phase2_upgrade_revokes_live_access_refresh_and_approval_without_changing_credentials() {
    let database =
        TestDatabase::new_sqlite_source16_default("phase2-live-auth-cutover.sqlite").await;
    fixture::install_current_upgrade_source(
        &database,
        fixture::Case {
            totp: fixture::TotpCase::Disabled,
            ..fixture::Case::retained()
        },
    )
    .await;
    assert!(
        database
            .apply_candidate_user_login(AccountCurrency::Usd, NOW * 1000, CandidateFailure::None)
            .unwrap()
    );
    let mut conn = SqliteFixtureConnection::connect(database.database_url()).unwrap();
    conn.historical_prefix(28).unwrap();
    drop(conn);
    let clock = Arc::new(AtomicI64::new(NOW));
    let auth = service_with_time(&database, Arc::clone(&clock));
    let PasswordLoginResult::Authenticated(old) = auth
        .login_user_password(SOURCE, "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("unbound retained admin")
    };
    let context = auth.validate_access(&old.access_token).await.unwrap();
    let before = UserAuthRepository::load(&database.runtime(), context.user_id)
        .await
        .unwrap();
    let ticket = auth
        .reauthenticate_user_ticket(
            SOURCE,
            &old.access_token,
            UserReauthScope::UserCreate,
            UserReauthCredential::Password("r103 synthetic manager password"),
        )
        .await
        .unwrap();
    drop(cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(database.database_url(),std::time::Duration::from_secs(5),database.runtime().id_generator().as_ref(),AccountCurrency::Usd).unwrap());
    assert_eq!(
        auth.validate_access(&old.access_token).await.err(),
        Some(UserSessionError::Invalid)
    );
    assert_eq!(
        auth.refresh_with_token(&old.refresh_token).await.err(),
        Some(UserSessionError::Invalid)
    );
    assert_eq!(
        auth.access_for_mediator(&old.mediator_token).await.err(),
        Some(UserSessionError::Invalid)
    );
    assert!(
        auth.consume_user_approval(&old.access_token, UserReauthScope::UserCreate, ticket)
            .await
            .is_err(),
        "an approval still held in the old service cannot outlive its revoked session"
    );
    let PasswordLoginResult::Authenticated(fresh) = auth
        .login_user_password(SOURCE, "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("retained password remains usable")
    };
    assert_eq!(
        UserAuthRepository::load(&database.runtime(), context.user_id)
            .await
            .unwrap(),
        before
    );
    assert!(
        auth.consume_user_approval(&fresh.access_token, UserReauthScope::UserCreate, ticket)
            .await
            .is_err(),
        "a new session cannot adopt the old ticket"
    );
    let fresh_ticket = auth
        .reauthenticate_user_ticket(
            SOURCE,
            &fresh.access_token,
            UserReauthScope::UserCreate,
            UserReauthCredential::Password("r103 synthetic manager password"),
        )
        .await
        .unwrap();
    assert!(
        auth.consume_user_approval(
            &fresh.access_token,
            UserReauthScope::UserCreate,
            fresh_ticket
        )
        .await
        .is_ok()
    );
    drop(cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(database.database_url(),std::time::Duration::from_secs(5),database.runtime().id_generator().as_ref(),AccountCurrency::Usd).unwrap());
    assert!(
        auth.validate_access(&fresh.access_token).await.is_ok(),
        "routine startup does not repeat the upgrade cutover"
    );
    assert!(database.runtime().close_and_drain().await.completed);
}
