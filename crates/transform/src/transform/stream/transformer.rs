use crate::wire_usage::WireProfileError;
use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};
use std::collections::BTreeMap;

use serde_json::Value;

use super::output_images::OutputImageStreamReducer;
use super::session::{SessionContext, StreamTransformContext};
use super::usage::{UsageMergeStrategy, WireUsageStreamReducer};
use crate::transform::adapter::{
    DecodedSourceStreamFrame, DownstreamAdapter, UpstreamAdapter, downstream_adapter_for,
    upstream_adapter_for,
};
use crate::transform::diagnostics::{
    capture_transform_diagnostics, merge_transform_summaries, transform_failure, transform_success,
};
use crate::transform::response::observe_responses_usage;
use crate::transform::unified::*;
use crate::transform::{
    TransformAction, TransformDiagnosticFact, TransformFailureOrigin, TransformOutcomeKind,
    TransformOutcomeSummary, TransformPhase, TransformReasonCode, TransformResult,
    TransformSemanticUnit, TransformSuccess,
};
use crate::wire_usage::{WireUsageError, WireUsageObservation, WireUsageProfile};
use crate::{SseEvent, TransformContext};
use cyder_domain::enums::{DownstreamProtocol, UpstreamProtocol};

pub struct StreamTransformer {
    context: TransformContext,
    public_model_identity: Option<String>,
    pub(in crate::transform) upstream_protocol: UpstreamProtocol,
    pub(in crate::transform) downstream_protocol: DownstreamProtocol,
    pub(in crate::transform) session: SessionContext,
    usage_reducer: WireUsageStreamReducer,
    output_image_reducer: OutputImageStreamReducer,
    last_meaningful_output_observed: bool,
    channel_chat_done_seen: bool,
    terminal_failure: Option<crate::transform::TransformFailure>,
    stream_summary: crate::transform::TransformDiagnosticCollector,
    completion_fact: Option<crate::TransformRunFact>,
}

fn skip_json_whitespace(bytes: &[u8], mut index: usize) -> usize {
    while bytes
        .get(index)
        .is_some_and(|byte| matches!(byte, b' ' | b'\n' | b'\r' | b'\t'))
    {
        index += 1;
    }
    index
}

fn parse_json_string_bounds(bytes: &[u8], start: usize) -> Option<(usize, usize, usize, bool)> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut index = start + 1;
    let mut escaped = false;
    while let Some(byte) = bytes.get(index) {
        match byte {
            b'\\' => {
                escaped = true;
                index = index.checked_add(2)?;
            }
            b'"' => return Some((start + 1, index, index + 1, escaped)),
            _ => index += 1,
        }
    }
    None
}

fn skip_json_value(bytes: &[u8], start: usize) -> Option<usize> {
    let start = skip_json_whitespace(bytes, start);
    match *bytes.get(start)? {
        b'"' => parse_json_string_bounds(bytes, start).map(|(_, _, end, _)| end),
        b'{' | b'[' => {
            let mut depth = 0_u32;
            let mut index = start;
            while let Some(byte) = bytes.get(index) {
                match byte {
                    b'"' => {
                        index = parse_json_string_bounds(bytes, index)?.2;
                        continue;
                    }
                    b'{' | b'[' => depth = depth.checked_add(1)?,
                    b'}' | b']' => {
                        depth = depth.checked_sub(1)?;
                        if depth == 0 {
                            return Some(index + 1);
                        }
                    }
                    _ => {}
                }
                index += 1;
            }
            None
        }
        _ => {
            let mut index = start;
            while bytes
                .get(index)
                .is_some_and(|byte| !matches!(byte, b',' | b'}' | b' ' | b'\n' | b'\r' | b'\t'))
            {
                index += 1;
            }
            (index > start).then_some(index)
        }
    }
}

fn anthropic_sse_payload_type(raw: &str) -> Option<&str> {
    let bytes = raw.as_bytes();
    let mut index = skip_json_whitespace(bytes, 0);
    if bytes.get(index) != Some(&b'{') {
        return None;
    }
    index += 1;
    loop {
        index = skip_json_whitespace(bytes, index);
        if bytes.get(index) == Some(&b'}') {
            return None;
        }
        let (key_start, key_end, key_next, key_escaped) = parse_json_string_bounds(bytes, index)?;
        index = skip_json_whitespace(bytes, key_next);
        if bytes.get(index) != Some(&b':') {
            return None;
        }
        index = skip_json_whitespace(bytes, index + 1);
        if !key_escaped && &bytes[key_start..key_end] == b"type" {
            let (value_start, value_end, _, value_escaped) =
                parse_json_string_bounds(bytes, index)?;
            if value_escaped {
                return None;
            }
            return std::str::from_utf8(&bytes[value_start..value_end]).ok();
        }
        index = skip_json_whitespace(bytes, skip_json_value(bytes, index)?);
        match bytes.get(index) {
            Some(b',') => index += 1,
            Some(b'}') | None => return None,
            _ => return None,
        }
    }
}

