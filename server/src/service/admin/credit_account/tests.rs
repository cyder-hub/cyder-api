use super::*;
use {
    crate::service::app_state::create_test_app_state,
    cyder_database::{
        TestDatabase,
        api_key::{CreateApiKeyCreditAccountPayload, CreateApiKeyPayload, RequiredNullable},
    },
    cyder_domain::enums::Action,
};

fn key_payload(name: &str, plan: Option<CreditReplenishmentPlanPayload>) -> CreateApiKeyPayload {
    CreateApiKeyPayload {
        name: name.to_string(),
        description: None,
        default_action: Some(Action::Allow),
        is_enabled: Some(true),
        expires_at: None,
        rate_limit_rpm: None,
        max_concurrent_requests: None,
        quota_daily_requests: None,
        quota_daily_tokens: None,
        quota_monthly_tokens: None,
        acl_rules: None,
        credit_account: CreateApiKeyCreditAccountPayload {
            currency_code: AccountCurrency::Cny,
            opening_balance_micros: 0,
            replenishment_plan: RequiredNullable(plan),
        },
    }
}

#[test]
fn admin_failure_contract_classifies_repository_errors_without_http_ownership() {
    assert_eq!(
        CreditAccountAdminError::Account(CreditAccountRepositoryError::AccountNotFound(17))
            .failure(),
        CreditAccountAdminFailure::NotFound("credit account 17 was not found".to_string())
    );
    assert_eq!(
        CreditAccountAdminError::Account(CreditAccountRepositoryError::CursorNotFound).failure(),
        CreditAccountAdminFailure::CursorNotFound
    );
    assert!(matches!(
        CreditAccountAdminError::Account(CreditAccountRepositoryError::InvalidInput("invalid"))
            .failure(),
        CreditAccountAdminFailure::Validation(message) if message.contains("invalid")
    ));
    assert_eq!(
        CreditAccountAdminError::Replenishment(CreditReplenishmentRepositoryError::PlanNotFound(
            23
        ))
        .failure(),
        CreditAccountAdminFailure::NotFound("credit account or plan 23 was not found".to_string())
    );
    assert_eq!(
        CreditAccountAdminError::MutationTask.failure(),
        CreditAccountAdminFailure::Unavailable
    );
}

#[tokio::test]
async fn manager_adjustment_idempotency_negative_balance_currency_gate_and_mutation_event_work() {
    let database = TestDatabase::new_sqlite_default("r76-credit-admin-adjust.sqlite").await;
    let app_state = create_test_app_state(database.clone()).await;
    let created = app_state
        .admin()
        .api_key
        .create_api_key(key_payload("credit-admin-adjust", None))
        .await
        .unwrap();
    let account_id = created.detail.credit_account.id;

    let changed = app_state
        .admin()
        .credit_account
        .change_currency(account_id, AccountCurrency::Usd, 0)
        .await
        .unwrap();
    assert_eq!(changed.currency_code, AccountCurrency::Usd);
    assert_eq!(changed.revision, 1);

    let operation_id = Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040611").unwrap();
    let added = app_state
        .admin()
        .credit_account
        .adjust(
            account_id,
            operation_id,
            CreditAdjustmentOperation::Add,
            ManagerAmountMicros::try_new(10).unwrap(),
            "operator correction".to_string(),
        )
        .await
        .unwrap();
    assert!(added.created);
    assert_eq!(added.receipt.operation_id, operation_id.to_string());
    assert_eq!(added.receipt.requested_amount_micros, 10);
    assert_eq!(added.receipt.applied_delta_micros, 10);
    assert_eq!(added.account.available_amount_micros, 10);
    assert_eq!(
        app_state
            .credit_runtime()
            .snapshot(account_id)
            .await
            .unwrap()
            .unwrap()
            .facts
            .available_amount_picos,
        10_000_000
    );
    let replay = app_state
        .admin()
        .credit_account
        .adjust(
            account_id,
            operation_id,
            CreditAdjustmentOperation::Add,
            ManagerAmountMicros::try_new(10).unwrap(),
            "operator correction".to_string(),
        )
        .await
        .unwrap();
    assert!(!replay.created);
    assert_eq!(replay.receipt, added.receipt);
    assert!(matches!(
        app_state
            .admin()
            .credit_account
            .adjust(
                account_id,
                operation_id,
                CreditAdjustmentOperation::Add,
                ManagerAmountMicros::try_new(11).unwrap(),
                "operator correction".to_string(),
            )
            .await,
        Err(CreditAccountAdminError::Account(
            CreditAccountRepositoryError::OperationConflict(_)
        ))
    ));

    let deducted = app_state
        .admin()
        .credit_account
        .adjust(
            account_id,
            Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040612").unwrap(),
            CreditAdjustmentOperation::Deduct,
            ManagerAmountMicros::try_new(20).unwrap(),
            "approved deduction".to_string(),
        )
        .await
        .unwrap();
    assert_eq!(deducted.account.available_amount_micros, -10);
    assert!(deducted.account.is_negative);
    assert_eq!(
        app_state
            .credit_runtime()
            .snapshot(account_id)
            .await
            .unwrap()
            .unwrap()
            .facts
            .available_amount_picos,
        -10_000_000
    );
    let set_zero = app_state
        .admin()
        .credit_account
        .adjust(
            account_id,
            Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040613").unwrap(),
            CreditAdjustmentOperation::SetTo,
            ManagerAmountMicros::try_new(0).unwrap(),
            "reset target to zero".to_string(),
        )
        .await
        .unwrap();
    assert_eq!(set_zero.account.available_amount_micros, 0);
    assert_eq!(set_zero.receipt.resulting_available_amount_micros, 0);
    assert!(!set_zero.account.is_negative);
    assert!(matches!(
        app_state
            .admin()
            .credit_account
            .change_currency(account_id, AccountCurrency::Cny, 1)
            .await,
        Err(CreditAccountAdminError::Account(
            CreditAccountRepositoryError::CurrencyChangeBlocked
        ))
    ));

    let events = app_state
        .admin()
        .credit_account
        .mutation_runner()
        .drain_mutation_events();
    let event = events
        .iter()
        .find(|event| event.event_name() == "manager.credit_account_adjusted")
        .expect("credit adjustment should emit a mutation event");
    assert!(event.fields().iter().any(|field| {
        field.key() == "credit_account_id" && field.value() == account_id.to_string()
    }));
    for forbidden in ["api_key_name", "timezone", "description", "message"] {
        assert!(event.fields().iter().all(|field| field.key() != forbidden));
    }
}

