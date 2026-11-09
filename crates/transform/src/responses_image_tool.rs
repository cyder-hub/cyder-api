//! Native Responses image-generation tool request rewriting and result reduction.
use cyder_domain::usage::observation::UsageProducerProfile;

use std::collections::BTreeSet;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Serialize;
use serde_json::Value;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenHostedImageToolIdentity {
    pub provider_id: i64,
    pub model_id: i64,
    pub model_version_id: i64,
    pub public_name: String,
    pub upstream_model_name: String,
}

impl FrozenHostedImageToolIdentity {
    fn validate(&self) -> Result<(), ResponsesImageToolError> {
        if self.provider_id <= 0
            || self.model_id <= 0
            || self.model_version_id <= 0
            || self.public_name.is_empty()
            || self.upstream_model_name.is_empty()
            || self.public_name.chars().any(char::is_control)
            || self.upstream_model_name.chars().any(char::is_control)
        {
            Err(ResponsesImageToolError::InvalidFrozenIdentity)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HostedImageToolRewrite {
    pub tool_ordinal: usize,
    pub explicit_public_model: bool,
    pub frozen_model_id: i64,
    pub frozen_model_version_id: i64,
}

/// Rewrites the one native image tool after catalog planning. It never resolves
/// names itself and never falls back to an upstream-native string.
pub fn rewrite_responses_image_tool(
    body: &mut Value,
    identity: &FrozenHostedImageToolIdentity,
) -> Result<HostedImageToolRewrite, ResponsesImageToolError> {
    rewrite_image_tool(body, identity, true)
}

/// xAI's Responses image tool has no model field. The frozen identity still
/// governs local ACL, usage, and rate selection; it is never sent as a tool
/// model or presented as xAI's actual chosen model.
pub fn rewrite_xai_responses_image_tool(
    body: &mut Value,
    identity: &FrozenHostedImageToolIdentity,
) -> Result<HostedImageToolRewrite, ResponsesImageToolError> {
    rewrite_image_tool(body, identity, false)
}

fn rewrite_image_tool(
    body: &mut Value,
    identity: &FrozenHostedImageToolIdentity,
    send_model: bool,
) -> Result<HostedImageToolRewrite, ResponsesImageToolError> {
    identity.validate()?;
    let tools = body
        .get_mut("tools")
        .and_then(Value::as_array_mut)
        .ok_or(ResponsesImageToolError::ToolMissing)?;
    let ordinals = tools
        .iter()
        .enumerate()
        .filter_map(|(ordinal, tool)| {
            (tool.get("type").and_then(Value::as_str) == Some("image_generation"))
                .then_some(ordinal)
        })
        .collect::<Vec<_>>();
    if ordinals.len() != 1 {
        return Err(if ordinals.is_empty() {
            ResponsesImageToolError::ToolMissing
        } else {
            ResponsesImageToolError::DuplicateTool
        });
    }
    let ordinal = ordinals[0];
    let tool = tools[ordinal]
        .as_object_mut()
        .ok_or(ResponsesImageToolError::InvalidTool)?;
    if !send_model && tool.contains_key("model") {
        return Err(ResponsesImageToolError::UnplannedModel);
    }
    let explicit_public_model = match tool.get("model") {
        None | Some(Value::Null) => false,
        Some(Value::String(value)) if value == &identity.public_name => true,
        Some(Value::String(_)) => return Err(ResponsesImageToolError::UnplannedModel),
        Some(_) => return Err(ResponsesImageToolError::InvalidTool),
    };
    if send_model {
        tool.insert(
            "model".to_owned(),
            Value::String(identity.upstream_model_name.clone()),
        );
    }
    Ok(HostedImageToolRewrite {
        tool_ordinal: ordinal,
        explicit_public_model,
        frozen_model_id: identity.model_id,
        frozen_model_version_id: identity.model_version_id,
    })
}

fn valid_xai_final_payload(encoded: &str) -> bool {
    STANDARD
        .decode(encoded)
        .is_ok_and(|bytes| crate::xai_images::detected_image_mime(&bytes).is_some())
}

/// xAI documents base64 image bytes for final tool results. Validate those
/// bytes before recording final image facts; progress and failed calls may
/// have no result at all.
pub fn validate_xai_image_tool_response(response: &Value) -> Result<(), ResponsesImageToolError> {
    let output = response
        .get("output")
        .and_then(Value::as_array)
        .ok_or(ResponsesImageToolError::InvalidResult)?;
    for item in output
        .iter()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("image_generation_call"))
    {
        match item.get("result").or_else(|| item.get("results")) {
            Some(Value::String(encoded)) if valid_xai_final_payload(encoded) => {}
            Some(Value::Array(results)) => {
                for result in results.iter().filter(|result| result_is_final(result)) {
                    let encoded = result
                        .get("b64_json")
                        .or_else(|| result.get("result"))
                        .and_then(Value::as_str)
                        .ok_or(ResponsesImageToolError::InvalidResult)?;
                    if !valid_xai_final_payload(encoded) {
                        return Err(ResponsesImageToolError::InvalidResult);
                    }
                }
            }
            None | Some(Value::Null)
                if item.get("status").and_then(Value::as_str) != Some("completed") => {}
            _ => return Err(ResponsesImageToolError::InvalidResult),
        }
    }
    Ok(())
}

pub fn validate_xai_image_tool_stream_event(event: &Value) -> Result<(), ResponsesImageToolError> {
    match event.get("type").and_then(Value::as_str) {
        Some("response.image_generation_call.final_image") => {
            let encoded = event
                .get("b64_json")
                .or_else(|| event.get("result"))
                .and_then(Value::as_str)
                .ok_or(ResponsesImageToolError::InvalidResult)?;
            if !valid_xai_final_payload(encoded) {
                return Err(ResponsesImageToolError::InvalidResult);
            }
        }
        Some("response.image_generation_call.completed") => {
            if let Some(encoded) = event.get("b64_json").or_else(|| event.get("result")) {
                if !encoded.as_str().is_some_and(valid_xai_final_payload) {
                    return Err(ResponsesImageToolError::InvalidResult);
                }
            }
        }
        Some("response.completed" | "response.failed" | "response.incomplete") => {
            if let Some(response) = event.get("response") {
                validate_xai_image_tool_response(response)?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct FinalImageIdentity {
    call_id: String,
    output_index: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponsesImageToolReducer {
    calls: BTreeSet<String>,
    finals: BTreeSet<FinalImageIdentity>,
    preview_ids: BTreeSet<FinalImageIdentity>,
    preview_events: u64,
    terminal: bool,
    image_tokens: Option<u64>,
    image_tokens_valid: bool,
    stream_events: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ResponsesImageToolObservation {
    pub call_count: u64,
    pub new_final_images: u64,
    pub final_image_count: u64,
    pub preview_event_count: u64,
    pub terminal: bool,
}

impl ResponsesImageToolReducer {
    pub fn observe_non_stream_response(
        &mut self,
        response: &Value,
    ) -> Result<ResponsesImageToolObservation, ResponsesImageToolError> {
        let output = response
            .get("output")
            .and_then(Value::as_array)
            .ok_or(ResponsesImageToolError::InvalidResult)?;
        let mut new_final_images = 0_u64;
        for item in output.iter().filter(|item| {
            item.get("type").and_then(Value::as_str) == Some("image_generation_call")
        }) {
            let call_id = call_id(item)?;
            self.calls.insert(call_id.to_owned());
            match item.get("result").or_else(|| item.get("results")) {
                Some(Value::String(result)) if !result.is_empty() => {
                    new_final_images += u64::from(self.finals.insert(FinalImageIdentity {
                        call_id: call_id.to_owned(),
                        output_index: 0,
                    }));
                }
                Some(Value::Array(results)) => {
                    for (index, result) in results.iter().enumerate() {
                        let output_index = result
                            .get("output_index")
                            .and_then(Value::as_u64)
                            .map(u32::try_from)
                            .transpose()
                            .map_err(|_| ResponsesImageToolError::InvalidResult)?
                            .unwrap_or(
                                u32::try_from(index)
                                    .map_err(|_| ResponsesImageToolError::Overflow)?,
                            );
                        let identity = FinalImageIdentity {
                            call_id: call_id.to_owned(),
                            output_index,
                        };
                        if result_is_final(result) {
                            new_final_images += u64::from(self.finals.insert(identity));
                        } else if result_is_preview(result) {
                            self.preview_ids.insert(identity);
                            self.preview_events = self
                                .preview_events
                                .checked_add(1)
                                .ok_or(ResponsesImageToolError::Overflow)?;
                        }
                    }
                }
                None | Some(Value::Null) => {}
                Some(_) => return Err(ResponsesImageToolError::InvalidResult),
            }
        }
        self.terminal = matches!(
            response.get("status").and_then(Value::as_str),
            Some("completed" | "incomplete" | "failed" | "cancelled")
        );
        self.observe_tool_usage(response);
        Ok(self.observation(new_final_images))
    }

    pub fn observe_stream_event(
        &mut self,
        event: &Value,
    ) -> Result<ResponsesImageToolObservation, ResponsesImageToolError> {
        self.stream_events = true;
        let event_type = event
            .get("type")
            .and_then(Value::as_str)
            .ok_or(ResponsesImageToolError::InvalidResult)?;
        let mut new_final_images = 0;
        match event_type {
            "response.image_generation_call.in_progress"
            | "response.image_generation_call.started" => {
                self.calls.insert(call_id(event)?.to_owned());
            }
            "response.image_generation_call.partial_image" => {
                let call_id = call_id(event)?.to_owned();
                self.calls.insert(call_id.clone());
                self.preview_ids.insert(FinalImageIdentity {
                    call_id,
                    output_index: stream_preview_index(event)?,
                });
                self.preview_events = self
                    .preview_events
                    .checked_add(1)
                    .ok_or(ResponsesImageToolError::Overflow)?;
            }
            "response.image_generation_call.completed"
            | "response.image_generation_call.final_image" => {
                let call_id = call_id(event)?.to_owned();
                self.calls.insert(call_id.clone());
                let output_index = stream_result_index(event)?;
                new_final_images = u64::from(self.finals.insert(FinalImageIdentity {
                    call_id,
                    output_index,
                }));
            }
            "response.completed" | "response.incomplete" | "response.failed" | "response.error" => {
                if let Some(response) = event.get("response") {
                    new_final_images = self.observe_response_payload(response)?;
                }
                self.terminal = true;
            }
            _ => return Err(ResponsesImageToolError::InvalidResult),
        }
        Ok(self.observation(new_final_images))
    }

    fn observation(&self, new_final_images: u64) -> ResponsesImageToolObservation {
        ResponsesImageToolObservation {
            call_count: self.calls.len() as u64,
            new_final_images,
            final_image_count: self.finals.len() as u64,
            preview_event_count: self.preview_events,
            terminal: self.terminal,
        }
    }

    pub fn usage_observation(
        &self,
        identity: cyder_domain::usage::observation::UsageComponentIdentity,
        image_spec: Option<&cyder_domain::usage::observation::ImageSpec>,
    ) -> Result<cyder_domain::usage::observation::UsageComponentObservation, ResponsesImageToolError>
    {
        use cyder_domain::usage::observation::{
            IMAGE_OUTPUT_FINAL, ImageResultClass, ImageResultIdentity, ImageResultSource,
            UsageAccountingRole, UsageObservationSemantics, UsageQuantitySource,
        };
        if !self.terminal {
            return Err(ResponsesImageToolError::InvalidResult);
        }
        let mut usage = cyder_domain::usage::observation::UsageComponentObservation::new(
            identity,
            UsageProducerProfile::HostedImageTool,
        )
        .map_err(|_| ResponsesImageToolError::InvalidResult)?;
        if !self.calls.is_empty() {
            usage.observe_execution();
        }
        if self.calls.is_empty() || !self.finals.is_empty() {
            usage
                .observe_quantity(
                    IMAGE_OUTPUT_FINAL,
                    self.finals.len() as u64,
                    UsageQuantitySource::GatewayObserved,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .map_err(|_| ResponsesImageToolError::InvalidResult)?;
        }
        for result in &self.finals {
            usage
                .observe_image_result(
                    ImageResultIdentity::new(
                        "responses.image_generation",
                        format!("{}:{}", result.call_id, result.output_index),
                    )
                    .map_err(|_| ResponsesImageToolError::InvalidResult)?,
                    ImageResultClass::Final,
                    if self.stream_events {
                        ImageResultSource::StreamEvent
                    } else {
                        ImageResultSource::ProviderResponse
                    },
                    image_spec.cloned(),
                    true,
                    false,
                )
                .map_err(|_| ResponsesImageToolError::InvalidResult)?;
        }
        for result in self
            .preview_ids
            .iter()
            .filter(|result| !self.finals.contains(*result))
        {
            usage
                .observe_image_result(
                    ImageResultIdentity::new(
                        "responses.image_generation.preview",
                        format!("{}:{}", result.call_id, result.output_index),
                    )
                    .map_err(|_| ResponsesImageToolError::InvalidResult)?,
                    ImageResultClass::Preview,
                    if self.stream_events {
                        ImageResultSource::StreamEvent
                    } else {
                        ImageResultSource::ProviderResponse
                    },
                    image_spec.cloned(),
                    true,
                    false,
                )
                .map_err(|_| ResponsesImageToolError::InvalidResult)?;
        }
        if self.image_tokens_valid
            && let Some(quantity) = self.image_tokens
        {
            observe_image_tokens(&mut usage, quantity)?;
        }
        usage.observe_terminal();
        Ok(usage)
    }

    fn observe_response_payload(
        &mut self,
        response: &Value,
    ) -> Result<u64, ResponsesImageToolError> {
        let before = self.finals.len();
        let terminal = self.terminal;
        self.observe_non_stream_response(response)?;
        self.terminal |= terminal;
        u64::try_from(self.finals.len().saturating_sub(before))
            .map_err(|_| ResponsesImageToolError::Overflow)
    }

    fn observe_tool_usage(&mut self, response: &Value) {
        let Some(value) = response.pointer("/tool_usage/image_gen/image_tokens") else {
            return;
        };
        let Some(next) = value.as_u64() else {
            self.image_tokens_valid = false;
            self.image_tokens = None;
            return;
        };
        if self.image_tokens.is_some_and(|previous| next < previous) {
            self.image_tokens_valid = false;
            self.image_tokens = None;
        } else if self.image_tokens_valid {
            self.image_tokens = Some(next);
        }
    }
}

impl Default for ResponsesImageToolReducer {
    fn default() -> Self {
        Self {
            calls: BTreeSet::new(),
            finals: BTreeSet::new(),
            preview_ids: BTreeSet::new(),
            preview_events: 0,
            terminal: false,
            image_tokens: None,
            image_tokens_valid: true,
            stream_events: false,
        }
    }
}

fn call_id(value: &Value) -> Result<&str, ResponsesImageToolError> {
    value
        .get("item_id")
        .or_else(|| value.get("call_id"))
        .or_else(|| value.get("id"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or(ResponsesImageToolError::InvalidResult)
}

fn result_is_final(value: &Value) -> bool {
    !matches!(
        value.get("type").and_then(Value::as_str),
        Some("partial_image" | "preview")
    ) && value
        .get("status")
        .and_then(Value::as_str)
        .is_none_or(|status| matches!(status, "completed" | "final"))
}

fn result_is_preview(value: &Value) -> bool {
    matches!(
        value.get("type").and_then(Value::as_str),
        Some("partial_image" | "preview")
    )
}

/// A preview's own call-local index.
///
/// The wire names the preview ordinal `partial_image_index`; when a provider
/// omits it, the item's `output_index` is the only stable value left. A preview
/// index is deliberately not collapsed onto the call's scalar final index:
/// previews and the terminal result are different facts, and only a preview
/// whose index *is* the final index of the same call is superseded.
fn stream_preview_index(value: &Value) -> Result<u32, ResponsesImageToolError> {
    for key in ["partial_image_index", "output_index"] {
        let Some(index) = value.get(key) else {
            continue;
        };
        return index
            .as_u64()
            .and_then(|index| u32::try_from(index).ok())
            .ok_or(ResponsesImageToolError::InvalidResult);
    }
    Ok(0)
}

fn stream_result_index(value: &Value) -> Result<u32, ResponsesImageToolError> {
    // Responses streaming `output_index` addresses the item in the response's
    // top-level output array. A hosted image call itself has one scalar result,
    // whose stable call-local index is zero. Still validate the wire value so
    // malformed indices do not silently pass through.
    value
        .get("output_index")
        .and_then(Value::as_u64)
        .map(u32::try_from)
        .transpose()
        .map_err(|_| ResponsesImageToolError::InvalidResult)
        .map(|_| 0)
}

fn observe_image_tokens(
    observation: &mut cyder_domain::usage::observation::UsageComponentObservation,
    quantity: u64,
) -> Result<(), ResponsesImageToolError> {
    use cyder_domain::usage::observation::{
        UsageAccountingRole, UsageCache, UsageDirection, UsageMeasure, UsageModality,
        UsageObservationScope, UsageObservationSemantics, UsagePurpose, UsageQuantityKey,
        UsageQuantitySource,
    };
    observation
        .observe_quantity(
            UsageQuantityKey {
                measure: UsageMeasure::Token,
                direction: UsageDirection::Output,
                modality: UsageModality::Image,
                cache: UsageCache::NotApplicable,
                purpose: UsagePurpose::Standard,
                scope: UsageObservationScope::Component,
            },
            quantity,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .map_err(|_| ResponsesImageToolError::InvalidResult)
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ResponsesImageToolError {
    #[error("frozen hosted image tool identity is invalid")]
    InvalidFrozenIdentity,
    #[error("Responses image generation tool is missing")]
    ToolMissing,
    #[error("Responses permits only one image generation tool definition")]
    DuplicateTool,
    #[error("Responses image generation tool is invalid")]
    InvalidTool,
    #[error("Responses image tool model was not resolved by the local planner")]
    UnplannedModel,
    #[error("Responses image generation result is invalid")]
    InvalidResult,
    #[error("Responses image generation counter overflow")]
    Overflow,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn identity() -> FrozenHostedImageToolIdentity {
        FrozenHostedImageToolIdentity {
            provider_id: 1,
            model_id: 20,
            model_version_id: 120,
            public_name: "image-tool".into(),
            upstream_model_name: "native-image-tool".into(),
        }
    }

    fn usage_identity() -> cyder_domain::usage::observation::UsageComponentIdentity {
        cyder_domain::usage::observation::UsageComponentIdentity::new(
            2,
            cyder_domain::usage::observation::UsageComponentRole::HostedImageTool,
            cyder_domain::model::BillingScene::HostedImageTool,
            1,
            20,
            120,
            "image-tool",
            "native-image-tool",
        )
        .unwrap()
    }

    fn freeze_tool_usage(
        tool: cyder_domain::usage::observation::UsageComponentObservation,
    ) -> cyder_domain::usage::observation::RequestUsageFact {
        let primary_identity = cyder_domain::usage::observation::UsageComponentIdentity::new(
            1,
            cyder_domain::usage::observation::UsageComponentRole::Primary,
            cyder_domain::model::BillingScene::Conversation,
            1,
            10,
            110,
            "main",
            "native-main",
        )
        .unwrap();
        let mut primary = cyder_domain::usage::observation::UsageComponentObservation::new(
            primary_identity,
            cyder_domain::usage::observation::UsageProducerProfile::ResponsesConversation,
        )
        .unwrap();
        primary.observe_terminal();
        let mut request = cyder_domain::usage::observation::RequestUsageObservation::default();
        request.add_component(primary).unwrap();
        request.add_component(tool).unwrap();
        request
            .freeze(cyder_domain::usage::observation::UsageFactFinality::Final)
            .unwrap()
    }

    #[test]
    fn request_rewrite_accepts_explicit_or_default_and_rejects_unplanned_or_duplicate() {
        for model in [Some(json!("image-tool")), None] {
            let mut tool = json!({"type":"image_generation", "quality":"high"});
            if let Some(model) = model {
                tool["model"] = model;
            }
            let mut body = json!({"model":"main", "tools":[tool]});
            let rewrite = rewrite_responses_image_tool(&mut body, &identity()).unwrap();
            assert_eq!(body["tools"][0]["model"], "native-image-tool");
            assert_eq!(rewrite.frozen_model_version_id, 120);
        }
        let mut native = json!({"tools":[{"type":"image_generation","model":"native-image-tool"}]});
        assert_eq!(
            rewrite_responses_image_tool(&mut native, &identity()),
            Err(ResponsesImageToolError::UnplannedModel)
        );
        let mut duplicate =
            json!({"tools":[{"type":"image_generation"},{"type":"image_generation"}]});
        assert_eq!(
            rewrite_responses_image_tool(&mut duplicate, &identity()),
            Err(ResponsesImageToolError::DuplicateTool)
        );
    }

    #[test]
    fn xai_image_tool_keeps_frozen_identity_without_sending_model() {
        for action in [None, Some("auto"), Some("generate"), Some("edit")] {
            let mut tool = json!({"type":"image_generation"});
            if let Some(action) = action {
                tool["action"] = json!(action);
            }
            let mut body = json!({"model":"host","tools":[tool]});
            let rewrite = rewrite_xai_responses_image_tool(&mut body, &identity()).unwrap();
            assert_eq!(rewrite.frozen_model_id, 20);
            assert_eq!(rewrite.frozen_model_version_id, 120);
            assert!(!rewrite.explicit_public_model);
            assert!(body["tools"][0].get("model").is_none());
            assert_eq!(
                body["tools"][0].get("action").and_then(Value::as_str),
                action
            );
        }
        for model in [json!("image-tool"), json!("native-image-tool"), Value::Null] {
            let mut body = json!({"tools":[{"type":"image_generation","model":model}]});
            assert_eq!(
                rewrite_xai_responses_image_tool(&mut body, &identity()),
                Err(ResponsesImageToolError::UnplannedModel)
            );
        }
        let mut other = json!({"tools":[{"type":"image_generation"}]});
        rewrite_responses_image_tool(&mut other, &identity()).unwrap();
        assert_eq!(other["tools"][0]["model"], "native-image-tool");
    }

    #[test]
    fn xai_image_tool_requires_real_final_image_bytes() {
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=";
        assert!(validate_xai_image_tool_response(&json!({"output":[{"type":"image_generation_call","id":"ig-1","status":"completed","result":png}]})).is_ok());
        assert!(validate_xai_image_tool_response(&json!({"output":[{"type":"image_generation_call","id":"ig-1","status":"completed","result":"AA=="}]})).is_err());
        assert!(validate_xai_image_tool_stream_event(&json!({"type":"response.image_generation_call.final_image","item_id":"ig-1","b64_json":"AA=="})).is_err());
        assert!(validate_xai_image_tool_stream_event(&json!({"type":"response.image_generation_call.final_image","item_id":"ig-1","b64_json":png})).is_ok());
    }

    #[test]
    fn reducer_tracks_multiple_calls_and_deduplicates_preview_final_and_terminal_replay() {
        let mut reducer = ResponsesImageToolReducer::default();
        assert_eq!(reducer.observe_stream_event(&json!({"type":"response.image_generation_call.partial_image","item_id":"call-a"})).unwrap().final_image_count, 0);
        assert_eq!(reducer.observe_stream_event(&json!({"type":"response.image_generation_call.final_image","item_id":"call-a","output_index":0})).unwrap().new_final_images, 1);
        assert_eq!(reducer.observe_stream_event(&json!({"type":"response.image_generation_call.completed","item_id":"call-a","output_index":0})).unwrap().new_final_images, 0);
        assert_eq!(reducer.observe_stream_event(&json!({"type":"response.image_generation_call.final_image","item_id":"call-b","output_index":0})).unwrap().final_image_count, 2);
        assert!(
            reducer
                .observe_stream_event(&json!({"type":"response.completed"}))
                .unwrap()
                .terminal
        );
        assert!(reducer.usage_observation(usage_identity(), None).is_ok());
        assert!(
            reducer
                .observe_stream_event(&json!({"type":"response.completed"}))
                .unwrap()
                .terminal
        );
    }

    #[test]
    fn execution_evidence_distinguishes_no_call_from_a_call_without_final_images() {
        for (output, expected) in [
            (json!([]), false),
            (
                json!([{"type":"image_generation_call","id":"empty-call","status":"failed"}]),
                true,
            ),
        ] {
            let mut reducer = ResponsesImageToolReducer::default();
            reducer
                .observe_non_stream_response(&json!({"status":"completed","output":output}))
                .unwrap();
            let observation = reducer.usage_observation(usage_identity(), None).unwrap();
            assert_eq!(observation.execution_observed(), expected);
            let fact = freeze_tool_usage(observation);
            assert!(
                !String::from_utf8(fact.canonical_json().unwrap())
                    .unwrap()
                    .contains("execution_observed")
            );
            let count = fact.components()[1]
                .quantities()
                .iter()
                .find(|q| q.key == cyder_domain::usage::observation::IMAGE_OUTPUT_FINAL)
                .unwrap()
                .value
                .quantity();
            assert_eq!(count, if expected { None } else { Some(0) });
        }
    }

    #[test]
    fn non_stream_result_uses_stable_call_and_output_identity() {
        let response = json!({"status":"completed","output":[
            {"type":"image_generation_call","id":"call-a","result":[
                {"type":"preview","output_index":0},
                {"type":"final_image","output_index":0,"b64_json":"AA=="},
                {"type":"final_image","output_index":1,"b64_json":"BB=="}
            ]}
        ]});
        let mut reducer = ResponsesImageToolReducer::default();
        let first = reducer.observe_non_stream_response(&response).unwrap();
        let replay = reducer.observe_non_stream_response(&response).unwrap();
        assert_eq!((first.call_count, first.final_image_count), (1, 2));
        assert_eq!(replay.new_final_images, 0);

        let string_result = json!({"status":"completed","output":[
            {"type":"image_generation_call","id":"call-string","result":"AA=="}
        ]});
        let mut reducer = ResponsesImageToolReducer::default();
        let observation = reducer.observe_non_stream_response(&string_result).unwrap();
        assert_eq!(
            (observation.call_count, observation.final_image_count),
            (1, 1)
        );
        assert!(reducer.usage_observation(usage_identity(), None).is_ok());
    }

    #[test]
    fn cumulative_completed_event_observes_nested_result_and_explicit_tool_tokens() {
        let event: Value = serde_json::from_slice(include_bytes!(
            "transform/testdata/cliproxy_siliconflow_sources/cliproxyapi-responses-image-tool.json"
        ))
        .unwrap();
        let mut reducer = ResponsesImageToolReducer::default();
        let observation = reducer.observe_stream_event(&event).unwrap();
        assert_eq!(observation.final_image_count, 1);
        assert!(observation.terminal);
        let usage = reducer.usage_observation(usage_identity(), None).unwrap();
        let fact = freeze_tool_usage(usage);
        assert_eq!(fact.components()[1].final_image_count(), 1);
        assert_eq!(fact.components()[1].image_results().len(), 1);
        assert!(fact.components()[1].quantities().iter().any(|quantity| {
            quantity.key.measure == cyder_domain::usage::observation::UsageMeasure::Token
                && quantity.key.modality == cyder_domain::usage::observation::UsageModality::Image
                && quantity.value.quantity() == Some(240)
        }));
    }

    #[test]
    fn cumulative_terminal_payload_reuses_the_streamed_call_identity() {
        let mut reducer = ResponsesImageToolReducer::default();
        let streamed = reducer
            .observe_stream_event(&json!({
                "type":"response.image_generation_call.final_image",
                "item_id":"call-image",
                "output_index":1
            }))
            .unwrap();
        assert_eq!(streamed.final_image_count, 1);

        let terminal = reducer
            .observe_stream_event(&json!({
                "type":"response.completed",
                "response":{
                    "status":"completed",
                    "output":[
                        {"type":"message","id":"message-1"},
                        {"type":"image_generation_call","id":"call-image","result":"AA=="}
                    ]
                }
            }))
            .unwrap();
        assert_eq!(terminal.new_final_images, 0);
        assert_eq!(terminal.final_image_count, 1);

        let fact = freeze_tool_usage(reducer.usage_observation(usage_identity(), None).unwrap());
        assert_eq!(fact.components()[1].final_image_count(), 1);
        assert_eq!(fact.components()[1].image_results().len(), 1);
    }

    #[test]
    fn streamed_preview_and_final_are_distinct_results_of_one_call() {
        let mut reducer = ResponsesImageToolReducer::default();
        for event in [
            json!({"type":"response.image_generation_call.partial_image","item_id":"call-a",
                "output_index":1,"partial_image_b64":"preview"}),
            // A replayed preview event is one fact, not two.
            json!({"type":"response.image_generation_call.partial_image","item_id":"call-a",
                "output_index":1,"partial_image_b64":"preview"}),
            json!({"type":"response.image_generation_call.final_image","item_id":"call-a",
                "output_index":0,"b64_json":"final"}),
            json!({"type":"response.image_generation_call.completed","item_id":"call-a",
                "output_index":0,"b64_json":"final"}),
            json!({"type":"response.completed"}),
        ] {
            reducer.observe_stream_event(&event).unwrap();
        }
        let fact = freeze_tool_usage(reducer.usage_observation(usage_identity(), None).unwrap());
        let component = &fact.components()[1];
        assert_eq!(component.final_image_count(), 1);
        assert_eq!(component.image_results().len(), 2);
        assert_eq!(
            component
                .image_results()
                .iter()
                .filter(|result| result.class
                    == cyder_domain::usage::observation::ImageResultClass::Preview)
                .count(),
            1
        );
        assert_eq!(
            component
                .image_results()
                .iter()
                .filter(|result| result.class
                    == cyder_domain::usage::observation::ImageResultClass::Final)
                .count(),
            1
        );
        // Only the final image is priced; the preview is never a final count.
        assert_eq!(
            component
                .quantities()
                .iter()
                .find(
                    |quantity| quantity.key == cyder_domain::usage::observation::IMAGE_OUTPUT_FINAL
                )
                .and_then(|quantity| quantity.value.quantity()),
            Some(1)
        );
    }

    #[test]
    fn preview_superseded_by_a_final_at_the_same_index_is_not_a_second_result() {
        let mut reducer = ResponsesImageToolReducer::default();
        reducer
            .observe_stream_event(&json!({
                "type":"response.image_generation_call.partial_image",
                "item_id":"call-a","partial_image_index":0,"output_index":0,
                "partial_image_b64":"preview"
            }))
            .unwrap();
        reducer
            .observe_stream_event(&json!({
                "type":"response.image_generation_call.final_image",
                "item_id":"call-a","partial_image_index":0,"output_index":0,
                "b64_json":"final"
            }))
            .unwrap();
        reducer
            .observe_stream_event(&json!({"type":"response.completed"}))
            .unwrap();
        let fact = freeze_tool_usage(reducer.usage_observation(usage_identity(), None).unwrap());
        let component = &fact.components()[1];
        assert_eq!(component.image_results().len(), 1);
        assert_eq!(
            component.image_results()[0].class,
            cyder_domain::usage::observation::ImageResultClass::Final
        );
    }

    #[test]
    fn failed_tool_with_partial_delivery_records_preview_without_inventing_final_zero() {
        let mut reducer = ResponsesImageToolReducer::default();
        reducer
            .observe_stream_event(&json!({
                "type":"response.image_generation_call.partial_image",
                "item_id":"call-a",
                "output_index":2,
                "partial_image_b64":"preview"
            }))
            .unwrap();
        reducer
            .observe_stream_event(&json!({"type":"response.failed"}))
            .unwrap();
        let usage = reducer.usage_observation(usage_identity(), None).unwrap();
        let fact = freeze_tool_usage(usage);
        let component = &fact.components()[1];
        assert_eq!(component.image_results().len(), 1);
        assert_eq!(
            component.image_results()[0].class,
            cyder_domain::usage::observation::ImageResultClass::Preview
        );
        assert_eq!(
            component
                .quantities()
                .iter()
                .find(
                    |quantity| quantity.key == cyder_domain::usage::observation::IMAGE_OUTPUT_FINAL
                )
                .and_then(|quantity| quantity.value.quantity()),
            None
        );
    }
}
