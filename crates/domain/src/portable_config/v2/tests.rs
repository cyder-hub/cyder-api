use serde_json::Value;

use super::*;
use crate::{
    canonical::ContentDigest,
    portable_config::{MAX_MANIFEST_COUNT, MODULE_COUNT},
};

const FIXTURE_BYTES: &[u8] = include_bytes!("fixtures/r9_9_v2_manifest.json");
const EVALUATED_AT: i64 = 1_700_000_000_000;

fn fixture() -> ValidatedV2Manifest {
    ValidatedV2Manifest::decode(FIXTURE_BYTES).expect("Portable V2 fixture should validate")
}

#[test]
fn fixed_v2_manifest_covers_current_pricing_and_has_a_golden_digest() {
    let fixture = fixture();
    let manifest = fixture.as_manifest();
    let card = &manifest.modules.cost_configuration.rate_cards[0];
    let scheduled = card.versions[0]
        .pricing
        .scheduled
        .as_ref()
        .expect("current fixture version should use scheduled pricing");

    assert_eq!(manifest.resource_schema_version, RESOURCE_SCHEMA_VERSION);
    assert_eq!(card.versions.len(), 2);
    assert_eq!(scheduled.timezone, "Asia/Shanghai");
    assert_eq!(scheduled.windows.len(), 2);
    assert_eq!(
        manifest.modules.physical_model.physical_models[0]
            .current_rate_card_ref
            .as_deref(),
        Some("rate_card:fixture")
    );
    assert_eq!(
        manifest
            .modules
            .cost_configuration
            .pricing_adjustments
            .len(),
        1
    );

    let canonical = fixture.canonical_bytes().unwrap();
    let digest = ContentDigest::compute(
        "portable_config.manifest",
        u32::from(RESOURCE_SCHEMA_VERSION),
        &canonical,
    )
    .unwrap();
    assert_eq!(
        digest.to_hex(),
        "4705ec8de3e4fa68c27511266ea6ef5569aa78198cf75497222d987575ac4c39"
    );
    let value = serde_json::to_value(manifest).unwrap();
    assert!(
        value["modules"]["provider_connectivity"]["providers"][0]
            .get("balance_query_config")
            .is_none(),
        "the optional field must not change the unconfigured V2 golden representation"
    );
}

#[test]
fn provider_balance_config_round_trips_full_v2_shape_and_external_currency() {
    let mut manifest = fixture().into_manifest();
    manifest.modules.provider_connectivity.providers[0].balance_query_config =
        Some(V2ProviderBalanceQueryConfig {
            url: "https://balance.example.test/v1/account?scope=current".to_string(),
            auth_type: V2ProviderBalanceAuthType::VertexOauth,
            currency: "AUD".to_string(),
            use_proxy: true,
            expression: "num(\"/credit/available\") - num(\"/credit/held\")".to_string(),
        });
    let validated = ValidatedV2Manifest::try_new(manifest).unwrap();
    let canonical = validated.canonical_bytes().unwrap();
    let decoded = ValidatedV2Manifest::decode(canonical.as_slice()).unwrap();
    let config = decoded
        .as_manifest()
        .modules
        .provider_connectivity
        .providers[0]
        .balance_query_config
        .as_ref()
        .unwrap();
    assert_eq!(config.auth_type, V2ProviderBalanceAuthType::VertexOauth);
    assert_eq!(config.currency, "AUD");
    assert!(config.use_proxy);
    assert_eq!(
        config.expression,
        "num(\"/credit/available\") - num(\"/credit/held\")"
    );
}

