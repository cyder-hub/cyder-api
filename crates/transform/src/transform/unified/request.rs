use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum UnifiedRole {
    System,
    #[default]
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UnifiedToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UnifiedToolResult {
    pub tool_call_id: String,
    pub name: Option<String>,
    pub output: UnifiedToolResultOutput,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UnifiedToolResultOutput {
    Text {
        text: String,
    },
    Content {
        parts: Vec<UnifiedToolResultPart>,
    },
    File {
        #[serde(skip_serializing_if = "Option::is_none")]
        filename: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        file_url: Option<String>,
    },
    Image {
        #[serde(skip_serializing_if = "Option::is_none")]
        image_url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        file_url: Option<String>,
    },
    Json {
        value: Value,
    },
    Error {
        error: Value,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UnifiedToolResultPart {
    Text {
        text: String,
    },
    File {
        #[serde(skip_serializing_if = "Option::is_none")]
        filename: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        file_url: Option<String>,
    },
    Image {
        #[serde(skip_serializing_if = "Option::is_none")]
        image_url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        file_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    Json {
        value: Value,
    },
}

impl UnifiedToolResult {
    pub fn legacy_content(&self) -> String {
        stringify_unified_tool_result_output(&self.output)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct UnifiedCitation {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UnifiedAnnotation {
    Citation(UnifiedCitation),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct UnifiedMessageItem {
    pub role: UnifiedRole,
    pub content: Vec<UnifiedContentPart>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<UnifiedAnnotation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct UnifiedReasoningItem {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub content: Vec<UnifiedContentPart>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<UnifiedAnnotation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UnifiedFunctionCallItem {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UnifiedFunctionCallOutputItem {
    pub tool_call_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub output: UnifiedToolResultOutput,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct UnifiedFileReferenceItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UnifiedItem {
    Message(UnifiedMessageItem),
    Reasoning(UnifiedReasoningItem),
    FunctionCall(UnifiedFunctionCallItem),
    FunctionCallOutput(UnifiedFunctionCallOutputItem),
    FileReference(UnifiedFileReferenceItem),
}

#[cfg(test)]
fn unified_tool_result_part_from_value(value: Value) -> UnifiedToolResultPart {
    if !is_closed_tool_result_part(&value) {
        return UnifiedToolResultPart::Json { value };
    }
    let type_name = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();

    match type_name {
        "text" | "output_text" => UnifiedToolResultPart::Text {
            text: value
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        },
        "file" => UnifiedToolResultPart::File {
            filename: value
                .get("filename")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            file_url: value
                .get("file_url")
                .and_then(Value::as_str)
                .map(ToString::to_string),
        },
        "image" => UnifiedToolResultPart::Image {
            image_url: value
                .get("image_url")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            file_url: value
                .get("file_url")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            detail: None,
        },
        _ => UnifiedToolResultPart::Json { value },
    }
}

// These legacy typed recipes are recognized only when the entire object fits.
// A business object sharing a tag is opaque, not permission to discard siblings.
#[cfg(test)]
fn is_closed_tool_result_part(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let allowed: &[&str] = match object.get("type").and_then(Value::as_str) {
        Some("text" | "output_text") => {
            return object.len() == 2 && object.get("text").is_some_and(Value::is_string);
        }
        Some("file") => &["type", "filename", "file_url"],
        Some("image") => &["type", "image_url", "file_url"],
        _ => return false,
    };
    object.iter().all(|(key, value)| {
        allowed.contains(&key.as_str()) && (value.is_string() || value.is_null())
    })
}

fn unified_tool_result_part_to_value(part: &UnifiedToolResultPart) -> Value {
    match part {
        UnifiedToolResultPart::Text { text } => {
            serde_json::json!({ "type": "text", "text": text })
        }
        UnifiedToolResultPart::File { filename, file_url } => {
            serde_json::json!({ "type": "file", "filename": filename, "file_url": file_url })
        }
        UnifiedToolResultPart::Image {
            image_url,
            file_url,
            detail,
        } => {
            let mut value = serde_json::json!({ "type": "image", "image_url": image_url, "file_url": file_url });
            if let Some(detail) = detail {
                value["detail"] = Value::String(detail.clone());
            }
            value
        }
        UnifiedToolResultPart::Json { value } => value.clone(),
    }
}

#[cfg(test)]
pub fn unified_tool_result_output_from_value(value: Value) -> UnifiedToolResultOutput {
    match value {
        Value::String(text) => UnifiedToolResultOutput::Text { text },
        Value::Array(items) => UnifiedToolResultOutput::Content {
            parts: items
                .into_iter()
                .map(unified_tool_result_part_from_value)
                .collect(),
        },
        Value::Object(_) => {
            if value
                .as_object()
                .is_some_and(|object| object.len() == 1 && object.contains_key("error"))
            {
                return UnifiedToolResultOutput::Error {
                    error: value
                        .get("error")
                        .expect("single-key error object must contain error")
                        .clone(),
                };
            }
            if !is_closed_tool_result_part(&value) {
                return UnifiedToolResultOutput::Json { value };
            }
            let type_name = value
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default();

            match type_name {
                "text" | "output_text" => UnifiedToolResultOutput::Text {
                    text: value
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                },
                "file" => UnifiedToolResultOutput::File {
                    filename: value
                        .get("filename")
                        .and_then(Value::as_str)
                        .map(ToString::to_string),
                    file_url: value
                        .get("file_url")
                        .and_then(Value::as_str)
                        .map(ToString::to_string),
                },
                "image" => UnifiedToolResultOutput::Image {
                    image_url: value
                        .get("image_url")
                        .and_then(Value::as_str)
                        .map(ToString::to_string),
                    file_url: value
                        .get("file_url")
                        .and_then(Value::as_str)
                        .map(ToString::to_string),
                },
                _ => UnifiedToolResultOutput::Json { value },
            }
        }
        other => UnifiedToolResultOutput::Json { value: other },
    }
}

pub fn unified_tool_result_output_to_value(output: &UnifiedToolResultOutput) -> Value {
    match output {
        UnifiedToolResultOutput::Text { text } => Value::String(text.clone()),
        UnifiedToolResultOutput::Content { parts } => Value::Array(
            parts
                .iter()
                .map(unified_tool_result_part_to_value)
                .collect(),
        ),
        UnifiedToolResultOutput::File { filename, file_url } => {
            serde_json::json!({ "type": "file", "filename": filename, "file_url": file_url })
        }
        UnifiedToolResultOutput::Image {
            image_url,
            file_url,
        } => {
            serde_json::json!({ "type": "image", "image_url": image_url, "file_url": file_url })
        }
        UnifiedToolResultOutput::Json { value } => value.clone(),
        UnifiedToolResultOutput::Error { error } => {
            serde_json::json!({ "error": error })
        }
    }
}

pub fn stringify_unified_tool_result_output(output: &UnifiedToolResultOutput) -> String {
    match output {
        UnifiedToolResultOutput::Text { text } => text.clone(),
        other => {
            let value = canonicalize_json(unified_tool_result_output_to_value(other));
            serde_json::to_string(&value).unwrap_or_else(|_| value.to_string())
        }
    }
}

fn canonicalize_json(value: Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.into_iter().map(canonicalize_json).collect()),
        Value::Object(object) => {
            let mut entries = object.into_iter().collect::<Vec<_>>();
            entries.sort_by(|left, right| left.0.cmp(&right.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key, canonicalize_json(value)))
                    .collect(),
            )
        }
        scalar => scalar,
    }
}

pub fn legacy_content_to_unified_items(
    role: UnifiedRole,
    content: Vec<UnifiedContentPart>,
) -> Vec<UnifiedItem> {
    let mut items = Vec::new();
    let mut message_parts = Vec::new();

    for part in content {
        match part {
            UnifiedContentPart::ToolCall(call) => {
                if !message_parts.is_empty() {
                    items.push(UnifiedItem::Message(UnifiedMessageItem {
                        role: role.clone(),
                        content: std::mem::take(&mut message_parts),
                        annotations: Vec::new(),
                    }));
                }
                items.push(UnifiedItem::FunctionCall(UnifiedFunctionCallItem {
                    id: call.id,
                    name: call.name,
                    arguments: call.arguments,
                }));
            }
            UnifiedContentPart::ToolResult(result) => {
                if !message_parts.is_empty() {
                    items.push(UnifiedItem::Message(UnifiedMessageItem {
                        role: role.clone(),
                        content: std::mem::take(&mut message_parts),
                        annotations: Vec::new(),
                    }));
                }
                items.push(UnifiedItem::FunctionCallOutput(
                    UnifiedFunctionCallOutputItem {
                        tool_call_id: result.tool_call_id,
                        name: result.name,
                        output: result.output,
                    },
                ));
            }
            UnifiedContentPart::Refusal { text } => {
                message_parts.push(UnifiedContentPart::Refusal { text });
            }
            UnifiedContentPart::Reasoning { text } => {
                if !message_parts.is_empty() {
                    items.push(UnifiedItem::Message(UnifiedMessageItem {
                        role: role.clone(),
                        content: std::mem::take(&mut message_parts),
                        annotations: Vec::new(),
                    }));
                }
                items.push(UnifiedItem::Reasoning(UnifiedReasoningItem {
                    content: vec![UnifiedContentPart::Reasoning { text }],
                    annotations: Vec::new(),
                }));
            }
            UnifiedContentPart::FileUrl {
                url,
                mime_type,
                filename,
            } => {
                if !message_parts.is_empty() {
                    items.push(UnifiedItem::Message(UnifiedMessageItem {
                        role: role.clone(),
                        content: std::mem::take(&mut message_parts),
                        annotations: Vec::new(),
                    }));
                }
                items.push(UnifiedItem::FileReference(UnifiedFileReferenceItem {
                    filename,
                    mime_type,
                    file_url: Some(url),
                    file_id: None,
                }));
            }
            UnifiedContentPart::FileId { file_id, filename } => {
                if !message_parts.is_empty() {
                    items.push(UnifiedItem::Message(UnifiedMessageItem {
                        role: role.clone(),
                        content: std::mem::take(&mut message_parts),
                        annotations: Vec::new(),
                    }));
                }
                items.push(UnifiedItem::FileReference(UnifiedFileReferenceItem {
                    filename,
                    mime_type: None,
                    file_url: None,
                    file_id: Some(file_id),
                }));
            }
            other => message_parts.push(other),
        }
    }

    if !message_parts.is_empty() {
        items.push(UnifiedItem::Message(UnifiedMessageItem {
            role,
            content: message_parts,
            annotations: Vec::new(),
        }));
    }

    items
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UnifiedContentPart {
    Text {
        text: String,
    },
    Refusal {
        text: String,
    },
    Reasoning {
        text: String,
    },
    ImageUrl {
        url: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    ImageData {
        mime_type: String,
        data: String,
    },
    AudioData {
        data: String,
        format: String,
    },
    FileUrl {
        url: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        mime_type: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        filename: Option<String>,
    },
    FileData {
        data: String,
        mime_type: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        filename: Option<String>,
    },
    FileId {
        file_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        filename: Option<String>,
    },
    ExecutableCode {
        language: String,
        code: String,
    },
    ToolCall(UnifiedToolCall),
    ToolResult(UnifiedToolResult),
}

impl UnifiedContentPart {
    pub fn is_empty(&self) -> bool {
        match self {
            UnifiedContentPart::Text { text } => text.trim().is_empty(),
            UnifiedContentPart::Refusal { text } => text.trim().is_empty(),
            UnifiedContentPart::Reasoning { text } => text.trim().is_empty(),
            UnifiedContentPart::ImageUrl { url, .. } => url.is_empty(),
            UnifiedContentPart::ImageData { data, .. } => data.is_empty(),
            UnifiedContentPart::AudioData { data, .. } => data.is_empty(),
            UnifiedContentPart::FileUrl { url, .. } => url.is_empty(),
            UnifiedContentPart::FileData { data, .. } => data.is_empty(),
            UnifiedContentPart::FileId { file_id, .. } => file_id.is_empty(),
            UnifiedContentPart::ExecutableCode { code, .. } => code.is_empty(),
            UnifiedContentPart::ToolCall(_) | UnifiedContentPart::ToolResult(_) => false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UnifiedMessage {
    pub role: UnifiedRole,
    pub content: Vec<UnifiedContentPart>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnifiedFunctionDefinition {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub parameters: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strict: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnifiedTool {
    #[serde(rename = "type")]
    pub type_: String,
    pub function: UnifiedFunctionDefinition,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UnifiedAllowedToolMode {
    Auto,
    Required,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UnifiedToolChoice {
    None,
    Auto,
    Required,
    Named {
        name: String,
    },
    Allowed {
        names: Vec<String>,
        mode: UnifiedAllowedToolMode,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UnifiedReasoningEffort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UnifiedStructuredOutput {
    JsonObject,
    JsonSchema {
        name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        schema: Value,
        strict: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UnifiedOpenAiRequestExtension {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub n: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_format: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logit_bias: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passthrough: Option<Value>,
}

impl UnifiedOpenAiRequestExtension {
    pub fn is_empty(&self) -> bool {
        self.tool_choice.is_none()
            && self.n.is_none()
            && self.response_format.is_none()
            && self.logit_bias.is_none()
            && self.user.is_none()
            && self.passthrough.is_none()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UnifiedAnthropicRequestExtension {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub structured_output_envelope_present: bool,
}

impl UnifiedAnthropicRequestExtension {
    pub fn is_empty(&self) -> bool {
        self.metadata.is_none() && self.top_k.is_none() && !self.structured_output_envelope_present
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UnifiedResponsesRequestExtension {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_format: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parallel_tool_calls: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UnifiedGeminiToolAssociation {
    pub unified_tool_call_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UnifiedGeminiRequestExtension {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_associations: Vec<UnifiedGeminiToolAssociation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
}

impl UnifiedGeminiRequestExtension {
    pub fn is_empty(&self) -> bool {
        self.tool_associations.is_empty() && self.top_k.is_none()
    }
}

impl UnifiedResponsesRequestExtension {
    pub fn is_empty(&self) -> bool {
        self.instructions.is_none()
            && self.tool_choice.is_none()
            && self.text_format.is_none()
            && self.reasoning.is_none()
            && self.parallel_tool_calls.is_none()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UnifiedRequestExtensions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openai: Option<UnifiedOpenAiRequestExtension>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anthropic: Option<UnifiedAnthropicRequestExtension>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub responses: Option<UnifiedResponsesRequestExtension>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gemini: Option<UnifiedGeminiRequestExtension>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UnifiedRequest {
    pub model: Option<String>,
    pub messages: Vec<UnifiedMessage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<UnifiedItem>,
    pub tools: Option<Vec<UnifiedTool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<UnifiedToolChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parallel_tool_calls: Option<bool>,
    pub stream: bool,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub top_p: Option<f64>,
    pub stop: Option<Vec<String>>,
    pub seed: Option<i64>,
    pub presence_penalty: Option<f64>,
    pub frequency_penalty: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<UnifiedReasoningEffort>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_budget_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structured_output: Option<UnifiedStructuredOutput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extensions: Option<UnifiedRequestExtensions>,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UnifiedRequestCore {
    pub model: Option<String>,
    pub messages: Vec<UnifiedMessage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<UnifiedItem>,
    pub tools: Option<Vec<UnifiedTool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<UnifiedToolChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parallel_tool_calls: Option<bool>,
    pub stream: bool,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub top_p: Option<f64>,
    pub stop: Option<Vec<String>>,
    pub seed: Option<i64>,
    pub presence_penalty: Option<f64>,
    pub frequency_penalty: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<UnifiedReasoningEffort>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_budget_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structured_output: Option<UnifiedStructuredOutput>,
}

impl UnifiedRequest {
    pub fn content_items(&self) -> Vec<UnifiedItem> {
        if !self.items.is_empty() {
            return self.items.clone();
        }

        self.messages
            .iter()
            .flat_map(|message| {
                legacy_content_to_unified_items(message.role.clone(), message.content.clone())
            })
            .collect()
    }

    pub fn openai_extension(&self) -> Option<&UnifiedOpenAiRequestExtension> {
        self.extensions.as_ref().and_then(|ext| ext.openai.as_ref())
    }

    pub fn anthropic_extension(&self) -> Option<&UnifiedAnthropicRequestExtension> {
        self.extensions
            .as_ref()
            .and_then(|ext| ext.anthropic.as_ref())
    }

    pub fn responses_extension(&self) -> Option<&UnifiedResponsesRequestExtension> {
        self.extensions
            .as_ref()
            .and_then(|ext| ext.responses.as_ref())
    }

    pub fn gemini_extension(&self) -> Option<&UnifiedGeminiRequestExtension> {
        self.extensions.as_ref().and_then(|ext| ext.gemini.as_ref())
    }

    #[cfg(test)]
    pub fn core(&self) -> UnifiedRequestCore {
        UnifiedRequestCore {
            model: self.model.clone(),
            messages: self.messages.clone(),
            items: self.items.clone(),
            tools: self.tools.clone(),
            tool_choice: self.tool_choice.clone(),
            parallel_tool_calls: self.parallel_tool_calls,
            stream: self.stream,
            temperature: self.temperature,
            max_tokens: self.max_tokens,
            top_p: self.top_p,
            stop: self.stop.clone(),
            seed: self.seed,
            presence_penalty: self.presence_penalty,
            frequency_penalty: self.frequency_penalty,
            reasoning_effort: self.reasoning_effort,
            reasoning_budget_tokens: self.reasoning_budget_tokens,
            structured_output: self.structured_output.clone(),
        }
    }

    #[cfg(test)]
    pub fn into_core_and_extensions(
        self,
    ) -> (UnifiedRequestCore, Option<UnifiedRequestExtensions>) {
        (
            UnifiedRequestCore {
                model: self.model,
                messages: self.messages,
                items: self.items,
                tools: self.tools,
                tool_choice: self.tool_choice,
                parallel_tool_calls: self.parallel_tool_calls,
                stream: self.stream,
                temperature: self.temperature,
                max_tokens: self.max_tokens,
                top_p: self.top_p,
                stop: self.stop,
                seed: self.seed,
                presence_penalty: self.presence_penalty,
                frequency_penalty: self.frequency_penalty,
                reasoning_effort: self.reasoning_effort,
                reasoning_budget_tokens: self.reasoning_budget_tokens,
                structured_output: self.structured_output,
            },
            self.extensions,
        )
    }

    #[cfg(test)]
    pub fn from_core_and_extensions(
        core: UnifiedRequestCore,
        extensions: Option<UnifiedRequestExtensions>,
    ) -> Self {
        Self {
            model: core.model,
            messages: core.messages,
            items: core.items,
            tools: core.tools,
            tool_choice: core.tool_choice,
            parallel_tool_calls: core.parallel_tool_calls,
            stream: core.stream,
            temperature: core.temperature,
            max_tokens: core.max_tokens,
            top_p: core.top_p,
            stop: core.stop,
            seed: core.seed,
            presence_penalty: core.presence_penalty,
            frequency_penalty: core.frequency_penalty,
            reasoning_effort: core.reasoning_effort,
            reasoning_budget_tokens: core.reasoning_budget_tokens,
            structured_output: core.structured_output,
            extensions,
        }
    }

    pub fn top_k(&self) -> Option<u32> {
        self.gemini_extension()
            .and_then(|ext| ext.top_k)
            .or_else(|| self.anthropic_extension().and_then(|ext| ext.top_k))
    }
}
