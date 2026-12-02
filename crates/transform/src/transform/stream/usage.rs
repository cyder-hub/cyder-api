use serde_json::Value;

use crate::SseEvent;
use crate::transform::providers::anthropic::AnthropicUsageReducer;
use crate::wire_usage::{
    WireField, WireFieldSet, WireIssueReason, WireUsageError, WireUsageObservation, WireValue,
};
use crate::wire_usage::{WireProfileError, WireUsageOperation, WireUsageProfile};
use cyder_domain::channel::ChannelApiIdentity;
use cyder_domain::enums::UpstreamProtocol;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::transform) enum UsageMergeStrategy {
    Replace,
    FinalOnly,
    AnthropicFields,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::transform) struct UsageFrameObservation {
    pub usage_observed: bool,
    pub snapshot_regression_observed: bool,
}

/// Owns strict original-wire Usage state for one upstream stream. Projection
/// caches remain separate and can be discarded without changing this state.
#[derive(Debug)]
pub(in crate::transform) struct WireUsageStreamReducer {
    protocol: UpstreamProtocol,
    channel_api: Option<ChannelApiIdentity>,
    profile: Option<WireUsageProfile>,
    anthropic: AnthropicUsageReducer,
    anthropic_pending: bool,
    latest: Option<WireUsageObservation>,
    pending: Option<WireUsageObservation>,
    pending_error: Option<WireUsageError>,
    previous_quantities: [Option<i64>; WireField::ALL.len()],
    regressed_fields: WireFieldSet,
    finalized: bool,
}

impl WireUsageStreamReducer {
    pub(crate) fn new(protocol: UpstreamProtocol) -> Self {
        Self {
            protocol,
            channel_api: None,
            profile: None,
            anthropic: AnthropicUsageReducer::default(),
            anthropic_pending: false,
            latest: None,
            pending: None,
            pending_error: None,
            previous_quantities: [None; WireField::ALL.len()],
            regressed_fields: WireFieldSet::empty(),
            finalized: false,
        }
    }

    pub(crate) fn new_for_channel_api(
        channel_api: &ChannelApiIdentity,
    ) -> Result<Self, WireProfileError> {
        let profile = WireUsageProfile::for_channel_api(channel_api)?;
        if profile.operation() != WireUsageOperation::Conversation {
            return Err(WireProfileError::UnsupportedChannelApi {
                channel_api: *channel_api,
            });
        }
        let mut reducer = Self::new(profile.protocol());
        reducer.channel_api = Some(*channel_api);
        reducer.profile = Some(profile);
        if profile == WireUsageProfile::DeepseekMessagesConversation {
            reducer.anthropic = AnthropicUsageReducer::deepseek_messages();
        } else if profile == WireUsageProfile::CliproxyapiMessagesConversation {
            reducer.anthropic = AnthropicUsageReducer::cliproxyapi_messages();
        } else if profile == WireUsageProfile::SiliconflowMessagesConversation {
            reducer.anthropic = AnthropicUsageReducer::siliconflow_messages();
        } else if profile == WireUsageProfile::OpenrouterMessagesConversation {
            reducer.anthropic = AnthropicUsageReducer::openrouter_messages();
        } else if profile == WireUsageProfile::OpencodeZenMessagesConversation {
            reducer.anthropic = AnthropicUsageReducer::opencode_zen_messages();
        } else if profile == WireUsageProfile::NewApiMessagesConversation {
            reducer.anthropic = AnthropicUsageReducer::newapi_messages();
        } else if profile == WireUsageProfile::OpencodeGoMessagesConversation {
            reducer.anthropic = AnthropicUsageReducer::opencode_go_messages();
        } else if profile == WireUsageProfile::CommandCodeMessagesConversation {
            reducer.anthropic = AnthropicUsageReducer::command_code_messages();
        }
        Ok(reducer)
    }