#[test]
fn provider_balance_config_rejects_invalid_url_currency_expression_and_result_fields() {
    let configured = || {
        let mut manifest = fixture().into_manifest();
        manifest.modules.provider_connectivity.providers[0].balance_query_config =
            Some(V2ProviderBalanceQueryConfig {
                url: "https://balance.example.test/account".to_string(),
                auth_type: V2ProviderBalanceAuthType::BearerApiKey,
                currency: "USD".to_string(),
                use_proxy: false,
                expression: "num(\"/balance\")".to_string(),
            });
        manifest
    };

    let mut invalid_url = configured();
    invalid_url.modules.provider_connectivity.providers[0]
        .balance_query_config
        .as_mut()
        .unwrap()
        .url = "file:///secret".to_string();
    assert_eq!(
        ValidatedV2Manifest::try_new(invalid_url).err(),
        Some(V2ValidationError::InvalidProvider)
    );

    let mut invalid_currency = configured();
    invalid_currency.modules.provider_connectivity.providers[0]
        .balance_query_config
        .as_mut()
        .unwrap()
        .currency = "ZZZ".to_string();
    assert_eq!(
        ValidatedV2Manifest::try_new(invalid_currency).err(),
        Some(V2ValidationError::InvalidProvider)
    );

    let mut invalid_expression = configured();
    invalid_expression.modules.provider_connectivity.providers[0]
        .balance_query_config
        .as_mut()
        .unwrap()
        .expression = "if true { 1 } else { 0 }".to_string();
    assert_eq!(
        ValidatedV2Manifest::try_new(invalid_expression).err(),
        Some(V2ValidationError::InvalidProvider)
    );

    let mut forbidden_result: Value = serde_json::to_value(configured()).unwrap();
    forbidden_result["modules"]["provider_connectivity"]["providers"][0]["balance_query_result"] =
        serde_json::json!({"balance": "100"});
    assert!(matches!(
        ValidatedV2Manifest::decode(&serde_json::to_vec(&forbidden_result).unwrap()),
        Err(V2ValidationError::InvalidEncoding)
    ));
}

#[test]
fn v2_decoder_rejects_unknown_fields_and_unlisted_currency() {
    let mut unknown: Value = serde_json::from_slice(FIXTURE_BYTES).unwrap();
    unknown["modules"]["physical_model"]["physical_models"][0]["revision"] = 1.into();
    assert!(matches!(
        ValidatedV2Manifest::decode(&serde_json::to_vec(&unknown).unwrap()),
        Err(V2ValidationError::InvalidEncoding)
    ));

    let mut currency: Value = serde_json::from_slice(FIXTURE_BYTES).unwrap();
    currency["modules"]["cost_configuration"]["rate_cards"][0]["currency_code"] = "AUD".into();
    assert!(matches!(
        ValidatedV2Manifest::decode(&serde_json::to_vec(&currency).unwrap()),
        Err(V2ValidationError::InvalidEncoding)
    ));
}

#[test]
fn v2_validator_rejects_broken_refs_and_pricing_shape_mismatch() {
    let mut broken = fixture().into_manifest();
    broken.modules.logical_model.logical_models[0].target_model_ref =
        "physical_model:missing".to_string();
    assert!(matches!(
        ValidatedV2Manifest::try_new(broken),
        Err(V2ValidationError::BrokenReference)
    ));

    let mut shape = fixture().into_manifest();
    let scheduled = shape.modules.cost_configuration.rate_cards[0].versions[0]
        .pricing
        .scheduled
        .as_mut()
        .unwrap();
    scheduled.alternate_profile.base.items[0].pricing_quantity += 1;
    assert!(matches!(
        ValidatedV2Manifest::try_new(shape),
        Err(V2ValidationError::InvalidPricing)
    ));

    let mut public_name = fixture().into_manifest();
    public_name.modules.logical_model.logical_models[0].public_name =
        public_name.modules.physical_model.physical_models[0]
            .public_name
            .clone();
    ValidatedV2Manifest::try_new(public_name)
        .expect("logical and provider-qualified physical names use separate namespaces");
}

