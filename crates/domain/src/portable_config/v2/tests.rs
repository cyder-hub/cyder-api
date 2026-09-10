use serde_json::Value;

use super::*;
use crate::{
    canonical::ContentDigest,
    portable_config::v1::{self, V1BillingMode, V1Manifest, V1Secret, V1SecretCredentialResource},
};

const FIXTURE_BYTES: &[u8] = include_bytes!("fixtures/r9_9_v2_manifest.json");
const EVALUATED_AT: i64 = 1_700_000_000_000;

fn fixture() -> ValidatedV2Manifest {
    ValidatedV2Manifest::decode(FIXTURE_BYTES).expect("Portable V2 fixture should validate")
}

fn v1_fixture() -> V1Manifest {
    serde_json::from_str(include_str!("../v1/fixtures/r9_4_v1_manifest.json"))
        .expect("frozen Portable V1 fixture should parse")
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
fn v1_conversion_discards_entire_cost_module_before_current_pricing_validation() {
    let baseline = CurrentImportPlan::from_v1(v1_fixture(), EVALUATED_AT).unwrap();
    let mut v1 = v1_fixture();
    v1.modules.cost_configuration.rate_cards[0].currency_code = "AUD".to_string();
    v1::validate_manifest(&v1).expect("AUD is valid under the frozen V1 closed-shape contract");

    let plan = CurrentImportPlan::from_v1(v1, EVALUATED_AT)
        .expect("retired V1 pricing should be discarded");
    assert!(baseline.manifest() == plan.manifest());
    assert_eq!(plan.source(), CurrentImportPlanSource::V1);
    assert!(
        plan.manifest()
            .modules
            .cost_configuration
            .rate_cards
            .is_empty()
    );
    assert!(
        plan.manifest()
            .modules
            .cost_configuration
            .pricing_adjustments
            .is_empty()
    );
    assert_eq!(
        plan.manifest().modules.physical_model.physical_models[0].billing_mode,
        V2BillingMode::Free
    );
    assert_eq!(
        plan.dispositions()[0],
        CurrentImportPlanDisposition::V1CostConfigurationDiscarded {
            rate_cards: 1,
            model_bindings: 1,
            promotions: 1,
        }
    );
}

#[test]
fn frozen_v1_fixture_has_a_golden_current_import_plan() {
    let plan = CurrentImportPlan::from_v1(v1_fixture(), EVALUATED_AT).unwrap();
    let manifest = ValidatedV2Manifest::try_new(plan.manifest().clone()).unwrap();
    let canonical = manifest.canonical_bytes().unwrap();
    let digest = ContentDigest::compute(
        "portable_config.import_plan",
        u32::from(RESOURCE_SCHEMA_VERSION),
        &canonical,
    )
    .unwrap();

    assert_eq!(plan.source(), CurrentImportPlanSource::V1);
    assert_eq!(
        plan.manifest().modules.provider_connectivity.providers[0]
            .default_source_ref
            .as_deref(),
        Some("source:00000001")
    );
    assert_eq!(
        plan.manifest().modules.downstream_api_key.api_keys[0].api_key_ref,
        "api_key:00000001"
    );
    assert_eq!(
        digest.to_hex(),
        "1c023fd5d62bb99dd165224e247543ecd25c8073f69e0737e958867ddce2ad65"
    );
}

#[test]
fn v1_conversion_preserves_metered_mode_without_recreating_old_binding() {
    let mut v1 = v1_fixture();
    v1.modules.physical_model.physical_models[0].billing_mode = V1BillingMode::Metered;
    let plan = CurrentImportPlan::from_v1(v1, EVALUATED_AT).unwrap();
    let model = &plan.manifest().modules.physical_model.physical_models[0];
    assert_eq!(model.billing_mode, V2BillingMode::Metered);
    assert_eq!(model.current_rate_card_ref, None);
}

#[test]
fn v1_conversion_discards_an_entire_patch_variant_when_current_limits_reject_it() {
    let mut v1 = v1_fixture();
    v1.modules.request_patch.variants[0].rules[0].description = Some("x".repeat(501));
    v1::validate_manifest(&v1).expect("the frozen V1 description limit is 1000 characters");

    let plan = CurrentImportPlan::from_v1(v1, EVALUATED_AT).unwrap();
    assert!(plan.manifest().modules.request_patch.variants.is_empty());
    assert!(plan.dispositions().iter().any(|disposition| {
        matches!(
            disposition,
            CurrentImportPlanDisposition::V1PatchVariantDiscarded { variant_ref }
                if variant_ref == "patch_variant:00000001"
        )
    }));
}

#[test]
fn v1_conversion_hard_fails_an_ambiguous_source_credential_relationship() {
    let mut v1 = v1_fixture();
    v1.modules.provider_connectivity.providers[0]
        .credentials
        .push(V1SecretCredentialResource {
            credential_ref: "provider_credential:00000002".to_string(),
            description: Some("second credential".to_string()),
            key_prefix: "sk-second".to_string(),
            key_last4: "2222".to_string(),
            secret: V1Secret::new("second-provider-secret"),
            is_enabled: true,
        });
    v1::validate_manifest(&v1).expect("the V1 graph allows two enabled Provider credentials");
    assert!(matches!(
        CurrentImportPlan::from_v1(v1, EVALUATED_AT),
        Err(CurrentImportPlanError::CoreRelationshipUnsupported)
    ));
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

    let v1_plan = CurrentImportPlan::from_v1(v1_fixture(), 1_700_000_100_000).unwrap();
    assert_eq!(
        v1_plan.manifest().modules.downstream_api_key.api_keys.len(),
        1
    );
    assert!(v1_plan.dispositions().iter().any(|disposition| matches!(
        disposition,
        CurrentImportPlanDisposition::ExpiredApiKeyDiscarded { count: 1 }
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
    assert_eq!(v1::CONTAINER_VERSION, CONTAINER_VERSION);
    assert_ne!(v1::RESOURCE_SCHEMA_VERSION, RESOURCE_SCHEMA_VERSION);
    assert_eq!(CONTAINER_VERSION, 1);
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
