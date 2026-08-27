use super::*;
use crate::{
    database::{
        TestDatabase, credit_account::CreditAccountRepository,
        credit_replenishment::CreditReplenishmentRepository,
    },
    domain::credit::CreditReplenishmentPlanPayload,
    schema::enum_def::{CreditReplenishmentInterval, CreditReplenishmentMode},
};

fn aggregate_payload(
    name: &str,
    opening_balance_micros: i64,
    plan: Option<CreditReplenishmentPlanPayload>,
) -> CreateApiKeyPayload {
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
            currency_code: AccountCurrency::Usd,
            opening_balance_micros,
            replenishment_plan: RequiredNullable(plan),
        },
    }
}

#[test]
fn ordinary_api_key_projection_does_not_select_secret_columns() {
    use crate::database::api_key::_postgres_model::ApiKeyDb as PostgresApiKeyDb;
    use crate::database::api_key::_sqlite_model::ApiKeyDb as SqliteApiKeyDb;

    let sqlite_query =
        crate::database::_sqlite_schema::api_key::table.select(SqliteApiKeyDb::as_select());
    let sqlite_sql = diesel::debug_query::<diesel::sqlite::Sqlite, _>(&sqlite_query).to_string();
    let postgres_query =
        crate::database::_postgres_schema::api_key::table.select(PostgresApiKeyDb::as_select());
    let postgres_sql = diesel::debug_query::<diesel::pg::Pg, _>(&postgres_query).to_string();

    for sql in [sqlite_sql, postgres_sql] {
        for secret_column in [
            "secret_ciphertext",
            "secret_nonce",
            "secret_format_version",
            "secret_key_fingerprint",
        ] {
            assert!(
                !sql.contains(secret_column),
                "ordinary api key projection selected {secret_column}: {sql}"
            );
        }
    }
}

#[test]
fn update_payload_distinguishes_explicit_null_from_missing_fields() {
    let payload: UpdateApiKeyMetadataPayload = serde_json::from_value(serde_json::json!({
        "quota_daily_requests": null,
    }))
    .expect("payload should deserialize");

    assert_eq!(payload.quota_daily_requests, Some(None));

    let missing_payload: UpdateApiKeyMetadataPayload =
        serde_json::from_value(serde_json::json!({})).expect("missing payload should deserialize");

    assert_eq!(missing_payload.quota_daily_requests, None);
}

#[test]
fn hash_prefix_and_last4_are_stable() {
    let secret = "cyder-abcdefghijklmnopqrstuvwxyz";
    assert_eq!(
        hash_api_key(secret),
        "c7355742a8aca380b74ca3a9daa93a237389768aaa09aa08ad30b05d437addae"
    );
    assert_eq!(key_prefix(secret), "cyder-abcdef");
    assert_eq!(key_last4(secret), "wxyz");
}

#[test]
fn create_payload_requires_credit_account_and_explicit_nullable_plan() {
    let missing_account = serde_json::json!({ "name": "missing-account" });
    assert!(serde_json::from_value::<CreateApiKeyPayload>(missing_account).is_err());

    let missing_plan = serde_json::json!({
        "name": "missing-plan",
        "credit_account": {
            "currency_code": "USD",
            "opening_balance_micros": 0
        }
    });
    assert!(serde_json::from_value::<CreateApiKeyPayload>(missing_plan).is_err());

    let explicit_null = serde_json::json!({
        "name": "explicit-null-plan",
        "credit_account": {
            "currency_code": "USD",
            "opening_balance_micros": 0,
            "replenishment_plan": null
        }
    });
    assert!(serde_json::from_value::<CreateApiKeyPayload>(explicit_null).is_ok());

    let unknown = serde_json::json!({
        "name": "unknown-field",
        "credit_account": {
            "currency_code": "USD",
            "opening_balance_micros": 0,
            "replenishment_plan": null,
            "unlimited": true
        }
    });
    assert!(serde_json::from_value::<CreateApiKeyPayload>(unknown).is_err());
}

