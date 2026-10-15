//! Finite Current read rows with actual User/Key issuance. Writer acceptance
//! lives in the proxy integration tests; these rows exercise read projections.
use cyder_database::{TestDatabase, api_key::ApiKeyIssuance, user::*};
use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};

pub(crate) async fn seed(database: &TestDatabase) -> UserKeySnapshot {
    database.upgrade_to_current_boundary_for_test().unwrap();
    let owner = UserRepository::create_with_account(
        database,
        CreateUserInput {
            username: "stats_owner".into(),
            nickname: "Statistics Owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at: 1,
        },
    )
    .await
    .unwrap();
    let key = UserKeyRepository::issue(
        database,
        CreateUserKeyInput {
            user_id: owner.user.id(),
            name: "operator-key".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: 1,
        },
        &ApiKeyIssuance::new(
            database.runtime().id_generator().generate_id(),
            "synthetic-statistics-key",
            None,
        ),
    )
    .await
    .unwrap();
    let config = cyder_domain::channel::ChannelConfig::Openai(
        cyder_domain::channel::KnownApiRootConfig::default(),
    )
    .to_json()
    .unwrap();
    use cyder_domain::{
        cost::rate_card::{CurrencyCode, v4::*},
        model::BillingScene,
    };
    for (id, scene, currency) in [
        (100, BillingScene::Conversation, "USD"),
        (200, BillingScene::HostedImageTool, "EUR"),
        (300, BillingScene::ImageGeneration, "EUR"),
    ] {
        let (selector, trigger) = if scene == BillingScene::Conversation {
            (
                serde_json::json!({"kind":"REQUEST_COUNT"}),
                serde_json::json!("UPSTREAM_SUCCESS"),
            )
        } else {
            (
                serde_json::json!({"kind":"USAGE","key":cyder_domain::usage::v2::IMAGE_OUTPUT_FINAL}),
                serde_json::Value::Null,
            )
        };
        let payload:PricingPayloadV4=serde_json::from_value(serde_json::json!({"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":selector,"unit_price":{"mode":"FLAT","amount_picos":100,"pricing_quantity":1},"charge_trigger":trigger}]},"tiers":[]},"scheduled":null})).unwrap();
        let pricing = ValidatedPricingPayloadV4::try_new(scene, None, payload).unwrap();
        cyder_database::catalog_v2::rate_card_json::RateCardJsonRepository::insert_with_initial_version(database,RateCardAggregateV4 {
            root:RateCardRootV4{id,name_key:format!("statistics price {id}"),name:format!("Statistics price {id}"),description:None,scene,currency_code:CurrencyCode::parse(currency).unwrap(),revision:0,created_at:1,updated_at:1,archived_at:None},
            versions:vec![RateCardVersionV4{id:id+1,rate_card_id:id,effective_from:1,pricing_schema_version:4,pricing_payload:pricing.canonical().into(),schedule_id:None,payload_hash:pricing.digest(),cancelled_at:None,cancellation_reason:None,created_at:1}],
        },1).await.unwrap();
    }
    let sql = include_str!("service/metrics/current_statistics_fixture.sql")
        .replace("__USER__", &key.user_id.to_string())
        .replace("__KEY__", &key.id.to_string())
        .replace("__CREDENTIAL__", &key.credential_id.to_string())
        .replace("__CONFIG__", &config.replace('\'', "''"));
    let sql = if database.backend() == cyder_database::runtime::DatabaseBackendKind::Postgres {
        sql.replace("X'", "'\\x")
    } else {
        sql
    };
    database.execute_batch(sql).await.unwrap();
    key
}
