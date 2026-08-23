use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::service::transform::unified::UnifiedSyntheticMetadata;

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct GeminiRequestPayload {
    pub(crate) contents: Vec<GeminiRequestContent>,
    #[serde(rename = "systemInstruction")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) system_instruction: Option<GeminiSystemInstruction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tools: Option<Vec<GeminiTools>>,
    #[serde(rename = "toolConfig")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tool_config: Option<GeminiToolConfig>,
    #[serde(rename = "generationConfig")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) generation_config: Option<GeminiGenerationConfig>,
    #[serde(rename = "safetySettings")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) safety_settings: Option<Vec<GeminiSafetySetting>>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum GeminiSystemInstruction {
    String(String),
    Object { parts: Vec<GeminiPart> },
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct GeminiRequestContent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) role: Option<String>,
    pub(crate) parts: Vec<GeminiPart>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct GeminiResponseContent {
    pub(crate) role: String,
    pub(crate) parts: Vec<GeminiPart>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum GeminiPart {
    Thought {
        text: String,
        thought: bool,
        #[serde(rename = "thoughtSignature")]
        #[serde(skip_serializing_if = "Option::is_none")]
        thought_signature: Option<String>,
    },
    Text {
        text: String,
    },
    ExecutableCode {
        #[serde(rename = "executableCode")]
        executable_code: GeminiExecutableCode,
    },
    FunctionCall {
        #[serde(rename = "functionCall")]
        function_call: GeminiFunctionCall,
        #[serde(rename = "thoughtSignature")]
        #[serde(skip_serializing_if = "Option::is_none")]
        thought_signature: Option<String>,
    },
    FunctionResponse {
        #[serde(rename = "functionResponse")]
        function_response: GeminiFunctionResponse,
    },
    InlineData {
        #[serde(rename = "inlineData")]
        inline_data: GeminiInlineData,
    },
    FileData {
        #[serde(rename = "fileData")]
        file_data: GeminiFileData,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct GeminiExecutableCode {
    pub(crate) language: String,
    pub(crate) code: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct GeminiFunctionCall {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) id: Option<String>,
    pub(crate) name: String,
    pub(crate) args: Value,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct GeminiFunctionResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) id: Option<String>,
    pub(crate) name: String,
    pub(crate) response: Value,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiInlineData {
    pub(crate) mime_type: String,
    pub(crate) data: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) display_name: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiFileData {
    pub(crate) mime_type: String,
    pub(crate) file_uri: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) display_name: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct GeminiTools {
    #[serde(rename = "functionDeclarations")]
    pub(crate) function_declarations: Vec<GeminiFunctionDefinition>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct GeminiFunctionDefinition {
    pub(crate) name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) description: Option<String>,
    pub(crate) parameters: Value,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiToolConfig {
    pub(crate) function_calling_config: GeminiFunctionCallingConfig,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiFunctionCallingConfig {
    pub(crate) mode: GeminiFunctionCallingMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) allowed_function_names: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum GeminiFunctionCallingMode {
    Auto,
    Any,
    None,
    Validated,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiGenerationConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) candidate_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) temperature: Option<f64>,
    #[serde(rename = "maxOutputTokens")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) max_output_tokens: Option<u32>,
    #[serde(rename = "topP")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) top_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) seed: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) presence_penalty: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) frequency_penalty: Option<f64>,
    #[serde(rename = "topK")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) top_k: Option<u32>,
    #[serde(rename = "stopSequences")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stop_sequences: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) thinking_config: Option<GeminiThinkingConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) response_mime_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) response_schema: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) response_json_schema: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) response_format: Option<GeminiResponseFormat>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct GeminiResponseFormat {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) text: Option<GeminiTextResponseFormat>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiTextResponseFormat {
    pub(crate) mime_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) schema: Option<Value>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiThinkingConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) thinking_level: Option<GeminiThinkingLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) thinking_budget: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) include_thoughts: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum GeminiThinkingLevel {
    Minimal,
    Low,
    Medium,
    High,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiSafetySetting {
    pub(crate) category: String,
    pub(crate) threshold: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiChunkResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) response_id: Option<String>,
    #[serde(default)]
    pub(crate) candidates: Vec<GeminiCandidate>,
    #[serde(rename = "promptFeedback")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) prompt_feedback: Option<GeminiPromptFeedback>,
    #[serde(rename = "usageMetadata")]
    #[serde(
        default,
        deserialize_with = "deserialize_optional_gemini_usage_lossy",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) usage_metadata: Option<GeminiUsageMetadata>,
    #[serde(skip)]
    pub(crate) synthetic_metadata: Option<UnifiedSyntheticMetadata>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiCandidate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) content: Option<GeminiResponseContent>,
    #[serde(rename = "finishReason")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) finish_reason: Option<String>,
    #[serde(rename = "safetyRatings")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) safety_ratings: Option<Vec<GeminiSafetyRating>>,
    #[serde(rename = "tokenCount")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) token_count: Option<u32>,
    #[serde(rename = "citationMetadata")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) citation_metadata: Option<GeminiCitationMetadata>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Modality {
    ModalityUnspecified,
    Text,
    Image,
    Video,
    Audio,
    Document,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModalityTokenCount {
    pub(crate) modality: Modality,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_u64_lossy",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) token_count: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiUsageMetadata {
    #[serde(
        default,
        deserialize_with = "deserialize_optional_u64_lossy",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) prompt_token_count: Option<u64>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_u64_lossy",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) candidates_token_count: Option<u64>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_u64_lossy",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) total_token_count: Option<u64>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_u64_lossy",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) thoughts_token_count: Option<u64>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_u64_lossy",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) cached_content_token_count: Option<u64>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_u64_lossy",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) tool_use_prompt_token_count: Option<u64>,
    #[serde(
        default,
        deserialize_with = "deserialize_modality_details_lossy",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(crate) prompt_tokens_details: Vec<ModalityTokenCount>,
    #[serde(
        default,
        deserialize_with = "deserialize_modality_details_lossy",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(crate) cache_tokens_details: Vec<ModalityTokenCount>,
    #[serde(
        default,
        deserialize_with = "deserialize_modality_details_lossy",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(crate) candidates_tokens_details: Vec<ModalityTokenCount>,
    #[serde(
        default,
        deserialize_with = "deserialize_modality_details_lossy",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(crate) tool_use_prompt_tokens_details: Vec<ModalityTokenCount>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiSafetyRating {
    pub(crate) category: String,
    pub(crate) probability: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiCitationMetadata {
    pub(crate) citation_sources: Vec<GeminiCitationSource>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiCitationSource {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) start_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) end_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) license: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiPromptFeedback {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) block_reason: Option<String>,
    #[serde(default)]
    pub(crate) safety_ratings: Vec<GeminiSafetyRating>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) response_id: Option<String>,
    #[serde(default)]
    pub(crate) candidates: Vec<GeminiCandidate>,
    #[serde(rename = "promptFeedback")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) prompt_feedback: Option<GeminiPromptFeedback>,
    #[serde(rename = "usageMetadata")]
    #[serde(
        default,
        deserialize_with = "deserialize_optional_gemini_usage_lossy",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) usage_metadata: Option<GeminiUsageMetadata>,
    #[serde(skip)]
    pub(crate) synthetic_metadata: Option<UnifiedSyntheticMetadata>,
}

fn deserialize_optional_u64_lossy<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<Value>::deserialize(deserializer)?.and_then(|value| value.as_u64()))
}

fn deserialize_optional_gemini_usage_lossy<'de, D>(
    deserializer: D,
) -> Result<Option<GeminiUsageMetadata>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<Value>::deserialize(deserializer)?
        .and_then(|value| serde_json::from_value(value).ok()))
}

fn deserialize_modality_details_lossy<'de, D>(
    deserializer: D,
) -> Result<Vec<ModalityTokenCount>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<Value>::deserialize(deserializer)?
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect())
}