#[tokio::test]
async fn api_key_aggregate_create_rotate_disable_and_delete_preserve_one_account() {
    let database = TestDatabase::new_sqlite_default("r76-api-key-credit-aggregate.sqlite").await;
    let zero = crate::database::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &aggregate_payload("aggregate-zero", 0, None),
    )
    .await
    .unwrap();
    assert_eq!(zero.detail.credit_account.available_amount_micros, 0);
    assert!(
        CreditAccountRepository::list_transactions(
            database.runtime().as_ref(),
            zero.detail.credit_account.id,
            None,
            50,
        )
        .await
        .unwrap()
        .items
        .is_empty()
    );
    let maximum = crate::database::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &aggregate_payload(
            "aggregate-maximum",
            crate::domain::credit::MAX_MANAGER_AMOUNT_MICROS,
            None,
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        maximum.detail.credit_account.available_amount_micros,
        crate::domain::credit::MAX_MANAGER_AMOUNT_MICROS
    );
    assert!(matches!(
        crate::database::api_key::ApiKeyRepository::create_test_aggregate(
            database.runtime().as_ref(),
            &aggregate_payload("aggregate-invalid-negative", -1, None),
        )
        .await,
        Err(PersistenceError::ParamInvalid(_))
    ));
    let plan = CreditReplenishmentPlanPayload {
        mode: CreditReplenishmentMode::FixedGrant,
        interval: CreditReplenishmentInterval::Weekly,
        grant_amount_micros: Some(40),
        cap_amount_micros: Some(100),
        target_amount_micros: None,
    };
    let created = crate::database::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &aggregate_payload("aggregate-positive", 25, Some(plan)),
    )
    .await
    .unwrap();
    let key_id = created.detail.id;
    let account_id = created.detail.credit_account.id;
    assert_eq!(
        created.detail.credit_account.currency_code,
        AccountCurrency::Usd
    );
    assert_eq!(created.detail.credit_account.available_amount_micros, 25);
    let transactions = CreditAccountRepository::list_transactions(
        database.runtime().as_ref(),
        account_id,
        None,
        50,
    )
    .await
    .unwrap();
    assert_eq!(transactions.items.len(), 1);
    assert_eq!(
        transactions.items[0].kind,
        CreditTransactionKind::OpeningGrant
    );
    let stored_plan =
        CreditReplenishmentRepository::load_by_account(database.runtime().as_ref(), account_id)
            .await
            .unwrap()
            .unwrap();
    assert!(stored_plan.enabled);
    assert_eq!(stored_plan.current_version.version, 1);

    let before = CreditAccountRepository::load(database.runtime().as_ref(), account_id)
        .await
        .unwrap()
        .unwrap();
    crate::database::api_key::ApiKeyRepository::update_metadata(
        database.runtime().as_ref(),
        key_id,
        &UpdateApiKeyMetadataPayload {
            is_enabled: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    crate::database::api_key::ApiKeyRepository::rotate_key(database.runtime().as_ref(), key_id)
        .await
        .unwrap();
    let unchanged = CreditAccountRepository::load(database.runtime().as_ref(), account_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(unchanged.revision, before.revision);
    assert_eq!(unchanged.projection, before.projection);
    let unchanged_plan =
        CreditReplenishmentRepository::load_by_account(database.runtime().as_ref(), account_id)
            .await
            .unwrap()
            .unwrap();
    assert!(unchanged_plan.enabled);
    assert_eq!(unchanged_plan.current_version.version, 1);

    crate::database::api_key::ApiKeyRepository::delete(database.runtime().as_ref(), key_id)
        .await
        .unwrap();
    let closed = CreditAccountRepository::load(database.runtime().as_ref(), account_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(closed.status, CreditAccountStatus::Closed);
    assert_eq!(closed.projection, before.projection);
    let disabled_plan =
        CreditReplenishmentRepository::load_by_account(database.runtime().as_ref(), account_id)
            .await
            .unwrap()
            .unwrap();
    assert!(!disabled_plan.enabled);
    assert_eq!(disabled_plan.current_version.version, 1);
}

#[tokio::test]
async fn duplicate_secret_rolls_back_the_entire_second_credit_aggregate() {
    let database = TestDatabase::new_sqlite_default("r76-api-key-credit-duplicate.sqlite").await;
    let secret = "cyder-duplicate-secret-contract";
    let first = ApiKeyIssuance::new(ID_GENERATOR.generate_id(), secret, None);
    crate::database::api_key::ApiKeyRepository::create_issued(
        database.runtime().as_ref(),
        &aggregate_payload("duplicate-first", 1, None),
        &first,
        chrono_tz::UTC,
    )
    .await
    .unwrap();
    let second = ApiKeyIssuance::new(ID_GENERATOR.generate_id(), secret, None);
    assert!(matches!(
        crate::database::api_key::ApiKeyRepository::create_issued(
            database.runtime().as_ref(),
            &aggregate_payload("duplicate-second", 1, None),
            &second,
            chrono_tz::UTC,
        )
        .await,
        Err(PersistenceError::DatabaseDup(_))
    ));
    assert_eq!(
        crate::database::api_key::ApiKeyRepository::list_all_active(database.runtime().as_ref())
            .await
            .unwrap()
            .into_iter()
            .filter(|row| row.name.starts_with("duplicate-"))
            .count(),
        1
    );
}

#[tokio::test]
async fn missing_hash_error_does_not_echo_authentication_material() {
    let database =
        crate::database::TestDatabase::new_sqlite_default("api-key-hash-error.sqlite").await;
    let hash = "f".repeat(64);
    let error =
        crate::database::api_key::ApiKeyRepository::get_by_hash(database.runtime().as_ref(), &hash)
            .await
            .expect_err("hash should not exist");
    let debug = format!("{error:?}");
    assert!(!debug.contains(&hash));
    assert!(!debug.contains("api_key_hash="));
}
