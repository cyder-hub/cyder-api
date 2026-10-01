use super::super::json_text::is_signed;
use super::{
    StreamRestoreError,
    events::{
        Field, Kind, SensitiveStreamRestorer, Template, UnitKey, borrowed_text, index, metadata,
    },
};
use crate::SseEvent;
use serde_json::{Value, json};

impl SensitiveStreamRestorer {
    pub(super) fn openai(
        &mut self,
        value: &mut Value,
        out: &mut Vec<SseEvent>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), StreamRestoreError> {
        let Some(choices) = value.get("choices").and_then(Value::as_array) else {
            return Ok(());
        };
        for i in 0..choices.len() {
            let base = format!("/choices/{i}");
            let choice = index(value.pointer(&format!("{base}/index")))?;
            let finished = value
                .pointer(&format!("{base}/finish_reason"))
                .is_some_and(|v| !v.is_null());
            if value
                .pointer(&format!("{base}/delta"))
                .is_some_and(is_signed)
            {
                if self.openai_choice_seen(choice) {
                    return Err(StreamRestoreError::Inconsistent);
                }
                continue;
            }
            for (wire, field, kind) in [
                ("content", Field::Text, self.text_kind()),
                ("reasoning_content", Field::Reasoning, Kind::Text),
                ("refusal", Field::Refusal, Kind::Text),
            ] {
                let path = format!("{base}/delta/{wire}");
                if value.pointer(&path).is_some_and(Value::is_string) {
                    let source = borrowed_text(value, &path)?;
                    self.preflight_template(value)?;
                    let template = openai_template(value, choice, None, wire, None);
                    let result = self.push(
                        UnitKey::Openai(choice, None, field),
                        kind,
                        source,
                        Some(template),
                        cancel,
                    )?;
                    self.patch_text(value, &path, result.text)?;
                    if finished {
                        self.finish_field(
                            &UnitKey::Openai(choice, None, field),
                            value,
                            &path,
                            cancel,
                        )?;
                    }
                }
            }
            let parts = value
                .pointer(&format!("{base}/delta/content"))
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            for p in 0..parts {
                let part_path = format!("{base}/delta/content/{p}");
                let block = value
                    .pointer(&part_path)
                    .ok_or(StreamRestoreError::Inconsistent)?;
                if is_signed(block) {
                    continue;
                }
                let (field, wire, kind) = match block.get("type").and_then(Value::as_str) {
                    Some("text" | "output_text") => (Field::Text, "text", self.text_kind()),
                    Some("refusal") => (Field::Refusal, "refusal", Kind::Text),
                    Some("summary_text" | "reasoning_text") => {
                        (Field::Reasoning, "text", Kind::Text)
                    }
                    _ => continue,
                };
                let block_type = block["type"].clone();
                let path = format!("{part_path}/{wire}");
                let source = borrowed_text(value, &path)?;
                self.preflight_template(value)?;
                let mut template = openai_template(value, choice, None, "content", None);
                let mut empty = json!({"type":block_type});
                empty[wire] = json!("");
                template.value.0["choices"][0]["delta"]["content"] = json!([empty]);
                template.path = format!("/choices/0/delta/content/0/{wire}");
                let result = self.push(
                    UnitKey::OpenaiPart(choice, p as u64, field),
                    kind,
                    source,
                    Some(template),
                    cancel,
                )?;
                self.patch_text(value, &path, result.text)?;
                if finished {
                    self.finish_field(
                        &UnitKey::OpenaiPart(choice, p as u64, field),
                        value,
                        &path,
                        cancel,
                    )?;
                }
            }
            let tools = value
                .pointer(&format!("{base}/delta/tool_calls"))
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            for tool in 0..tools {
                let tool_base = format!("{base}/delta/tool_calls/{tool}");
                let tool_index = index(value.pointer(&format!("{tool_base}/index")))?;
                let path = format!("{tool_base}/function/arguments");
                if value.pointer(&path).is_some_and(Value::is_string) {
                    let source = borrowed_text(value, &path)?;
                    self.preflight_template(value)?;
                    let template = openai_template(
                        value,
                        choice,
                        Some(tool_index),
                        "arguments",
                        value.pointer(&format!("{tool_base}/id")),
                    );
                    let result = self.push(
                        UnitKey::Openai(choice, Some(tool_index), Field::Tool),
                        Kind::Tool,
                        source,
                        Some(template),
                        cancel,
                    )?;
                    self.patch_text(value, &path, result.text)?;
                    if finished {
                        self.finish_field(
                            &UnitKey::Openai(choice, Some(tool_index), Field::Tool),
                            value,
                            &path,
                            cancel,
                        )?;
                    }
                }
            }
            // Legacy function_call uses a separate identity from indexed tools.
            let path = format!("{base}/delta/function_call/arguments");
            if value.pointer(&path).is_some_and(Value::is_string) {
                let source = borrowed_text(value, &path)?;
                self.preflight_template(value)?;
                let mut template = openai_template(value, choice, None, "function_call", None);
                template.value.0["choices"][0]["delta"]["function_call"] = json!({"arguments":""});
                template.path = "/choices/0/delta/function_call/arguments".into();
                let result = self.push(
                    UnitKey::Openai(choice, None, Field::Tool),
                    Kind::Tool,
                    source,
                    Some(template),
                    cancel,
                )?;
                self.patch_text(value, &path, result.text)?;
                if finished {
                    self.finish_field(
                        &UnitKey::Openai(choice, None, Field::Tool),
                        value,
                        &path,
                        cancel,
                    )?;
                }
            }
            if finished {
                self.finish_where(
                    |key| matches!(key, UnitKey::Openai(c, ..) | UnitKey::OpenaiPart(c, ..) if *c == choice),
                    out,
                    cancel,
                )?;
            }
        }
        Ok(())
    }
}
fn openai_template(
    source: &Value,
    choice: u64,
    tool: Option<u64>,
    field: &str,
    id: Option<&Value>,
) -> Template {
    let mut value = metadata(source);
    let mut delta = json!({});
    let path = if let Some(tool) = tool {
        let mut call = json!({"index":tool,"function":{"arguments":""}});
        if let Some(id) = id {
            call["id"] = id.clone();
        }
        delta["tool_calls"] = json!([call]);
        "/choices/0/delta/tool_calls/0/function/arguments".into()
    } else {
        delta[field] = json!("");
        format!("/choices/0/delta/{field}")
    };
    value["choices"] = json!([{"index":choice,"delta":delta,"finish_reason":null}]);
    Template::new(value, path, None)
}
