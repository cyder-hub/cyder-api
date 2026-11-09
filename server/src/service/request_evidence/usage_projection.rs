//! Project actual wire/native observations into the current price-independent usage fact.
use cyder_domain::usage::observation::{
    IMAGE_OUTPUT_FINAL, RequestUsageFact, RequestUsageObservation, UsageAccountingRole, UsageCache,
    UsageComponentIdentity, UsageComponentObservation, UsageComponentRole, UsageDirection,
    UsageFactFinality, UsageMeasure, UsageModality, UsageObservationScope,
    UsageObservationSemantics, UsageProducerProfile, UsagePurpose, UsageQuantityKey,
    UsageQuantitySource, UsageUnknownReason,
};
use cyder_transform::wire_usage::{
    WireDetail, WireEvidenceSource, WireFinality, WireMeter, WireUsageObservation,
    WireUsageProfile, WireValue,
};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
#[path = "usage_projection/tests.rs"]
mod tests;

pub(crate) fn project_request_usage_fact(
    wire_usage: Option<&WireUsageObservation>,
    wire_usage_finality: WireFinality,
    identities: &[UsageComponentIdentity],
    native_components: Vec<UsageComponentObservation>,
    succeeded: bool,
    downstream_formed: bool,
) -> Result<RequestUsageFact, &'static str> {
    let identity = identities
        .first()
        .ok_or("usage projection has no primary component")?
        .clone();
    let mut ids = BTreeSet::new();
    if identity.role != UsageComponentRole::Primary
        || identities
            .iter()
            .skip(1)
            .any(|i| i.role != UsageComponentRole::HostedImageTool)
        || identities.iter().any(|i| !ids.insert(i.component_id))
    {
        return Err("usage requires one primary and distinct actual tool identities");
    }
    let profile_for_scene = |scene| match scene {
        cyder_domain::model::BillingScene::Conversation => UsageProducerProfile::OpenAiConversation,
        cyder_domain::model::BillingScene::ImageGeneration
        | cyder_domain::model::BillingScene::ImageEdit => UsageProducerProfile::OpenAiImages,
        cyder_domain::model::BillingScene::Embedding => UsageProducerProfile::Embedding,
        cyder_domain::model::BillingScene::Rerank => UsageProducerProfile::Rerank,
        cyder_domain::model::BillingScene::CountTokens => UsageProducerProfile::CountTokens,
        cyder_domain::model::BillingScene::HostedImageTool => UsageProducerProfile::HostedImageTool,
    };
    let profile_for_wire = |profile| match profile {
        // These Chat contracts declare native image output on the primary
        // component; other OpenAI-wire Chat profiles remain text-only.
        WireUsageProfile::OpenrouterChatConversation | WireUsageProfile::NewApiChatConversation => {
            UsageProducerProfile::OpenAiConversationImages
        }
        WireUsageProfile::OpenAiConversation
        | WireUsageProfile::DeepseekChatConversation
        | WireUsageProfile::ClinepassChatConversation
        | WireUsageProfile::CliproxyapiChatConversation
        | WireUsageProfile::SiliconflowChatConversation
        | WireUsageProfile::OpencodeZenChatConversation
        | WireUsageProfile::OpencodeGoChatConversation
        | WireUsageProfile::CommandCodeChatConversation
        | WireUsageProfile::XaiChatConversation => UsageProducerProfile::OpenAiConversation,
        WireUsageProfile::ResponsesConversation
        | WireUsageProfile::DeepseekResponsesConversation
        | WireUsageProfile::CliproxyapiResponsesConversation
        | WireUsageProfile::OpenrouterResponsesConversation
        | WireUsageProfile::OpencodeZenResponsesConversation
        | WireUsageProfile::XaiResponsesConversation
        | WireUsageProfile::NewApiResponsesConversation
        | WireUsageProfile::OpencodeGoResponsesConversation
        | WireUsageProfile::CommandCodeResponsesConversation => {
            UsageProducerProfile::ResponsesConversation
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
            UsageProducerProfile::AnthropicConversation
        }
        WireUsageProfile::GeminiConversation
        | WireUsageProfile::CliproxyapiGeminiConversation
        | WireUsageProfile::OpencodeZenGeminiConversation
        | WireUsageProfile::NewApiGeminiConversation
        | WireUsageProfile::OpencodeGoGeminiConversation => {
            UsageProducerProfile::GeminiConversation
        }
        WireUsageProfile::OpenAiImages
        | WireUsageProfile::SiliconflowImages
        | WireUsageProfile::XaiImages
        | WireUsageProfile::NewApiImages => UsageProducerProfile::OpenAiImages,
        WireUsageProfile::OpenAiEmbedding
        | WireUsageProfile::SiliconflowEmbedding
        | WireUsageProfile::NewApiEmbedding => UsageProducerProfile::Embedding,
        WireUsageProfile::OpenAiRerank
        | WireUsageProfile::SiliconflowRerank
        | WireUsageProfile::NewApiRerank => UsageProducerProfile::Rerank,
        WireUsageProfile::GeminiCountTokens => UsageProducerProfile::CountTokens,
    };
    let profile = if identity.scene == cyder_domain::model::BillingScene::Conversation {
        wire_usage
            .map(|usage| profile_for_wire(usage.profile()))
            .unwrap_or_else(|| profile_for_scene(identity.scene))
    } else {
        profile_for_scene(identity.scene)
    };
    let mut component =
        UsageComponentObservation::new_all_modality_token_totals(identity.clone(), profile)
            .map_err(|_| "invalid usage component")?;
    let source = |value: WireEvidenceSource| match value {
        WireEvidenceSource::ProviderReported => UsageQuantitySource::ProviderReported,
        WireEvidenceSource::DerivedExact => UsageQuantitySource::GatewayObserved,
        WireEvidenceSource::Unavailable => UsageQuantitySource::GatewayObserved,
    };
    let key = |measure, direction, modality, cache, purpose| UsageQuantityKey {
        measure,
        direction,
        modality: if measure == UsageMeasure::Token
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
            {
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
                    .map_err(|_| "invalid usage quantity")?,
                WireValue::Unavailable => component
                    .mark_unknown(
                        quantity_key,
                        UsageAccountingRole::Chargeable,
                        unknown_reason(cyder_transform::wire_usage::WireField::Meter(meter)),
                    )
                    .map_err(|_| "invalid unknown usage")?,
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
                    .map_err(|_| "invalid usage detail")?;
            } else if matches!(wire_usage.details().get(detail), WireValue::Unavailable) {
                component
                    .mark_unknown(
                        quantity_key,
                        UsageAccountingRole::Detail,
                        unknown_reason(cyder_transform::wire_usage::WireField::Detail(detail)),
                    )
                    .map_err(|_| "invalid unknown detail")?;
            }
        }
    }
    component.observe_terminal();
    let mut native_map = BTreeMap::new();
    for native in native_components {
        if !identities.iter().any(|i| i == native.identity()) {
            return Err("native usage identity differs from dispatch identity");
        }
        if native_map
            .insert(native.identity().component_id, native)
            .is_some()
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
        .map_err(|_| "invalid request usage")?;
    for identity in identities
        .iter()
        .filter(|candidate| candidate.component_id != identity.component_id)
    {
        let component = if let Some(mut native) = native_components.remove(&identity.component_id) {
            if !native.execution_observed() {
                continue;
            }
            if downstream_formed && succeeded {
                native.mark_final_images_downstream_materialized();
            }
            native
        } else {
            continue;
        };
        observation
            .add_component(component)
            .map_err(|_| "invalid request usage")?;
    }
    if !native_components.is_empty() {
        return Err("native usage references an unknown component");
    }
    let finality = if succeeded || wire_usage_finality == WireFinality::Final {
        UsageFactFinality::Final
    } else {
        UsageFactFinality::NonFinal
    };
    observation
        .freeze(finality)
        .map_err(|_| "failed to freeze usage")
}
