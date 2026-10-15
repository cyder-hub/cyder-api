use std::sync::Arc;

use cyder_database::TestDatabase;
use cyder_domain::{credit::AccountCurrency, enums::Action, user::UserKeyOwnership};

use super::*;
use crate::service::{
    admin::user::{
        CreateUserKeyRequest, CreateUserRequest, UpdateUserRequest, UserKeyIssued, UserView,
    },
    app_state::{AppState, create_test_app_state},
};

#[path = "../../../../crates/database/tests/fixtures/user_foundation_baseline/mod.rs"]
#[allow(dead_code)]
mod baseline;
#[path = "../../../../crates/database/tests/fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod transition;

async fn candidate_state(file_name: &str) -> (TestDatabase, Arc<AppState>) {
    let database = TestDatabase::new_sqlite_default(file_name).await;
    baseline::seed(&database).await;
    assert!(transition::apply(&database, false).unwrap());
    transition::upgrade_current_for_key_tests(&database).await;
    transition::install_current_key_policy_for_test(&database, 100).await;
    let state = create_test_app_state(database.clone()).await;
    (database, state)
}

async fn create_user_key(
    state: &Arc<AppState>,
    username: &str,
    currency_code: AccountCurrency,
    key_enabled: bool,
    expires_at: Option<i64>,
) -> (UserView, UserKeyIssued) {
    let user = state
        .admin()
        .user
        .create_user(CreateUserRequest {
            username: username.to_owned(),
            nickname: username.to_owned(),
            currency_code,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let key = state
        .admin()
        .user
        .issue_key(
            user.id,
            CreateUserKeyRequest {
                name: format!("{username}_key"),
                description: None,
                is_enabled: key_enabled,
                expires_at,
            },
        )
        .await
        .unwrap();
    (user, key)
}

async fn drain(database: &TestDatabase, state: &Arc<AppState>) {
    state.evidence_writer().close_and_drain().await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn exact_user_wallet_balance_is_shared_across_keys_and_ignores_generation_limits() {
    let (database, state) = candidate_state("user-wallet-balance-exact.sqlite").await;
    let (user, first) =
        create_user_key(&state, "balance_shared", AccountCurrency::Cny, true, None).await;
    let second = state
        .admin()
        .user
        .issue_key(
            user.id,
            CreateUserKeyRequest {
                name: "second_key".into(),
                description: None,
                is_enabled: true,
                expires_at: None,
            },
        )
        .await
        .unwrap();
    database.execute_batch(format!(
        "UPDATE credit_balance_projection SET revision=revision+1,available_amount_picos=29050000000001,updated_at=updated_at+1 WHERE credit_account_id={}",
        user.wallet.account_id,
    )).await.unwrap();
    let before = baseline::accounting::snapshot::rows(
        &database,
        &format!(
            "SELECT CAST(revision AS TEXT)||':'||CAST(available_amount_picos AS TEXT) AS value FROM credit_balance_projection WHERE credit_account_id={}",
            user.wallet.account_id,
        ),
    );
    let governed = state
        .admin()
        .user
        .update_user(
            user.id,
            UpdateUserRequest {
                expected_policy_revision: user.policy_revision,
                expected_revision: user.revision,
                nickname: user.nickname.clone(),
                is_enabled: true,
                rate_limit_rpm: Some(1),
                max_concurrent_requests: Some(1),
            },
        )
        .await
        .unwrap();
    assert_eq!(governed.max_concurrent_requests, Some(1));
    let guard = state
        .user_governance()
        .begin_guard(UserKeyOwnership::try_new(user.id, first.key.id).unwrap())
        .await
        .unwrap();
    assert!(
        state
            .user_governance()
            .begin_guard(UserKeyOwnership::try_new(user.id, second.key.id).unwrap())
            .await
            .is_err()
    );
    for secret in [&first.api_key, &second.api_key] {
        assert_eq!(
            state.account_balance().query(&state, secret).await,
            Ok(AccountBalanceView {
                balance: "29.050000000001".into(),
                currency: AccountCurrency::Cny,
            })
        );
    }
    guard.finish().await.unwrap();
    let after = baseline::accounting::snapshot::rows(
        &database,
        &format!(
            "SELECT CAST(revision AS TEXT)||':'||CAST(available_amount_picos AS TEXT) AS value FROM credit_balance_projection WHERE credit_account_id={}",
            user.wallet.account_id,
        ),
    );
    assert_eq!(after, before);
    drain(&database, &state).await;
}

#[tokio::test]
async fn user_and_key_lifecycle_are_enforced_for_balance_queries() {
    let (database, state) = candidate_state("user-wallet-balance-lifecycle.sqlite").await;
    let (_, disabled_key) = create_user_key(
        &state,
        "balance_key_disabled",
        AccountCurrency::Usd,
        false,
        Some(1),
    )
    .await;
    assert_eq!(
        state
            .account_balance()
            .query(&state, &disabled_key.api_key)
            .await,
        Err(AccountBalanceError::ApiKeyDisabled)
    );
    let (_, expired_key) = create_user_key(
        &state,
        "balance_key_expired",
        AccountCurrency::Usd,
        true,
        Some(1),
    )
    .await;
    assert_eq!(
        state
            .account_balance()
            .query(&state, &expired_key.api_key)
            .await,
        Err(AccountBalanceError::ApiKeyExpired)
    );
    let (disabled_user, user_key) = create_user_key(
        &state,
        "balance_user_disabled",
        AccountCurrency::Usd,
        true,
        None,
    )
    .await;
    state
        .admin()
        .user
        .update_user(
            disabled_user.id,
            UpdateUserRequest {
                expected_policy_revision: disabled_user.policy_revision,
                expected_revision: disabled_user.revision,
                nickname: disabled_user.nickname,
                is_enabled: false,
                rate_limit_rpm: None,
                max_concurrent_requests: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        state
            .account_balance()
            .query(&state, &user_key.api_key)
            .await,
        Err(AccountBalanceError::ApiKeyDisabled)
    );
    let (revoked_user, revoked) =
        create_user_key(&state, "balance_revoked", AccountCurrency::Cny, true, None).await;
    state
        .admin()
        .user
        .revoke_key(revoked_user.id, revoked.key.id, revoked.key.revision)
        .await
        .unwrap();
    assert_eq!(
        state
            .account_balance()
            .query(&state, &revoked.api_key)
            .await,
        Err(AccountBalanceError::InvalidApiKey)
    );
    let (rotated_user, old) =
        create_user_key(&state, "balance_rotated", AccountCurrency::Cny, true, None).await;
    let rotated = state
        .admin()
        .user
        .rotate_key(rotated_user.id, old.key.id, old.key.revision)
        .await
        .unwrap();
    assert_eq!(
        state.account_balance().query(&state, &old.api_key).await,
        Err(AccountBalanceError::InvalidApiKey)
    );
    assert!(
        state
            .account_balance()
            .query(&state, &rotated.api_key)
            .await
            .is_ok()
    );
    assert_eq!(
        state
            .account_balance()
            .query(&state, "not-a-cyder-key")
            .await,
        Err(AccountBalanceError::InvalidApiKey)
    );
    drain(&database, &state).await;
}

#[tokio::test]
async fn missing_user_projection_shutdown_and_database_close_fail_closed() {
    let (database, state) = candidate_state("user-wallet-balance-fail-closed.sqlite").await;
    let (user, key) =
        create_user_key(&state, "balance_missing", AccountCurrency::Cny, true, None).await;
    database
        .execute_batch(format!(
            "DELETE FROM credit_balance_projection WHERE credit_account_id={}",
            user.wallet.account_id
        ))
        .await
        .unwrap();
    assert_eq!(
        state.account_balance().query(&state, &key.api_key).await,
        Err(AccountBalanceError::AccountUnavailable)
    );
    state
        .proxy_lifecycle()
        .begin_shutdown(crate::service::lifecycle::ShutdownCause::ExternalSignal);
    assert_eq!(
        state.account_balance().query(&state, &key.api_key).await,
        Err(AccountBalanceError::ServiceUnavailable)
    );
    drain(&database, &state).await;

    let (closed_database, closed_state) =
        candidate_state("user-wallet-balance-closed.sqlite").await;
    let (_, closed_key) = create_user_key(
        &closed_state,
        "balance_closed",
        AccountCurrency::Cny,
        true,
        None,
    )
    .await;
    closed_state.evidence_writer().close_and_drain().await;
    assert!(closed_database.runtime().close_and_drain().await.completed);
    assert_eq!(
        closed_state
            .account_balance()
            .query(&closed_state, &closed_key.api_key)
            .await,
        Err(AccountBalanceError::ServiceUnavailable)
    );
}

#[tokio::test]
async fn balance_queries_follow_each_user_account_without_cross_owner_leakage() {
    let (database, state) = candidate_state("user-wallet-balance-isolation.sqlite").await;
    let (first, first_key) =
        create_user_key(&state, "balance_first", AccountCurrency::Cny, true, None).await;
    let (second, second_key) =
        create_user_key(&state, "balance_second", AccountCurrency::Usd, true, None).await;
    database.execute_batch(format!(
        "UPDATE credit_balance_projection SET revision=revision+1,available_amount_picos=1,updated_at=updated_at+1 WHERE credit_account_id={};UPDATE credit_balance_projection SET revision=revision+1,available_amount_picos=-1,updated_at=updated_at+1 WHERE credit_account_id={}",
        first.wallet.account_id, second.wallet.account_id,
    )).await.unwrap();
    assert_eq!(
        state
            .account_balance()
            .query(&state, &first_key.api_key)
            .await
            .unwrap(),
        AccountBalanceView {
            balance: "0.000000000001".into(),
            currency: AccountCurrency::Cny,
        }
    );
    assert_eq!(
        state
            .account_balance()
            .query(&state, &second_key.api_key)
            .await
            .unwrap(),
        AccountBalanceView {
            balance: "-0.000000000001".into(),
            currency: AccountCurrency::Usd,
        }
    );
    drain(&database, &state).await;
}
