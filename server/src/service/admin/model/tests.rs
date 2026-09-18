use std::sync::Arc;

use cyder_database::TestDatabase;
use cyder_database::provider::{NewProvider, ProviderRepository};
use cyder_domain::channel::{
    CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType, KnownApiRootConfig,
};
use cyder_domain::cost::rate_card::{
    PRICING_SCHEMA_VERSION, PriceBandV1, PriceItemV1, PriceProfileV1, PricingPayloadV1,
};
use cyder_domain::enums::{BillingMode, ModelKind, ProviderApiKeyMode};
use cyder_domain::usage::UsageMeter;

use super::*;
use crate::service::admin::mutation::AdminMutationRunner;
use crate::service::admin::rate_card::{CreateRateCardInput, RateCardAdminService};
use crate::service::catalog::CatalogService;

#[test]
fn manager_model_billing_readiness_is_server_owned_and_closed() {
    assert_eq!(
        project_model_billing_readiness(BillingMode::Free, false, false),
        ModelBillingReadiness::Free
    );
    assert_eq!(
        project_model_billing_readiness(BillingMode::Metered, false, true),
        ModelBillingReadiness::RateCardNotReady
    );
    assert_eq!(
        project_model_billing_readiness(BillingMode::Metered, true, false),
        ModelBillingReadiness::FxNotReady
    );
    assert_eq!(
        project_model_billing_readiness(BillingMode::Metered, true, true),
        ModelBillingReadiness::MeteredReady
    );
    assert_eq!(
        serde_json::to_value(ModelBillingReadiness::MeteredReady).unwrap(),
        serde_json::json!("METERED_READY")
    );
}

async fn services() -> (TestDatabase, ModelAdminService, RateCardAdminService) {
    let database = TestDatabase::new_sqlite_default("terminal-model-admin.sqlite").await;
    ProviderRepository::create(
        &database,
        &NewProvider {
            id: 8_101,
            provider_key: "admin-provider".to_string(),
            name: "Admin Provider".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    cyder_domain::channel::ChannelType::Openai,
                ),
                base_url_override: Some("https://admin.example.com/v1".to_string()),
                use_proxy: false,
            }),
        },
    )
    .await
    .expect("provider fixture should persist");
    let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
    let runner = Arc::new(AdminMutationRunner::new(catalog));
    (
        database,
        ModelAdminService::new(Arc::clone(&runner)),
        RateCardAdminService::new(runner),
    )
}

fn pricing() -> PricingPayloadV1 {
    PricingPayloadV1 {
        standard: Some(PriceProfileV1 {
            base: PriceBandV1 {
                min_total_input_tokens: 0,
                items: vec![PriceItemV1 {
                    meter: UsageMeter::TokenUncachedInput,
                    amount_picos: 2_000,
                    pricing_quantity: 1_000,
                    charge_trigger: None,
                }],
            },
            tiers: Vec::new(),
        }),
        scheduled: None,
    }
}

#[tokio::test]
async fn terminal_rate_card_binding_updates_only_model_governance_identity() {
    let (_database, model_service, rate_card_service) = services().await;
    let model = model_service
        .create_model(CreateModelInput {
            provider_id: 8_101,
            public_name: "metered-model".to_string(),
            upstream_model_name: None,
            model_kind: ModelKind::Chat,
            billing_mode: BillingMode::Free,
            is_enabled: true,
        })
        .await
        .expect("model should persist");
    let card = rate_card_service
        .create(CreateRateCardInput {
            name: "Chat USD".to_string(),
            description: Some("terminal V1 pricing".to_string()),
            model_kind: ModelKind::Chat,
            currency_code: "USD".to_string(),
        })
        .await
        .expect("Rate Card Root should persist");
    let card = rate_card_service
        .create_version_effective_now_for_test(
            card.summary.id,
            card.summary.revision,
            PRICING_SCHEMA_VERSION,
            pricing(),
        )
        .await
        .expect("effective Rate Card Version should persist");

    let mutation = model_service
        .update_rate_card_governance(model.id, 0, BillingMode::Metered, Some(card.summary.id))
        .await
        .expect("terminal Model governance should bind the Rate Card");
    assert_eq!(mutation.revision, 1);
    assert_eq!(mutation.current_rate_card_id, Some(card.summary.id));
    assert!(mutation.warnings.is_empty());

    let summaries = model_service
        .load_rate_card_summaries(&[model.id])
        .await
        .expect("Model billing summaries should load in one bounded query plan");
    let summary = summaries.get(&model.id).expect("bound Model summary");
    assert_eq!(summary.rate_card_id, card.summary.id);
    assert_eq!(summary.current_version.as_ref().unwrap().version_no, 1);
}

#[tokio::test]
async fn terminal_rate_card_binding_rejects_stale_model_revision() {
    let (_database, model_service, _rate_card_service) = services().await;
    let model = model_service
        .create_model(CreateModelInput {
            provider_id: 8_101,
            public_name: "revision-model".to_string(),
            upstream_model_name: None,
            model_kind: ModelKind::Chat,
            billing_mode: BillingMode::Free,
            is_enabled: true,
        })
        .await
        .unwrap();

    let error = model_service
        .update_rate_card_governance(model.id, 99, BillingMode::Free, None)
        .await
        .expect_err("stale expected_revision must fail closed");
    assert!(matches!(error, ModelAdminError::Invariant(_)));
}
