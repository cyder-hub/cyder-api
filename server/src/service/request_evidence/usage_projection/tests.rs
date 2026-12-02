#[path = "tests/boundaries.rs"]
mod boundaries;
#[path = "tests/owners.rs"]
mod owners;
use cyder_domain::usage::owners::{NormalizedRequestUsage, OwnerQuantity, normalize_request_usage};
fn normalized(
    wire: Option<&WireUsageObservation>,
    finality: WireFinality,
    ids: &[UsageComponentIdentity],
    native: Vec<cyder_domain::usage::observation::UsageComponentObservation>,
    succeeded: bool,
    downstream_formed: bool,
) -> Result<NormalizedRequestUsage, &'static str> {
    let fact =
        project_request_usage_fact(wire, finality, ids, native, succeeded, downstream_formed)?;
    normalize_request_usage(&fact).map_err(|_| "invalid owner usage")
}
/// Independent test totals of saved owner quantities; no pricing/status suppression.
fn total(usage: &NormalizedRequestUsage, key: OwnerQuantity) -> Option<u64> {
    usage
        .primary()
        .into_iter()
        .chain(usage.tools())
        .filter_map(|owner| owner.summary().known(key))
        .reduce(|a, b| a.checked_add(b).unwrap())
}

use super::*;
use cyder_domain::{
    model::BillingScene,
    usage::observation::{
        IMAGE_OUTPUT_FINAL, TOKEN_INPUT_STANDARD, TOKEN_INPUT_TOTAL, UsageComponentIdentity,
        UsageComponentRole, UsageProducerProfile,
    },
};
use cyder_transform::{
    images::{NativeImagesResponse, observe_native_images_usage},
    wire_usage::{
        WireEvidenceSource, WireFinality, WireMeter, WireUsageObservation, WireUsageProfile,
    },
};

fn rating(scene: BillingScene) -> Vec<UsageComponentIdentity> {
    vec![
        UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            scene,
            10,
            20,
            30,
            "public",
            "native",
        )
        .unwrap(),
    ]
}

