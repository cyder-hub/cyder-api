use cyder_database::{
    TestDatabase,
    api_key::{ApiKeyRepository, CreateApiKeyCreditAccountPayload, CreateApiKeyPayload},
    credit_account::{ACCOUNT_BALANCE_SNAPSHOT_QUERY_COUNT, AccountBalanceSnapshot},
};
use cyder_domain::{credit::AccountCurrency, enums::Action};

fn payload() -> CreateApiKeyPayload {
    CreateApiKeyPayload {
        name: "postgres-account-balance".to_string(),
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
        credit_account: CreateApiKeyCreditAccountPayload::zero_balance_for_test(
            AccountCurrency::Usd,
        ),
    }
}

#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 cyder_schema_test database"]
async fn account_balance_identity_and_projection_share_one_postgres_snapshot() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target the dedicated cyder_schema_test database");
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_schema_test", "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    let created = ApiKeyRepository::create_test_aggregate(database.runtime().as_ref(), &payload())
        .await
        .unwrap();
    database
        .execute_unbounded_fixture_batch(format!(
            "UPDATE credit_balance_projection
                SET revision = revision + 1,
                    available_amount_picos = -9223372036854775808,
                    updated_at = updated_at + 1
              WHERE credit_account_id = {}",
            created.detail.credit_account.id
        ))
        .await;

    let counter = database.query_counter().await;
    let before = counter.queries();
    let snapshot = ApiKeyRepository::get_account_balance_snapshot_by_hash(
        database.runtime().as_ref(),
        &cyder_domain::api_key::hash_api_key(&created.reveal.api_key),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        counter.queries() - before,
        ACCOUNT_BALANCE_SNAPSHOT_QUERY_COUNT as u64 + 1,
        "bb8 connection validation is separate from the one balance SQL statement"
    );
    assert_eq!(snapshot.api_key_id, created.detail.id);
    assert_eq!(
        snapshot.account,
        Some(AccountBalanceSnapshot {
            currency: AccountCurrency::Usd,
            available_amount_picos: i64::MIN,
        })
    );
    assert!(database.runtime().close_and_drain().await.completed);
}