    fn observe_value(
        &self,
        value: &Value,
        required: bool,
    ) -> Result<Option<WireUsageObservation>, WireUsageError> {
        match self.profile {
            Some(
                profile @ (WireUsageProfile::DeepseekChatConversation
                | WireUsageProfile::DeepseekResponsesConversation
                | WireUsageProfile::DeepseekMessagesConversation
                | WireUsageProfile::ClinepassChatConversation
                | WireUsageProfile::OpencodeGoChatConversation
                | WireUsageProfile::OpencodeGoResponsesConversation
                | WireUsageProfile::OpencodeGoMessagesConversation
                | WireUsageProfile::OpencodeGoGeminiConversation
                | WireUsageProfile::CommandCodeChatConversation
                | WireUsageProfile::CommandCodeResponsesConversation
                | WireUsageProfile::CommandCodeMessagesConversation),
            ) => crate::transform::channel_usage::observe_declared_usage(profile, value, required),
            Some(
                profile @ (WireUsageProfile::CliproxyapiChatConversation
                | WireUsageProfile::CliproxyapiResponsesConversation
                | WireUsageProfile::CliproxyapiGeminiConversation),
            ) => crate::transform::channel_usage::cliproxyapi::observe_value(
                profile, value, required,
            ),
            Some(
                profile @ (WireUsageProfile::SiliconflowChatConversation
                | WireUsageProfile::SiliconflowMessagesConversation),
            ) => crate::transform::channel_usage::siliconflow::observe_generation_value(
                profile,
                value,
                required,
                &[],
            ),
            Some(
                profile @ (WireUsageProfile::OpenrouterChatConversation
                | WireUsageProfile::OpenrouterResponsesConversation
                | WireUsageProfile::OpenrouterMessagesConversation),
            ) => {
                crate::transform::channel_usage::openrouter::observe_value(profile, value, required)
            }
            Some(
                profile @ (WireUsageProfile::OpencodeZenChatConversation
                | WireUsageProfile::OpencodeZenResponsesConversation
                | WireUsageProfile::OpencodeZenMessagesConversation
                | WireUsageProfile::OpencodeZenGeminiConversation),
            ) => crate::transform::channel_usage::opencode_zen::observe_value(
                profile, value, required,
            ),
            Some(
                profile @ (WireUsageProfile::NewApiChatConversation
                | WireUsageProfile::NewApiResponsesConversation
                | WireUsageProfile::NewApiMessagesConversation
                | WireUsageProfile::NewApiGeminiConversation),
            ) => crate::transform::channel_usage::newapi::observe_value(profile, value, required),
            Some(
                profile @ (WireUsageProfile::XaiChatConversation
                | WireUsageProfile::XaiResponsesConversation),
            ) => {
                let raw = serde_json::to_vec(value).map_err(|_| {
                    WireUsageError::ProducerProfileMismatch {
                        expected: WireUsageProfile::XaiChatConversation,
                        observed: profile,
                    }
                })?;
                crate::transform::channel_usage::xai::observe_bytes(profile, &raw, required)
            }
            _ => observe_protocol_usage(self.protocol, value, required),
        }
    }

    pub(crate) fn protocol(&self) -> UpstreamProtocol {
        self.protocol
    }

    pub(crate) fn declared_channel_profile(&self) -> Option<WireUsageProfile> {
        self.profile.filter(|profile| {
            matches!(
                profile,
                WireUsageProfile::DeepseekChatConversation
                    | WireUsageProfile::DeepseekResponsesConversation
                    | WireUsageProfile::DeepseekMessagesConversation
                    | WireUsageProfile::ClinepassChatConversation
                    | WireUsageProfile::OpencodeGoChatConversation
                    | WireUsageProfile::OpencodeGoResponsesConversation
                    | WireUsageProfile::OpencodeGoMessagesConversation
                    | WireUsageProfile::OpencodeGoGeminiConversation
                    | WireUsageProfile::CommandCodeChatConversation
                    | WireUsageProfile::CommandCodeResponsesConversation
                    | WireUsageProfile::CommandCodeMessagesConversation
                    | WireUsageProfile::CliproxyapiChatConversation
                    | WireUsageProfile::CliproxyapiResponsesConversation
                    | WireUsageProfile::CliproxyapiMessagesConversation
                    | WireUsageProfile::CliproxyapiGeminiConversation
                    | WireUsageProfile::SiliconflowChatConversation
                    | WireUsageProfile::SiliconflowMessagesConversation
                    | WireUsageProfile::OpenrouterChatConversation
                    | WireUsageProfile::OpenrouterResponsesConversation
                    | WireUsageProfile::OpenrouterMessagesConversation
                    | WireUsageProfile::OpencodeZenChatConversation
                    | WireUsageProfile::OpencodeZenResponsesConversation
                    | WireUsageProfile::OpencodeZenMessagesConversation
                    | WireUsageProfile::OpencodeZenGeminiConversation
                    | WireUsageProfile::XaiChatConversation
                    | WireUsageProfile::XaiResponsesConversation
                    | WireUsageProfile::NewApiChatConversation
                    | WireUsageProfile::NewApiResponsesConversation
                    | WireUsageProfile::NewApiMessagesConversation
                    | WireUsageProfile::NewApiGeminiConversation
            )
        })
    }