#[test]
fn physical_public_names_are_unique_within_each_provider() {
    let mut same_provider = fixture().into_manifest();
    let mut duplicate = same_provider.modules.physical_model.physical_models[0].clone();
    duplicate.model_ref = "physical_model:same-provider-duplicate".to_string();
    same_provider
        .modules
        .physical_model
        .physical_models
        .push(duplicate);
    assert!(matches!(
        ValidatedV2Manifest::try_new(same_provider),
        Err(V2ValidationError::InvalidModel)
    ));

    let mut cross_provider = fixture().into_manifest();
    let mut provider = cross_provider.modules.provider_connectivity.providers[0].clone();
    provider.provider_ref = "provider:second".to_string();
    provider.provider_key = "second".to_string();
    provider.name = "Second Provider".to_string();
    provider.default_source_ref = Some("source:second".to_string());
    provider.sources[0].source_ref = "source:second".to_string();
    provider.credentials.clear();
    cross_provider
        .modules
        .provider_connectivity
        .providers
        .push(provider);

    let mut model = cross_provider.modules.physical_model.physical_models[0].clone();
    model.model_ref = "physical_model:second".to_string();
    model.provider_ref = "provider:second".to_string();
    model.source_bindings[0].source_ref = "source:second".to_string();
    cross_provider
        .modules
        .physical_model
        .physical_models
        .push(model);
    ValidatedV2Manifest::try_new(cross_provider)
        .expect("different providers may publish the same physical model name");
}

#[test]
fn v2_validator_rejects_invalid_source_schedule_and_adjustment_structures() {
    let mut source = fixture().into_manifest();
    source.modules.provider_connectivity.providers[0].sources[0].base_url =
        "https://user@example.test/v1".to_string();
    assert!(matches!(
        ValidatedV2Manifest::try_new(source),
        Err(V2ValidationError::InvalidProvider)
    ));

    let mut path = fixture().into_manifest();
    path.modules.provider_connectivity.providers[0].sources[0].chat_completions_path_override =
        Some("/chat/completions".to_string());
    assert!(matches!(
        ValidatedV2Manifest::try_new(path),
        Err(V2ValidationError::InvalidProvider)
    ));

    let mut schedule = fixture().into_manifest();
    let windows = &mut schedule.modules.cost_configuration.rate_cards[0].versions[0]
        .pricing
        .scheduled
        .as_mut()
        .unwrap()
        .windows;
    windows.push(V2ScheduleWindow {
        day_selector: V2DaySelector::Weekdays,
        start_minute: 400,
        end_minute: 600,
    });
    assert!(matches!(
        ValidatedV2Manifest::try_new(schedule),
        Err(V2ValidationError::InvalidPricing)
    ));

    let mut adjustment = fixture().into_manifest();
    let mut second = adjustment.modules.cost_configuration.pricing_adjustments[0].clone();
    second.adjustment_ref = "pricing_adjustment:overlap".to_string();
    second.name = "Overlapping adjustment".to_string();
    adjustment
        .modules
        .cost_configuration
        .pricing_adjustments
        .push(second);
    assert!(matches!(
        ValidatedV2Manifest::try_new(adjustment),
        Err(V2ValidationError::InvalidPricing)
    ));
}

#[test]
fn v2_stable_refs_are_package_global_and_unordered_inputs_are_canonicalized() {
    let original = fixture();
    let mut reordered = original.as_manifest().clone();
    let scheduled = reordered.modules.cost_configuration.rate_cards[0].versions[0]
        .pricing
        .scheduled
        .as_mut()
        .unwrap();
    scheduled.default_profile.base.items.reverse();
    scheduled.alternate_profile.base.items.reverse();
    scheduled.windows.reverse();
    if let V2DaySelector::ExplicitDays { weekdays } = &mut scheduled.windows[0].day_selector {
        weekdays.reverse();
    }
    let reordered = ValidatedV2Manifest::try_new(reordered).unwrap();
    assert_eq!(
        original.canonical_bytes().unwrap().as_slice(),
        reordered.canonical_bytes().unwrap().as_slice()
    );

    let mut duplicate_ref = fixture().into_manifest();
    let mut second_card = duplicate_ref.modules.cost_configuration.rate_cards[0].clone();
    second_card.rate_card_ref = "rate_card:second".to_string();
    second_card.name_key = "second".to_string();
    second_card.name = "Second".to_string();
    duplicate_ref
        .modules
        .cost_configuration
        .rate_cards
        .push(second_card);
    assert!(matches!(
        ValidatedV2Manifest::try_new(duplicate_ref),
        Err(V2ValidationError::InvalidPricing)
    ));
}