#[tokio::test]
async fn runtime_in_flight_count_blocks_currency_change_and_is_visible_in_detail() {
    let database = TestDatabase::new_sqlite_default("r76-credit-admin-in-flight.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let created = app_state
        .admin()
        .api_key
        .create_api_key(key_payload("credit-admin-in-flight", None))
        .await
        .unwrap();
    let account_id = created.detail.credit_account.id;
    let mut runtime_account = CreditAccountRepository::load(&app_state.database(), account_id)
        .await
        .unwrap()
        .unwrap();
    runtime_account.projection.revision = 1;
    runtime_account.projection.available_amount_picos = 1;
    app_state
        .credit_runtime()
        .publish_snapshot(&runtime_account)
        .await
        .unwrap();
    let lease = app_state.credit_runtime().admit(account_id).await.unwrap();

    let detail = app_state
        .admin()
        .credit_account
        .get_account(account_id)
        .await
        .unwrap();
    assert_eq!(detail.in_flight_count, 1);
    assert!(!detail.replenishment_timezone.is_empty());
    assert!(matches!(
        app_state
            .admin()
            .credit_account
            .change_currency(account_id, AccountCurrency::Usd, 0)
            .await,
        Err(CreditAccountAdminError::CurrencyChangeInFlight(1))
    ));

    lease.release().await;
    assert_eq!(
        app_state
            .credit_runtime()
            .snapshot(account_id)
            .await
            .unwrap()
            .unwrap()
            .in_flight_count,
        0
    );
}

#[tokio::test]
async fn api_key_create_and_delete_publish_open_then_closed_runtime_facts() {
    let database = TestDatabase::new_sqlite_default("r76-credit-api-key-runtime.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let created = app_state
        .admin()
        .api_key
        .create_api_key(key_payload("credit-api-key-runtime", None))
        .await
        .unwrap();
    let account_id = created.detail.credit_account.id;
    assert_eq!(
        app_state
            .credit_runtime()
            .snapshot(account_id)
            .await
            .unwrap()
            .unwrap()
            .facts
            .status,
        CreditAccountStatus::Open
    );

    app_state
        .admin()
        .api_key
        .delete_api_key(created.detail.id)
        .await
        .unwrap();
    assert_eq!(
        app_state
            .credit_runtime()
            .snapshot(account_id)
            .await
            .unwrap()
            .unwrap()
            .facts
            .status,
        CreditAccountStatus::Closed
    );
}

#[tokio::test]
async fn active_plan_blocks_currency_until_exact_revision_delete_disables_it() {
    let database = TestDatabase::new_sqlite_default("r76-credit-admin-plan.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let plan = CreditReplenishmentPlanPayload {
        mode: CreditReplenishmentMode::TopUpTo,
        interval: CreditReplenishmentInterval::Monthly,
        grant_amount_micros: None,
        cap_amount_micros: None,
        target_amount_micros: Some(100),
    };
    let created = app_state
        .admin()
        .api_key
        .create_api_key(key_payload("credit-admin-plan", Some(plan)))
        .await
        .unwrap();
    let account_id = created.detail.credit_account.id;
    assert!(matches!(
        app_state
            .admin()
            .credit_account
            .change_currency(account_id, AccountCurrency::Usd, 0)
            .await,
        Err(CreditAccountAdminError::Account(
            CreditAccountRepositoryError::CurrencyChangeBlocked
        ))
    ));
    assert!(matches!(
        app_state
            .admin()
            .credit_account
            .disable_plan(account_id, 2)
            .await,
        Err(CreditAccountAdminError::Replenishment(
            CreditReplenishmentRepositoryError::RevisionConflict {
                expected: 2,
                actual: 1
            }
        ))
    ));
    let disabled = app_state
        .admin()
        .credit_account
        .disable_plan(account_id, 1)
        .await
        .unwrap();
    assert!(!disabled.replenishment_plan.unwrap().enabled);
    let changed = app_state
        .admin()
        .credit_account
        .change_currency(account_id, AccountCurrency::Usd, 0)
        .await
        .unwrap();
    assert_eq!(changed.currency_code, AccountCurrency::Usd);
}