    pub(crate) fn rejects_stream_decode_failure(&self) -> bool {
        matches!(
            self.profile,
            Some(
                WireUsageProfile::DeepseekChatConversation
                    | WireUsageProfile::DeepseekResponsesConversation
                    | WireUsageProfile::DeepseekMessagesConversation
                    | WireUsageProfile::ClinepassChatConversation
                    | WireUsageProfile::OpencodeGoChatConversation
                    | WireUsageProfile::OpencodeGoResponsesConversation
                    | WireUsageProfile::OpencodeGoMessagesConversation
                    | WireUsageProfile::OpencodeGoGeminiConversation
                    | WireUsageProfile::CommandCodeChatConversation
                    | WireUsageProfile::CommandCodeResponsesConversation
                    | WireUsageProfile::CommandCodeMessagesConversation
                    | WireUsageProfile::CliproxyapiChatConversation
                    | WireUsageProfile::CliproxyapiResponsesConversation
                    | WireUsageProfile::CliproxyapiGeminiConversation
                    | WireUsageProfile::SiliconflowChatConversation
                    | WireUsageProfile::SiliconflowMessagesConversation
                    | WireUsageProfile::XaiChatConversation
                    | WireUsageProfile::XaiResponsesConversation
                    | WireUsageProfile::NewApiChatConversation
                    | WireUsageProfile::NewApiResponsesConversation
                    | WireUsageProfile::NewApiMessagesConversation
                    | WireUsageProfile::NewApiGeminiConversation
            )
        )
    }

    pub(crate) fn channel_projection(&self) -> Option<crate::transform::unified::UnifiedUsage> {
        self.declared_channel_profile()?;
        let observed = if self.protocol == UpstreamProtocol::Anthropic {
            self.anthropic.finish(false).ok().flatten()
        } else {
            self.latest.clone()
        }?;
        crate::transform::response::project_channel_usage(&observed)
    }

