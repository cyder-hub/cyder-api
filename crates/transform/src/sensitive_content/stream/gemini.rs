use super::super::{
    JsonOutputMode,
    json_text::{is_signed, json_size},
};
use super::{
    StreamRestoreError,
    events::{
        Field, HeldGemini, Kind, PrivateValue, SensitiveStreamRestorer, Template, UnitKey,
        borrowed_text, index, metadata, value_memory,
    },
};
use crate::SseEvent;
use cyder_domain::{enums::DownstreamProtocol, sensitive_content::limits::MAX_STREAM_UNITS};
use serde_json::{Value, json};

impl SensitiveStreamRestorer {
    pub(super) fn gemini(
        &mut self,
        value: &mut Value,
        original: &str,
        out: &mut Vec<SseEvent>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), StreamRestoreError> {
        let candidates = value
            .get("candidates")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        for c in 0..candidates {
            let base = format!("/candidates/{c}");
            let candidate = match value.pointer(&format!("{base}/index")) {
                Some(index_value) => index(Some(index_value))?,
                None => c as u64,
            };
            let finished = value
                .pointer(&format!("{base}/finishReason"))
                .is_some_and(|v| !v.is_null());
            let parts_path = format!("{base}/content/parts");
            let parts = value
                .pointer(&parts_path)
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            let mut removed = Vec::new();
            for p in 0..parts {
                let part_path = format!("{parts_path}/{p}");
                let part = value
                    .pointer(&part_path)
                    .ok_or(StreamRestoreError::Inconsistent)?;
                let signed =
                    is_signed(part) || part.get("thought").and_then(Value::as_bool) == Some(true);
                let tool = part.get("functionCall").is_some();
                // Native chunks reuse array positions for thought and answer
                // parts. A thought is a distinct opaque semantic field, and
                // must not mark a later ordinary answer at that position.
                if part.get("thought").and_then(Value::as_bool) == Some(true) && !tool {
                    continue;
                }
                if signed && !tool {
                    if self.has_unit(&UnitKey::Gemini(candidate, p as u64, Field::Text))
                        || self.has_unit(&UnitKey::Gemini(candidate, p as u64, Field::Reasoning))
                        || self.has_unit(&UnitKey::Gemini(candidate, p as u64, Field::Refusal))
                    {
                        return Err(StreamRestoreError::Inconsistent);
                    }
                    let keys = self
                        .held_gemini
                        .iter()
                        .filter(|held| {
                            matches!(held.key, UnitKey::GeminiTool(c, ..) if c == candidate)
                                && held.part == p as u64
                        })
                        .map(|held| &held.key)
                        .collect::<std::collections::HashSet<_>>();
                    // A signature without a call ID must identify one held
                    // logical call. Ambiguous bindings are never guessed.
                    if keys.len() > 1 {
                        return Err(StreamRestoreError::Inconsistent);
                    }
                    let key = keys.into_iter().next().cloned();
                    if let Some(key) = key {
                        for held in &mut self.held_gemini {
                            if held.key == key {
                                held.signed = true;
                            }
                        }
                        // Keep the opaque binding after its original call
                        // fragments, even when it precedes finishReason/EOF.
                        self.hold_gemini_part(value, original, &part_path, key, p as u64, true)?;
                        removed.push(p);
                        continue;
                    }
                }
                // Function-call binding may arrive on a later part fragment.
                // Hold original calls under the existing SSE buffer budget.
                if tool {
                    let raw_part = super::wire::pointer(original, &part_path)?;
                    if let Some(args) = part.pointer("/functionCall/args") {
                        if super::wire::pointer(raw_part, "/functionCall/args")?.len()
                            > cyder_domain::sensitive_content::limits::MAX_TOOL_ARGUMENT_BYTES
                        {
                            return Err(StreamRestoreError::ToolBytes);
                        }
                        json_size(
                            args,
                            cyder_domain::sensitive_content::limits::MAX_TOOL_ARGUMENT_BYTES,
                        )
                        .map_err(|_| StreamRestoreError::ToolBytes)?;
                    }
                    let id = part.pointer("/functionCall/id").and_then(Value::as_str);
                    self.check_buffer(id.map_or(0, str::len) + 64)?;
                    let key = UnitKey::GeminiTool(
                        candidate,
                        if id.is_some() { 0 } else { p as u64 },
                        id.map(Into::into),
                    );
                    let signed = signed
                        || self
                            .held_gemini
                            .iter()
                            .any(|held| held.key == key && held.signed);
                    if signed {
                        for held in &mut self.held_gemini {
                            if held.key == key {
                                held.signed = true;
                            }
                        }
                    }
                    self.hold_gemini_part(value, original, &part_path, key, p as u64, signed)?;
                    removed.push(p);
                    continue;
                }
                if signed {
                    continue;
                }
                for (path_suffix, field, kind) in [
                    ("text", Field::Text, self.text_kind()),
                    ("executableCode/code", Field::Reasoning, Kind::Text),
                    ("codeExecutionResult/output", Field::Refusal, Kind::Text),
                ] {
                    let path = format!("{part_path}/{path_suffix}");
                    if value.pointer(&path).is_some_and(Value::is_string) {
                        let source = borrowed_text(value, &path)?;
                        let empty = match field {
                            Field::Text => json!({"text":""}),
                            Field::Reasoning => json!({"executableCode":{"code":""}}),
                            _ => json!({"codeExecutionResult":{"output":""}}),
                        };
                        self.preflight_template(value)?;
                        let mut template = gemini_template(value, candidate, empty);
                        template.path = format!("/candidates/0/content/parts/0/{path_suffix}");
                        let result = self.push(
                            UnitKey::Gemini(candidate, p as u64, field),
                            kind,
                            source,
                            Some(template),
                            cancel,
                        )?;
                        self.patch_text(value, &path, result.text)?;
                        if finished {
                            self.finish_field(
                                &UnitKey::Gemini(candidate, p as u64, field),
                                value,
                                &path,
                                cancel,
                            )?;
                        }
                    }
                }
                if value
                    .pointer(&format!("{part_path}/functionResponse"))
                    .is_some()
                {
                    let mut wrapper = PrivateValue(
                        gemini_template(
                            value,
                            candidate,
                            json!({"functionResponse":value.pointer(&format!("{part_path}/functionResponse")).ok_or(StreamRestoreError::Inconsistent)?.clone()}),
                        )
                        .value
                        .0
                        .clone(),
                    );
                    let result = super::super::restore_response(
                        DownstreamProtocol::Gemini,
                        &mut wrapper.0,
                        self.mapping_ref()?,
                        JsonOutputMode::Plain,
                        self.text_limits(),
                        cancel,
                    )
                    .map_err(|_| StreamRestoreError::InvalidJson)?;
                    self.add_restorations(result.restorations)?;
                    if value
                        .pointer(&format!("{part_path}/functionResponse/response"))
                        .is_some()
                    {
                        self.patch_native(value, original, &format!("{part_path}/functionResponse/response"),
                            wrapper.0["candidates"][0]["content"]["parts"][0]["functionResponse"]["response"].take())?;
                    }
                }
            }
            if let Some(parts) = value.pointer_mut(&parts_path).and_then(Value::as_array_mut) {
                if !removed.is_empty() {
                    self.frame_budget
                        .as_mut()
                        .ok_or(StreamRestoreError::Inconsistent)?
                        .removed
                        .insert(parts_path.clone(), removed.iter().copied().collect());
                }
                for p in removed.into_iter().rev() {
                    let mut part = parts.remove(p);
                    super::super::json_text::wipe(&mut part);
                }
            }
            if finished {
                self.finish_where(
                    |key| matches!(key, UnitKey::Gemini(gc, ..) if *gc == candidate),
                    out,
                    cancel,
                )?;
                self.flush_gemini(Some(candidate), out, cancel)?;
            }
        }
        Ok(())
    }
    fn hold_gemini_part(
        &mut self,
        value: &Value,
        original: &str,
        path: &str,
        key: UnitKey,
        part_index: u64,
        signed: bool,
    ) -> Result<(), StreamRestoreError> {
        let part = value
            .pointer(path)
            .ok_or(StreamRestoreError::Inconsistent)?;
        let raw_part = super::wire::pointer(original, path)?;
        let candidate = match &key {
            UnitKey::GeminiTool(candidate, ..) => *candidate,
            _ => return Err(StreamRestoreError::Inconsistent),
        };
        let id_bytes = match &key {
            UnitKey::GeminiTool(_, _, Some(id)) => id.capacity(),
            _ => 0,
        };
        json_size(part, self.limits.buffer_limit_bytes)
            .map_err(|_| StreamRestoreError::TemporaryBytes)?;
        let bytes = value_memory(part) + raw_part.len();
        self.preflight_template_with_payload(
            value,
            bytes + value_memory(part) + std::mem::size_of::<HeldGemini>(),
        )?;
        let template = gemini_template(value, candidate, part.clone());
        let bytes =
            bytes + value_memory(&template.value.0) + std::mem::size_of::<HeldGemini>() + id_bytes;
        self.check_buffer(bytes)?;
        if !self.held_gemini.iter().any(|held| held.key == key)
            && self.active_units() >= MAX_STREAM_UNITS
        {
            return Err(StreamRestoreError::Units);
        }
        self.held_gemini.push(HeldGemini {
            key,
            part: part_index,
            template,
            signed,
            bytes,
            raw_part: raw_part.into(),
        });
        Ok(())
    }
    pub(super) fn flush_gemini(
        &mut self,
        candidate: Option<u64>,
        out: &mut Vec<SseEvent>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), StreamRestoreError> {
        let mut i = 0;
        while i < self.held_gemini.len() {
            if !matches!(self.held_gemini[i].key, UnitKey::GeminiTool(c, ..) if candidate.is_none_or(|wanted| c == wanted))
            {
                i += 1;
                continue;
            }
            let mut held = self.held_gemini.remove(i);
            if cancel() {
                return Err(cyder_domain::sensitive_content::ProcessingError::Cancelled.into());
            }
            if !held.signed {
                let result = super::super::restore_response(
                    DownstreamProtocol::Gemini,
                    &mut held.template.value.0,
                    self.mapping_ref()?,
                    JsonOutputMode::Plain,
                    self.text_limits(),
                    cancel,
                )
                .map_err(|_| StreamRestoreError::InvalidJson)?;
                self.add_restorations(result.restorations)?;
            }
            let part = &held.template.value.0["candidates"][0]["content"]["parts"][0];
            if !held.signed {
                if let Some(args) = part.pointer("/functionCall/args") {
                    super::wire::native_bytes(
                        super::wire::pointer(held.raw_part.expose(), "/functionCall/args")?,
                        args,
                        cyder_domain::sensitive_content::limits::MAX_TOOL_ARGUMENT_BYTES,
                        false,
                        cancel,
                    )
                    .map_err(|_| StreamRestoreError::ToolBytes)?;
                }
            }
            let raw = if held.signed {
                None
            } else {
                let mut changed = std::collections::HashSet::new();
                changed.insert(String::new());
                Some(cyder_domain::sensitive_content::SensitiveText::new(
                    super::wire::project(
                        held.raw_part.expose(),
                        part,
                        &changed,
                        &std::collections::HashMap::new(),
                        self.limits,
                        self.limits.event_limit_bytes,
                        cancel,
                    )?,
                ))
            };
            let raw_part = serde_json::from_str::<&serde_json::value::RawValue>(
                raw.as_ref()
                    .map_or(held.raw_part.expose(), |text| text.expose()),
            )
            .map_err(|_| StreamRestoreError::InvalidJson)?;
            let candidate = match held.key {
                UnitKey::GeminiTool(c, ..) => c,
                _ => return Err(StreamRestoreError::Inconsistent),
            };
            let envelope = PartEnvelope {
                header: Header(&held.template.value.0),
                candidates: [Candidate {
                    index: candidate,
                    content: Content {
                        role: "model",
                        parts: [raw_part],
                    },
                }],
            };
            self.emit_serialized(SseEvent::default(), &envelope, out)?;
        }
        Ok(())
    }
}
#[derive(serde::Serialize)]
struct PartEnvelope<'a> {
    #[serde(flatten)]
    header: Header<'a>,
    candidates: [Candidate<'a>; 1],
}
#[derive(serde::Serialize)]
struct Candidate<'a> {
    index: u64,
    content: Content<'a>,
}
#[derive(serde::Serialize)]
struct Content<'a> {
    role: &'static str,
    parts: [&'a serde_json::value::RawValue; 1],
}
struct Header<'a>(&'a Value);
impl serde::Serialize for Header<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        if let Some(fields) = self.0.as_object() {
            for (key, value) in fields {
                if key != "candidates" {
                    map.serialize_entry(key, value)?;
                }
            }
        }
        map.end()
    }
}
fn gemini_template(source: &Value, candidate: u64, part: Value) -> Template {
    let mut value = metadata(source);
    value["candidates"] = json!([{"index":candidate,"content":{"role":"model","parts":[part]}}]);
    Template::new(value, String::new(), None)
}
