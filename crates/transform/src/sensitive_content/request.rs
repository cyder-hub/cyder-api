use cyder_domain::{
    enums::UpstreamProtocol,
    sensitive_content::{CompiledPolicy, ProcessingError, RestoreMap, TextLimits, limits::*},
};
use serde_json::Value;

use super::{
    RequestProtection, SafeTextPath, TextAccessError, TextField, TextProtectionFailure,
    json_text::{JsonTextKind, Path, TextPlan, is_signed},
};

/// Apply only to a final conversation request. Utilities never enter this
/// interface. All supported fields are collected before the one core pass, so
/// a later BLOCK wins without producing a partial request.
pub fn protect_request(
    protocol: UpstreamProtocol,
    payload: &mut Value,
    policy: &CompiledPolicy,
    limits: TextLimits,
    cancelled: impl Fn() -> bool,
) -> Result<RequestProtection, TextProtectionFailure> {
    if !policy.policy().is_enabled() {
        return Ok(RequestProtection {
            changed: false,
            restore_map: RestoreMap::default(),
            stats: Default::default(),
        });
    }
    let mut visitor = Visitor {
        root: payload,
        plan: TextPlan::new(limits.max_input_bytes, &cancelled),
        cancelled: &cancelled,
    };
    match protocol {
        UpstreamProtocol::Openai => visitor.openai()?,
        UpstreamProtocol::Responses => visitor.responses()?,
        UpstreamProtocol::Anthropic => visitor.anthropic()?,
        UpstreamProtocol::Gemini => visitor.gemini()?,
    }
    let result = policy
        .protect(&visitor.plan.texts(), limits, &cancelled)
        .map_err(|failure| TextProtectionFailure {
            error: failure.error.into(),
            path: None,
            stats: failure.stats,
        })?;
    let changed = visitor
        .plan
        .apply(payload, result.texts, limits.max_output_bytes)
        .map_err(|mut failure| {
            failure.stats = result.stats.clone();
            // Nothing was written into the final request or published as a
            // restore map when final JSON encoding/budget preparation failed.
            failure.stats.replacements = 0;
            failure.stats.mappings = 0;
            for rule in &mut failure.stats.rules {
                rule.replacements = 0;
            }
            failure
        })?;
    Ok(RequestProtection {
        changed,
        restore_map: result.restore_map,
        stats: result.stats,
    })
}

