use cyder_database::{
    TestDatabase,
    api_key::{ApiKeyRepository, CreateApiKeyCreditAccountPayload, CreateApiKeyPayload},
    credit_account::CreditAccountRepository,
};
use cyder_domain::{credit::AccountCurrency, enums::Action};

use super::*;
use crate::service::app_state::create_test_app_state;

fn payload(
    name: &str,
    currency: AccountCurrency,
    is_enabled: bool,
    expires_at: Option<i64>,
) -> CreateApiKeyPayload {
    CreateApiKeyPayload {
        name: name.to_string(),
        description: None,
        default_action: Some(Action::Allow),
        is_enabled: Some(is_enabled),
        expires_at,
        rate_limit_rpm: Some(1),
        max_concurrent_requests: Some(1),
        quota_daily_requests: Some(1),
        quota_daily_tokens: Some(1),
        quota_monthly_tokens: Some(1),
        acl_rules: None,
        credit_account: CreateApiKeyCreditAccountPayload::zero_balance_for_test(currency),
    }
}

async fn create_verifier_only_key(
    database: &TestDatabase,
    name: &str,
    currency: AccountCurrency,
    is_enabled: bool,
    expires_at: Option<i64>,
) -> cyder_database::api_key::ApiKeyDetailWithSecret {
    ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &payload(name, currency, is_enabled, expires_at),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn exact_balance_ignores_generation_governance_and_has_no_financial_side_effect() {
    let database = TestDatabase::new_sqlite_default("account-balance-service-exact.sqlite").await;
    let created =
        create_verifier_only_key(&database, "exact", AccountCurrency::Cny, true, None).await;
    let account_id = created.detail.credit_account.id;
    database
        .execute_unbounded_fixture_batch(format!(
            "UPDATE credit_balance_projection
                SET revision = revision + 1,
                    available_amount_picos = 29050000000001,
                    updated_at = updated_at + 1
              WHERE credit_account_id = {account_id}"
        ))
        .await;
    let before = CreditAccountRepository::load(database.runtime().as_ref(), account_id)
        .await
        .unwrap()
        .unwrap();
    let app_state = create_test_app_state(database.clone()).await;

    let cached = app_state
        .catalog()
        .get_api_key(&created.reveal.api_key)
        .await
        .unwrap()
        .unwrap();
    let lease = app_state
        .api_key_governance()
        .try_begin_api_key_request(&cached)
        .await
        .unwrap()
        .expect("the first governed request should hold the only concurrency lease");
    assert!(
        app_state
            .api_key_governance()
            .try_begin_api_key_request(&cached)
            .await
            .is_err(),
        "generation admission must already be exhausted"
    );

    assert_eq!(
        app_state
            .account_balance()
            .query(&app_state, &created.reveal.api_key)
            .await,
        Ok(AccountBalanceView {
            balance: "29.050000000001".to_string(),
            currency: AccountCurrency::Cny,
        })
    );
    let after = CreditAccountRepository::load(database.runtime().as_ref(), account_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after, before);
    app_state
        .api_key_governance()
        .release_api_key_request_lease(lease)
        .await
        .unwrap();
}

#[tokio::test]
async fn lifecycle_classification_preserves_deleted_disabled_and_expired_precedence() {
    let database = TestDatabase::new_sqlite_default("account-balance-service-auth.sqlite").await;
    let disabled = create_verifier_only_key(
        &database,
        "disabled-expired",
        AccountCurrency::Usd,
        false,
        Some(1),
    )
    .await;
    let expired =
        create_verifier_only_key(&database, "expired", AccountCurrency::Usd, true, Some(1)).await;
    let deleted =
        create_verifier_only_key(&database, "deleted", AccountCurrency::Usd, true, None).await;
    let revoked =
        create_verifier_only_key(&database, "revoked", AccountCurrency::Usd, true, None).await;
    let revoked_old_secret = revoked.reveal.api_key.clone();
    let app_state = create_test_app_state(database).await;

    assert_eq!(
        app_state
            .account_balance()
            .query(&app_state, &disabled.reveal.api_key)
            .await,
        Err(AccountBalanceError::ApiKeyDisabled)
    );
    assert_eq!(
        app_state
            .account_balance()
            .query(&app_state, &expired.reveal.api_key)
            .await,
        Err(AccountBalanceError::ApiKeyExpired)
    );

    app_state
        .admin()
        .api_key
        .delete_api_key(deleted.detail.id)
        .await
        .unwrap();
    assert_eq!(
        app_state
            .account_balance()
            .query(&app_state, &deleted.reveal.api_key)
            .await,
        Err(AccountBalanceError::InvalidApiKey)
    );

    app_state
        .admin()
        .api_key
        .rotate_api_key(revoked.detail.id)
        .await
        .unwrap();
    assert_eq!(
        app_state
            .account_balance()
            .query(&app_state, &revoked_old_secret)
            .await,
        Err(AccountBalanceError::InvalidApiKey)
    );
    assert_eq!(
        app_state
            .account_balance()
            .query(&app_state, "not-a-cyder-key")
            .await,
        Err(AccountBalanceError::InvalidApiKey)
    );
}

#[tokio::test]
async fn missing_projection_restart_shutdown_and_database_close_fail_closed() {
    let missing_db =
        TestDatabase::new_sqlite_default("account-balance-service-unavailable.sqlite").await;
    let missing =
        create_verifier_only_key(&missing_db, "missing", AccountCurrency::Cny, true, None).await;
    missing_db
        .execute_unbounded_fixture_batch(format!(
            "DELETE FROM credit_balance_projection WHERE credit_account_id = {}",
            missing.detail.credit_account.id
        ))
        .await;
    let missing_state = create_test_app_state(missing_db).await;
    assert_eq!(
        missing_state
            .account_balance()
            .query(&missing_state, &missing.reveal.api_key)
            .await,
        Err(AccountBalanceError::AccountUnavailable)
    );

    let restart_db =
        TestDatabase::new_sqlite_default("account-balance-service-restart.sqlite").await;
    let restart_key =
        create_verifier_only_key(&restart_db, "restart", AccountCurrency::Cny, true, None).await;
    let restart_state = create_test_app_state(restart_db).await;
    restart_state
        .portable_config_runtime()
        .mark_restart_required();
    assert_eq!(
        restart_state
            .account_balance()
            .query(&restart_state, &restart_key.reveal.api_key)
            .await,
        Err(AccountBalanceError::ServiceUnavailable)
    );

    let shutdown_db =
        TestDatabase::new_sqlite_default("account-balance-service-shutdown.sqlite").await;
    let shutdown_key =
        create_verifier_only_key(&shutdown_db, "shutdown", AccountCurrency::Cny, true, None).await;
    let shutdown_state = create_test_app_state(shutdown_db).await;
    shutdown_state
        .proxy_lifecycle()
        .begin_shutdown(crate::service::lifecycle::ShutdownCause::ExternalSignal);
    assert_eq!(
        shutdown_state
            .account_balance()
            .query(&shutdown_state, &shutdown_key.reveal.api_key)
            .await,
        Err(AccountBalanceError::ServiceUnavailable)
    );

    let closed_db = TestDatabase::new_sqlite_default("account-balance-service-closed.sqlite").await;
    let closed_key =
        create_verifier_only_key(&closed_db, "closed", AccountCurrency::Cny, true, None).await;
    let closed_state = create_test_app_state(closed_db.clone()).await;
    assert!(closed_db.runtime().close_and_drain().await.completed);
    assert_eq!(
        closed_state
            .account_balance()
            .query(&closed_state, &closed_key.reveal.api_key)
            .await,
        Err(AccountBalanceError::ServiceUnavailable)
    );
}

#[tokio::test]
async fn metadata_mutation_does_not_allow_cross_account_reads() {
    let database =
        TestDatabase::new_sqlite_default("account-balance-service-isolation.sqlite").await;
    let first =
        create_verifier_only_key(&database, "first", AccountCurrency::Cny, true, None).await;
    let second =
        create_verifier_only_key(&database, "second", AccountCurrency::Usd, true, None).await;
    database
        .execute_unbounded_fixture_batch(format!(
            "UPDATE credit_balance_projection
                SET revision = revision + 1, available_amount_picos = 1, updated_at = updated_at + 1
              WHERE credit_account_id = {};
             UPDATE credit_balance_projection
                SET revision = revision + 1, available_amount_picos = -1, updated_at = updated_at + 1
              WHERE credit_account_id = {};",
            first.detail.credit_account.id, second.detail.credit_account.id
        ))
        .await;
    let app_state = create_test_app_state(database).await;

    assert_eq!(
        app_state
            .account_balance()
            .query(&app_state, &first.reveal.api_key)
            .await
            .unwrap(),
        AccountBalanceView {
            balance: "0.000000000001".to_string(),
            currency: AccountCurrency::Cny,
        }
    );
    assert_eq!(
        app_state
            .account_balance()
            .query(&app_state, &second.reveal.api_key)
            .await
            .unwrap(),
        AccountBalanceView {
            balance: "-0.000000000001".to_string(),
            currency: AccountCurrency::Usd,
        }
    );
}
