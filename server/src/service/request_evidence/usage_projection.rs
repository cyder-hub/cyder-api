//! Project wire observations into transient V2 facts for native V24 rating.
//! Historical normalizers exist only for frozen source tests.

use cyder_transform::wire_usage::{WireFinality, WireUsageObservation};

#[cfg(test)]
mod v22_tests;
#[cfg(test)]
mod v24_tests;

#[derive(Clone, Copy, PartialEq, Eq)]
enum UsageProjectionFormat {
    Legacy,
    V22,
    V24,
}

#[cfg(test)]
pub(crate) fn project_request_usage_v2(
    wire_usage: Option<&WireUsageObservation>,
    wire_usage_finality: WireFinality,
    identities: &[cyder_domain::usage::v2::UsageComponentIdentity],
    native_components: Vec<cyder_domain::usage::v2::UsageComponentObservation>,
    succeeded: bool,
    downstream_formed: bool,
) -> Result<cyder_domain::usage::v2::RequestUsageFact, &'static str> {
    project_usage(
        wire_usage,
        wire_usage_finality,
        identities,
        native_components,
        succeeded,
        downstream_formed,
        UsageProjectionFormat::Legacy,
    )
}

/// Frozen V22 source normalization; normal finalization uses V24.
#[cfg(test)]
pub(crate) fn project_request_usage_v22(
    wire_usage: Option<&WireUsageObservation>,
    wire_usage_finality: WireFinality,
    identities: &[cyder_domain::usage::v2::UsageComponentIdentity],
    native_components: Vec<cyder_domain::usage::v2::UsageComponentObservation>,
    succeeded: bool,
    downstream_formed: bool,
) -> Result<cyder_domain::usage::v22::NormalizedRequestUsageV22, &'static str> {
    let fact = project_request_usage_fact_v22(
        wire_usage,
        wire_usage_finality,
        identities,
        native_components,
        succeeded,
        downstream_formed,
    )?;
    cyder_domain::usage::v22::normalize_request_usage_v22(&fact)
        .map_err(|_| "invalid V22 usage normalization")
}

/// Transient evidence for the frozen V22 source normalizer.
#[cfg(test)]
pub(crate) fn project_request_usage_fact_v22(
    wire_usage: Option<&WireUsageObservation>,
    wire_usage_finality: WireFinality,
    identities: &[cyder_domain::usage::v2::UsageComponentIdentity],
    native_components: Vec<cyder_domain::usage::v2::UsageComponentObservation>,
    succeeded: bool,
    downstream_formed: bool,
) -> Result<cyder_domain::usage::v2::RequestUsageFact, &'static str> {
    project_usage(
        wire_usage,
        wire_usage_finality,
        identities,
        native_components,
        succeeded,
        downstream_formed,
        UsageProjectionFormat::V22,
    )
}

/// Native V24 capture accepts actual image owners without the single-tool row limit.
pub(crate) fn project_request_usage_fact_v24(
    wire_usage: Option<&WireUsageObservation>,
    wire_usage_finality: WireFinality,
    identities: &[cyder_domain::usage::v2::UsageComponentIdentity],
    native_components: Vec<cyder_domain::usage::v2::UsageComponentObservation>,
    succeeded: bool,
    downstream_formed: bool,
) -> Result<cyder_domain::usage::v2::RequestUsageFact, &'static str> {
    project_usage(
        wire_usage,
        wire_usage_finality,
        identities,
        native_components,
        succeeded,
        downstream_formed,
        UsageProjectionFormat::V24,
    )
}

#[cfg(test)]
pub(crate) fn project_request_usage_v24(
    wire_usage: Option<&WireUsageObservation>,
    wire_usage_finality: WireFinality,
    identities: &[cyder_domain::usage::v2::UsageComponentIdentity],
    native_components: Vec<cyder_domain::usage::v2::UsageComponentObservation>,
    succeeded: bool,
    downstream_formed: bool,
) -> Result<cyder_domain::usage::v24::NormalizedRequestUsageV24, &'static str> {
    let fact = project_usage(
        wire_usage,
        wire_usage_finality,
        identities,
        native_components,
        succeeded,
        downstream_formed,
        UsageProjectionFormat::V24,
    )?;
    cyder_domain::usage::v24::normalize_request_usage_v24(&fact)
        .map_err(|_| "invalid V24 usage normalization")
}