#[test]
fn v2_patch_json_is_bounded_while_decoding() {
    let mut too_deep: Value = serde_json::from_slice(FIXTURE_BYTES).unwrap();
    let mut nested = Value::Null;
    for _ in 0..18 {
        nested = Value::Array(vec![nested]);
    }
    too_deep["modules"]["request_patch"]["variants"][0]["rules"][0]["value_json"] = nested;
    assert!(matches!(
        ValidatedV2Manifest::decode(&serde_json::to_vec(&too_deep).unwrap()),
        Err(V2ValidationError::InvalidEncoding)
    ));

    let mut too_large: Value = serde_json::from_slice(FIXTURE_BYTES).unwrap();
    too_large["modules"]["request_patch"]["variants"][0]["rules"][0]["value_json"] =
        "x".repeat(64 * 1024).into();
    assert!(matches!(
        ValidatedV2Manifest::decode(&serde_json::to_vec(&too_large).unwrap()),
        Err(V2ValidationError::InvalidEncoding)
    ));
}

#[test]
fn v2_wire_fields_exclude_database_and_encryption_storage_fields() {
    let value = serde_json::to_value(fixture().as_manifest()).unwrap();
    let mut keys = Vec::new();
    collect_object_keys(&value, &mut keys);
    for forbidden in [
        "id",
        "revision",
        "current_version_id",
        "ciphertext",
        "nonce",
        "fingerprint",
        "secret_hmac",
    ] {
        assert!(!keys.contains(&forbidden), "forbidden field {forbidden}");
    }
}

#[test]
fn current_import_plan_skips_resources_that_expired_after_export() {
    let v2_plan = CurrentImportPlan::from_v2(fixture(), 1_800_000_000_000).unwrap();
    assert!(
        v2_plan
            .manifest()
            .modules
            .downstream_api_key
            .api_keys
            .is_empty()
    );
    assert!(
        v2_plan
            .manifest()
            .modules
            .cost_configuration
            .pricing_adjustments
            .is_empty()
    );
    assert!(v2_plan.dispositions().iter().any(|disposition| matches!(
        disposition,
        CurrentImportPlanDisposition::ExpiredApiKeyDiscarded { count: 1 }
    )));
    assert!(v2_plan.dispositions().iter().any(|disposition| matches!(
        disposition,
        CurrentImportPlanDisposition::ExpiredPricingAdjustmentDiscarded { count: 1 }
    )));
}

#[test]
fn current_v2_plan_preserves_pricing_and_adjustment_timestamps_without_shifting() {
    let validated = fixture();
    let expected_versions = validated
        .as_manifest()
        .modules
        .cost_configuration
        .rate_cards[0]
        .versions
        .iter()
        .map(|version| version.effective_from)
        .collect::<Vec<_>>();
    let expected_adjustment = validated
        .as_manifest()
        .modules
        .cost_configuration
        .pricing_adjustments[0]
        .clone();
    let plan = CurrentImportPlan::from_v2(validated, EVALUATED_AT).unwrap();
    let actual_versions = plan.manifest().modules.cost_configuration.rate_cards[0]
        .versions
        .iter()
        .map(|version| version.effective_from)
        .collect::<Vec<_>>();
    let actual_adjustment = &plan
        .manifest()
        .modules
        .cost_configuration
        .pricing_adjustments[0];

    assert_eq!(actual_versions, expected_versions);
    assert_eq!(actual_adjustment.starts_at, expected_adjustment.starts_at);
    assert_eq!(actual_adjustment.ends_at, expected_adjustment.ends_at);
    assert_eq!(actual_adjustment.stopped_at, expected_adjustment.stopped_at);
}

#[test]
fn resource_container_and_receipt_schema_versions_are_separate_contracts() {
    assert_eq!(CONTAINER_VERSION, 1);
    assert_eq!(RESOURCE_SCHEMA_VERSION, 2);
    assert_eq!(MODULE_COUNT, 6);
    assert_eq!(MAX_RESOURCE_ITEMS, MAX_MANIFEST_COUNT);
    assert_eq!(RECEIPT_PAYLOAD_SCHEMA_VERSION, 1);
}

fn collect_object_keys<'a>(value: &'a Value, output: &mut Vec<&'a str>) {
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                output.push(key);
                collect_object_keys(value, output);
            }
        }
        Value::Array(values) => {
            for value in values {
                collect_object_keys(value, output);
            }
        }
        _ => {}
    }
}
