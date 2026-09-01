use super::*;
use {
    crate::{
        TestDatabase, credit_account::CreditAccountRepository,
        credit_replenishment::CreditReplenishmentRepository,
    },
    cyder_domain::credit::CreditReplenishmentPlanPayload,
    cyder_domain::enums::{CreditReplenishmentInterval, CreditReplenishmentMode, RuleScope},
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
    use crate::api_key::_postgres_model::ApiKeyDb as PostgresApiKeyDb;
    use crate::api_key::_sqlite_model::ApiKeyDb as SqliteApiKeyDb;

    let sqlite_query = crate::_sqlite_schema::api_key::table.select(SqliteApiKeyDb::as_select());
    let sqlite_sql = diesel::debug_query::<diesel::sqlite::Sqlite, _>(&sqlite_query).to_string();
    let postgres_query =
        crate::_postgres_schema::api_key::table.select(PostgresApiKeyDb::as_select());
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
    let zero = crate::api_key::ApiKeyRepository::create_test_aggregate(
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
    let maximum = crate::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &aggregate_payload(
            "aggregate-maximum",
            cyder_domain::credit::MAX_MANAGER_AMOUNT_MICROS,
            None,
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        maximum.detail.credit_account.available_amount_micros,
        cyder_domain::credit::MAX_MANAGER_AMOUNT_MICROS
    );
    assert!(matches!(
        crate::api_key::ApiKeyRepository::create_test_aggregate(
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
    let created = crate::api_key::ApiKeyRepository::create_test_aggregate(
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
    crate::api_key::ApiKeyRepository::update_metadata(
        database.runtime().as_ref(),
        key_id,
        &UpdateApiKeyMetadataPayload {
            is_enabled: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    crate::api_key::ApiKeyRepository::rotate_key(database.runtime().as_ref(), key_id)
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

    crate::api_key::ApiKeyRepository::delete(database.runtime().as_ref(), key_id)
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
async fn api_key_aggregate_round_trips_logical_and_physical_acl_scopes() {
    let database = TestDatabase::new_sqlite_default("r51-api-key-logical-acl.sqlite").await;
    database
        .execute_unbounded_fixture_batch(
            "INSERT INTO provider (
                id, provider_key, name, provider_api_key_mode,
                is_enabled, deleted_at, created_at, updated_at
             ) VALUES
                (101, 'r51-acl-provider', 'R5.1 ACL Provider', 'QUEUE', TRUE, NULL, 1, 1);
             INSERT INTO model (
                id, provider_id, model_name, real_model_name, model_kind,
                source_selection_mode, billing_mode, is_enabled, deleted_at,
                created_at, updated_at
             ) VALUES
                (201, 101, 'r51-acl-model', NULL, 'CHAT',
                 'INHERIT_ALL', 'METERED', TRUE, NULL, 1, 1);
             INSERT INTO logical_model (
                id, name, description, model_kind, target_model_id,
                is_enabled, revision, deleted_at, created_at, updated_at
             ) VALUES
                (301, 'r51-acl-logical', NULL, 'CHAT', 201,
                 TRUE, 0, NULL, 1, 1);",
        )
        .await;

    let rules = vec![
        ApiKeyAclRuleInput {
            id: None,
            effect: Action::Allow,
            scope: RuleScope::Provider,
            provider_id: Some(101),
            model_id: None,
            logical_model_id: None,
            priority: 10,
            is_enabled: Some(true),
            description: Some("provider".to_string()),
        },
        ApiKeyAclRuleInput {
            id: None,
            effect: Action::Deny,
            scope: RuleScope::Model,
            provider_id: Some(101),
            model_id: Some(201),
            logical_model_id: None,
            priority: 20,
            is_enabled: Some(true),
            description: Some("physical".to_string()),
        },
        ApiKeyAclRuleInput {
            id: None,
            effect: Action::Allow,
            scope: RuleScope::LogicalModel,
            provider_id: None,
            model_id: None,
            logical_model_id: Some(301),
            priority: 30,
            is_enabled: Some(true),
            description: Some("logical".to_string()),
        },
    ];
    let mut payload = aggregate_payload("r51-acl-round-trip", 0, None);
    payload.acl_rules = Some(rules);
    let created = ApiKeyRepository::create_test_aggregate(database.runtime().as_ref(), &payload)
        .await
        .unwrap();
    let api_key_id = created.detail.id;
    assert_eq!(created.detail.acl_rules.len(), 3);
    assert_eq!(created.detail.acl_rules[0].scope, RuleScope::Provider);
    assert_eq!(created.detail.acl_rules[0].provider_id, Some(101));
    assert_eq!(created.detail.acl_rules[1].scope, RuleScope::Model);
    assert_eq!(created.detail.acl_rules[1].model_id, Some(201));
    assert_eq!(created.detail.acl_rules[2].scope, RuleScope::LogicalModel);
    assert_eq!(created.detail.acl_rules[2].logical_model_id, Some(301));

    let loaded = ApiKeyRepository::get_detail(database.runtime().as_ref(), api_key_id)
        .await
        .unwrap();
    assert_eq!(loaded.acl_rules.len(), 3);
    assert_eq!(loaded.acl_rules[2].logical_model_id, Some(301));
    assert_eq!(
        crate::api_key_acl_rule::ApiKeyAclRuleRepository::list_by_api_key_id(
            database.runtime().as_ref(),
            api_key_id,
        )
        .await
        .unwrap()
        .into_iter()
        .map(|rule| (
            rule.scope,
            rule.provider_id,
            rule.model_id,
            rule.logical_model_id
        ))
        .collect::<Vec<_>>(),
        [
            (RuleScope::Provider, Some(101), None, None),
            (RuleScope::Model, Some(101), Some(201), None),
            (RuleScope::LogicalModel, None, None, Some(301)),
        ]
    );

    let updated = ApiKeyRepository::update_metadata(
        database.runtime().as_ref(),
        api_key_id,
        &UpdateApiKeyMetadataPayload {
            acl_rules: Some(vec![ApiKeyAclRuleInput {
                id: None,
                effect: Action::Deny,
                scope: RuleScope::LogicalModel,
                provider_id: None,
                model_id: None,
                logical_model_id: Some(301),
                priority: 5,
                is_enabled: Some(false),
                description: Some("replacement".to_string()),
            }]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(updated.acl_rules.len(), 1);
    assert_eq!(updated.acl_rules[0].scope, RuleScope::LogicalModel);
    assert_eq!(updated.acl_rules[0].logical_model_id, Some(301));
    assert!(!updated.acl_rules[0].is_enabled);
}

#[tokio::test]
async fn duplicate_secret_rolls_back_the_entire_second_credit_aggregate() {
    let database = TestDatabase::new_sqlite_default("r76-api-key-credit-duplicate.sqlite").await;
    let secret = "cyder-duplicate-secret-contract";
    let first = ApiKeyIssuance::new(
        database.runtime().id_generator().generate_id(),
        secret,
        None,
    );
    crate::api_key::ApiKeyRepository::create_issued(
        database.runtime().as_ref(),
        &aggregate_payload("duplicate-first", 1, None),
        &first,
        chrono_tz::UTC,
    )
    .await
    .unwrap();
    let second = ApiKeyIssuance::new(
        database.runtime().id_generator().generate_id(),
        secret,
        None,
    );
    assert!(matches!(
        crate::api_key::ApiKeyRepository::create_issued(
            database.runtime().as_ref(),
            &aggregate_payload("duplicate-second", 1, None),
            &second,
            chrono_tz::UTC,
        )
        .await,
        Err(PersistenceError::DatabaseDup(_))
    ));
    assert_eq!(
        crate::api_key::ApiKeyRepository::list_all_active(database.runtime().as_ref())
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
    let database = crate::TestDatabase::new_sqlite_default("api-key-hash-error.sqlite").await;
    let hash = "f".repeat(64);
    let error = crate::api_key::ApiKeyRepository::get_by_hash(database.runtime().as_ref(), &hash)
        .await
        .expect_err("hash should not exist");
    let debug = format!("{error:?}");
    assert!(!debug.contains(&hash));
    assert!(!debug.contains("api_key_hash="));
}

#[tokio::test]
async fn r54_availability_catalog_list_retains_disabled_and_expired_but_excludes_deleted_keys() {
    let database =
        crate::TestDatabase::new_sqlite_default("r54-api-key-availability-catalog.sqlite").await;
    database
        .execute_unbounded_fixture_batch(
            "INSERT INTO api_key (
                id, api_key_hash, key_prefix, key_last4, name, default_action,
                is_enabled, expires_at, created_at, updated_at, deleted_at
             ) VALUES
                (95401, 'r54-active-hash', 'active', '5401', 'r54-active', 'ALLOW',
                 TRUE, NULL, 1, 1, NULL),
                (95402, 'r54-disabled-hash', 'disable', '5402', 'r54-disabled', 'DENY',
                 FALSE, NULL, 1, 1, NULL),
                (95403, 'r54-expired-hash', 'expired', '5403', 'r54-expired', 'ALLOW',
                 TRUE, 1, 1, 1, NULL),
                (95404, 'r54-deleted-hash', 'deleted', '5404', 'r54-deleted', 'ALLOW',
                 TRUE, NULL, 1, 2, 2);",
        )
        .await;

    let undeleted = ApiKeyRepository::list_all_undeleted(database.runtime().as_ref())
        .await
        .unwrap();
    assert_eq!(
        undeleted
            .iter()
            .map(|api_key| api_key.name.as_str())
            .collect::<Vec<_>>(),
        vec!["r54-expired", "r54-disabled", "r54-active"]
    );
    assert_eq!(
        ApiKeyRepository::list_all_active(database.runtime().as_ref())
            .await
            .unwrap()
            .iter()
            .map(|api_key| api_key.name.as_str())
            .collect::<Vec<_>>(),
        vec!["r54-active"]
    );
}
