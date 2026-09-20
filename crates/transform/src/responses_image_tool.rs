//! Native Responses image-generation tool request rewriting and result reduction.

use std::collections::BTreeSet;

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
    let explicit_public_model = match tool.get("model") {
        None | Some(Value::Null) => false,
        Some(Value::String(value)) if value == &identity.public_name => true,
        Some(Value::String(_)) => return Err(ResponsesImageToolError::UnplannedModel),
        Some(_) => return Err(ResponsesImageToolError::InvalidTool),
    };
    tool.insert(
        "model".to_owned(),
        Value::String(identity.upstream_model_name.clone()),
    );
    Ok(HostedImageToolRewrite {
        tool_ordinal: ordinal,
        explicit_public_model,
        frozen_model_id: identity.model_id,
        frozen_model_version_id: identity.model_version_id,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct FinalImageIdentity {
    call_id: String,
    output_index: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResponsesImageToolReducer {
    calls: BTreeSet<String>,
    finals: BTreeSet<FinalImageIdentity>,
    previews: u64,
    terminal: bool,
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
                        if !result_is_final(result) {
                            continue;
                        }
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
                        new_final_images += u64::from(self.finals.insert(FinalImageIdentity {
                            call_id: call_id.to_owned(),
                            output_index,
                        }));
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
        Ok(self.observation(new_final_images))
    }

    pub fn observe_stream_event(
        &mut self,
        event: &Value,
    ) -> Result<ResponsesImageToolObservation, ResponsesImageToolError> {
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
                self.calls.insert(call_id(event)?.to_owned());
                self.previews = self
                    .previews
                    .checked_add(1)
                    .ok_or(ResponsesImageToolError::Overflow)?;
            }
            "response.image_generation_call.completed"
            | "response.image_generation_call.final_image" => {
                let call_id = call_id(event)?.to_owned();
                self.calls.insert(call_id.clone());
                let output_index = event
                    .get("output_index")
                    .and_then(Value::as_u64)
                    .map(u32::try_from)
                    .transpose()
                    .map_err(|_| ResponsesImageToolError::InvalidResult)?
                    .unwrap_or(0);
                new_final_images = u64::from(self.finals.insert(FinalImageIdentity {
                    call_id,
                    output_index,
                }));
            }
            "response.completed" | "response.incomplete" | "response.failed" | "response.error" => {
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
            preview_event_count: self.previews,
            terminal: self.terminal,
        }
    }

    pub fn usage_observation(
        &self,
        identity: cyder_domain::usage::v2::UsageComponentIdentity,
        image_spec: Option<&cyder_domain::usage::v2::ImageSpec>,
    ) -> Result<cyder_domain::usage::v2::UsageComponentObservation, ResponsesImageToolError> {
        use cyder_domain::usage::v2::{
            IMAGE_OUTPUT_FINAL, ImageResultClass, ImageResultIdentity, ImageResultSource,
            UsageAccountingRole, UsageObservationSemantics, UsageProducerProfileV2,
            UsageQuantitySource,
        };
        if !self.terminal {
            return Err(ResponsesImageToolError::InvalidResult);
        }
        let mut usage = cyder_domain::usage::v2::UsageComponentObservation::new(
            identity,
            UsageProducerProfileV2::HostedImageTool,
        )
        .map_err(|_| ResponsesImageToolError::InvalidResult)?;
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
                    ImageResultSource::ProviderResponse,
                    image_spec.cloned(),
                    true,
                    false,
                )
                .map_err(|_| ResponsesImageToolError::InvalidResult)?;
        }
        usage.observe_terminal();
        Ok(usage)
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

    fn usage_identity() -> cyder_domain::usage::v2::UsageComponentIdentity {
        cyder_domain::usage::v2::UsageComponentIdentity::new(
            2,
            cyder_domain::usage::v2::UsageComponentRole::HostedImageTool,
            cyder_domain::model::BillingScene::HostedImageTool,
            1,
            20,
            120,
            "image-tool",
            "native-image-tool",
        )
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
}
