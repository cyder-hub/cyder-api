use super::super::json_text::{is_signed, json_size};
use super::{
    StreamRestoreError,
    events::{SensitiveStreamRestorer, borrowed_text},
};
use cyder_domain::enums::DownstreamProtocol;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Credit all original eligible fields before building any replacements. This
/// permits shrinking fields to compensate for growing fields in the same event
/// while bounding the prepared output before allocation or JSON serialization.
pub(super) struct FrameBudget {
    pub remaining: usize,
    paths: HashSet<String>,
    bytes: usize,
    pub changed: HashSet<String>,
    pub removed: HashMap<String, HashSet<usize>>,
}
impl FrameBudget {
    pub fn new(
        state: &SensitiveStreamRestorer,
        value: &Value,
        original: &str,
        max: usize,
    ) -> Result<Self, StreamRestoreError> {
        let size = original.len() + original.bytes().filter(|b| *b == b'\n').count() * 6;
        let mut budget = Self {
            remaining: 0,
            paths: HashSet::new(),
            bytes: 0,
            changed: HashSet::new(),
            removed: HashMap::new(),
        };
        let mut removed = 0;
        let mut add = |path: String| -> Result<(), StreamRestoreError> {
            if value.pointer(&path).is_some() {
                let memory = path.capacity() + 64;
                state.check_buffer(budget.bytes + memory)?;
                let raw = super::wire::pointer(original, &path)?;
                removed += raw.len() + raw.bytes().filter(|b| *b == b'\n').count() * 6;
                budget.bytes += memory;
                budget.paths.insert(path);
            }
            Ok(())
        };
        match state.protocol {
            DownstreamProtocol::Openai => {
                for c in 0..count(value, "/choices") {
                    let base = format!("/choices/{c}/delta");
                    if value.pointer(&base).is_some_and(is_signed) {
                        continue;
                    }
                    for field in ["content", "reasoning_content", "refusal"] {
                        let path = format!("{base}/{field}");
                        if value.pointer(&path).is_some_and(Value::is_string) {
                            add(path)?;
                        }
                    }
                    for p in 0..count(value, &format!("{base}/content")) {
                        add_part(value, &format!("{base}/content/{p}"), &mut add)?;
                    }
                    for t in 0..count(value, &format!("{base}/tool_calls")) {
                        let path = format!("{base}/tool_calls/{t}/function/arguments");
                        if value.pointer(&path).is_some_and(Value::is_string) {
                            add(path)?;
                        }
                    }
                    let path = format!("{base}/function_call/arguments");
                    if value.pointer(&path).is_some_and(Value::is_string) {
                        add(path)?;
                    }
                }
            }
            DownstreamProtocol::Anthropic => match value["type"].as_str() {
                Some("content_block_start")
                    if !value.get("content_block").is_some_and(is_signed) =>
                {
                    match value.pointer("/content_block/type").and_then(Value::as_str) {
                        Some("text") => add("/content_block/text".into())?,
                        Some("tool_use") => add("/content_block/input".into())?,
                        _ => {}
                    }
                }
                Some("content_block_delta") => {
                    if value["index"]
                        .as_u64()
                        .and_then(|id| state.opaque_anthropic.get(&id))
                        .copied()
                        == Some(false)
                    {
                        match value.pointer("/delta/type").and_then(Value::as_str) {
                            Some("text_delta") => add("/delta/text".into())?,
                            Some("input_json_delta") => add("/delta/partial_json".into())?,
                            _ => {}
                        }
                    }
                }
                _ => {}
            },
            DownstreamProtocol::Responses => {
                let kind = value["type"].as_str().unwrap_or("");
                match kind {
                    "response.output_text.delta"
                    | "response.refusal.delta"
                    | "response.reasoning_text.delta"
                    | "response.reasoning_summary_text.delta"
                    | "response.function_call_arguments.delta" => add("/delta".into())?,
                    "response.output_text.done"
                    | "response.reasoning_text.done"
                    | "response.reasoning_summary_text.done" => add("/text".into())?,
                    "response.refusal.done" => add("/refusal".into())?,
                    "response.function_call_arguments.done" => add("/arguments".into())?,
                    "response.content_part.done" | "response.reasoning_summary_part.done" => {
                        add_part(value, "/part", &mut add)?
                    }
                    "response.output_item.done" => add_item(value, "/item", &mut add)?,
                    "response.completed"
                    | "response.incomplete"
                    | "response.failed"
                    | "response.done" => {
                        for i in 0..count(value, "/response/output") {
                            add_item(value, &format!("/response/output/{i}"), &mut add)?;
                        }
                    }
                    _ => {}
                }
            }
            DownstreamProtocol::Gemini => {
                for c in 0..count(value, "/candidates") {
                    for p in 0..count(value, &format!("/candidates/{c}/content/parts")) {
                        let base = format!("/candidates/{c}/content/parts/{p}");
                        let part = value
                            .pointer(&base)
                            .ok_or(StreamRestoreError::Inconsistent)?;
                        if part.get("functionCall").is_some() {
                            add(base)?;
                            continue;
                        }
                        if is_signed(part) || part["thought"].as_bool() == Some(true) {
                            continue;
                        }
                        for field in [
                            "text",
                            "executableCode/code",
                            "codeExecutionResult/output",
                            "functionResponse/response",
                        ] {
                            let path = format!("{base}/{field}");
                            if value.pointer(&path).is_some() {
                                add(path)?;
                            }
                        }
                    }
                }
            }
        }
        let fixed = size
            .checked_sub(removed)
            .ok_or(StreamRestoreError::Inconsistent)?;
        budget.remaining = max
            .checked_sub(fixed)
            .ok_or(StreamRestoreError::TransportBytes)?;
        Ok(budget)
    }
    pub fn reserve(
        &mut self,
        path: &str,
        replacement: &impl serde::Serialize,
    ) -> Result<(), StreamRestoreError> {
        if !self.paths.remove(path) {
            return Err(StreamRestoreError::Inconsistent);
        }
        let size = json_size(replacement, self.remaining)
            .map_err(|_| StreamRestoreError::TransportBytes)?;
        self.remaining -= size;
        Ok(())
    }
    pub fn bytes(&self) -> usize {
        self.bytes
            + self
                .changed
                .iter()
                .map(|p| p.capacity() + 64)
                .sum::<usize>()
            + self
                .removed
                .iter()
                .map(|(p, indices)| p.capacity() + 64 + indices.len() * 32)
                .sum::<usize>()
    }
    fn reserve_native(
        &mut self,
        path: &str,
        original: &str,
        replacement: &Value,
    ) -> Result<(), StreamRestoreError> {
        if !self.paths.remove(path) {
            return Err(StreamRestoreError::Inconsistent);
        }
        let size = super::wire::native_bytes(
            super::wire::pointer(original, path)?,
            replacement,
            self.remaining,
            true,
            &|| false,
        )?;
        self.remaining -= size;
        Ok(())
    }
}
impl SensitiveStreamRestorer {
    pub(super) fn patch_text(
        &mut self,
        value: &mut Value,
        path: &str,
        text: cyder_domain::sensitive_content::SensitiveText,
    ) -> Result<(), StreamRestoreError> {
        let changed = value.pointer(path).and_then(Value::as_str) != Some(text.expose());
        self.frame_budget
            .as_mut()
            .ok_or(StreamRestoreError::Inconsistent)?
            .reserve(path, &text.expose())?;
        if changed {
            self.frame_budget
                .as_mut()
                .ok_or(StreamRestoreError::Inconsistent)?
                .changed
                .insert(path.into());
        }
        super::events::set_text(value, path, text)
    }
    pub(super) fn append_text(
        &mut self,
        value: &mut Value,
        path: &str,
        tail: cyder_domain::sensitive_content::SensitiveText,
    ) -> Result<(), StreamRestoreError> {
        if tail.expose().is_empty() {
            return Ok(());
        }
        let budget = self
            .frame_budget
            .as_mut()
            .ok_or(StreamRestoreError::Inconsistent)?;
        // patch_text already reserved the field's quotes and current delta.
        // Reserve only the escaped suffix before extending the owned string.
        let extra = json_size(&tail.expose(), budget.remaining.saturating_add(2))
            .map_err(|_| StreamRestoreError::TransportBytes)?
            .checked_sub(2)
            .ok_or(StreamRestoreError::Inconsistent)?;
        budget.remaining = budget
            .remaining
            .checked_sub(extra)
            .ok_or(StreamRestoreError::TransportBytes)?;
        let Some(Value::String(text)) = value.pointer_mut(path) else {
            return Err(StreamRestoreError::Inconsistent);
        };
        super::text::append(text, tail.expose(), self.limits.event_limit_bytes)?;
        budget.changed.insert(path.into());
        Ok(())
    }
    pub(super) fn patch_native(
        &mut self,
        value: &mut Value,
        original: &str,
        path: &str,
        replacement: Value,
    ) -> Result<(), StreamRestoreError> {
        let changed = value.pointer(path) != Some(&replacement);
        self.frame_budget
            .as_mut()
            .ok_or(StreamRestoreError::Inconsistent)?
            .reserve_native(path, original, &replacement)?;
        if changed {
            self.frame_budget
                .as_mut()
                .ok_or(StreamRestoreError::Inconsistent)?
                .changed
                .insert(path.into());
        }
        let field = value
            .pointer_mut(path)
            .ok_or(StreamRestoreError::Inconsistent)?;
        super::super::json_text::wipe(field);
        *field = replacement;
        Ok(())
    }
    pub(super) fn fragment_limit(&self) -> usize {
        self.frame_budget
            .as_ref()
            .map_or(self.limits.event_limit_bytes, |b| {
                b.remaining.min(self.limits.event_limit_bytes)
            })
    }
}
fn count(value: &Value, path: &str) -> usize {
    value
        .pointer(path)
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}
fn add_part(
    value: &Value,
    path: &str,
    add: &mut impl FnMut(String) -> Result<(), StreamRestoreError>,
) -> Result<(), StreamRestoreError> {
    let Some(block) = value.pointer(path) else {
        return Ok(());
    };
    if is_signed(block) {
        return Ok(());
    }
    let field = match block["type"].as_str() {
        Some("text" | "output_text" | "summary_text" | "reasoning_text") => "text",
        Some("refusal") => "refusal",
        _ => return Ok(()),
    };
    let path = format!("{path}/{field}");
    if borrowed_text(value, &path).is_ok() {
        add(path)?;
    }
    Ok(())
}
fn add_item(
    value: &Value,
    path: &str,
    add: &mut impl FnMut(String) -> Result<(), StreamRestoreError>,
) -> Result<(), StreamRestoreError> {
    let Some(item) = value.pointer(path) else {
        return Ok(());
    };
    if is_signed(item) {
        return Ok(());
    }
    match item["type"].as_str() {
        Some("function_call") => add(format!("{path}/arguments"))?,
        Some("message" | "reasoning") => {
            for array in ["content", "summary"] {
                if array == "summary" && item["type"] == "message" {
                    continue;
                }
                let parts = format!("{path}/{array}");
                for p in 0..count(value, &parts) {
                    add_part(value, &format!("{parts}/{p}"), add)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}
