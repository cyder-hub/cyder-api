//! Projection from transient provider-wire usage into the only persisted Usage V2 graph.

use cyder_transform::wire_usage::{WireFinality, WireUsageObservation};

pub(crate) fn project_request_usage_v2(
    wire_usage: Option<&WireUsageObservation>,
    wire_usage_finality: WireFinality,
    rating: &cyder_domain::cost::rating::v4::RatingContextV3,
    native_components: Vec<cyder_domain::usage::v2::UsageComponentObservation>,
    succeeded: bool,
    downstream_formed: bool,
) -> Result<cyder_domain::usage::v2::RequestUsageFact, &'static str> {
    use cyder_domain::usage::v2::{
        IMAGE_OUTPUT_FINAL, ImageResultClass, ImageResultIdentity, ImageResultSource,
        RequestUsageObservation, UsageAccountingRole, UsageCache, UsageComponentObservation,
        UsageDirection, UsageFactFinality, UsageMeasure, UsageModality, UsageObservationScope,
        UsageObservationSemantics, UsageProducerProfileV2, UsagePurpose, UsageQuantityKey,
        UsageQuantitySource, UsageUnknownReason,
    };
    use cyder_transform::wire_usage::{
        WireDetail, WireEvidenceSource, WireMeter, WireUsageProfile, WireValue,
    };
    use std::collections::BTreeMap;
    let identity = rating
        .components()
        .first()
        .ok_or("rating context has no primary component")?
        .identity
        .clone();
    let profile_for_scene = |scene| match scene {
        cyder_domain::model::BillingScene::Conversation => {
            UsageProducerProfileV2::OpenAiConversation
        }
        cyder_domain::model::BillingScene::ImageGeneration
        | cyder_domain::model::BillingScene::ImageEdit => UsageProducerProfileV2::OpenAiImages,
        cyder_domain::model::BillingScene::Embedding => UsageProducerProfileV2::Embedding,
        cyder_domain::model::BillingScene::Rerank => UsageProducerProfileV2::Rerank,
        cyder_domain::model::BillingScene::CountTokens => UsageProducerProfileV2::CountTokens,
        cyder_domain::model::BillingScene::HostedImageTool => {
            UsageProducerProfileV2::HostedImageTool
        }
    };
    let profile_for_wire = |profile| match profile {
        WireUsageProfile::OpenAiConversation
        | WireUsageProfile::DeepseekChatConversation
        | WireUsageProfile::ClinepassChatConversation => UsageProducerProfileV2::OpenAiConversation,
        WireUsageProfile::ResponsesConversation
        | WireUsageProfile::DeepseekResponsesConversation => {
            UsageProducerProfileV2::ResponsesConversation
        }
        WireUsageProfile::AnthropicConversation
        | WireUsageProfile::DeepseekMessagesConversation => {
            UsageProducerProfileV2::AnthropicConversation
        }
        WireUsageProfile::GeminiConversation => UsageProducerProfileV2::GeminiConversation,
        WireUsageProfile::OpenAiImages => UsageProducerProfileV2::OpenAiImages,
        WireUsageProfile::OpenAiEmbedding => UsageProducerProfileV2::Embedding,
        WireUsageProfile::OpenAiRerank => UsageProducerProfileV2::Rerank,
        WireUsageProfile::GeminiCountTokens => UsageProducerProfileV2::CountTokens,
    };
    let profile = if identity.scene == cyder_domain::model::BillingScene::Conversation {
        wire_usage
            .map(|usage| profile_for_wire(usage.profile()))
            .unwrap_or_else(|| profile_for_scene(identity.scene))
    } else {
        profile_for_scene(identity.scene)
    };
    let mut component = UsageComponentObservation::new(identity.clone(), profile)
        .map_err(|_| "invalid V2 usage component")?;
    let source = |value: WireEvidenceSource| match value {
        WireEvidenceSource::ProviderReported => UsageQuantitySource::ProviderReported,
        WireEvidenceSource::DerivedExact => UsageQuantitySource::GatewayObserved,
        WireEvidenceSource::Unavailable => UsageQuantitySource::GatewayObserved,
    };
    let key = |measure, direction, modality, cache, purpose| UsageQuantityKey {
        measure,
        direction,
        modality,
        cache,
        purpose,
        scope: UsageObservationScope::Component,
    };
    let mappings = [
        (
            WireMeter::TokenUncachedInput,
            key(
                UsageMeasure::Token,
                UsageDirection::Input,
                UsageModality::Text,
                UsageCache::Uncached,
                UsagePurpose::Standard,
            ),
        ),
        (
            WireMeter::TokenCacheRead,
            key(
                UsageMeasure::Token,
                UsageDirection::Input,
                UsageModality::Text,
                UsageCache::Read,
                UsagePurpose::Standard,
            ),
        ),
        (
            WireMeter::TokenCacheWrite,
            key(
                UsageMeasure::Token,
                UsageDirection::Input,
                UsageModality::Text,
                UsageCache::Write,
                UsagePurpose::Standard,
            ),
        ),
        (
            WireMeter::TokenOutput,
            key(
                UsageMeasure::Token,
                UsageDirection::Output,
                UsageModality::Text,
                UsageCache::NotApplicable,
                UsagePurpose::Standard,
            ),
        ),
        (
            WireMeter::ImageInputCount,
            key(
                UsageMeasure::Image,
                UsageDirection::Input,
                UsageModality::Image,
                UsageCache::NotApplicable,
                UsagePurpose::ReferenceImage,
            ),
        ),
        (WireMeter::ImageOutputCount, IMAGE_OUTPUT_FINAL),
    ];
    if let Some(wire_usage) = wire_usage {
        for (meter, quantity_key) in mappings {
            if !profile.supports_quantity(quantity_key) {
                continue;
            }
            match wire_usage.meters().get(meter) {
                WireValue::Known {
                    quantity,
                    source: evidence_source,
                } => component
                    .observe_quantity(
                        quantity_key,
                        u64::try_from(quantity.get()).map_err(|_| "negative usage quantity")?,
                        source(evidence_source),
                        UsageAccountingRole::Chargeable,
                        UsageObservationSemantics::Absolute,
                    )
                    .map_err(|_| "invalid V2 usage quantity")?,
                WireValue::Unavailable => component
                    .mark_unknown(
                        quantity_key,
                        UsageAccountingRole::Chargeable,
                        UsageUnknownReason::NotObserved,
                    )
                    .map_err(|_| "invalid V2 unknown usage")?,
                WireValue::NotApplicable => {}
            }
        }
        let detail_mappings = [
            (
                WireDetail::ReasoningOutputTokens,
                key(
                    UsageMeasure::Token,
                    UsageDirection::Output,
                    UsageModality::Text,
                    UsageCache::NotApplicable,
                    UsagePurpose::Reasoning,
                ),
            ),
            (
                WireDetail::ImageInputTokens,
                key(
                    UsageMeasure::Token,
                    UsageDirection::Input,
                    UsageModality::Image,
                    UsageCache::Uncached,
                    UsagePurpose::Standard,
                ),
            ),
            (
                WireDetail::ImageOutputTokens,
                key(
                    UsageMeasure::Token,
                    UsageDirection::Output,
                    UsageModality::Image,
                    UsageCache::NotApplicable,
                    UsagePurpose::Standard,
                ),
            ),
        ];
        for (detail, quantity_key) in detail_mappings {
            if !profile.supports_quantity(quantity_key) {
                continue;
            }
            if let WireValue::Known {
                quantity,
                source: evidence_source,
            } = wire_usage.details().get(detail)
            {
                component
                    .observe_quantity(
                        quantity_key,
                        u64::try_from(quantity.get()).map_err(|_| "negative detail quantity")?,
                        source(evidence_source),
                        UsageAccountingRole::Detail,
                        UsageObservationSemantics::Absolute,
                    )
                    .map_err(|_| "invalid V2 usage detail")?;
            }
        }
        if profile.supports_quantity(IMAGE_OUTPUT_FINAL)
            && let Some(count) = wire_usage
                .meters()
                .get(WireMeter::ImageOutputCount)
                .quantity()
        {
            let count = usize::try_from(count).map_err(|_| "invalid image count")?;
            for ordinal in 0..count {
                component
                    .observe_image_result(
                        ImageResultIdentity::new("gateway.output", format!("{}", ordinal + 1))
                            .map_err(|_| "invalid image identity")?,
                        ImageResultClass::Final,
                        ImageResultSource::GatewayDecoded,
                        None,
                        true,
                        downstream_formed && succeeded,
                    )
                    .map_err(|_| "invalid image result")?;
            }
        }
    }
    component.observe_terminal();
    let mut native_components = native_components
        .into_iter()
        .map(|component| (component.identity().component_id, component))
        .collect::<BTreeMap<_, _>>();
    if let Some(mut native) = native_components.remove(&identity.component_id) {
        if downstream_formed && succeeded {
            native.mark_final_images_downstream_materialized();
        }
        component = native;
    }
    let mut observation = RequestUsageObservation::default();
    observation
        .add_component(component)
        .map_err(|_| "invalid V2 request usage")?;
    for context in rating
        .components()
        .iter()
        .filter(|context| context.identity.component_id != identity.component_id)
    {
        let component =
            if let Some(mut native) = native_components.remove(&context.identity.component_id) {
                if downstream_formed && succeeded {
                    native.mark_final_images_downstream_materialized();
                }
                native
            } else {
                let mut missing = UsageComponentObservation::new(
                    context.identity.clone(),
                    profile_for_scene(context.identity.scene),
                )
                .map_err(|_| "invalid V2 usage component")?;
                missing.observe_terminal();
                missing
            };
        observation
            .add_component(component)
            .map_err(|_| "invalid V2 request usage")?;
    }
    if !native_components.is_empty() {
        return Err("native usage references an unknown component");
    }
    let finality =
        if succeeded || wire_usage.is_some() && wire_usage_finality == WireFinality::Final {
            UsageFactFinality::Final
        } else {
            UsageFactFinality::NonFinal
        };
    observation
        .freeze(finality)
        .map_err(|_| "failed to freeze V2 usage")
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::{
        cost::{
            rate_card::CurrencyCode,
            rating::v4::{ComponentBillingContextV3, ComponentRatingContextV3, RatingContextV3},
        },
        model::BillingScene,
        usage::v2::{
            TOKEN_INPUT_STANDARD, TOKEN_INPUT_TOTAL, UsageComponentIdentity, UsageComponentRole,
            UsageProducerProfileV2,
        },
    };
    use cyder_transform::{
        images::{NativeImagesResponse, observe_native_images_usage},
        wire_usage::{WireFinality, WireUsageObservation, WireUsageProfile},
    };

    fn rating(scene: BillingScene) -> RatingContextV3 {
        let identity = UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            scene,
            10,
            20,
            30,
            "public",
            "native",
        )
        .unwrap();
        let currency = CurrencyCode::parse("USD").unwrap();
        let component = ComponentRatingContextV3::try_new(
            identity,
            ComponentBillingContextV3::Free {
                retained_rate_card_id: None,
                retained_rate_card_version_id: None,
            },
            None,
            &currency,
            100,
        )
        .unwrap();
        RatingContextV3::try_new("request-1", 100, currency, vec![component]).unwrap()
    }

    #[test]
    fn wire_projection_filters_quantities_unsupported_by_the_selected_producer() {
        for (scene, wire_profile, expected_profile) in [
            (
                BillingScene::Conversation,
                WireUsageProfile::OpenAiConversation,
                UsageProducerProfileV2::OpenAiConversation,
            ),
            (
                BillingScene::Embedding,
                WireUsageProfile::OpenAiEmbedding,
                UsageProducerProfileV2::Embedding,
            ),
        ] {
            let wire = WireUsageObservation::dispatched(wire_profile);
            let fact = project_request_usage_v2(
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
                    .any(|quantity| quantity.key == TOKEN_INPUT_STANDARD)
            );
            assert!(
                fact.components()[0]
                    .quantities()
                    .iter()
                    .all(|quantity| quantity.key != TOKEN_INPUT_TOTAL),
                "the total-input tier basis is derived during rating, not persisted as duplicate usage evidence",
            );
        }
    }

    #[test]
    fn native_image_replacement_preserves_successful_downstream_materialization() {
        let rating = rating(BillingScene::ImageGeneration);
        let response =
            NativeImagesResponse::parse(br#"{"created":1,"data":[{"b64_json":"AA=="}]}"#).unwrap();
        let native = observe_native_images_usage(
            rating.components()[0].identity.clone(),
            UsageProducerProfileV2::OpenAiImages,
            &response,
            None,
        )
        .unwrap();
        let fact =
            project_request_usage_v2(None, WireFinality::Final, &rating, vec![native], true, true)
                .unwrap();
        assert_eq!(fact.components()[0].image_results().len(), 1);
        assert!(fact.components()[0].image_results()[0].downstream_materialized);
    }
}