fn responses_image_event(raw: &str) -> Option<bool> {
    let value = serde_json::from_str::<Value>(raw).ok()?;
    let event_type = value.get("type").and_then(Value::as_str)?;
    if event_type.starts_with("response.image_generation_call.") {
        return Some(false);
    }
    let terminal = matches!(
        event_type,
        "response.completed" | "response.incomplete" | "response.failed" | "response.error"
    );
    if terminal
        && value
            .pointer("/response/output")
            .and_then(Value::as_array)
            .is_some_and(|output| {
                output.iter().any(|item| {
                    item.get("type").and_then(Value::as_str) == Some("image_generation_call")
                })
            })
    {
        Some(true)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceStreamTermination {
    Succeeded,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StreamFrameDisposition {
    EmptyFrame,
    LifecycleSent,
    LifecycleNoOutput,
    SemanticNoOutput,
    Passthrough,
    ObservationDegraded,
    ControlledLoss,
    Sent,
}

#[derive(Debug)]
pub struct StreamTransformOutput {
    pub events: Vec<SseEvent>,
    pub meaningful_output_observed: bool,
    pub disposition: StreamFrameDisposition,
}

impl std::ops::Deref for StreamTransformOutput {
    type Target = [SseEvent];

    fn deref(&self) -> &Self::Target {
        &self.events
    }
}

impl IntoIterator for StreamTransformOutput {
    type Item = SseEvent;
    type IntoIter = std::vec::IntoIter<SseEvent>;

    fn into_iter(self) -> Self::IntoIter {
        self.events.into_iter()
    }
}

pub struct StreamBatchTransformOutput {
    pub events: Vec<SseEvent>,
    pub input_event_count: usize,
    pub accounted_input_count: usize,
    pub disposition_counts: BTreeMap<StreamFrameDisposition, usize>,
}

impl StreamTransformer {
    pub fn new(
        context: &TransformContext,
        upstream_protocol: UpstreamProtocol,
        downstream_protocol: DownstreamProtocol,
    ) -> Self {
        Self::new_with_context(
            context.clone(),
            upstream_protocol,
            downstream_protocol,
            None,
        )
    }

    pub fn new_for_channel_api(
        context: &TransformContext,
        channel_api: &ChannelApiIdentity,
        downstream_protocol: DownstreamProtocol,
        public_model_identity: Option<&str>,
    ) -> Result<Self, WireProfileError> {
        let usage_reducer = WireUsageStreamReducer::new_for_channel_api(channel_api)?;
        let mut transformer = Self::new_with_public_model_identity(
            context,
            usage_reducer.protocol(),
            downstream_protocol,
            public_model_identity,
        );
        transformer.session.set_source_channel_api(*channel_api);
        transformer.usage_reducer = usage_reducer;
        Ok(transformer)
    }

    pub fn new_with_public_model_identity(
        context: &TransformContext,
        upstream_protocol: UpstreamProtocol,
        downstream_protocol: DownstreamProtocol,
        public_model_identity: Option<&str>,
    ) -> Self {
        Self::new_with_context(
            context.clone(),
            upstream_protocol,
            downstream_protocol,
            public_model_identity
                .filter(|identity| !identity.is_empty())
                .map(str::to_owned),
        )
    }

    fn new_with_context(
        context: TransformContext,
        upstream_protocol: UpstreamProtocol,
        downstream_protocol: DownstreamProtocol,
        public_model_identity: Option<String>,
    ) -> Self {
        Self {
            context,
            public_model_identity,
            upstream_protocol,
            downstream_protocol,
            session: SessionContext::default(),
            usage_reducer: WireUsageStreamReducer::new(upstream_protocol),
            output_image_reducer: OutputImageStreamReducer::new(upstream_protocol),
            last_meaningful_output_observed: false,
            channel_chat_done_seen: false,
            terminal_failure: None,
            stream_summary: Default::default(),
            completion_fact: None,
        }
    }

    pub fn transform_event_with_observation(
        &mut self,
        event: SseEvent,
    ) -> TransformResult<StreamTransformOutput> {
        self.transform_event(event)
    }

    pub fn transform_events(
        &mut self,
        events: Vec<SseEvent>,
    ) -> TransformResult<StreamBatchTransformOutput> {
        let input_event_count = events.len();
        let mut transformed = Vec::new();
        let mut summaries = Vec::with_capacity(input_event_count);
        let mut accounted_input_count = 0;
        let mut disposition_counts = BTreeMap::new();
        for event in events {
            match self.transform_event(event) {
                Ok(success) => {
                    transformed.extend(success.value.events);
                    *disposition_counts
                        .entry(success.value.disposition)
                        .or_default() += 1;
                    summaries.push(success.summary);
                    accounted_input_count += 1;
                }
                Err(mut failure) => {
                    summaries.push(failure.summary);
                    failure.summary = merge_transform_summaries(summaries);
                    return Err(failure);
                }
            }
        }
        Ok(TransformSuccess {
            value: StreamBatchTransformOutput {
                events: transformed,
                input_event_count,
                accounted_input_count,
                disposition_counts,
            },
            summary: merge_transform_summaries(summaries),
        })
    }

    fn source_adapter(&self) -> &'static UpstreamAdapter {
        upstream_adapter_for(self.upstream_protocol)
    }

    fn target_adapter(&self) -> &'static DownstreamAdapter {
        downstream_adapter_for(self.downstream_protocol)
    }

    pub(in crate::transform) fn stream_context(&mut self) -> StreamTransformContext<'_> {
        StreamTransformContext::new(
            &self.context,
            self.upstream_protocol,
            self.downstream_protocol,
            self.public_model_identity.as_deref(),
            &mut self.session,
        )
    }

    fn record_transformed_events(&mut self, events: &[SseEvent]) {
        for event in events {
            self.session.push_transformed_event(event.clone());
        }
    }

    pub(in crate::transform) fn usage_merge_strategy(&self) -> UsageMergeStrategy {
        match self.upstream_protocol {
            UpstreamProtocol::Gemini | UpstreamProtocol::Responses => UsageMergeStrategy::Replace,
            UpstreamProtocol::Anthropic => UsageMergeStrategy::AnthropicFields,
            UpstreamProtocol::Openai => UsageMergeStrategy::FinalOnly,
        }
    }

    /// Drains the wire-specific reducer once per observed snapshot. A terminal
    /// caller sets `usage_required` to materialize controlled missing fields.
    pub fn observe_usage_fact(
        &mut self,
        usage_required: bool,
    ) -> Result<Option<WireUsageObservation>, WireUsageError> {
        self.usage_reducer.take_observation(usage_required)
    }

    pub fn diagnostics_snapshot(&self) -> TransformOutcomeSummary {
        let summary = self.stream_summary.snapshot();
        if summary.total_fact_count == 0 {
            merge_transform_summaries([summary, self.session.diagnostics_snapshot()])
        } else {
            summary
        }
    }

    /// The caller has consumed a source terminal or successfully encoded EOF output.
    pub fn record_completion(&mut self) {
        if let Some(completion) = self.completion_fact {
            self.stream_summary
                .record_run_fact(crate::TransformSide::Response, completion);
        }
    }

    pub fn record_entry(&mut self) {
        self.stream_summary.record_run_fact(
            crate::TransformSide::Response,
            crate::TransformRunFact::Entered,
        );
    }

    pub fn validate_source_termination(&self) -> TransformResult<()> {
        if let Some(failure) = &self.terminal_failure {
            return Err(failure.clone());
        }
        if self.upstream_protocol == UpstreamProtocol::Gemini
            && self.session.gemini_source_observation_degraded()
        {
            let (semantic_unit, reason_code) =
                self.session.gemini_source_observation_error().unwrap_or((
                    TransformSemanticUnit::Lifecycle,
                    TransformReasonCode::IllegalUpstreamTerminal,
                ));
            return Err(transform_failure(
                TransformFailureOrigin::UpstreamPayload,
                TransformPhase::StreamDecode,
                semantic_unit,
                reason_code,
                None,
            ));
        }
        let terminal_is_valid = match self.upstream_protocol {
            UpstreamProtocol::Responses => self.session.responses_source_terminal_seen(),
            UpstreamProtocol::Anthropic => self.session.anthropic_source_terminal_seen(),
            UpstreamProtocol::Gemini => self.session.gemini_source_terminal_seen(),
            UpstreamProtocol::Openai
                if self.usage_reducer.declared_channel_profile().is_some()
                    || self.is_ollama_cloud_chat() =>
            {
                self.channel_chat_done_seen
            }
            UpstreamProtocol::Openai => true,
        };
        if terminal_is_valid {
            return Ok(transform_success(
                (),
                TransformPhase::StreamDecode,
                TransformSemanticUnit::Lifecycle,
                TransformOutcomeKind::Lossless,
                TransformAction::PassThrough,
                TransformReasonCode::LosslessConversion,
            ));
        }

        Err(transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            TransformPhase::StreamDecode,
            TransformSemanticUnit::Lifecycle,
            TransformReasonCode::IllegalUpstreamTerminal,
            None,
        ))
    }

    pub fn source_termination(&self) -> Option<SourceStreamTermination> {
        if self.terminal_failure.is_some()
            && (self.usage_reducer.declared_channel_profile().is_some() || self.is_ollama_cloud())
        {
            return Some(SourceStreamTermination::Failed);
        }
        match self.upstream_protocol {
            UpstreamProtocol::Openai if self.channel_chat_done_seen => {
                Some(SourceStreamTermination::Succeeded)
            }
            UpstreamProtocol::Responses if self.session.responses_source_terminal_seen() => {
                Some(if self.session.responses_source_failed() {
                    SourceStreamTermination::Failed
                } else {
                    SourceStreamTermination::Succeeded
                })
            }
            UpstreamProtocol::Anthropic if self.session.anthropic_source_terminal_seen() => {
                Some(if self.session.anthropic_source_failed() {
                    SourceStreamTermination::Failed
                } else {
                    SourceStreamTermination::Succeeded
                })
            }
            UpstreamProtocol::Gemini if self.session.gemini_source_failed() => {
                Some(SourceStreamTermination::Failed)
            }
            _ => None,
        }
    }

    pub fn finalize_source_eof_events(&mut self) -> TransformResult<Vec<SseEvent>> {
        if self.upstream_protocol == UpstreamProtocol::Gemini
            && self.downstream_protocol != DownstreamProtocol::Gemini
        {
            let finish_reason = self.session.finish_reason_cache_clone().ok_or_else(|| {
                transform_failure(
                    TransformFailureOrigin::UpstreamPayload,
                    TransformPhase::StreamDecode,
                    TransformSemanticUnit::Lifecycle,
                    TransformReasonCode::IllegalUpstreamTerminal,
                    None,
                )
            })?;
            let mut terminal_events = Vec::new();
            if self.downstream_protocol == DownstreamProtocol::Anthropic
                && !self.session.anthropic_target_message_started()
            {
                terminal_events.push(UnifiedStreamEvent::MessageStart {
                    id: Some(self.get_or_generate_stream_id()),
                    model: self.session.stream_model_clone(),
                    role: UnifiedRole::Assistant,
                });
            }
            terminal_events.push(UnifiedStreamEvent::MessageDelta {
                finish_reason: Some(finish_reason),
            });
            if let Some(usage) = self.session.unified_usage_cache_clone() {
                terminal_events.push(UnifiedStreamEvent::Usage { usage });
            }
            terminal_events.push(UnifiedStreamEvent::MessageStop);
            let success = self.stream_events_to_target_events(terminal_events)?;
            self.record_transformed_events(&success.value);
            self.stream_summary.absorb(success.summary.clone());
            return Ok(success);
        }

        Ok(transform_success(
            Vec::new(),
            TransformPhase::StreamEncode,
            TransformSemanticUnit::Lifecycle,
            TransformOutcomeKind::Lossless,
            TransformAction::Drop,
            TransformReasonCode::NoSemanticOutput,
        ))
    }

    fn observe_degraded_responses_core(&mut self, raw: &str) -> Result<(), ()> {
        let value = serde_json::from_str::<Value>(raw).map_err(|_| ())?;
        let Some(event_type) = value.get("type").and_then(Value::as_str) else {
            return Ok(());
        };

        if event_type == "response.usage" {
            if let Some(usage) = observe_responses_usage(&value) {
                self.session.merge_usage(usage, UsageMergeStrategy::Replace);
            }
            return Ok(());
        }

        if event_type == "error" {
            let code_is_valid = value
                .get("code")
                .and_then(Value::as_str)
                .is_some_and(|code| !code.is_empty());
            let message_is_valid = value
                .get("message")
                .and_then(Value::as_str)
                .is_some_and(|message| !message.is_empty());
            if !code_is_valid || !message_is_valid {
                return Err(());
            }
            self.session
                .mark_responses_source_terminal(Some(value.clone()));
            return Ok(());
        }

        if !matches!(
            event_type,
            "response.queued"
                | "response.in_progress"
                | "response.completed"
                | "response.incomplete"
                | "response.failed"
        ) {
            return Ok(());
        }

        let response = value.get("response").ok_or(())?;
        let response_id = response
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or(())?;
        let response_model = response
            .get("model")
            .and_then(Value::as_str)
            .filter(|model| !model.is_empty())
            .ok_or(())?;
        if !self
            .session
            .responses_source_identity_matches(response_id, response_model)
        {
            return Err(());
        }

        let status = response.get("status").and_then(Value::as_str).ok_or(())?;
        let error = response.get("error").filter(|error| !error.is_null());
        match event_type {
            "response.queued" if status == "queued" && error.is_none() => return Ok(()),
            "response.in_progress" if status == "in_progress" && error.is_none() => {
                return Ok(());
            }
            "response.completed" if status == "completed" && error.is_none() => {}
            "response.incomplete" if status == "incomplete" && error.is_none() => {
                if !response
                    .get("incomplete_details")
                    .and_then(|details| details.get("reason"))
                    .and_then(Value::as_str)
                    .is_some_and(|reason| !reason.is_empty())
                {
                    return Err(());
                }
            }
            "response.failed" if status == "failed" && error.is_some() => {}
            _ => return Err(()),
        }

        if let Some(usage) = observe_responses_usage(&value) {
            self.session.merge_usage(usage, UsageMergeStrategy::Replace);
        }
        self.session.mark_responses_source_terminal(error.cloned());
        Ok(())
    }

    pub(crate) fn get_or_generate_stream_id(&mut self) -> String {
        self.session
            .get_or_generate_stream_id(&self.context, self.upstream_protocol)
    }

    pub(in crate::transform) fn normalize_unified_chunk_session_state(
        &mut self,
        unified_chunk: &mut UnifiedChunkResponse,
    ) {
        let chunk_core = unified_chunk.core();
        self.session.set_stream_model_if_present(chunk_core.model);
        if self.upstream_protocol == UpstreamProtocol::Gemini {
            for choice in &mut unified_chunk.choices {
                let has_tool_call = choice
                    .delta
                    .content
                    .iter()
                    .any(|part| matches!(part, UnifiedContentPartDelta::ToolCallDelta(_)));
                if has_tool_call {
                    self.session
                        .mark_gemini_source_tool_call_candidate(choice.index);
                }
                if choice.finish_reason.as_deref() == Some("stop")
                    && self
                        .session
                        .gemini_source_candidate_has_tool_call(choice.index)
                {
                    choice.finish_reason = Some("tool_calls".to_string());
                }
                for part in &mut choice.delta.content {
                    if let UnifiedContentPartDelta::ToolCallDelta(tool_call) = part {
                        if let Some(id) = tool_call.id.clone() {
                            self.session.remember_tool_call_id(id);
                        } else {
                            let stable_id = self.session.get_or_create_gemini_tool_call_id(
                                choice.index,
                                tool_call.index,
                                tool_call.name.as_deref().unwrap_or(""),
                            );
                            tool_call.id = Some(stable_id.clone());
                            self.session.remember_tool_call_id(stable_id);
                        }
                    }
                }
            }
        }

        if let Some(usage) = chunk_core.usage {
            if self.upstream_protocol != UpstreamProtocol::Gemini
                || !self.session.gemini_usage_observation_degraded()
            {
                self.session.merge_usage(usage, self.usage_merge_strategy());
            }
        }
        if let Some(finish_reason) = unified_chunk
            .choices
            .iter()
            .find_map(|choice| choice.finish_reason.clone())
        {
            self.session.set_finish_reason_cache(Some(finish_reason));
        }
    }

    pub(crate) fn update_session_from_stream_events(&mut self, events: &[UnifiedStreamEvent]) {
        for event in events {
            self.update_session_from_stream_event(event);
        }
    }

    pub(crate) fn update_session_from_stream_event(&mut self, event: &UnifiedStreamEvent) {
        let strategy = self.usage_merge_strategy();
        self.session.update_from_stream_event(event, strategy);
    }

    fn stream_events_to_target_events(
        &mut self,
        mut stream_events: Vec<UnifiedStreamEvent>,
    ) -> TransformResult<Vec<SseEvent>> {
        if self.downstream_protocol == DownstreamProtocol::Anthropic
            && (self.is_ollama_cloud_chat()
                || matches!(
                    self.usage_reducer.declared_channel_profile(),
                    Some(
                        crate::wire_usage::WireUsageProfile::ClinepassChatConversation
                            | crate::wire_usage::WireUsageProfile::CommandCodeChatConversation
                            | crate::wire_usage::WireUsageProfile::OpenrouterChatConversation
                            | crate::wire_usage::WireUsageProfile::DeepseekChatConversation
                            | crate::wire_usage::WireUsageProfile::DeepseekResponsesConversation
                    )
                ))
        {
            let mut context = self.stream_context();
            let state = context.anthropic_session_mut();
            for event in &mut stream_events {
                let (kind, index) = match event {
                    UnifiedStreamEvent::ContentBlockStart { index, .. }
                    | UnifiedStreamEvent::ContentBlockDelta { index, .. }
                    | UnifiedStreamEvent::ContentBlockStop { index } => {
                        (super::session::ChatBlockKind::Text, index)
                    }
                    UnifiedStreamEvent::ReasoningStart { index }
                    | UnifiedStreamEvent::ReasoningDelta { index, .. }
                    | UnifiedStreamEvent::ReasoningStop { index } => {
                        (super::session::ChatBlockKind::Reasoning, index)
                    }
                    UnifiedStreamEvent::ToolCallStart { index, .. }
                    | UnifiedStreamEvent::ToolCallArgumentsDelta { index, .. }
                    | UnifiedStreamEvent::ToolCallStop { index, .. } => {
                        (super::session::ChatBlockKind::Tool, index)
                    }
                    _ => continue,
                };
                let key = (kind, *index);
                let allocated = if let Some(known) = state.chat_block_indices.get(&key) {
                    *known
                } else {
                    let next = state.clinepass_next_block_index;
                    state.clinepass_next_block_index = next.checked_add(1).ok_or_else(|| {
                        transform_failure(
                            TransformFailureOrigin::TargetCapability,
                            TransformPhase::StreamEncode,
                            TransformSemanticUnit::Lifecycle,
                            TransformReasonCode::InvalidProtocolShape,
                            None,
                        )
                    })?;
                    state.chat_block_indices.insert(key, next);
                    next
                };
                *index = allocated;
            }
        }
        if self.downstream_protocol == DownstreamProtocol::Responses
            && (self.upstream_protocol == UpstreamProtocol::Anthropic
                || self.is_ollama_cloud_chat()
                || matches!(
                    self.usage_reducer.declared_channel_profile(),
                    Some(
                        crate::wire_usage::WireUsageProfile::ClinepassChatConversation
                            | crate::wire_usage::WireUsageProfile::CommandCodeChatConversation
                            | crate::wire_usage::WireUsageProfile::OpenrouterChatConversation
                            | crate::wire_usage::WireUsageProfile::DeepseekChatConversation
                            | crate::wire_usage::WireUsageProfile::DeepseekMessagesConversation
                    )
                ))
        {
            if self.upstream_protocol == UpstreamProtocol::Anthropic {
                // Native Messages blocks are projected by their semantic
                // lifecycle. Generic item mirrors must not create duplicates
                // or overwrite completed thought in the Responses snapshot.
                stream_events.retain(|event| {
                    !matches!(
                        event,
                        UnifiedStreamEvent::ItemAdded { .. } | UnifiedStreamEvent::ItemDone { .. }
                    )
                });
            }
            let invalid = || {
                transform_failure(
                    TransformFailureOrigin::TargetCapability,
                    TransformPhase::StreamEncode,
                    TransformSemanticUnit::Lifecycle,
                    TransformReasonCode::InvalidProtocolShape,
                    None,
                )
            };
            let mut context = self.stream_context();
            let state = context.responses_mut();
            let last = state
                .chat_tool_output_indices
                .values()
                .copied()
                .chain(state.chat_reasoning_output_indices.values().copied())
                .max();
            // MessageStart owns index zero. Keep the codec cursor unchanged:
            // its first event still has to materialize that message.
            let mut next = state.next_output_index.max(1);
            if let Some(last) = last {
                next = next.max(last.checked_add(1).ok_or_else(invalid)?);
            }
            for event in &mut stream_events {
                let (index, item_index, tool) = match event {
                    UnifiedStreamEvent::ContentPartAdded {
                        item_index,
                        part_index,
                        ..
                    }
                    | UnifiedStreamEvent::ContentPartDone {
                        item_index,
                        part_index,
                        ..
                    } => {
                        let source_index = item_index.unwrap_or(*part_index);
                        let next_part = u32::try_from(state.chat_text_part_indices.len())
                            .map_err(|_| invalid())?;
                        *part_index = *state
                            .chat_text_part_indices
                            .entry(source_index)
                            .or_insert(next_part);
                        *item_index = Some(0);
                        continue;
                    }
                    UnifiedStreamEvent::ReasoningStart { index }
                    | UnifiedStreamEvent::ReasoningStop { index } => (index, None, false),
                    UnifiedStreamEvent::ReasoningDelta {
                        index,
                        item_index,
                        part_index,
                        ..
                    } => {
                        *part_index = Some(0);
                        (index, Some(item_index), false)
                    }
                    UnifiedStreamEvent::ToolCallStart { index, .. }
                    | UnifiedStreamEvent::ToolCallStop { index, .. } => (index, None, true),
                    UnifiedStreamEvent::ToolCallArgumentsDelta {
                        index, item_index, ..
                    } => (index, Some(item_index), true),
                    UnifiedStreamEvent::ContentBlockDelta {
                        index,
                        item_index,
                        part_index,
                        ..
                    } => {
                        let source_index = *index;
                        let next_part = u32::try_from(state.chat_text_part_indices.len())
                            .map_err(|_| invalid())?;
                        let allocated = *state
                            .chat_text_part_indices
                            .entry(source_index)
                            .or_insert(next_part);
                        *index = 0;
                        *item_index = Some(0);
                        *part_index = Some(allocated);
                        continue;
                    }
                    _ => continue,
                };
                let known = if tool {
                    state.chat_tool_output_indices.get(index).copied()
                } else {
                    state.chat_reasoning_output_indices.get(index).copied()
                };
                let allocated = if let Some(known) = known {
                    known
                } else {
                    let allocated = next;
                    next = next.checked_add(1).ok_or_else(invalid)?;
                    if tool {
                        state.chat_tool_output_indices.insert(*index, allocated);
                    } else {
                        state
                            .chat_reasoning_output_indices
                            .insert(*index, allocated);
                    }
                    allocated
                };
                *index = allocated;
                if let Some(item_index) = item_index {
                    *item_index = Some(allocated);
                }
            }
        }

        if let Some(error) = stream_events.iter().find_map(|event| match event {
            UnifiedStreamEvent::Error { error } => Some(error),
            _ => None,
        }) {
            self.session.set_last_error(error.clone());
            return Err(transform_failure(
                TransformFailureOrigin::UpstreamPayload,
                TransformPhase::StreamDecode,
                TransformSemanticUnit::StreamError,
                TransformReasonCode::InvalidProtocolShape,
                None,
            ));
        }

        if self.session.usage_projection_blocked() {
            stream_events.retain(|event| !matches!(event, UnifiedStreamEvent::Usage { .. }));
        }

        crate::transform::public_identity::apply_to_unified_stream_events(
            &mut stream_events,
            self.downstream_protocol,
            self.public_model_identity.as_deref(),
        );

        let target_adapter = self.target_adapter();
        let mut context = self.stream_context();
        (target_adapter.stream.encode_events)(stream_events, &mut context)
    }

    /// Only codec scratch metadata is supplied for the platform's sparse SSE
    /// frames. Native delivery and the original usage observer keep actual bytes.
    fn prepare_clinepass_stream_frame(
        &mut self,
        body: &mut Value,
    ) -> Result<(), crate::TransformFailure> {
        let invalid = |reason| {
            transform_failure(
                TransformFailureOrigin::UpstreamPayload,
                TransformPhase::StreamDecode,
                TransformSemanticUnit::Lifecycle,
                reason,
                None,
            )
        };
        let id = body
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| invalid(TransformReasonCode::InvalidProtocolShape))?;
        if self
            .session
            .stream_id_clone()
            .is_some_and(|known| known != id)
        {
            return Err(invalid(TransformReasonCode::IllegalUpstreamTerminal));
        }
        let choices = body
            .get("choices")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid(TransformReasonCode::InvalidProtocolShape))?;
        if self.session.finish_reason_cache().is_some() && !choices.is_empty() {
            return Err(invalid(TransformReasonCode::IllegalUpstreamTerminal));
        }
        super::super::chat_reasoning::prepare_stream_content(
            body,
            self.downstream_protocol != DownstreamProtocol::Openai,
        )?;
        let mut ids = std::collections::BTreeMap::new();
        for (index, call) in self.stream_context().openai_source_tool_calls() {
            if let Some(id) = call.id.as_ref() {
                ids.insert(id.clone(), *index);
            }
        }
        for choice in body
            .get("choices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for call in choice
                .pointer("/delta/tool_calls")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let (Some(id), Some(index)) = (
                    call.get("id").and_then(Value::as_str),
                    call.get("index").and_then(Value::as_u64),
                ) {
                    let index = u32::try_from(index)
                        .map_err(|_| invalid(TransformReasonCode::InvalidProtocolShape))?;
                    if id.trim().is_empty()
                        || ids
                            .insert(id.to_owned(), index)
                            .is_some_and(|known| known != index)
                    {
                        return Err(invalid(TransformReasonCode::InvalidProtocolShape));
                    }
                }
            }
        }
        let source_model = self.session.stream_model_clone();
        let first_frame = !self.session.has_stream_id();
        let object = body
            .as_object_mut()
            .ok_or_else(|| invalid(TransformReasonCode::InvalidProtocolShape))?;
        let mut synthetic = false;
        for (field, value) in [
            ("object", Value::String("chat.completion.chunk".into())),
            ("created", Value::Number(0.into())),
            (
                "model",
                Value::String(
                    source_model
                        .or_else(|| self.public_model_identity.clone())
                        .unwrap_or_else(|| "unknown".into()),
                ),
            ),
        ] {
            if !object.contains_key(field) {
                object.insert(field.into(), value);
                synthetic = true;
            }
        }
        if first_frame {
            if let Some(choice) = object
                .get_mut("choices")
                .and_then(Value::as_array_mut)
                .and_then(|choices| choices.first_mut())
            {
                if let Some(delta) = choice.get_mut("delta").and_then(Value::as_object_mut) {
                    if !delta.contains_key("role") {
                        delta.insert("role".into(), Value::String("assistant".into()));
                        synthetic = true;
                    }
                }
            }
        }
        if synthetic {
            crate::transform::diagnostics::record_captured_transform_fact(
                TransformDiagnosticFact {
                    sequence: 0,
                    phase: TransformPhase::StreamDecode,
                    semantic_unit: TransformSemanticUnit::Metadata,
                    outcome: TransformOutcomeKind::Lossless,
                    action: TransformAction::Synthesize,
                    reason_code: TransformReasonCode::SyntheticEnvelope,
                    safe_summary: None,
                },
            );
        }
        Ok(())
    }

    fn decode_source_frame(&mut self, raw: &str) -> TransformResult<DecodedSourceStreamFrame> {
        let source_adapter = self.source_adapter();
        let declared_profile = self.usage_reducer.declared_channel_profile();
        if declared_profile.is_none() && !self.is_ollama_cloud() {
            return (source_adapter.stream.decode_source)(raw, &mut self.stream_context());
        }
        let mut body: Value = serde_json::from_str(raw).map_err(|_| {
            transform_failure(
                TransformFailureOrigin::UpstreamPayload,
                TransformPhase::StreamDecode,
                TransformSemanticUnit::StreamFrame,
                TransformReasonCode::InvalidProtocolShape,
                None,
            )
        })?;
        let usage_present = body.get("usage").is_some_and(|value| !value.is_null())
            || ["response", "message", "delta"].iter().any(|container| {
                body.get(container)
                    .and_then(|value| value.get("usage"))
                    .is_some_and(|value| !value.is_null())
            });
        if body.get("error").is_some_and(|error| !error.is_null())
            || body.get("type").and_then(Value::as_str) == Some("error")
            || body
                .get("choices")
                .and_then(Value::as_array)
                .is_some_and(|choices| {
                    choices
                        .iter()
                        .any(|choice| choice["finish_reason"] == "error")
                })
        {
            return Err(transform_failure(
                TransformFailureOrigin::UpstreamPayload,
                TransformPhase::StreamDecode,
                TransformSemanticUnit::StreamError,
                if self.usage_reducer.declared_channel_profile()
                    == Some(crate::wire_usage::WireUsageProfile::ClinepassChatConversation)
                {
                    TransformReasonCode::UpstreamApplicationFailed
                } else {
                    TransformReasonCode::InvalidProtocolShape
                },
                None,
            ));
        }
        let mut native_reasoning = false;
        match self.usage_reducer.declared_channel_profile() {
            Some(WireUsageProfile::ClinepassChatConversation) => {
                self.prepare_clinepass_stream_frame(&mut body)?
            }
            profile
                if self.is_ollama_cloud_chat()
                    || matches!(
                        profile,
                        Some(
                            WireUsageProfile::OpenrouterChatConversation
                                | WireUsageProfile::CommandCodeChatConversation
                        )
                    ) =>
            {
                if self.downstream_protocol == DownstreamProtocol::Openai {
                    native_reasoning = super::super::chat_reasoning::observe_native_stream_text(
                        &mut body,
                        self.stream_context()
                            .current_content_block_index()
                            .is_some(),
                    );
                } else {
                    super::super::chat_reasoning::project_stream_content(
                        &mut body,
                        !self.session.has_stream_id(),
                    )?;
                }
            }
            _ => {}
        }
        if declared_profile.is_none() {
            // Ollama Cloud keeps the original wire's usage fields. Only its
            // content carrier and application-error boundary need this pass.
            let scratch = serde_json::to_string(&body).expect("JSON Value serialization");
            let decoded =
                (source_adapter.stream.decode_source)(&scratch, &mut self.stream_context())?;
            self.last_meaningful_output_observed |= native_reasoning;
            return Ok(decoded);
        }
        if self.upstream_protocol == UpstreamProtocol::Anthropic
            && self.downstream_protocol != DownstreamProtocol::Anthropic
            && (body.get("content_block").is_some_and(|block| {
                block["type"] == "thinking"
                    && block.get("signature").is_some_and(|signature| {
                        !signature.is_null() && signature.as_str() != Some("")
                    })
            }) || body
                .get("delta")
                .is_some_and(|delta| delta["type"] == "signature_delta"))
        {
            return Err(transform_failure(
                TransformFailureOrigin::TargetCapability,
                TransformPhase::StreamEncode,
                TransformSemanticUnit::ReasoningContent,
                TransformReasonCode::UnsupportedReasoning,
                None,
            ));
        }
        if self.upstream_protocol == UpstreamProtocol::Responses {
            if self.downstream_protocol != DownstreamProtocol::Responses {
                let opaque = |item: &Value| {
                    item["type"] == "reasoning"
                        && item
                            .get("encrypted_content")
                            .is_some_and(|value| !value.is_null() && value.as_str() != Some(""))
                };
                if body.get("item").is_some_and(opaque)
                    || body
                        .get("response")
                        .and_then(|response| response.get("output"))
                        .and_then(Value::as_array)
                        .is_some_and(|items| items.iter().any(opaque))
                {
                    return Err(transform_failure(
                        TransformFailureOrigin::TargetCapability,
                        TransformPhase::StreamEncode,
                        TransformSemanticUnit::ReasoningContent,
                        TransformReasonCode::UnsupportedReasoning,
                        None,
                    ));
                }
            }
            let downstream = self.downstream_protocol;
            let native = super::deepseek::observe_custom_frame(
                &mut body,
                self.stream_context().responses_mut(),
                downstream,
            )?;
            if let Some(meaningful_output) = native {
                return Ok(transform_success(
                    DecodedSourceStreamFrame::NativeSemantic { meaningful_output },
                    TransformPhase::StreamDecode,
                    TransformSemanticUnit::ToolCallDelta,
                    TransformOutcomeKind::Passthrough,
                    TransformAction::PassThrough,
                    TransformReasonCode::SameWirePassthrough,
                ));
            }
            if let Some(items) = body
                .get_mut("response")
                .and_then(|response| response.get_mut("output"))
                .and_then(Value::as_array_mut)
            {
                for item in items {
                    if item["type"] == "reasoning"
                        && let Some(object) = item.as_object_mut()
                    {
                        object
                            .entry("summary")
                            .or_insert_with(|| serde_json::json!([]));
                    }
                }
            }
            if let Some(item) = body.get_mut("item").and_then(Value::as_object_mut) {
                if item.get("type").is_some_and(|kind| kind == "reasoning") {
                    item.entry("summary")
                        .or_insert_with(|| serde_json::json!([]));
                }
            }
        }
        // Original frames have already entered the producer-specific observer.
        // Content codecs receive a scratch copy without generic wire Usage DTOs.
        // No normalization changes the original event delivered on the native wire.
        if let Some(root) = body.as_object_mut() {
            root.remove("usage");
            for container in ["response", "message", "delta"] {
                if let Some(object) = root.get_mut(container).and_then(Value::as_object_mut) {
                    object.remove("usage");
                }
            }
            if self.usage_reducer.declared_channel_profile()
                == Some(crate::wire_usage::WireUsageProfile::SiliconflowChatConversation)
            {
                // SiliconFlow Chat chunks may omit envelope metadata. The
                // source codec receives only these scratch values; the original
                // same-wire event remains byte-for-byte available downstream.
                root.entry("created")
                    .or_insert_with(|| Value::Number(0.into()));
                root.entry("model").or_insert_with(|| {
                    Value::String(
                        self.public_model_identity
                            .clone()
                            .unwrap_or_else(|| "unknown".into()),
                    )
                });
            }
        }
        let scratch = serde_json::to_string(&body).expect("JSON Value serialization");
        let mut decoded =
            (source_adapter.stream.decode_source)(&scratch, &mut self.stream_context())?;
        self.last_meaningful_output_observed |= native_reasoning;
        let projected = self.usage_reducer.channel_projection();
        match &mut decoded.value {
            DecodedSourceStreamFrame::NativeSemantic { .. } => {}
            DecodedSourceStreamFrame::Events(events) => {
                events.retain(|event| !matches!(event, UnifiedStreamEvent::Usage { .. }));
                if let Some(usage) = projected {
                    self.session
                        .merge_usage(usage.clone(), UsageMergeStrategy::Replace);
                    // Emit Usage only on actual usage-bearing input frames. The
                    // last trusted snapshot remains available to terminal codecs.
                    if usage_present {
                        events.push(UnifiedStreamEvent::Usage { usage });
                    }
                }
            }
            DecodedSourceStreamFrame::LegacyChunk(chunk) => chunk.usage = projected,
        }
        Ok(decoded)
    }

    fn is_ollama_cloud_chat(&self) -> bool {
        self.session.source_channel_api()
            == Some(ChannelApiIdentity {
                channel_type: ChannelType::OllamaCloud,
                api_id: ChannelApiId::ChatCompletions,
            })
    }

    fn is_ollama_cloud(&self) -> bool {
        self.session
            .source_channel_api()
            .is_some_and(|api| api.channel_type == ChannelType::OllamaCloud)
    }

    fn declares_platform_frames(&self) -> bool {
        self.session.source_channel_api().is_some_and(|identity| {
            crate::transform::channel_events::owns_platform_frames(identity.channel_type)
        })
    }

    fn is_platform_metadata_frame(&self, event: &SseEvent) -> bool {
        let Some(identity) = self.session.source_channel_api() else {
            return false;
        };
        crate::transform::channel_events::is_platform_metadata_frame(
            identity.channel_type,
            self.upstream_protocol,
            event.event.as_deref(),
            &event.data,
        )
    }

    pub fn transform_event(&mut self, event: SseEvent) -> TransformResult<StreamTransformOutput> {
        self.record_entry();
        if let Some(failure) = &self.terminal_failure {
            return Err(failure.clone());
        }

        if self.channel_chat_done_seen && !event.data.is_empty() {
            let failure = transform_failure(
                TransformFailureOrigin::UpstreamPayload,
                TransformPhase::StreamDecode,
                TransformSemanticUnit::Lifecycle,
                TransformReasonCode::IllegalUpstreamTerminal,
                None,
            );
            self.terminal_failure = Some(failure.clone());
            return Err(failure);
        }
        // Platform metadata frames are dropped before any observer sees them,
        // so a cost frame can never add an output image, a token quantity, a
        // unified event or a failure. The stream is never extended to wait for
        // one either; a frame the platform already sent is simply classified.
        if self.is_platform_metadata_frame(&event) {
            return Ok(transform_success(
                StreamTransformOutput {
                    events: Vec::new(),
                    meaningful_output_observed: false,
                    disposition: StreamFrameDisposition::SemanticNoOutput,
                },
                TransformPhase::StreamDecode,
                TransformSemanticUnit::StreamFrame,
                TransformOutcomeKind::Lossless,
                TransformAction::Drop,
                TransformReasonCode::NoSemanticOutput,
            ));
        }
        self.output_image_reducer.observe_event(&event);
        let usage_frame = self.usage_reducer.observe_event(&event);
        if usage_frame.usage_observed {
            self.session
                .prepare_usage_projection_frame(usage_frame.snapshot_regression_observed);
        }

        let input_is_empty = event.data.is_empty();
        let input_is_done = event.data == "[DONE]";
        let original_event = (!input_is_empty).then(|| event.clone());
        let session_before = self.session.semantic_snapshot();
        let (result, mut captured_summary) =
            capture_transform_diagnostics(|| self.transform_event_inner(event));
        match result {
            Ok(mut success) => {
                if self.completion_fact == Some(crate::TransformRunFact::PassthroughCompleted) {
                    success.summary.retain_response_observation();
                    captured_summary.retain_response_observation();
                }
                success.summary = merge_transform_summaries([success.summary, captured_summary]);
                if let Some(fact) = success.summary.control_fact() {
                    let failure = crate::transform::TransformFailure {
                        request_validation: None,
                        origin: if fact.action == TransformAction::Reject {
                            TransformFailureOrigin::TargetCapability
                        } else {
                            TransformFailureOrigin::TargetEncoding
                        },
                        phase: fact.phase,
                        semantic_unit: fact.semantic_unit,
                        reason_code: fact.reason_code,
                        summary: success.summary,
                    };
                    self.session.restore_semantic_snapshot(session_before);
                    self.stream_summary.absorb(failure.summary.clone());
                    self.terminal_failure = Some(failure.clone());
                    return Err(failure);
                }
                let disposition = classify_stream_disposition(
                    input_is_empty,
                    input_is_done,
                    &success.value,
                    &success.summary,
                );
                if let Some(original_event) = original_event {
                    self.session.push_original_event(original_event);
                }
                self.record_transformed_events(&success.value);
                self.stream_summary.absorb(success.summary.clone());
                Ok(TransformSuccess {
                    value: StreamTransformOutput {
                        events: success.value,
                        meaningful_output_observed: self.last_meaningful_output_observed,
                        disposition,
                    },
                    summary: success.summary,
                })
            }
            Err(mut failure) => {
                failure.summary = merge_transform_summaries([failure.summary, captured_summary]);
                self.session.restore_semantic_snapshot(session_before);
                self.stream_summary.absorb(failure.summary.clone());
                self.terminal_failure = Some(failure.clone());
                Err(failure)
            }
        }
    }

    fn transform_event_inner(&mut self, event: SseEvent) -> TransformResult<Vec<SseEvent>> {
        self.last_meaningful_output_observed = false;
        if event.data.is_empty() {
            return Ok(transform_success(
                Vec::new(),
                TransformPhase::StreamDecode,
                TransformSemanticUnit::StreamFrame,
                TransformOutcomeKind::Lossless,
                TransformAction::Drop,
                TransformReasonCode::NoSemanticOutput,
            ));
        }

        if self.upstream_protocol == UpstreamProtocol::Anthropic
            && let Some(event_name) = event.event.as_deref()
            && let Some(payload_type) = anthropic_sse_payload_type(&event.data)
            && event_name != payload_type
        {
            return Err(transform_failure(
                TransformFailureOrigin::UpstreamPayload,
                TransformPhase::StreamDecode,
                TransformSemanticUnit::Lifecycle,
                TransformReasonCode::StreamEventTypeMismatch,
                Some(crate::transform::TransformSafeSummary::from_bytes(
                    event.data.as_bytes(),
                )),
            ));
        }

        if self.upstream_protocol == UpstreamProtocol::Responses
            && self.usage_reducer.declared_channel_profile().is_some()
            && let Some(event_name) = event.event.as_deref()
            && let Ok(body) = serde_json::from_str::<Value>(&event.data)
            && body
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|payload_type| payload_type != event_name)
        {
            return Err(transform_failure(
                TransformFailureOrigin::UpstreamPayload,
                TransformPhase::StreamDecode,
                TransformSemanticUnit::Lifecycle,
                TransformReasonCode::StreamEventTypeMismatch,
                None,
            ));
        }

        // Handle OpenAI-compatible stream termination before same-wire observation,
        // because `[DONE]` is a valid marker rather than a JSON source frame.
        if self.upstream_protocol == UpstreamProtocol::Openai && event.data == "[DONE]" {
            if self.usage_reducer.declared_channel_profile().is_some()
                || self.declares_platform_frames()
                || self.is_ollama_cloud_chat()
            {
                if self.session.finish_reason_cache().is_none() {
                    return Err(transform_failure(
                        TransformFailureOrigin::UpstreamPayload,
                        TransformPhase::StreamDecode,
                        TransformSemanticUnit::Lifecycle,
                        TransformReasonCode::IllegalUpstreamTerminal,
                        None,
                    ));
                }
                self.channel_chat_done_seen = true;
            }
            let transformed = match self.downstream_protocol {
                DownstreamProtocol::Anthropic => {
                    self.stream_events_to_target_events(vec![UnifiedStreamEvent::MessageStop])
                }
                DownstreamProtocol::Responses
                    if self.is_ollama_cloud_chat()
                        || matches!(
                        self.usage_reducer.declared_channel_profile(),
                        Some(
                            crate::wire_usage::WireUsageProfile::ClinepassChatConversation
                                | crate::wire_usage::WireUsageProfile::CommandCodeChatConversation
                                | crate::wire_usage::WireUsageProfile::OpenrouterChatConversation
                                | crate::wire_usage::WireUsageProfile::DeepseekChatConversation
                        )
                    ) =>
                {
                    self.stream_events_to_target_events(vec![UnifiedStreamEvent::MessageStop])
                }
                DownstreamProtocol::Gemini => Ok(transform_success(
                    Vec::new(),
                    TransformPhase::StreamDecode,
                    TransformSemanticUnit::Lifecycle,
                    TransformOutcomeKind::Lossless,
                    TransformAction::Drop,
                    TransformReasonCode::NoSemanticOutput,
                )),
                _ => Ok(transform_success(
                    vec![event],
                    TransformPhase::StreamDecode,
                    TransformSemanticUnit::Lifecycle,
                    TransformOutcomeKind::Lossless,
                    TransformAction::Send,
                    TransformReasonCode::LosslessConversion,
                )),
            };
            return transformed;
        }

        if matches!(
            (self.upstream_protocol, self.downstream_protocol),
            (UpstreamProtocol::Openai, DownstreamProtocol::Openai)
                | (UpstreamProtocol::Responses, DownstreamProtocol::Responses)
                | (UpstreamProtocol::Anthropic, DownstreamProtocol::Anthropic)
                | (UpstreamProtocol::Gemini, DownstreamProtocol::Gemini)
        ) {
            self.completion_fact = Some(crate::TransformRunFact::PassthroughCompleted);
            if matches!(
                self.usage_reducer.declared_channel_profile(),
                Some(
                    crate::wire_usage::WireUsageProfile::CliproxyapiResponsesConversation
                        | crate::wire_usage::WireUsageProfile::XaiResponsesConversation
                        | crate::wire_usage::WireUsageProfile::NewApiResponsesConversation
                        | crate::wire_usage::WireUsageProfile::OpencodeGoResponsesConversation
                        | crate::wire_usage::WireUsageProfile::CommandCodeResponsesConversation
                )
            ) && let Some(terminal) = responses_image_event(&event.data)
            {
                if terminal && self.observe_degraded_responses_core(&event.data).is_err() {
                    return Err(transform_failure(
                        TransformFailureOrigin::UpstreamPayload,
                        TransformPhase::StreamDecode,
                        TransformSemanticUnit::ResponsesUnknownItem,
                        TransformReasonCode::InvalidProtocolShape,
                        None,
                    ));
                }
                self.last_meaningful_output_observed = true;
                let public_event =
                    crate::transform::public_identity::apply_to_same_wire_stream_event(
                        event,
                        self.downstream_protocol,
                        self.public_model_identity.as_deref(),
                    );
                return Ok(transform_success(
                    vec![public_event],
                    TransformPhase::StreamDecode,
                    TransformSemanticUnit::StreamFrame,
                    TransformOutcomeKind::Passthrough,
                    TransformAction::PassThrough,
                    TransformReasonCode::SameWirePassthrough,
                ));
            }
            // Best effort to update session state from passthrough events (e.g. usage info)
            // is transactional as an observation: a rejected DTO must not retain
            // partially inferred lifecycle state, while the original frame remains
            // available for usage/diagnostic fallback.
            let observation_session_before = self.session.semantic_snapshot();
            let decoded_frame = self.decode_source_frame(&event.data);
            let observation_summary = match decoded_frame {
                Ok(success) => {
                    self.last_meaningful_output_observed |=
                        success.value.meaningful_output_observed();
                    if self.usage_reducer.declared_channel_profile()
                        == Some(crate::wire_usage::WireUsageProfile::ClinepassChatConversation)
                        && serde_json::from_str::<Value>(&event.data)
                            .ok()
                            .is_some_and(|body| {
                                body.get("choices").and_then(Value::as_array).is_some_and(
                                    |choices| {
                                        choices.iter().any(|choice| {
                                            choice
                                                .pointer("/delta/reasoning_details")
                                                .and_then(Value::as_array)
                                                .is_some_and(|details| !details.is_empty())
                                        })
                                    },
                                )
                            })
                    {
                        self.last_meaningful_output_observed = true;
                    }
                    match success.value {
                        DecodedSourceStreamFrame::NativeSemantic { .. } => {}
                        DecodedSourceStreamFrame::Events(stream_events) => {
                            self.update_session_from_stream_events(&stream_events);
                        }
                        DecodedSourceStreamFrame::LegacyChunk(mut unified_chunk) => {
                            self.normalize_unified_chunk_session_state(&mut unified_chunk);
                        }
                    }
                    success.summary
                }
                Err(failure) => {
                    if self.usage_reducer.rejects_stream_decode_failure() || self.is_ollama_cloud()
                    {
                        return Err(failure);
                    }
                    let preserve_gemini_core = self.upstream_protocol == UpstreamProtocol::Gemini
                        && failure.semantic_unit == TransformSemanticUnit::Usage;
                    if !preserve_gemini_core {
                        self.session
                            .restore_semantic_snapshot(observation_session_before);
                    }
                    if self.upstream_protocol == UpstreamProtocol::Gemini {
                        let mut context = self.stream_context();
                        if preserve_gemini_core {
                            context.invalidate_gemini_usage_observation();
                        } else {
                            context.invalidate_gemini_stream_observation(
                                failure.semantic_unit,
                                failure.reason_code,
                            );
                        }
                    }
                    if self.upstream_protocol == UpstreamProtocol::Anthropic
                        && failure.reason_code == TransformReasonCode::InvalidProtocolShape
                    {
                        return Err(failure);
                    }
                    if self.upstream_protocol == UpstreamProtocol::Responses
                        && self.observe_degraded_responses_core(&event.data).is_err()
                    {
                        return Err(failure);
                    }
                    let fact = TransformDiagnosticFact {
                        sequence: 0,
                        phase: TransformPhase::ResponseObserve,
                        semantic_unit: TransformSemanticUnit::StreamFrame,
                        outcome: TransformOutcomeKind::ObservationDegraded,
                        action: TransformAction::PassThrough,
                        reason_code: TransformReasonCode::ObservationParseFailed,
                        safe_summary: failure
                            .summary
                            .facts
                            .first()
                            .and_then(|fact| fact.safe_summary.clone()),
                    };
                    self.session.record_diagnostic(fact.clone());
                    let mut collector = crate::transform::TransformDiagnosticCollector::default();
                    collector.record(fact);
                    collector.into_summary()
                }
            };
            let public_event = crate::transform::public_identity::apply_to_same_wire_stream_event(
                event,
                self.downstream_protocol,
                self.public_model_identity.as_deref(),
            );
            let passthrough = transform_success(
                vec![public_event],
                TransformPhase::StreamDecode,
                TransformSemanticUnit::StreamFrame,
                TransformOutcomeKind::Passthrough,
                TransformAction::PassThrough,
                TransformReasonCode::SameWirePassthrough,
            );
            return Ok(TransformSuccess {
                value: passthrough.value,
                summary: merge_transform_summaries([observation_summary, passthrough.summary]),
            });
        }

        let target_adapter = self.target_adapter();
        self.completion_fact = Some(crate::TransformRunFact::ConversionCompleted);
        let decoded_frame = self.decode_source_frame(&event.data);

        let decoded = decoded_frame?;
        self.last_meaningful_output_observed = decoded.value.meaningful_output_observed();
        let decoded_summary = decoded.summary;
        let transformed = match decoded.value {
            DecodedSourceStreamFrame::NativeSemantic { .. } => Err(transform_failure(
                TransformFailureOrigin::TargetCapability,
                TransformPhase::StreamEncode,
                TransformSemanticUnit::ToolCall,
                TransformReasonCode::UnsupportedContent,
                None,
            )),
            DecodedSourceStreamFrame::Events(stream_events) => {
                self.update_session_from_stream_events(&stream_events);
                self.stream_events_to_target_events(stream_events)
            }
            DecodedSourceStreamFrame::LegacyChunk(mut unified_chunk) => {
                if self.upstream_protocol == UpstreamProtocol::Gemini
                    && unified_chunk
                        .synthetic_metadata
                        .as_ref()
                        .is_none_or(|metadata| !metadata.id)
                    && self.session.stream_id_clone().is_none()
                {
                    self.session.set_stream_id(unified_chunk.id.clone());
                }
                let consistent_id = self.get_or_generate_stream_id();
                unified_chunk.id = consistent_id;
                self.normalize_unified_chunk_session_state(&mut unified_chunk);
                if self.session.usage_projection_blocked() {
                    unified_chunk.usage = None;
                }
                if self.upstream_protocol == UpstreamProtocol::Gemini
                    && self.downstream_protocol != DownstreamProtocol::Gemini
                {
                    for choice in &mut unified_chunk.choices {
                        choice.finish_reason = None;
                    }
                    unified_chunk.usage = None;
                }
                crate::transform::public_identity::apply_to_unified_chunk(
                    &mut unified_chunk,
                    self.downstream_protocol,
                    self.public_model_identity.as_deref(),
                );
                let mut context = self.stream_context();
                (target_adapter.stream.encode_legacy_chunk)(unified_chunk, &mut context)
            }
        };

        match transformed {
            Ok(mut success) => {
                success.summary = merge_transform_summaries([decoded_summary, success.summary]);
                Ok(success)
            }
            Err(mut failure) => {
                failure.summary = merge_transform_summaries([decoded_summary, failure.summary]);
                Err(failure)
            }
        }
    }

    pub fn materialized_output_image_count(&self) -> Result<Option<i64>, WireUsageError> {
        self.output_image_reducer.quantity()
    }
}

pub(super) fn classify_stream_disposition(
    input_is_empty: bool,
    input_is_done: bool,
    events: &[SseEvent],
    summary: &TransformOutcomeSummary,
) -> StreamFrameDisposition {
    if summary
        .outcome_counts
        .contains_key(&TransformOutcomeKind::ObservationDegraded)
    {
        return StreamFrameDisposition::ObservationDegraded;
    }
    if summary.outcome_counts.keys().any(|outcome| {
        matches!(
            outcome,
            TransformOutcomeKind::ControlledLossMinor | TransformOutcomeKind::ControlledLossMajor
        )
    }) {
        return StreamFrameDisposition::ControlledLoss;
    }
    if input_is_empty {
        return StreamFrameDisposition::EmptyFrame;
    }
    if input_is_done {
        return if events.is_empty() {
            StreamFrameDisposition::LifecycleNoOutput
        } else {
            StreamFrameDisposition::LifecycleSent
        };
    }
    if events.is_empty() {
        return StreamFrameDisposition::SemanticNoOutput;
    }
    if summary
        .outcome_counts
        .contains_key(&TransformOutcomeKind::Passthrough)
    {
        StreamFrameDisposition::Passthrough
    } else {
        StreamFrameDisposition::Sent
    }
}