    pub(crate) fn observe_event(&mut self, event: &SseEvent) -> UsageFrameObservation {
        if self.finalized || event.data.is_empty() || event.data == "[DONE]" {
            return UsageFrameObservation::default();
        }
        if !event_may_contain_usage(self.protocol, &event.data) {
            return UsageFrameObservation::default();
        }
        if self.protocol == UpstreamProtocol::Anthropic {
            if !self.anthropic.observe_event_bytes(&event.data) {
                return UsageFrameObservation::default();
            }
            self.anthropic_pending = true;
            return UsageFrameObservation {
                usage_observed: true,
                snapshot_regression_observed: self.anthropic.snapshot_regression_observed(),
            };
        }

        let Ok(value) = serde_json::from_str::<Value>(&event.data) else {
            return UsageFrameObservation::default();
        };

        if self.protocol == UpstreamProtocol::Openai
            && !matches!(
                self.profile,
                Some(WireUsageProfile::ClinepassChatConversation)
            )
            && !is_openai_final_usage_snapshot(&value)
        {
            return UsageFrameObservation::default();
        }

        let observed = if let Some(
            profile @ (WireUsageProfile::CliproxyapiChatConversation
            | WireUsageProfile::CliproxyapiResponsesConversation
            | WireUsageProfile::CliproxyapiGeminiConversation),
        ) = self.declared_channel_profile()
        {
            crate::transform::channel_usage::cliproxyapi::observe_bytes(
                profile,
                event.data.as_bytes(),
                false,
            )
        } else if let Some(profile @ WireUsageProfile::SiliconflowChatConversation) =
            self.declared_channel_profile()
        {
            crate::transform::channel_usage::siliconflow::observe_generation_bytes(
                profile,
                event.data.as_bytes(),
                false,
            )
        } else if let Some(
            profile @ (WireUsageProfile::OpenrouterChatConversation
            | WireUsageProfile::OpenrouterResponsesConversation
            | WireUsageProfile::OpenrouterMessagesConversation),
        ) = self.declared_channel_profile()
        {
            crate::transform::channel_usage::openrouter::observe_bytes(
                profile,
                event.data.as_bytes(),
                false,
            )
        } else if let Some(
            profile @ (WireUsageProfile::OpencodeZenChatConversation
            | WireUsageProfile::OpencodeZenResponsesConversation
            | WireUsageProfile::OpencodeZenMessagesConversation
            | WireUsageProfile::OpencodeZenGeminiConversation),
        ) = self.declared_channel_profile()
        {
            crate::transform::channel_usage::opencode_zen::observe_bytes(
                profile,
                event.data.as_bytes(),
                false,
            )
        } else if let Some(
            profile @ (WireUsageProfile::NewApiChatConversation
            | WireUsageProfile::NewApiResponsesConversation
            | WireUsageProfile::NewApiMessagesConversation
            | WireUsageProfile::NewApiGeminiConversation),
        ) = self.declared_channel_profile()
        {
            crate::transform::channel_usage::newapi::observe_bytes(
                profile,
                event.data.as_bytes(),
                false,
            )
        } else if let Some(
            profile @ (WireUsageProfile::XaiChatConversation
            | WireUsageProfile::XaiResponsesConversation),
        ) = self.declared_channel_profile()
        {
            crate::transform::channel_usage::xai::observe_bytes(
                profile,
                event.data.as_bytes(),
                false,
            )
        } else if let Some(profile) = self.declared_channel_profile() {
            crate::transform::channel_usage::observe_declared_usage_bytes(
                profile,
                event.data.as_bytes(),
                false,
            )
        } else {
            self.observe_value(&value, false)
        };
        self.accept_observation(observed)
    }

    pub(crate) fn take_observation(
        &mut self,
        usage_required: bool,
    ) -> Result<Option<WireUsageObservation>, WireUsageError> {
        if self.protocol == UpstreamProtocol::Anthropic {
            if self.finalized || (!usage_required && !self.anthropic_pending) {
                return Ok(None);
            }
            if usage_required {
                self.finalized = true;
            }
            self.anthropic_pending = false;
            return self.anthropic.finish(usage_required);
        }
        if let Some(error) = self.pending_error.take() {
            return Err(error);
        }
        if !usage_required {
            return Ok(self.pending.take());
        }
        if self.finalized {
            return Ok(self.pending.take());
        }
        self.finalized = true;

        let observed = if let Some(latest) = self.latest.clone() {
            Ok(Some(latest))
        } else {
            self.observe_value(&Value::Object(Default::default()), true)
        }?;
        let Some(observed) = observed else {
            return Ok(None);
        };
        let observed = self.normalize_cumulative_snapshot(observed)?;
        self.latest = Some(observed.clone());
        self.pending = None;
        Ok(Some(observed))
    }

    fn accept_observation(
        &mut self,
        observed: Result<Option<WireUsageObservation>, WireUsageError>,
    ) -> UsageFrameObservation {
        match observed {
            Ok(Some(observed)) => match self.normalize_cumulative_snapshot(observed) {
                Ok(observed) => {
                    let snapshot_regression_observed = observed.issues().iter().any(|issue| {
                        issue.reason == WireIssueReason::SnapshotRegression
                            && !issue.affected_fields.is_empty()
                    });
                    self.latest = Some(observed.clone());
                    self.pending = Some(observed);
                    UsageFrameObservation {
                        usage_observed: true,
                        snapshot_regression_observed,
                    }
                }
                Err(error) => {
                    self.pending_error = Some(error);
                    UsageFrameObservation {
                        usage_observed: true,
                        snapshot_regression_observed: false,
                    }
                }
            },
            Ok(None) => UsageFrameObservation::default(),
            Err(error) => {
                self.pending_error = Some(error);
                UsageFrameObservation {
                    usage_observed: true,
                    snapshot_regression_observed: false,
                }
            }
        }
    }