#[allow(clippy::too_many_arguments)]
fn project_usage(
    wire_usage: Option<&WireUsageObservation>,
    wire_usage_finality: WireFinality,
    identities: &[cyder_domain::usage::v2::UsageComponentIdentity],
    native_components: Vec<cyder_domain::usage::v2::UsageComponentObservation>,
    succeeded: bool,
    downstream_formed: bool,
    format: UsageProjectionFormat,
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
    let format22 = format != UsageProjectionFormat::Legacy;
    let identity = identities
        .first()
        .ok_or("usage projection has no primary component")?
        .clone();
    if format22 {
        use cyder_domain::usage::v2::UsageComponentRole;
        let mut ids = std::collections::BTreeSet::new();
        if format == UsageProjectionFormat::V22 && identities.len() > 2
            || identity.role != UsageComponentRole::Primary
            || identities
                .iter()
                .skip(1)
                .any(|i| i.role != UsageComponentRole::HostedImageTool)
            || identities.iter().any(|i| !ids.insert(i.component_id))
        {
            return Err("V22 requires one primary and at most one distinct tool");
        }
    }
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
        // These Chat contracts declare native image output on the primary
        // component; other OpenAI-wire Chat profiles remain text-only.
        WireUsageProfile::OpenrouterChatConversation | WireUsageProfile::NewApiChatConversation => {
            UsageProducerProfileV2::OpenAiConversationImages
        }
        WireUsageProfile::OpenAiConversation
        | WireUsageProfile::DeepseekChatConversation
        | WireUsageProfile::ClinepassChatConversation
        | WireUsageProfile::CliproxyapiChatConversation
        | WireUsageProfile::SiliconflowChatConversation
        | WireUsageProfile::OpencodeZenChatConversation
        | WireUsageProfile::OpencodeGoChatConversation
        | WireUsageProfile::CommandCodeChatConversation
        | WireUsageProfile::XaiChatConversation => UsageProducerProfileV2::OpenAiConversation,
        WireUsageProfile::ResponsesConversation
        | WireUsageProfile::DeepseekResponsesConversation
        | WireUsageProfile::CliproxyapiResponsesConversation
        | WireUsageProfile::OpenrouterResponsesConversation
        | WireUsageProfile::OpencodeZenResponsesConversation
        | WireUsageProfile::XaiResponsesConversation
        | WireUsageProfile::NewApiResponsesConversation
        | WireUsageProfile::OpencodeGoResponsesConversation
        | WireUsageProfile::CommandCodeResponsesConversation => {
            UsageProducerProfileV2::ResponsesConversation
        }
        WireUsageProfile::AnthropicConversation
        | WireUsageProfile::DeepseekMessagesConversation
        | WireUsageProfile::CliproxyapiMessagesConversation
        | WireUsageProfile::SiliconflowMessagesConversation
        | WireUsageProfile::OpenrouterMessagesConversation
        | WireUsageProfile::OpencodeZenMessagesConversation
        | WireUsageProfile::NewApiMessagesConversation
        | WireUsageProfile::OpencodeGoMessagesConversation
        | WireUsageProfile::CommandCodeMessagesConversation => {
            UsageProducerProfileV2::AnthropicConversation
        }
        WireUsageProfile::GeminiConversation
        | WireUsageProfile::CliproxyapiGeminiConversation
        | WireUsageProfile::OpencodeZenGeminiConversation
        | WireUsageProfile::NewApiGeminiConversation
        | WireUsageProfile::OpencodeGoGeminiConversation => {
            UsageProducerProfileV2::GeminiConversation
        }
        WireUsageProfile::OpenAiImages
        | WireUsageProfile::SiliconflowImages
        | WireUsageProfile::XaiImages
        | WireUsageProfile::NewApiImages => UsageProducerProfileV2::OpenAiImages,
        WireUsageProfile::OpenAiEmbedding
        | WireUsageProfile::SiliconflowEmbedding
        | WireUsageProfile::NewApiEmbedding => UsageProducerProfileV2::Embedding,
        WireUsageProfile::OpenAiRerank
        | WireUsageProfile::SiliconflowRerank
        | WireUsageProfile::NewApiRerank => UsageProducerProfileV2::Rerank,
        WireUsageProfile::GeminiCountTokens => UsageProducerProfileV2::CountTokens,
    };
    let profile = if identity.scene == cyder_domain::model::BillingScene::Conversation {
        wire_usage
            .map(|usage| profile_for_wire(usage.profile()))
            .unwrap_or_else(|| profile_for_scene(identity.scene))
    } else {
        profile_for_scene(identity.scene)
    };
    let mut component = if format22 {
        UsageComponentObservation::new_all_modality_token_totals(identity.clone(), profile)
    } else {
        UsageComponentObservation::new(identity.clone(), profile)
    }
    .map_err(|_| "invalid usage component")?;
    let source = |value: WireEvidenceSource| match value {
        WireEvidenceSource::ProviderReported => UsageQuantitySource::ProviderReported,
        WireEvidenceSource::DerivedExact => UsageQuantitySource::GatewayObserved,
        WireEvidenceSource::Unavailable => UsageQuantitySource::GatewayObserved,
    };
    let key = |measure, direction, modality, cache, purpose| UsageQuantityKey {
        measure,
        direction,
        modality: if format22
            && measure == UsageMeasure::Token
            && purpose == UsagePurpose::Standard
            && modality == UsageModality::Text
        {
            UsageModality::All
        } else {
            modality
        },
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
        let unknown_reason = |field| {
            use cyder_transform::wire_usage::WireIssueReason;
            let mut reason = UsageUnknownReason::NotObserved;
            if format22 {
                for issue in wire_usage
                    .issues()
                    .iter()
                    .filter(|i| i.affected_fields.contains(field))
                {
                    reason = match issue.reason {
                        WireIssueReason::ComponentConflict | WireIssueReason::MalformedValue => {
                            UsageUnknownReason::ConflictingObservation
                        }
                        WireIssueReason::ArithmeticOverflow => {
                            UsageUnknownReason::ArithmeticOverflow
                        }
                        WireIssueReason::SnapshotRegression => {
                            UsageUnknownReason::SnapshotRegression
                        }
                        WireIssueReason::TerminalUsageNotObserved => {
                            UsageUnknownReason::TerminalNotObserved
                        }
                        WireIssueReason::ExpectedFieldMissing => reason,
                    };
                }
            }
            reason
        };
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
                        unknown_reason(cyder_transform::wire_usage::WireField::Meter(meter)),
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
            } else if format22 && matches!(wire_usage.details().get(detail), WireValue::Unavailable)
            {
                component
                    .mark_unknown(
                        quantity_key,
                        UsageAccountingRole::Detail,
                        unknown_reason(cyder_transform::wire_usage::WireField::Detail(detail)),
                    )
                    .map_err(|_| "invalid V22 unknown detail")?;
            }
        }
        if !format22
            && profile.supports_quantity(IMAGE_OUTPUT_FINAL)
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
    let mut native_map = BTreeMap::new();
    for native in native_components {
        if format22 && !identities.iter().any(|i| i == native.identity()) {
            return Err("native usage identity differs from dispatch identity");
        }
        if native_map
            .insert(native.identity().component_id, native)
            .is_some()
            && format22
        {
            return Err("duplicate native usage observation");
        }
    }
    let mut native_components = native_map;
    if let Some(mut native) = native_components.remove(&identity.component_id) {
        if downstream_formed && succeeded {
            native.mark_final_images_downstream_materialized();
        }
        if identity.scene == cyder_domain::model::BillingScene::Conversation && wire_usage.is_some()
        {
            component
                .merge_native_image_overlay(native)
                .map_err(|_| "native conversation usage overlay conflicts with wire usage")?;
        } else {
            component = native;
        }
    }
    let mut observation = RequestUsageObservation::default();
    observation
        .add_component(component)
        .map_err(|_| "invalid V2 request usage")?;
    for identity in identities
        .iter()
        .filter(|candidate| candidate.component_id != identity.component_id)
    {
        let component = if let Some(mut native) = native_components.remove(&identity.component_id) {
            if format22 && !native.execution_observed() {
                continue;
            }
            if downstream_formed && succeeded {
                native.mark_final_images_downstream_materialized();
            }
            native
        } else if format22 {
            continue;
        } else {
            let mut missing =
                UsageComponentObservation::new(identity.clone(), profile_for_scene(identity.scene))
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
    let finality = if succeeded
        || (wire_usage.is_some() || format22) && wire_usage_finality == WireFinality::Final
    {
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
        model::BillingScene,
        usage::v2::{
            IMAGE_OUTPUT_FINAL, TOKEN_INPUT_STANDARD, TOKEN_INPUT_TOTAL, UsageComponentIdentity,
            UsageComponentRole, UsageProducerProfileV2,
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
    fn only_the_openrouter_chat_profile_records_a_native_image_output() {
        for (wire_profile, expected_profile, records_images) in [
            (
                WireUsageProfile::OpenrouterChatConversation,
                UsageProducerProfileV2::OpenAiConversationImages,
                true,
            ),
            (
                WireUsageProfile::OpencodeZenChatConversation,
                UsageProducerProfileV2::OpenAiConversation,
                false,
            ),
            (
                WireUsageProfile::CliproxyapiChatConversation,
                UsageProducerProfileV2::OpenAiConversation,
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
            let fact = project_request_usage_v2(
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
                assert_eq!(component.image_results().len(), 2);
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
                UsageProducerProfileV2::OpenAiConversation,
            ),
            (
                WireUsageProfile::CliproxyapiResponsesConversation,
                UsageProducerProfileV2::ResponsesConversation,
            ),
            (
                WireUsageProfile::CliproxyapiMessagesConversation,
                UsageProducerProfileV2::AnthropicConversation,
            ),
            (
                WireUsageProfile::CliproxyapiGeminiConversation,
                UsageProducerProfileV2::GeminiConversation,
            ),
        ] {
            let wire = WireUsageObservation::dispatched(wire_profile);
            let fact = project_request_usage_v2(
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
    fn siliconflow_transient_profiles_project_to_existing_v2_families() {
        for (scene, wire_profile, expected_profile) in [
            (
                BillingScene::Conversation,
                WireUsageProfile::SiliconflowChatConversation,
                UsageProducerProfileV2::OpenAiConversation,
            ),
            (
                BillingScene::Conversation,
                WireUsageProfile::SiliconflowMessagesConversation,
                UsageProducerProfileV2::AnthropicConversation,
            ),
            (
                BillingScene::Embedding,
                WireUsageProfile::SiliconflowEmbedding,
                UsageProducerProfileV2::Embedding,
            ),
            (
                BillingScene::Rerank,
                WireUsageProfile::SiliconflowRerank,
                UsageProducerProfileV2::Rerank,
            ),
            (
                BillingScene::ImageGeneration,
                WireUsageProfile::SiliconflowImages,
                UsageProducerProfileV2::OpenAiImages,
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
            if wire_profile == WireUsageProfile::SiliconflowImages {
                assert_eq!(fact.components()[0].image_results().len(), 2);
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
        let fact = project_request_usage_v2(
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
            quantity.key.cache == cyder_domain::usage::v2::UsageCache::Read
                && quantity.value.quantity() == Some(3)
        }));
    }
}
