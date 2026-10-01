use super::super::json_text::is_signed;
use super::{
    StreamRestoreError,
    events::{Kind, SensitiveStreamRestorer, Template, UnitKey, borrowed_text, index},
};
use crate::SseEvent;
use serde_json::{Value, json};

impl SensitiveStreamRestorer {
    pub(super) fn anthropic(
        &mut self,
        value: &mut Value,
        original: &str,
        out: &mut Vec<SseEvent>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), StreamRestoreError> {
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        match kind.as_str() {
            "content_block_start" => {
                let block = index(value.get("index"))?;
                if self.active_units() >= cyder_domain::sensitive_content::limits::MAX_STREAM_UNITS
                {
                    return Err(StreamRestoreError::Units);
                }
                if self.opaque_anthropic.contains_key(&block)
                    || self.has_unit(&UnitKey::Anthropic(block))
                {
                    return Err(StreamRestoreError::Inconsistent);
                }
                let content = value
                    .get("content_block")
                    .ok_or(StreamRestoreError::Inconsistent)?;
                let opaque = is_signed(content)
                    || matches!(
                        content.get("type").and_then(Value::as_str),
                        Some("thinking" | "redacted_thinking")
                    );
                let is_text = content.get("type").and_then(Value::as_str) == Some("text")
                    && content.get("text").is_some_and(Value::is_string);
                let is_tool = content.get("type").and_then(Value::as_str) == Some("tool_use");
                self.check_buffer(64)?;
                self.opaque_anthropic.insert(block, opaque);
                if !opaque && is_text {
                    let source = borrowed_text(value, "/content_block/text")?;
                    let result = self.push(
                        UnitKey::Anthropic(block),
                        self.text_kind(),
                        source,
                        Some(anthropic_template(block, false)),
                        cancel,
                    )?;
                    self.patch_text(value, "/content_block/text", result.text)?;
                }
                // tool_use.input on start is the protocol's native initial object.
                // It is not a fragment of the subsequently streamed partial_json.
                if !opaque && is_tool {
                    self.restore_anthropic_initial(value, original, cancel)?;
                }
            }
            "content_block_delta" => {
                let block = index(value.get("index"))?;
                if self.anthropic_closed.contains(&block) {
                    return Err(StreamRestoreError::Inconsistent);
                }
                let opaque = *self
                    .opaque_anthropic
                    .get(&block)
                    .ok_or(StreamRestoreError::Inconsistent)?;
                if opaque {
                    return Ok(());
                }
                let delta_type = value
                    .pointer("/delta/type")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let (path, kind, tool) = match delta_type {
                    "text_delta" => ("/delta/text", self.text_kind(), false),
                    "input_json_delta" => ("/delta/partial_json", Kind::Tool, true),
                    "signature_delta" => return Err(StreamRestoreError::Inconsistent),
                    _ => return Ok(()),
                };
                let source = borrowed_text(value, path)?;
                let result = self.push(
                    UnitKey::Anthropic(block),
                    kind,
                    source,
                    Some(anthropic_template(block, tool)),
                    cancel,
                )?;
                self.patch_text(value, path, result.text)?;
            }
            "content_block_stop" => {
                let block = index(value.get("index"))?;
                if !self.opaque_anthropic.contains_key(&block) {
                    return Err(StreamRestoreError::Inconsistent);
                }
                self.finish_unit(&UnitKey::Anthropic(block), out, cancel)?;
                if !self.anthropic_closed.contains(&block) {
                    self.check_buffer(64)?;
                    self.anthropic_closed.insert(block);
                }
            }
            "message_delta"
                if value
                    .pointer("/delta/stop_reason")
                    .is_some_and(|v| !v.is_null()) =>
            {
                self.finish_where(|key| matches!(key, UnitKey::Anthropic(..)), out, cancel)?;
            }
            "message_stop" => {
                self.finish_where(|key| matches!(key, UnitKey::Anthropic(..)), out, cancel)?;
                let count = self
                    .opaque_anthropic
                    .keys()
                    .filter(|id| !self.anthropic_closed.contains(id))
                    .count();
                self.check_buffer(count * 64)?;
                self.anthropic_closed.extend(self.opaque_anthropic.keys());
            }
            _ => {}
        }
        Ok(())
    }
    fn restore_anthropic_initial(
        &mut self,
        value: &mut Value,
        original: &str,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), StreamRestoreError> {
        if value.pointer("/content_block/input").is_some()
            && super::wire::pointer(original, "/content_block/input")?.len()
                > cyder_domain::sensitive_content::limits::MAX_TOOL_ARGUMENT_BYTES
        {
            return Err(StreamRestoreError::ToolBytes);
        }
        let content = value
            .get("content_block")
            .ok_or(StreamRestoreError::Inconsistent)?
            .clone();
        let mut wrapper = super::events::PrivateValue(json!({"content":[content]}));
        let result = super::super::restore_response(
            cyder_domain::enums::DownstreamProtocol::Anthropic,
            &mut wrapper.0,
            self.mapping_ref()?,
            JsonOutputMode::Plain,
            self.text_limits(),
            cancel,
        )
        .map_err(|_| StreamRestoreError::InvalidJson)?;
        self.add_restorations(result.restorations)?;
        if value.pointer("/content_block/input").is_some() {
            super::wire::native_bytes(
                super::wire::pointer(original, "/content_block/input")?,
                &wrapper.0["content"][0]["input"],
                cyder_domain::sensitive_content::limits::MAX_TOOL_ARGUMENT_BYTES,
                false,
                cancel,
            )
            .map_err(|_| StreamRestoreError::ToolBytes)?;
            self.patch_native(
                value,
                original,
                "/content_block/input",
                wrapper.0["content"][0]["input"].take(),
            )?;
        }
        Ok(())
    }
}
use super::super::JsonOutputMode;
fn anthropic_template(index: u64, tool: bool) -> Template {
    let (kind, field) = if tool {
        ("input_json_delta", "partial_json")
    } else {
        ("text_delta", "text")
    };
    let mut value = json!({"type":"content_block_delta","index":index,"delta":{"type":kind}});
    value["delta"][field] = json!("");
    Template::new(
        value,
        format!("/delta/{field}"),
        Some("content_block_delta"),
    )
}