struct Visitor<'r, 'c> {
    root: &'r Value,
    plan: TextPlan<'c>,
    cancelled: &'c dyn Fn() -> bool,
}
impl Visitor<'_, '_> {
    fn check(&self) -> Result<(), TextProtectionFailure> {
        if (self.cancelled)() {
            Err(ProcessingError::Cancelled.into())
        } else {
            Ok(())
        }
    }
    fn text(&mut self, path: Path) -> Result<(), TextProtectionFailure> {
        self.check()?;
        self.plan.text(self.root, path)
    }
    fn result_text(&mut self, path: Path, safe: SafeTextPath) -> Result<(), TextProtectionFailure> {
        self.check()?;
        self.plan
            .encoded_json(self.root, path, safe, JsonTextKind::ResultProbe)
    }
    fn arguments(&mut self, path: Path, safe: SafeTextPath) -> Result<(), TextProtectionFailure> {
        self.check()?;
        self.plan
            .encoded_json(self.root, path, safe, JsonTextKind::ToolArguments)
    }
    fn json(
        &mut self,
        path: Path,
        safe: SafeTextPath,
        arguments: bool,
    ) -> Result<(), TextProtectionFailure> {
        self.check()?;
        self.plan.native_json(self.root, path, safe, arguments)
    }
    fn array_len(&self, path: &Path) -> usize {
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
    fn text_content(
        &mut self,
        path: Path,
        safe: SafeTextPath,
        tool_result: bool,
    ) -> Result<(), TextProtectionFailure> {
        if path.get(self.root).is_some_and(Value::is_string) {
            return if tool_result {
                self.result_text(path, safe)
            } else {
                self.text(path)
            };
        }
        for i in 0..self.array_len(&path) {
            let part = path.index(i);
            if self.signed(&part) {
                continue;
            }
            let mut safe = safe;
            safe.part = Some(i);
            match self.kind(&part) {
                "text" | "input_text" | "output_text" | "summary_text" | "reasoning_text" => {
                    if tool_result {
                        self.result_text(part.key("text"), safe)?;
                    } else {
                        self.text(part.key("text"))?;
                    }
                }
                "refusal" => self.text(part.key("refusal"))?,
                _ => {} // media, opaque thinking, and unknown block types
            }
        }
        Ok(())
    }
    fn schema(
        &mut self,
        path: Path,
        depth: usize,
        safe: SafeTextPath,
    ) -> Result<(), TextProtectionFailure> {
        self.check()?;
        let Some(Value::Object(schema)) = path.get(self.root) else {
            return Ok(());
        };
        if depth >= MAX_JSON_DEPTH {
            return Err(TextProtectionFailure::access(
                TextAccessError::JsonDepth,
                safe,
            ));
        }
        // Copy only child keys, never the subtree or property values.
        let map_children = [
            "properties",
            "patternProperties",
            "$defs",
            "definitions",
            "dependentSchemas",
        ]
        .into_iter()
        .filter_map(|key| {
            schema
                .get(key)
                .and_then(Value::as_object)
                .map(|map| (key, map.keys().cloned().collect::<Vec<_>>()))
        })
        .collect::<Vec<_>>();
        self.text(path.key("title"))?;
        self.text(path.key("description"))?;
        for (key, children) in map_children {
            for child in children {
                self.schema(path.key(key).key(&child), depth + 2, safe)?;
            }
        }
        for key in [
            "items",
            "additionalItems",
            "additionalProperties",
            "unevaluatedItems",
            "unevaluatedProperties",
            "contains",
            "propertyNames",
            "not",
            "if",
            "then",
            "else",
        ] {
            let child = path.key(key);
            if child.get(self.root).is_some_and(Value::is_array) {
                for i in 0..self.array_len(&child) {
                    self.schema(child.index(i), depth + 2, safe)?;
                }
            } else {
                self.schema(child, depth + 1, safe)?;
            }
        }
        for key in ["allOf", "anyOf", "oneOf", "prefixItems"] {
            let child = path.key(key);
            for i in 0..self.array_len(&child) {
                self.schema(child.index(i), depth + 2, safe)?;
            }
        }
        Ok(())
    }
    fn openai(&mut self) -> Result<(), TextProtectionFailure> {
        let messages = Path::default().key("messages");
        for i in 0..self.array_len(&messages) {
            self.check()?;
            let message = messages.index(i);
            if self.signed(&message) {
                continue;
            }
            let role = message
                .key("role")
                .get(self.root)
                .and_then(Value::as_str)
                .unwrap_or("");
            let tool_result = matches!(role, "tool" | "function");
            let safe = SafeTextPath {
                field: if tool_result {
                    TextField::ToolResult
                } else {
                    TextField::Message
                },
                item: Some(i),
                part: None,
                tool: None,
            };
            self.text_content(message.key("content"), safe, tool_result)?;
            self.text(message.key("reasoning_content"))?;
            self.text(message.key("refusal"))?;
            let calls = message.key("tool_calls");
            for tool in 0..self.array_len(&calls) {
                let safe = SafeTextPath {
                    field: TextField::ToolArguments,
                    tool: Some(tool),
                    ..safe
                };
                self.arguments(calls.index(tool).key("function").key("arguments"), safe)?;
            }
            self.arguments(
                message.key("function_call").key("arguments"),
                SafeTextPath {
                    field: TextField::ToolArguments,
                    ..safe
                },
            )?;
        }
        for name in ["tools", "functions"] {
            let tools = Path::default().key(name);
            for tool in 0..self.array_len(&tools) {
                let mut function = tools.index(tool);
                if name == "tools" {
                    if self.kind(&function) != "function" {
                        continue;
                    }
                    function = function.key("function");
                }
                self.text(function.key("description"))?;
                self.schema(
                    function.key("parameters"),
                    0,
                    SafeTextPath {
                        tool: Some(tool),
                        ..SafeTextPath::field(TextField::SchemaAnnotation)
                    },
                )?;
            }
        }
        let format = Path::default().key("response_format");
        self.schema(
            format.key("json_schema").key("schema"),
            0,
            SafeTextPath::field(TextField::SchemaAnnotation),
        )?;
        Ok(())
    }
    fn responses(&mut self) -> Result<(), TextProtectionFailure> {
        self.text(Path::default().key("instructions"))?;
        let input = Path::default().key("input");
        if input.get(self.root).is_some_and(Value::is_string) {
            self.text(input.clone())?;
        }
        for i in 0..self.array_len(&input) {
            let item = input.index(i);
            if self.signed(&item) {
                continue;
            }
            let safe = SafeTextPath {
                item: Some(i),
                ..SafeTextPath::field(TextField::Message)
            };
            match self.kind(&item) {
                "message" => self.text_content(item.key("content"), safe, false)?,
                "" if item
                    .key("role")
                    .get(self.root)
                    .is_some_and(Value::is_string) =>
                {
                    self.text_content(item.key("content"), safe, false)?
                }
                "function_call" => self.arguments(
                    item.key("arguments"),
                    SafeTextPath {
                        field: TextField::ToolArguments,
                        ..safe
                    },
                )?,
                "function_call_output" => {
                    let output = item.key("output");
                    let safe = SafeTextPath {
                        field: TextField::ToolResult,
                        ..safe
                    };
                    match output.get(self.root) {
                        Some(Value::String(_)) => self.result_text(output, safe)?,
                        Some(Value::Array(values))
                            if values.iter().any(|v| v.get("type").is_some()) =>
                        {
                            self.text_content(output, safe, true)?
                        }
                        Some(_) => self.json(output, safe, false)?,
                        None => {}
                    }
                }
                "reasoning" => {
                    self.text_content(
                        item.key("summary"),
                        SafeTextPath {
                            field: TextField::Reasoning,
                            ..safe
                        },
                        false,
                    )?;
                    self.text_content(
                        item.key("content"),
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
        let tools = Path::default().key("tools");
        for tool in 0..self.array_len(&tools) {
            let function = tools.index(tool);
            if self.kind(&function) != "function" {
                continue;
            }
            self.text(function.key("description"))?;
            self.schema(
                function.key("parameters"),
                0,
                SafeTextPath {
                    tool: Some(tool),
                    ..SafeTextPath::field(TextField::SchemaAnnotation)
                },
            )?;
        }
        self.schema(
            Path::default().key("text").key("format").key("schema"),
            0,
            SafeTextPath::field(TextField::SchemaAnnotation),
        )?;
        Ok(())
    }
    fn anthropic_content(
        &mut self,
        path: Path,
        safe: SafeTextPath,
        result: bool,
    ) -> Result<(), TextProtectionFailure> {
        if path.get(self.root).is_some_and(Value::is_string) {
            return if result {
                self.result_text(path, safe)
            } else {
                self.text(path)
            };
        }
        for i in 0..self.array_len(&path) {
            let block = path.index(i);
            if self.signed(&block) {
                continue;
            }
            let safe = SafeTextPath {
                part: Some(i),
                ..safe
            };
            match self.kind(&block) {
                "text" => {
                    if result {
                        self.result_text(block.key("text"), safe)?;
                    } else {
                        self.text(block.key("text"))?;
                    }
                }
                "tool_use" if !result => self.json(
                    block.key("input"),
                    SafeTextPath {
                        field: TextField::ToolArguments,
                        ..safe
                    },
                    true,
                )?,
                "tool_result" if !result => self.anthropic_content(
                    block.key("content"),
                    SafeTextPath {
                        field: TextField::ToolResult,
                        ..safe
                    },
                    true,
                )?,
                _ => {}
            }
        }
        Ok(())
    }
    fn anthropic(&mut self) -> Result<(), TextProtectionFailure> {
        self.anthropic_content(
            Path::default().key("system"),
            SafeTextPath::field(TextField::System),
            false,
        )?;
        let messages = Path::default().key("messages");
        for i in 0..self.array_len(&messages) {
            if self.signed(&messages.index(i)) {
                continue;
            }
            self.anthropic_content(
                messages.index(i).key("content"),
                SafeTextPath {
                    item: Some(i),
                    ..SafeTextPath::field(TextField::Message)
                },
                false,
            )?;
        }
        let tools = Path::default().key("tools");
        for tool in 0..self.array_len(&tools) {
            let function = tools.index(tool);
            self.text(function.key("description"))?;
            self.schema(
                function.key("input_schema"),
                0,
                SafeTextPath {
                    tool: Some(tool),
                    ..SafeTextPath::field(TextField::SchemaAnnotation)
                },
            )?;
        }
        self.schema(
            Path::default()
                .key("output_config")
                .key("format")
                .key("schema"),
            0,
            SafeTextPath::field(TextField::SchemaAnnotation),
        )?;
        Ok(())
    }
    fn gemini_parts(
        &mut self,
        path: Path,
        safe: SafeTextPath,
    ) -> Result<(), TextProtectionFailure> {
        for i in 0..self.array_len(&path) {
            let part = path.index(i);
            if self.signed(&part)
                || part.key("thought").get(self.root).and_then(Value::as_bool) == Some(true)
            {
                continue;
            }
            let safe = SafeTextPath {
                part: Some(i),
                ..safe
            };
            self.text(part.key("text"))?;
            self.json(
                part.key("functionCall").key("args"),
                SafeTextPath {
                    field: TextField::ToolArguments,
                    ..safe
                },
                true,
            )?;
            self.json(
                part.key("functionResponse").key("response"),
                SafeTextPath {
                    field: TextField::ToolResult,
                    ..safe
                },
                false,
            )?;
            self.text(part.key("executableCode").key("code"))?;
            self.text(part.key("codeExecutionResult").key("output"))?;
        }
        Ok(())
    }
    fn gemini(&mut self) -> Result<(), TextProtectionFailure> {
        let system = Path::default().key("systemInstruction");
        if system.get(self.root).is_some_and(Value::is_string) {
            self.text(system.clone())?;
        }
        self.gemini_parts(system.key("parts"), SafeTextPath::field(TextField::System))?;
        let contents = Path::default().key("contents");
        for i in 0..self.array_len(&contents) {
            self.gemini_parts(
                contents.index(i).key("parts"),
                SafeTextPath {
                    item: Some(i),
                    ..SafeTextPath::field(TextField::Message)
                },
            )?;
        }
        let tools = Path::default().key("tools");
        for tool in 0..self.array_len(&tools) {
            let declarations = tools.index(tool).key("functionDeclarations");
            for i in 0..self.array_len(&declarations) {
                let function = declarations.index(i);
                self.text(function.key("description"))?;
                for key in [
                    "parameters",
                    "parametersJsonSchema",
                    "response",
                    "responseJsonSchema",
                ] {
                    self.schema(
                        function.key(key),
                        0,
                        SafeTextPath {
                            tool: Some(tool),
                            item: Some(i),
                            ..SafeTextPath::field(TextField::SchemaAnnotation)
                        },
                    )?;
                }
            }
        }
        let generation = Path::default().key("generationConfig");
        for key in [
            "responseSchema",
            "responseJsonSchema",
            "response_schema",
            "response_json_schema",
        ] {
            self.schema(
                generation.key(key),
                0,
                SafeTextPath::field(TextField::SchemaAnnotation),
            )?;
        }
        for key in ["responseFormat", "response_format"] {
            self.schema(
                generation.key(key).key("text").key("schema"),
                0,
                SafeTextPath::field(TextField::SchemaAnnotation),
            )?;
        }
        Ok(())
    }
}
