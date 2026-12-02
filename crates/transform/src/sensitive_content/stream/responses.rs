use super::super::json_text::is_signed;
use super::{
    StreamRestoreError,
    events::{Field, Kind, SensitiveStreamRestorer, Template, UnitKey, borrowed_text, index, text},
};
use crate::SseEvent;
use cyder_domain::sensitive_content::SensitiveText;
use serde_json::{Value, json};

impl SensitiveStreamRestorer {
    pub(super) fn responses(
        &mut self,
        value: &mut Value,
        out: &mut Vec<SseEvent>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), StreamRestoreError> {
        let event_type = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if let Some(output_index) = value.get("output_index") {
            let output_index = index(Some(output_index))?;
            if let Some(item) = value
                .get("item_id")
                .or_else(|| value.pointer("/item/id"))
                .and_then(Value::as_str)
            {
                self.register_response_index(item, output_index)?;
            }
        }
        let scalar = match event_type.as_str() {
            "response.output_text.delta" | "response.output_text.done" => {
                Some((Field::Text, "content_index", false))
            }
            "response.refusal.delta" | "response.refusal.done" => {
                Some((Field::Refusal, "content_index", false))
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_summary_text.done" => {
                Some((Field::Reasoning, "summary_index", true))
            }
            "response.reasoning_text.delta" | "response.reasoning_text.done" => {
                Some((Field::Reasoning, "content_index", false))
            }
            "response.function_call_arguments.delta" | "response.function_call_arguments.done" => {
                Some((Field::Tool, "", false))
            }
            _ => None,
        };
        if let Some((field, part_field, summary)) = scalar {
            let item = text(value, "/item_id")?;
            let part = if part_field.is_empty() {
                0
            } else {
                index(value.get(part_field))?
            };
            let key = response_key(item.expose(), part, field, summary)?;
            let kind = match field {
                Field::Text => self.text_kind(),
                Field::Tool => Kind::Tool,
                _ => Kind::Text,
            };
            let delta_type = event_type.replace(".done", ".delta");
            let template = self.response_template(item.expose(), part, part_field, &delta_type);
            if event_type.ends_with(".delta") {
                let source = borrowed_text(value, "/delta")?;
                let result = self.push(key, kind, source, Some(template), cancel)?;
                self.patch_text(value, "/delta", result.text)?;
            } else {
                let path = match field {
                    Field::Tool => "/arguments",
                    Field::Refusal => "/refusal",
                    _ => "/text",
                };
                let source = borrowed_text(value, path)?;
                let result = self.snapshot(key, kind, source, template, out, cancel)?;
                self.patch_text(value, path, result)?;
            }
            return Ok(());
        }
        match event_type.as_str() {
            "response.content_part.done" | "response.reasoning_summary_part.done" => {
                let item = text(value, "/item_id")?;
                let summary = event_type == "response.reasoning_summary_part.done";
                let part_field = if summary {
                    "summary_index"
                } else {
                    "content_index"
                };
                let part = index(value.get(part_field))?;
                self.response_part(value, "/part", item.expose(), part, summary, out, cancel)?;
            }
            "response.output_item.done" => {
                self.response_item(value, "/item", out, cancel)?;
            }
            "response.completed" | "response.incomplete" | "response.failed" | "response.done" => {
                let items = value
                    .pointer("/response/output")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                for i in 0..items {
                    if let Some(id) = value
                        .pointer(&format!("/response/output/{i}/id"))
                        .and_then(Value::as_str)
                    {
                        self.register_response_index(id, i as u64)?;
                    }
                    self.response_item(value, &format!("/response/output/{i}"), out, cancel)?;
                }
                self.finish_where(|key| matches!(key, UnitKey::Responses(..)), out, cancel)?;
            }
            _ => {}
        }
        Ok(())
    }
    fn response_item(
        &mut self,
        value: &mut Value,
        path: &str,
        out: &mut Vec<SseEvent>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), StreamRestoreError> {
        let item = value
            .pointer(path)
            .ok_or(StreamRestoreError::Inconsistent)?;
        let item_type = item
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        // Unknown item contracts stay opaque and need no invented identity.
        if !matches!(
            item_type.as_str(),
            "message" | "reasoning" | "function_call"
        ) {
            return Ok(());
        }
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .map(SensitiveText::from)
            .ok_or(StreamRestoreError::Inconsistent)?;
        if is_signed(item) {
            if self.has_response_item(id.expose()) {
                return Err(StreamRestoreError::Inconsistent);
            }
            return Ok(());
        }
        match item_type.as_str() {
            "function_call" => {
                let field = format!("{path}/arguments");
                let source = borrowed_text(value, &field)?;
                let result = self.snapshot(
                    response_key(id.expose(), 0, Field::Tool, false)?,
                    Kind::Tool,
                    source,
                    self.response_template(
                        id.expose(),
                        0,
                        "",
                        "response.function_call_arguments.delta",
                    ),
                    out,
                    cancel,
                )?;
                self.patch_text(value, &field, result)?;
            }
            "message" | "reasoning" => {
                for (parts, summary) in [("content", false), ("summary", true)] {
                    if item_type == "message" && summary {
                        continue;
                    }
                    let parts_path = format!("{path}/{parts}");
                    let count = value
                        .pointer(&parts_path)
                        .and_then(Value::as_array)
                        .map_or(0, Vec::len);
                    for i in 0..count {
                        self.response_part(
                            value,
                            &format!("{parts_path}/{i}"),
                            id.expose(),
                            i as u64,
                            summary,
                            out,
                            cancel,
                        )?;
                    }
                }
            }
            _ => {}
        }
        self.finish_where(
            |key| matches!(key, UnitKey::Responses(item, ..) if item.expose() == id.expose()),
            out,
            cancel,
        )?;
        Ok(())
    }
    fn response_part(
        &mut self,
        value: &mut Value,
        path: &str,
        item: &str,
        part: u64,
        summary: bool,
        out: &mut Vec<SseEvent>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), StreamRestoreError> {
        let block = value
            .pointer(path)
            .ok_or(StreamRestoreError::Inconsistent)?;
        let (field, wire, delta) = match block.get("type").and_then(Value::as_str) {
            Some("output_text" | "text") => (Field::Text, "text", "response.output_text.delta"),
            Some("refusal") => (Field::Refusal, "refusal", "response.refusal.delta"),
            Some("summary_text") => (
                Field::Reasoning,
                "text",
                "response.reasoning_summary_text.delta",
            ),
            Some("reasoning_text") => (Field::Reasoning, "text", "response.reasoning_text.delta"),
            _ => return Ok(()),
        };
        let key = response_key(item, part, field, summary)?;
        if is_signed(block) {
            if self.has_unit(&key) {
                return Err(StreamRestoreError::Inconsistent);
            }
            return Ok(());
        }
        let path = format!("{path}/{wire}");
        let source = borrowed_text(value, &path)?;
        let kind = if field == Field::Text {
            self.text_kind()
        } else {
            Kind::Text
        };
        let result = self.snapshot(
            key,
            kind,
            source,
            self.response_template(
                item,
                part,
                if summary {
                    "summary_index"
                } else {
                    "content_index"
                },
                delta,
            ),
            out,
            cancel,
        )?;
        self.patch_text(value, &path, result)?;
        Ok(())
    }
    fn has_response_item(&self, item: &str) -> bool {
        self.response_item_seen(item)
    }
    fn register_response_index(
        &mut self,
        item: &str,
        index: u64,
    ) -> Result<(), StreamRestoreError> {
        let id = SensitiveText::from(item);
        match self.responses_indices.get(&id) {
            Some(previous) if *previous != index => Err(StreamRestoreError::Inconsistent),
            Some(_) => Ok(()),
            None => {
                self.check_buffer(id.capacity() + 64)?;
                self.responses_indices.insert(id, index);
                Ok(())
            }
        }
    }
}
fn response_key(
    item: &str,
    part: u64,
    field: Field,
    summary: bool,
) -> Result<UnitKey, StreamRestoreError> {
    let part = if field == Field::Reasoning {
        part.checked_mul(2)
            .and_then(|n| n.checked_add(u64::from(!summary)))
            .ok_or(StreamRestoreError::Inconsistent)?
    } else {
        part
    };
    Ok(UnitKey::Responses(item.into(), part, field))
}
impl SensitiveStreamRestorer {
    fn response_template(&self, item: &str, part: u64, part_field: &str, kind: &str) -> Template {
        let mut value = json!({"type":kind,"item_id":item,"delta":""});
        if let Some(index) = self.responses_indices.get(&SensitiveText::from(item)) {
            value["output_index"] = json!(index);
        }
        if !part_field.is_empty() {
            value[part_field] = json!(part);
        }
        Template::new(value, "/delta".into(), Some(kind))
    }
}