    fn normalize_cumulative_snapshot(
        &mut self,
        mut observed: WireUsageObservation,
    ) -> Result<WireUsageObservation, WireUsageError> {
        if self.protocol == UpstreamProtocol::Openai && self.declared_channel_profile().is_none() {
            return Ok(observed);
        }

        for issue in observed.issues() {
            if issue.reason == WireIssueReason::SnapshotRegression {
                self.regressed_fields = self.regressed_fields.union(issue.affected_fields);
            }
        }
        for (index, field) in WireField::ALL.into_iter().enumerate() {
            if let WireValue::Known { quantity, .. } = observation_value(&observed, field) {
                let quantity = quantity.get();
                if self.regressed_fields.contains(field) {
                    continue;
                }
                match self.previous_quantities[index] {
                    Some(previous) if quantity < previous => {
                        self.regressed_fields = self.regressed_fields.with(field);
                    }
                    _ => self.previous_quantities[index] = Some(quantity),
                }
            }
        }
        for field in self.regressed_fields.fields() {
            observed.degrade(field, WireIssueReason::SnapshotRegression)?;
        }
        Ok(observed)
    }
}

fn event_may_contain_usage(protocol: UpstreamProtocol, data: &str) -> bool {
    let wire_key = match protocol {
        UpstreamProtocol::Openai | UpstreamProtocol::Responses | UpstreamProtocol::Anthropic => {
            "\"usage\""
        }
        UpstreamProtocol::Gemini => "\"usageMetadata\"",
    };
    data.contains(wire_key)
}

pub(crate) fn is_openai_final_usage_snapshot(value: &Value) -> bool {
    value.get("usage").is_some_and(|usage| !usage.is_null())
        && value
            .get("choices")
            .and_then(Value::as_array)
            .is_some_and(|choices| {
                choices.is_empty()
                    || choices.iter().all(|choice| {
                        choice
                            .get("finish_reason")
                            .is_some_and(|finish_reason| !finish_reason.is_null())
                    })
            })
}

fn observe_protocol_usage(
    protocol: UpstreamProtocol,
    value: &Value,
    usage_required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    match protocol {
        UpstreamProtocol::Openai => {
            crate::transform::providers::openai::observe_openai_response_usage(
                value,
                usage_required,
            )
        }
        UpstreamProtocol::Responses => {
            crate::transform::providers::responses::observe_responses_usage(value, usage_required)
        }
        UpstreamProtocol::Anthropic => unreachable!("Anthropic owns a field reducer"),
        UpstreamProtocol::Gemini => {
            crate::transform::providers::gemini::observe_gemini_usage(value, usage_required)
        }
    }
}

