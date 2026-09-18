use super::*;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct IncompleteDetails {
    pub reason: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Error {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Tool {
    Function(FunctionTool),
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct FunctionTool {
    pub name: String,
    pub description: Option<String>,
    pub parameters: Option<Value>,
    pub strict: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(untagged)]
pub enum ToolChoice {
    Value(ToolChoiceValue),
    Specific(SpecificToolChoice),
    Allowed(AllowedToolChoice),
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum ToolChoiceValue {
    None,
    Auto,
    Required,
}

impl Default for ToolChoice {
    fn default() -> Self {
        Self::Value(ToolChoiceValue::Auto)
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SpecificToolChoice {
    #[serde(rename = "type")]
    pub _type: String, // "function"
    pub name: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AllowedToolChoice {
    #[serde(rename = "type")]
    pub _type: String, // "allowed_tools"
    pub tools: Vec<SpecificToolChoice>,
    pub mode: ToolChoiceValue,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum Truncation {
    Auto,
    Disabled,
}

impl Default for Truncation {
    fn default() -> Self {
        Self::Disabled
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TextField {
    pub format: TextResponseFormat,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verbosity: Option<Verbosity>,
}

impl Default for TextField {
    fn default() -> Self {
        Self {
            format: TextResponseFormat::Text,
            verbosity: None,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TextResponseFormat {
    Text,
    JsonObject,
    JsonSchema {
        name: String,
        description: Option<String>,
        schema: Option<Value>,
        strict: bool,
    },
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum Verbosity {
    Low,
    Medium,
    High,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Reasoning {
    pub effort: Option<ReasoningEffort>,
    pub summary: Option<ReasoningSummary>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningEffort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningSummary {
    Concise,
    Detailed,
    Auto,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct InputTokensDetails {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_tokens: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct OutputTokensDetails {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Usage {
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub total_tokens: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens_details: Option<InputTokensDetails>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens_details: Option<OutputTokensDetails>,
}

impl From<Usage> for UnifiedUsage {
    fn from(usage: Usage) -> Self {
        Self {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            total_tokens: usage.total_tokens,
            cached_tokens: usage
                .input_tokens_details
                .and_then(|details| details.cached_tokens),
            reasoning_tokens: usage
                .output_tokens_details
                .and_then(|details| details.reasoning_tokens),
            ..Default::default()
        }
    }
}

impl From<UnifiedUsage> for Usage {
    fn from(unified_usage: UnifiedUsage) -> Self {
        Self {
            input_tokens: unified_usage.input_tokens,
            output_tokens: unified_usage.output_tokens,
            total_tokens: unified_usage.total_tokens,
            input_tokens_details: unified_usage.cached_tokens.map(|cached_tokens| {
                InputTokensDetails {
                    cached_tokens: Some(cached_tokens),
                }
            }),
            output_tokens_details: unified_usage.reasoning_tokens.map(|reasoning_tokens| {
                OutputTokensDetails {
                    reasoning_tokens: Some(reasoning_tokens),
                }
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn missing_details_survive_typed_decode_and_cross_wire_projection() {
        let usage: Usage = serde_json::from_value(json!({
            "input_tokens": 10,
            "output_tokens": 5,
            "total_tokens": 15
        }))
        .unwrap();
        assert!(usage.input_tokens_details.is_none());
        assert!(usage.output_tokens_details.is_none());

        let unified = UnifiedUsage::from(usage);
        assert_eq!(unified.cached_tokens, None);
        assert_eq!(unified.reasoning_tokens, None);

        let projected = serde_json::to_value(Usage::from(unified)).unwrap();
        assert!(projected.get("input_tokens_details").is_none());
        assert!(projected.get("output_tokens_details").is_none());
    }
}