#[test]
fn wire_projection_filters_quantities_unsupported_by_the_selected_producer() {
    for (scene, wire_profile, expected_profile) in [
        (
            BillingScene::Conversation,
            WireUsageProfile::OpenAiConversation,
            UsageProducerProfile::OpenAiConversation,
        ),
        (
            BillingScene::Embedding,
            WireUsageProfile::OpenAiEmbedding,
            UsageProducerProfile::Embedding,
        ),
    ] {
        let wire = WireUsageObservation::dispatched(wire_profile);
        let fact = project_request_usage_fact(
            Some(&wire),
            WireFinality::Final,
            &rating(scene),
            Vec::new(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(fact.components()[0].producer_profile(), expected_profile);
        assert!(
            fact.components()[0]
                .quantities()
                .iter()
                .any(|quantity| quantity.key
                    == cyder_domain::usage::observation::UsageQuantityKey {
                        modality: cyder_domain::usage::observation::UsageModality::All,
                        ..TOKEN_INPUT_STANDARD
                    })
        );
        assert!(
            fact.components()[0]
                .quantities()
                .iter()
                .all(|quantity| quantity.key
                    != cyder_domain::usage::observation::UsageQuantityKey {
                        modality: cyder_domain::usage::observation::UsageModality::All,
                        ..TOKEN_INPUT_TOTAL
                    }),
            "the total-input tier basis is derived during rating, not persisted as duplicate usage evidence",
        );
    }
}

#[test]
fn only_the_openrouter_chat_profile_records_a_native_image_output() {
    for (wire_profile, expected_profile, records_images) in [
        (
            WireUsageProfile::OpenrouterChatConversation,
            UsageProducerProfile::OpenAiConversationImages,
            true,
        ),
        (
            WireUsageProfile::OpencodeZenChatConversation,
            UsageProducerProfile::OpenAiConversation,
            false,
        ),
        (
            WireUsageProfile::CliproxyapiChatConversation,
            UsageProducerProfile::OpenAiConversation,
            false,
        ),
    ] {
        let mut wire = WireUsageObservation::dispatched(wire_profile);
        wire.observe_meter(
            WireMeter::ImageOutputCount,
            2,
            WireEvidenceSource::DerivedExact,
        )
        .unwrap();
        let fact = project_request_usage_fact(
            Some(&wire),
            WireFinality::Final,
            &rating(BillingScene::Conversation),
            Vec::new(),
            true,
            true,
        )
        .unwrap();
        let component = &fact.components()[0];
        assert_eq!(component.producer_profile(), expected_profile);
        let image_quantities = component
            .quantities()
            .iter()
            .filter(|quantity| quantity.key == IMAGE_OUTPUT_FINAL)
            .collect::<Vec<_>>();
        assert_eq!(
            image_quantities.is_empty(),
            !records_images,
            "{wire_profile:?}"
        );
        if records_images {
            assert_eq!(image_quantities[0].value.quantity(), Some(2));
            assert!(component.image_results().is_empty());
        } else {
            assert!(
                component.image_results().is_empty(),
                "{wire_profile:?} must not invent a chat image fact"
            );
        }
    }
}

#[test]
fn cliproxyapi_transient_profiles_project_to_their_exact_persisted_wire_families() {
    for (wire_profile, expected_profile) in [
        (
            WireUsageProfile::CliproxyapiChatConversation,
            UsageProducerProfile::OpenAiConversation,
        ),
        (
            WireUsageProfile::CliproxyapiResponsesConversation,
            UsageProducerProfile::ResponsesConversation,
        ),
        (
            WireUsageProfile::CliproxyapiMessagesConversation,
            UsageProducerProfile::AnthropicConversation,
        ),
        (
            WireUsageProfile::CliproxyapiGeminiConversation,
            UsageProducerProfile::GeminiConversation,
        ),
    ] {
        let wire = WireUsageObservation::dispatched(wire_profile);
        let fact = project_request_usage_fact(
            Some(&wire),
            WireFinality::Final,
            &rating(BillingScene::Conversation),
            Vec::new(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(fact.components()[0].producer_profile(), expected_profile);
    }
}

#[test]
fn siliconflow_transient_profiles_project_to_usage_families() {
    for (scene, wire_profile, expected_profile) in [
        (
            BillingScene::Conversation,
            WireUsageProfile::SiliconflowChatConversation,
            UsageProducerProfile::OpenAiConversation,
        ),
        (
            BillingScene::Conversation,
            WireUsageProfile::SiliconflowMessagesConversation,
            UsageProducerProfile::AnthropicConversation,
        ),
        (
            BillingScene::Embedding,
            WireUsageProfile::SiliconflowEmbedding,
            UsageProducerProfile::Embedding,
        ),
        (
            BillingScene::Rerank,
            WireUsageProfile::SiliconflowRerank,
            UsageProducerProfile::Rerank,
        ),
        (
            BillingScene::ImageGeneration,
            WireUsageProfile::SiliconflowImages,
            UsageProducerProfile::OpenAiImages,
        ),
    ] {
        let mut wire = WireUsageObservation::dispatched(wire_profile);
        if wire_profile == WireUsageProfile::SiliconflowImages {
            wire.observe_meter(
                WireMeter::ImageOutputCount,
                2,
                WireEvidenceSource::DerivedExact,
            )
            .unwrap();
        } else {
            wire.observe_meter(
                WireMeter::TokenUncachedInput,
                7,
                WireEvidenceSource::ProviderReported,
            )
            .unwrap();
        }
        let fact = project_request_usage_fact(
            Some(&wire),
            WireFinality::Final,
            &rating(scene),
            Vec::new(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(fact.components()[0].producer_profile(), expected_profile);
        if wire_profile == WireUsageProfile::SiliconflowImages {
            assert!(fact.components()[0].image_results().is_empty());
        }
    }
}

#[test]
fn native_image_replacement_preserves_successful_downstream_materialization() {
    let rating = rating(BillingScene::ImageGeneration);
    let response =
        NativeImagesResponse::parse(br#"{"created":1,"data":[{"b64_json":"AA=="}]}"#).unwrap();
    let native = observe_native_images_usage(
        rating[0].clone(),
        UsageProducerProfile::OpenAiImages,
        &response,
        None,
    )
    .unwrap();
    let fact =
        project_request_usage_fact(None, WireFinality::Final, &rating, vec![native], true, true)
            .unwrap();
    assert_eq!(fact.components()[0].image_results().len(), 1);
    assert!(fact.components()[0].image_results()[0].downstream_materialized);
}

#[test]
fn cliproxyapi_gemini_native_image_replacement_keeps_final_and_thought() {
    let rating = rating(BillingScene::Conversation);
    let response = serde_json::json!({
        "candidates":[{
            "index":0,
            "finishReason":"STOP",
            "content":{"parts":[
                {"inlineData":{"mimeType":"image/png","data":"RklOQUw="}},
                {"thought":true,"thoughtSignature":"sig-1","inlineData":{"mimeType":"image/png","data":"VEhPVUdIVA=="}}
            ]}
        }],
        "usageMetadata":{"promptTokenCount":11,"candidatesTokenCount":7}
    });
    let mut reducer = cyder_transform::gemini_images::GeminiNativeImageReducer::default();
    reducer.observe_chunk(&response).unwrap();
    let native = reducer.usage_observation(rating[0].clone()).unwrap();
    let mut wire =
        WireUsageObservation::dispatched(WireUsageProfile::CliproxyapiGeminiConversation);
    wire.observe_meter(
        WireMeter::TokenUncachedInput,
        8,
        WireEvidenceSource::ProviderReported,
    )
    .unwrap();
    wire.observe_meter(
        WireMeter::TokenCacheRead,
        3,
        WireEvidenceSource::ProviderReported,
    )
    .unwrap();
    wire.observe_meter(
        WireMeter::TokenOutput,
        7,
        WireEvidenceSource::ProviderReported,
    )
    .unwrap();
    let fact = project_request_usage_fact(
        Some(&wire),
        WireFinality::Final,
        &rating,
        vec![native],
        true,
        true,
    )
    .unwrap();
    assert_eq!(fact.components()[0].image_results().len(), 2);
    assert_eq!(fact.components()[0].final_image_count(), 1);
    assert!(fact.components()[0].quantities().iter().any(|quantity| {
        quantity.key.cache == cyder_domain::usage::observation::UsageCache::Read
            && quantity.value.quantity() == Some(3)
    }));
}