fn observation_value(observation: &WireUsageObservation, field: WireField) -> WireValue {
    match field {
        WireField::Meter(meter) => observation.meters().get(meter),
        WireField::Detail(detail) => observation.details().get(detail),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::wire_usage::{WireDetail, WireEvidenceSource, WireMeter};

    fn event(data: Value) -> SseEvent {
        SseEvent {
            data: serde_json::to_string(&data).unwrap(),
            ..Default::default()
        }
    }

    #[test]
    fn cumulative_snapshots_replace_without_accumulating_and_regression_is_sticky() {
        let mut reducer = WireUsageStreamReducer::new(UpstreamProtocol::Gemini);
        for output in [7, 7, 6, 8] {
            reducer.observe_event(&event(json!({"usageMetadata":{
                "promptTokenCount":3,
                "cachedContentTokenCount":1,
                "candidatesTokenCount":output,
                "thoughtsTokenCount":0,
                "toolUsePromptTokenCount":0,
                "totalTokenCount":3 + output
            }})));
            let observed = reducer
                .take_observation(false)
                .unwrap()
                .expect("each usage snapshot must be pending once");
            let expected = if output < 7 || output == 8 {
                WireValue::Unavailable
            } else {
                WireValue::known(output, WireEvidenceSource::DerivedExact).unwrap()
            };
            assert_eq!(observed.meters().get(WireMeter::TokenOutput), expected);
        }
    }

    #[test]
    fn openai_accepts_usage_only_on_a_terminal_snapshot() {
        let mut reducer = WireUsageStreamReducer::new(UpstreamProtocol::Openai);
        reducer.observe_event(&event(json!({
            "choices":[{"index":0,"delta":{"content":"hello"}}],
            "usage":{
                "prompt_tokens":3,
                "completion_tokens":1,
                "total_tokens":4,
                "prompt_tokens_details":{"cached_tokens":1},
                "completion_tokens_details":{"reasoning_tokens":0}
            }
        })));
        assert!(reducer.take_observation(false).unwrap().is_none());

        reducer.observe_event(&event(json!({
            "choices":[{
                "index":0,
                "delta":{"content":""},
                "finish_reason":"stop"
            }],
            "usage":{
                "prompt_tokens":3,
                "completion_tokens":2,
                "total_tokens":5,
                "prompt_tokens_details":{"cached_tokens":1},
                "completion_tokens_details":{"reasoning_tokens":1}
            }
        })));
        let observed = reducer
            .take_observation(false)
            .unwrap()
            .expect("the final OpenAI Usage snapshot must be observed");
        assert_eq!(
            observed.meters().get(WireMeter::TokenOutput),
            WireValue::known(2, WireEvidenceSource::ProviderReported).unwrap(),
        );

        let mut separate_usage_reducer = WireUsageStreamReducer::new(UpstreamProtocol::Openai);
        separate_usage_reducer.observe_event(&event(json!({
            "choices":[],
            "usage":{
                "prompt_tokens":3,
                "completion_tokens":2,
                "total_tokens":5,
                "prompt_tokens_details":{"cached_tokens":1},
                "completion_tokens_details":{"reasoning_tokens":1}
            }
        })));
        assert!(
            separate_usage_reducer
                .take_observation(false)
                .unwrap()
                .is_some(),
            "the standard OpenAI empty-choices Usage frame must remain supported",
        );
    }

    #[test]
    fn duplicate_gemini_snapshots_do_not_double_count_image_output_tokens() {
        let mut reducer = WireUsageStreamReducer::new(UpstreamProtocol::Gemini);
        let snapshot = json!({"usageMetadata":{
            "promptTokenCount":3,
            "candidatesTokenCount":5,
            "thoughtsTokenCount":0,
            "toolUsePromptTokenCount":0,
            "totalTokenCount":8,
            "promptTokensDetails":[{"modality":"TEXT","tokenCount":3}],
            "candidatesTokensDetails":[
                {"modality":"TEXT","tokenCount":3},
                {"modality":"IMAGE","tokenCount":2}
            ]
        }});

        for _ in 0..2 {
            reducer.observe_event(&event(snapshot.clone()));
            let observed = reducer
                .take_observation(false)
                .unwrap()
                .expect("each Gemini Usage snapshot must replace the prior snapshot");
            assert_eq!(
                observed.details().get(WireDetail::ImageOutputTokens),
                WireValue::known(2, WireEvidenceSource::DerivedExact).unwrap(),
            );
        }
    }

    #[test]
    fn anthropic_field_reducer_preserves_start_fields_and_replaces_output() {
        let mut reducer = WireUsageStreamReducer::new(UpstreamProtocol::Anthropic);
        reducer.observe_event(&event(json!({"type":"message_start","message":{"usage":{
            "input_tokens":11,
            "cache_creation_input_tokens":2,
            "cache_read_input_tokens":3
        }}})));
        reducer.take_observation(false).unwrap().unwrap();
        reducer.observe_event(&event(json!({
            "type":"message_delta","usage":{"output_tokens":7}
        })));
        let observed = reducer.take_observation(false).unwrap().unwrap();
        assert_eq!(
            observed.meters().get(WireMeter::TokenUncachedInput),
            WireValue::known(11, WireEvidenceSource::ProviderReported).unwrap(),
        );
        assert_eq!(
            observed.meters().get(WireMeter::TokenOutput),
            WireValue::known(7, WireEvidenceSource::ProviderReported).unwrap(),
        );
    }
}
