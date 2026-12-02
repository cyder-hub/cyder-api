//! Restore final projected downstream values using only this request's map.
use cyder_domain::{
    enums::{DownstreamProtocol, UpstreamProtocol},
    sensitive_content::{BudgetKind, ProcessingError, RestoreMap, TextLimits},
};
use serde_json::Value;

use super::{
    SafeTextPath, TextField, TextProtectionFailure,
    json_text::{JsonTextKind, Path, TextPlan, is_signed},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum JsonOutputMode {
    #[default]
    Plain,
    DeclaredJson,
}

/// Inspect the actual final generation declaration, never the HTTP envelope's
/// application/json content type or a heuristic on model-produced prose.
pub fn json_output_mode(protocol: UpstreamProtocol, request: &Value) -> JsonOutputMode {
    let format = match protocol {
        UpstreamProtocol::Openai => request.pointer("/response_format/type"),
        UpstreamProtocol::Responses => request.pointer("/text/format/type"),
        UpstreamProtocol::Anthropic => request.pointer("/output_config/format/type"),
        UpstreamProtocol::Gemini => None,
    }
    .and_then(Value::as_str);
    let declared = (match protocol {
        UpstreamProtocol::Openai | UpstreamProtocol::Responses => {
            matches!(format, Some("json_object" | "json_schema"))
        }
        UpstreamProtocol::Anthropic => format == Some("json_schema"),
        UpstreamProtocol::Gemini => false,
    }) || (protocol == UpstreamProtocol::Gemini
        && [
            "/generationConfig/responseMimeType",
            "/generationConfig/response_mime_type",
            "/generationConfig/responseFormat/text/mimeType",
            "/generationConfig/response_format/text/mime_type",
        ]
        .iter()
        .any(|path| request.pointer(path).and_then(Value::as_str) == Some("application/json")));
    if declared {
        JsonOutputMode::DeclaredJson
    } else {
        JsonOutputMode::Plain
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResponseRestoration {
    pub changed: bool,
    pub restorations: u64,
}

pub fn restore_response(
    protocol: DownstreamProtocol,
    payload: &mut Value,
    mapping: &RestoreMap,
    mode: JsonOutputMode,
    limits: TextLimits,
    cancelled: impl Fn() -> bool,
) -> Result<ResponseRestoration, TextProtectionFailure> {
    restore_response_inner(protocol, payload, mapping, mode, limits, &cancelled, None)
}
pub(super) fn restore_response_for_wire(
    protocol: DownstreamProtocol,
    payload: &mut Value,
    mapping: &RestoreMap,
    mode: JsonOutputMode,
    limits: TextLimits,
    cancelled: &dyn Fn() -> bool,
    changed: &mut dyn FnMut(&Path),
) -> Result<ResponseRestoration, TextProtectionFailure> {
    restore_response_inner(
        protocol,
        payload,
        mapping,
        mode,
        limits,
        cancelled,
        Some(changed),
    )
}
fn restore_response_inner(
    protocol: DownstreamProtocol,
    payload: &mut Value,
    mapping: &RestoreMap,
    mode: JsonOutputMode,
    limits: TextLimits,
    cancelled: &dyn Fn() -> bool,
    changed: Option<&mut dyn FnMut(&Path)>,
) -> Result<ResponseRestoration, TextProtectionFailure> {
    if mapping.is_empty() && mode == JsonOutputMode::Plain {
        return Ok(ResponseRestoration::default());
    }
    let mut visitor = ResponseVisitor {
        root: payload,
        plan: TextPlan::new(limits.max_input_bytes, cancelled),
        mode,
    };
    match protocol {
        DownstreamProtocol::Openai => visitor.openai()?,
        DownstreamProtocol::Responses => visitor.responses()?,
        DownstreamProtocol::Anthropic => visitor.anthropic()?,
        DownstreamProtocol::Gemini => visitor.gemini()?,
    }
    let mut texts = Vec::new();
    let (mut output_bytes, mut restorations) = (0_usize, 0_u64);
    for text in visitor.plan.texts() {
        let remaining = limits
            .max_output_bytes
            .checked_sub(output_bytes)
            .ok_or(ProcessingError::LimitExceeded(BudgetKind::OutputBytes))?;
        let restored = mapping.restore(text, remaining, &cancelled)?;
        output_bytes = output_bytes
            .checked_add(
                restored
                    .text
                    .as_ref()
                    .map_or(text.len(), |text| text.expose().len()),
            )
            .ok_or(ProcessingError::LimitExceeded(BudgetKind::OutputBytes))?;
        restorations = restorations
            .checked_add(restored.restorations)
            .ok_or(ProcessingError::Internal)?;
        texts.push(restored.text);
    }
    let changed = match changed {
        Some(changed) => {
            visitor
                .plan
                .apply_for_wire(payload, texts, limits.max_output_bytes, changed)?
        }
        None => visitor
            .plan
            .apply(payload, texts, limits.max_output_bytes)?,
    };
    Ok(ResponseRestoration {
        changed,
        restorations,
    })
}
struct ResponseVisitor<'r, 'c> {
    root: &'r Value,
    plan: TextPlan<'c>,
    mode: JsonOutputMode,
}
impl ResponseVisitor<'_, '_> {
    fn count(&self, path: &Path) -> usize {
        path.get(self.root)
            .and_then(Value::as_array)
            .map_or(0, Vec::len)
    }
    fn kind(&self, path: &Path) -> &str {
        path.key("type")
            .get(self.root)
            .and_then(Value::as_str)
            .unwrap_or("")
    }
    fn signed(&self, path: &Path) -> bool {
        path.get(self.root).is_some_and(is_signed)
    }
    fn plain(&mut self, path: Path) -> Result<(), TextProtectionFailure> {
        self.plan.text(self.root, path)
    }
    fn text(&mut self, path: Path, safe: SafeTextPath) -> Result<(), TextProtectionFailure> {
        match self.mode {
            JsonOutputMode::Plain => self.plain(path),
            JsonOutputMode::DeclaredJson => {
                self.plan
                    .encoded_json(self.root, path, safe, JsonTextKind::DeclaredOutput)
            }
        }
    }
    fn arguments(&mut self, path: Path, safe: SafeTextPath) -> Result<(), TextProtectionFailure> {
        self.plan
            .encoded_json(self.root, path, safe, JsonTextKind::ToolArguments)
    }
    fn native(
        &mut self,
        path: Path,
        safe: SafeTextPath,
        arguments: bool,
    ) -> Result<(), TextProtectionFailure> {
        self.plan.native_json(self.root, path, safe, arguments)
    }
    fn content(
        &mut self,
        path: Path,
        safe: SafeTextPath,
        final_text: bool,
    ) -> Result<(), TextProtectionFailure> {
        if path.get(self.root).is_some_and(Value::is_string) {
            return if final_text {
                self.text(path, safe)
            } else {
                self.plain(path)
            };
        }
        for part in 0..self.count(&path) {
            let block = path.index(part);
            if self.signed(&block) {
                continue;
            }
            let safe = SafeTextPath {
                part: Some(part),
                ..safe
            };
            match self.kind(&block) {
                "text" | "output_text" => {
                    if final_text {
                        self.text(block.key("text"), safe)?;
                    } else {
                        self.plain(block.key("text"))?;
                    }
                }
                "summary_text" | "reasoning_text" => self.plain(block.key("text"))?,
                "refusal" => self.plain(block.key("refusal"))?,
                _ => {}
            }
        }
        Ok(())
    }
    fn openai(&mut self) -> Result<(), TextProtectionFailure> {
        let choices = Path::default().key("choices");
        for item in 0..self.count(&choices) {
            let safe = SafeTextPath {
                item: Some(item),
                ..SafeTextPath::field(TextField::Message)
            };
            for field in ["message", "delta"] {
                let message = choices.index(item).key(field);
                if self.signed(&message) {
                    continue;
                }
                self.content(message.key("content"), safe, true)?;
                self.plain(message.key("reasoning_content"))?;
                self.plain(message.key("refusal"))?;
                let calls = message.key("tool_calls");
                for tool in 0..self.count(&calls) {
                    self.arguments(
                        calls.index(tool).key("function").key("arguments"),
                        SafeTextPath {
                            field: TextField::ToolArguments,
                            tool: Some(tool),
                            ..safe
                        },
                    )?;
                }
                self.arguments(
                    message.key("function_call").key("arguments"),
                    SafeTextPath {
                        field: TextField::ToolArguments,
                        ..safe
                    },
                )?;
            }
        }
        Ok(())
    }
    fn responses(&mut self) -> Result<(), TextProtectionFailure> {
        let output = Path::default().key("output");
        for item in 0..self.count(&output) {
            let block = output.index(item);
            if self.signed(&block) {
                continue;
            }
            let safe = SafeTextPath {
                item: Some(item),
                ..SafeTextPath::field(TextField::Message)
            };
            match self.kind(&block) {
                "message" => self.content(block.key("content"), safe, true)?,
                "function_call" => self.arguments(
                    block.key("arguments"),
                    SafeTextPath {
                        field: TextField::ToolArguments,
                        ..safe
                    },
                )?,
                "reasoning" => {
                    self.content(
                        block.key("summary"),
                        SafeTextPath {
                            field: TextField::Reasoning,
                            ..safe
                        },
                        false,
                    )?;
                    self.content(
                        block.key("content"),
                        SafeTextPath {
                            field: TextField::Reasoning,
                            ..safe
                        },
                        false,
                    )?;
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn anthropic(&mut self) -> Result<(), TextProtectionFailure> {
        let content = Path::default().key("content");
        for part in 0..self.count(&content) {
            let block = content.index(part);
            if self.signed(&block) {
                continue;
            }
            let safe = SafeTextPath {
                part: Some(part),
                ..SafeTextPath::field(TextField::Message)
            };
            match self.kind(&block) {
                "text" => self.text(block.key("text"), safe)?,
                "tool_use" => self.native(
                    block.key("input"),
                    SafeTextPath {
                        field: TextField::ToolArguments,
                        ..safe
                    },
                    true,
                )?,
                _ => {}
            }
        }
        Ok(())
    }
    fn gemini(&mut self) -> Result<(), TextProtectionFailure> {
        let candidates = Path::default().key("candidates");
        for item in 0..self.count(&candidates) {
            let parts = candidates.index(item).key("content").key("parts");
            for part in 0..self.count(&parts) {
                let block = parts.index(part);
                if self.signed(&block)
                    || block.key("thought").get(self.root).and_then(Value::as_bool) == Some(true)
                {
                    continue;
                }
                let safe = SafeTextPath {
                    item: Some(item),
                    part: Some(part),
                    ..SafeTextPath::field(TextField::Message)
                };
                self.text(block.key("text"), safe)?;
                self.native(
                    block.key("functionCall").key("args"),
                    SafeTextPath {
                        field: TextField::ToolArguments,
                        ..safe
                    },
                    true,
                )?;
                self.native(
                    block.key("functionResponse").key("response"),
                    SafeTextPath {
                        field: TextField::ToolResult,
                        ..safe
                    },
                    false,
                )?;
                self.plain(block.key("executableCode").key("code"))?;
                self.plain(block.key("codeExecutionResult").key("output"))?;
            }
        }
        Ok(())
    }
}
