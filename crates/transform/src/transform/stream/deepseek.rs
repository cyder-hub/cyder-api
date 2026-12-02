use super::session::{
    MAX_STREAM_TOOL_ARGUMENT_BYTES, ResponsesSessionState, try_append_tool_arguments,
};
use crate::transform::{
    TransformFailureOrigin, TransformPhase, TransformReasonCode, TransformSemanticUnit,
};
use crate::transform_failure;
use cyder_domain::enums::DownstreamProtocol;
use serde_json::Value;

#[derive(Debug, Clone)]
pub(in crate::transform) struct CustomToolState {
    id: String,
    call_id: String,
    input: String,
    input_done: bool,
    item_done: bool,
}
fn invalid() -> crate::TransformFailure {
    transform_failure(
        TransformFailureOrigin::UpstreamPayload,
        TransformPhase::StreamDecode,
        TransformSemanticUnit::ToolCallDelta,
        TransformReasonCode::InvalidProtocolShape,
        None,
    )
}
fn text<'a>(body: &'a Value, field: &str) -> Result<&'a str, crate::TransformFailure> {
    body.get(field).and_then(Value::as_str).ok_or_else(invalid)
}
fn index(body: &Value) -> Result<u32, crate::TransformFailure> {
    body.get("output_index")
        .and_then(Value::as_u64)
        .and_then(|index| u32::try_from(index).ok())
        .ok_or_else(invalid)
}
fn identity_matches(item: &Value, tool: &CustomToolState) -> bool {
    item["type"] == "custom_tool_call"
        && item["id"] == tool.id
        && item["call_id"] == tool.call_id
        && item["name"] == "apply_patch"
        && item["input"] == tool.input
}

/// Native custom calls have a raw-input contract, not JSON function arguments.
/// This bounded channel adapter validates them without manufacturing IR calls.
/// Terminal scratch output omits only these validated native-only items; actual
/// downstream frames and the original upstream bytes remain unchanged.
pub(in crate::transform) fn observe_custom_frame(
    body: &mut Value,
    state: &mut ResponsesSessionState,
    downstream: DownstreamProtocol,
) -> Result<Option<bool>, crate::TransformFailure> {
    let event = body
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let item_custom = body
        .get("item")
        .is_some_and(|item| item["type"] == "custom_tool_call");
    let terminal = matches!(
        event.as_str(),
        "response.completed" | "response.incomplete" | "response.failed"
    );
    let terminal_custom = terminal
        && body
            .get("response")
            .and_then(|response| response.get("output"))
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(|item| item["type"] == "custom_tool_call"));
    let input_event = matches!(
        event.as_str(),
        "response.custom_tool_call_input.delta" | "response.custom_tool_call_input.done"
    );
    if !item_custom
        && !terminal_custom
        && !input_event
        && !(terminal && !state.source_custom_tools.is_empty())
    {
        return Ok(None);
    }
    if downstream != DownstreamProtocol::Responses {
        return Err(transform_failure(
            TransformFailureOrigin::TargetCapability,
            TransformPhase::StreamEncode,
            TransformSemanticUnit::ToolCall,
            TransformReasonCode::UnsupportedContent,
            None,
        ));
    }
    if !state.source_created_seen || state.source_terminal_seen {
        return Err(invalid());
    }
    if terminal {
        let items = body
            .get_mut("response")
            .and_then(|response| response.get_mut("output"))
            .and_then(Value::as_array_mut)
            .ok_or_else(invalid)?;
        let mut seen = std::collections::BTreeSet::new();
        for item in items
            .iter()
            .filter(|item| item["type"] == "custom_tool_call")
        {
            let id = text(item, "id")?;
            let tool = state
                .source_custom_tools
                .values()
                .find(|tool| tool.id == id)
                .ok_or_else(invalid)?;
            if !seen.insert(id.to_owned())
                || !identity_matches(item, tool)
                || event != "response.failed" && !tool.item_done
            {
                return Err(invalid());
            }
        }
        if event != "response.failed" && seen.len() != state.source_custom_tools.len() {
            return Err(invalid());
        }
        items.retain(|item| item["type"] != "custom_tool_call");
        return Ok(None);
    }
    if let Some(sequence) = body.get("sequence_number") {
        let sequence = sequence.as_u64().ok_or_else(invalid)?;
        if state
            .source_last_sequence_number
            .is_some_and(|last| sequence <= last)
        {
            return Err(invalid());
        }
        state.source_last_sequence_number = Some(sequence);
    }
    let output_index = index(body)?;
    match event.as_str() {
        "response.output_item.added" if item_custom => {
            let item = &body["item"];
            let id = text(item, "id")?;
            let call_id = text(item, "call_id")?;
            if id.is_empty()
                || call_id.is_empty()
                || item["name"] != "apply_patch"
                || item["input"] != ""
                || state.source_output_item_ids.contains_key(&output_index)
                || state
                    .source_output_item_ids
                    .values()
                    .any(|known| known == id)
                || state
                    .source_custom_tools
                    .values()
                    .any(|tool| tool.call_id == call_id)
            {
                return Err(invalid());
            }
            state
                .source_output_item_ids
                .insert(output_index, id.to_owned());
            state.source_custom_tools.insert(
                output_index,
                CustomToolState {
                    id: id.to_owned(),
                    call_id: call_id.to_owned(),
                    input: String::new(),
                    input_done: false,
                    item_done: false,
                },
            );
            Ok(Some(true))
        }
        "response.custom_tool_call_input.delta" | "response.custom_tool_call_input.done" => {
            let tool = state
                .source_custom_tools
                .get_mut(&output_index)
                .ok_or_else(invalid)?;
            if text(body, "item_id")? != tool.id || tool.input_done || tool.item_done {
                return Err(invalid());
            }
            if event.ends_with(".delta") {
                let delta = text(body, "delta")?;
                if !try_append_tool_arguments(&mut tool.input, delta) {
                    return Err(invalid());
                }
                Ok(Some(!delta.is_empty()))
            } else {
                if text(body, "input")? != tool.input
                    || tool.input.len() > MAX_STREAM_TOOL_ARGUMENT_BYTES
                {
                    return Err(invalid());
                }
                tool.input_done = true;
                Ok(Some(false))
            }
        }
        "response.output_item.done" if item_custom => {
            let tool = state
                .source_custom_tools
                .get_mut(&output_index)
                .ok_or_else(invalid)?;
            if !tool.input_done || tool.item_done || !identity_matches(&body["item"], tool) {
                return Err(invalid());
            }
            tool.item_done = true;
            state.source_output_items_done.insert(output_index);
            Ok(Some(false))
        }
        _ => Err(invalid()),
    }
}
