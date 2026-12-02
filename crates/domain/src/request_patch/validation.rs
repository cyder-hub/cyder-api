use http::header::{HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    canonical::BoundedJsonValue,
    channel::ApiRequestContractId,
    enums::{RequestPatchOperation, RequestPatchPlacement},
    payload::{BoundedPayload, PayloadKind},
};

pub use crate::payload::{
    MAX_REQUEST_PATCH_DESCRIPTION_CHARS, MAX_REQUEST_PATCH_JSON_DEPTH,
    MAX_REQUEST_PATCH_PAYLOAD_BYTES, MAX_REQUEST_PATCH_RULES, MAX_REQUEST_PATCH_TARGET_BYTES,
    MAX_REQUEST_PATCH_VALUE_BYTES,
};

pub const MAX_REQUEST_PATCH_SUFFIX_BYTES: usize = 64;

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    bincode::Encode,
    bincode::Decode,
    thiserror::Error,
)]
pub enum RequestPatchSuffixValidationError {
    #[error("request patch suffix must not be empty")]
    Empty,
    #[error("request patch suffix must contain at most 64 ASCII bytes")]
    TooLong,
    #[error("request patch suffix must match [a-z0-9]+(?:-[a-z0-9]+)*")]
    InvalidFormat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestPatchValidationError {
    Suffix(RequestPatchSuffixValidationError),
    ParamInvalid(Option<String>),
}

impl std::fmt::Display for RequestPatchValidationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Suffix(error) => error.fmt(formatter),
            Self::ParamInvalid(message) => {
                formatter.write_str(message.as_deref().unwrap_or("invalid Request Patch input"))
            }
        }
    }
}

impl std::error::Error for RequestPatchValidationError {}

impl RequestPatchValidationError {
    pub fn into_message(self) -> Option<String> {
        match self {
            Self::Suffix(error) => Some(error.to_string()),
            Self::ParamInvalid(message) => message,
        }
    }
}

pub type RequestPatchValidationResult<T> = Result<T, RequestPatchValidationError>;

const HARD_FORBIDDEN_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "api-key",
    "x-api-key",
    "x-goog-api-key",
    "anthropic-version",
    "cookie",
    "host",
    "content-length",
    "content-type",
    "content-encoding",
    "transfer-encoding",
    "accept-encoding",
    "x-request-id",
    "x-client-request-id",
];
pub const UNSUPPORTED_OBSERVABILITY_HEADERS: [&str; 3] = ["traceparent", "tracestate", "baggage"];
const HARD_FORBIDDEN_BODY_TARGETS: &[&str] = &[
    "/tools",
    "/model",
    "/stream",
    "/stream_options/include_usage",
    "/store",
    "/previous_response_id",
    "/conversation",
    "/background",
    "/generationConfig/candidateCount",
];
const HARD_FORBIDDEN_QUERY_TARGETS: &[&str] = &["key", "alt"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RequestPatchVariantInput {
    pub provider_id: i64,
    pub request_contract: ApiRequestContractId,
    pub model_id: Option<i64>,
    pub suffix: Option<String>,
    pub enabled: bool,
    pub expose_in_models: bool,
    pub rules: Vec<RequestPatchRuleInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RequestPatchRuleInput {
    pub placement: RequestPatchPlacement,
    pub target: String,
    pub operation: RequestPatchOperation,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub value_json: Option<Option<Value>>,
    pub description: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NormalizedRequestPatchRule {
    pub placement: RequestPatchPlacement,
    pub target: String,
    pub operation: RequestPatchOperation,
    pub value_json: Option<String>,
    pub description: Option<String>,
}

fn json_scalar_to_string(value: &Value) -> RequestPatchValidationResult<String> {
    match value {
        Value::Null => Ok("null".to_string()),
        Value::Bool(value) => Ok(value.to_string()),
        Value::Number(value) => Ok(value.to_string()),
        Value::String(value) => Ok(value.clone()),
        Value::Array(_) | Value::Object(_) => Err(RequestPatchValidationError::ParamInvalid(Some(
            "HEADER and QUERY rules only accept JSON scalar values".to_string(),
        ))),
    }
}

fn normalize_header_target(target: &str) -> RequestPatchValidationResult<String> {
    if target.is_empty() || target.trim().is_empty() {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "request patch target cannot be empty".to_string(),
        )));
    }
    if target.trim() != target {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "HEADER target cannot contain surrounding whitespace".to_string(),
        )));
    }
    let normalized = target.to_ascii_lowercase();
    HeaderName::from_bytes(normalized.as_bytes()).map_err(|error| {
        RequestPatchValidationError::ParamInvalid(Some(format!(
            "invalid HEADER target '{target}': {error}"
        )))
    })?;
    Ok(normalized)
}

fn normalize_query_target(target: &str) -> RequestPatchValidationResult<String> {
    if target.is_empty() || target.trim().is_empty() {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "request patch target cannot be empty".to_string(),
        )));
    }
    if target.trim() != target {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "QUERY target cannot contain surrounding whitespace".to_string(),
        )));
    }
    if target.chars().any(|character| {
        character.is_control()
            || character.is_whitespace()
            || matches!(character, '&' | '=' | '#' | '?')
    }) {
        return Err(RequestPatchValidationError::ParamInvalid(Some(format!(
            "invalid QUERY target '{target}'"
        ))));
    }
    Ok(target.to_string())
}

fn validate_json_pointer(target: &str) -> RequestPatchValidationResult<()> {
    if target.is_empty() || target.trim().is_empty() {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "request patch target cannot be empty".to_string(),
        )));
    }
    if target.trim() != target {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "BODY target cannot contain surrounding whitespace".to_string(),
        )));
    }
    if !target.starts_with('/') {
        return Err(RequestPatchValidationError::ParamInvalid(Some(format!(
            "BODY target '{target}' must be a JSON Pointer"
        ))));
    }
    for segment in target.split('/').skip(1) {
        let mut characters = segment.chars().peekable();
        while let Some(character) = characters.next() {
            if character == '~' {
                match characters.next() {
                    Some('0') | Some('1') => {}
                    _ => {
                        return Err(RequestPatchValidationError::ParamInvalid(Some(format!(
                            "BODY target '{target}' contains an invalid JSON Pointer escape"
                        ))));
                    }
                }
            }
        }
    }
    Ok(())
}

pub fn normalize_target(
    placement: RequestPatchPlacement,
    target: &str,
) -> RequestPatchValidationResult<String> {
    if target.len() > MAX_REQUEST_PATCH_TARGET_BYTES {
        return Err(RequestPatchValidationError::ParamInvalid(Some(format!(
            "request patch target exceeds {MAX_REQUEST_PATCH_TARGET_BYTES} bytes"
        ))));
    }
    match placement {
        RequestPatchPlacement::Header => normalize_header_target(target),
        RequestPatchPlacement::Query => normalize_query_target(target),
        RequestPatchPlacement::Body => {
            validate_json_pointer(target)?;
            Ok(target.to_string())
        }
    }
}

pub fn validate_request_patch_suffix(
    suffix: &str,
) -> Result<(), RequestPatchSuffixValidationError> {
    if suffix.is_empty() {
        return Err(RequestPatchSuffixValidationError::Empty);
    }
    if suffix.len() > MAX_REQUEST_PATCH_SUFFIX_BYTES {
        return Err(RequestPatchSuffixValidationError::TooLong);
    }
    if suffix.starts_with('-')
        || suffix.ends_with('-')
        || suffix.contains("--")
        || suffix.chars().any(|character| {
            !character.is_ascii_lowercase() && !character.is_ascii_digit() && character != '-'
        })
    {
        return Err(RequestPatchSuffixValidationError::InvalidFormat);
    }
    Ok(())
}

pub fn normalize_suffix(suffix: Option<&str>) -> RequestPatchValidationResult<Option<String>> {
    let Some(suffix) = suffix else {
        return Ok(None);
    };
    validate_request_patch_suffix(suffix).map_err(RequestPatchValidationError::Suffix)?;
    Ok(Some(suffix.to_string()))
}

fn validate_value_for_placement(
    placement: RequestPatchPlacement,
    operation: RequestPatchOperation,
    value_json: &Option<Option<Value>>,
) -> RequestPatchValidationResult<Option<String>> {
    match operation {
        RequestPatchOperation::Remove => {
            if value_json.as_ref().is_some_and(Option::is_some) {
                return Err(RequestPatchValidationError::ParamInvalid(Some(
                    "REMOVE rules must not include value_json".to_string(),
                )));
            }
            Ok(None)
        }
        RequestPatchOperation::Set => {
            let null_value = Value::Null;
            let value = match value_json {
                Some(Some(value)) => value,
                Some(None) => &null_value,
                None => {
                    return Err(RequestPatchValidationError::ParamInvalid(Some(
                        "SET rules must include value_json".to_string(),
                    )));
                }
            };
            match placement {
                RequestPatchPlacement::Header => {
                    let rendered = json_scalar_to_string(value)?;
                    HeaderValue::from_str(&rendered).map_err(|error| {
                        RequestPatchValidationError::ParamInvalid(Some(format!(
                            "invalid HEADER value for target: {error}"
                        )))
                    })?;
                }
                RequestPatchPlacement::Query => {
                    json_scalar_to_string(value)?;
                }
                RequestPatchPlacement::Body => {}
            }
            let bounded = BoundedJsonValue::try_from_value(
                value.clone(),
                MAX_REQUEST_PATCH_VALUE_BYTES,
                MAX_REQUEST_PATCH_JSON_DEPTH,
            )
            .map_err(|error| {
                RequestPatchValidationError::ParamInvalid(Some(format!(
                    "invalid bounded value_json: {error}"
                )))
            })?;
            Ok(Some(
                String::from_utf8(bounded.canonical_bytes().to_vec())
                    .expect("canonical JSON is UTF-8"),
            ))
        }
    }
}

fn matches_body_prefix(target: &str, prefix: &str) -> bool {
    target == prefix || target.starts_with(&format!("{prefix}/"))
}

pub fn is_body_ancestor_or_descendant(left: &str, right: &str) -> bool {
    left != right && (matches_body_prefix(left, right) || matches_body_prefix(right, left))
}

fn is_request_id_header(target: &str) -> bool {
    target == "request-id"
        || target.ends_with("-request-id")
        || matches!(target, "x-amzn-requestid" | "x-amz-request-id")
}

pub fn is_unsupported_observability_header(target: &str) -> bool {
    UNSUPPORTED_OBSERVABILITY_HEADERS
        .iter()
        .any(|reserved| target.eq_ignore_ascii_case(reserved))
}

pub fn validate_reserved_target(
    placement: RequestPatchPlacement,
    target: &str,
) -> RequestPatchValidationResult<()> {
    match placement {
        RequestPatchPlacement::Header => {
            if HARD_FORBIDDEN_HEADERS.contains(&target)
                || is_request_id_header(target)
                || is_unsupported_observability_header(target)
            {
                return Err(RequestPatchValidationError::ParamInvalid(Some(format!(
                    "HEADER target '{target}' is reserved and cannot be modified"
                ))));
            }
        }
        RequestPatchPlacement::Query => {
            if HARD_FORBIDDEN_QUERY_TARGETS
                .iter()
                .any(|reserved| target.eq_ignore_ascii_case(reserved))
            {
                return Err(RequestPatchValidationError::ParamInvalid(Some(format!(
                    "QUERY target '{target}' is reserved and cannot be modified"
                ))));
            }
        }
        RequestPatchPlacement::Body => {
            if HARD_FORBIDDEN_BODY_TARGETS.iter().any(|reserved| {
                target == *reserved
                    || matches_body_prefix(target, reserved)
                    || matches_body_prefix(reserved, target)
            }) {
                return Err(RequestPatchValidationError::ParamInvalid(Some(format!(
                    "BODY target '{target}' is reserved and cannot be modified"
                ))));
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestPatchProtectionContext {
    pub request_contract: ApiRequestContractId,

    pub multipart: bool,
}

/// Runtime and Manager validation share this contract-aware protection table.
/// Parent and child JSON pointers are both protected so replacing `/tools`
/// cannot bypass a protected `/tools/0/model` leaf.
pub fn validate_reserved_target_for_context(
    context: RequestPatchProtectionContext,
    placement: RequestPatchPlacement,
    target: &str,
) -> RequestPatchValidationResult<()> {
    if placement == RequestPatchPlacement::Body && context.multipart {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "BODY rules cannot modify the final multipart request".into(),
        )));
    }
    validate_reserved_target(placement, target).or_else(|error| {
        if placement == RequestPatchPlacement::Body
            && target == "/background"
            && matches!(
                context.request_contract,
                ApiRequestContractId::ImagesGenerations
                    | ApiRequestContractId::ImagesEdits
                    | ApiRequestContractId::OpenrouterImages
            )
        {
            Ok(())
        } else {
            Err(error)
        }
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestSemanticIdentity {
    pub model: Option<String>,
    pub stream: Option<bool>,
    pub hosted_image_tool_models: Vec<Option<String>>,
}

pub fn project_request_semantic_identity(body: &Value) -> RequestSemanticIdentity {
    let hosted_image_tool_models = body
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|tool| tool.get("type").and_then(Value::as_str) == Some("image_generation"))
        .map(|tool| tool.get("model").and_then(Value::as_str).map(str::to_owned))
        .collect();
    RequestSemanticIdentity {
        model: body.get("model").and_then(Value::as_str).map(str::to_owned),
        stream: body.get("stream").and_then(Value::as_bool),
        hosted_image_tool_models,
    }
}

pub fn validate_semantic_identity_unchanged(
    before: &Value,
    after: &Value,
) -> RequestPatchValidationResult<RequestSemanticIdentity> {
    let before = project_request_semantic_identity(before);
    validate_projected_semantic_identity_unchanged(&before, after)
}

pub fn validate_projected_semantic_identity_unchanged(
    before: &RequestSemanticIdentity,
    after: &Value,
) -> RequestPatchValidationResult<RequestSemanticIdentity> {
    let after = project_request_semantic_identity(after);
    if *before != after {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "Request Patch changed model, stream, or hosted image tool identity".to_string(),
        )));
    }
    Ok(after)
}

pub fn normalize_rules(
    inputs: &[RequestPatchRuleInput],
) -> RequestPatchValidationResult<Vec<NormalizedRequestPatchRule>> {
    normalize_rules_inner(inputs, None)
}

pub fn normalize_rules_for_context(
    inputs: &[RequestPatchRuleInput],
    context: RequestPatchProtectionContext,
) -> RequestPatchValidationResult<Vec<NormalizedRequestPatchRule>> {
    normalize_rules_inner(inputs, Some(context))
}

fn normalize_rules_inner(
    inputs: &[RequestPatchRuleInput],
    context: Option<RequestPatchProtectionContext>,
) -> RequestPatchValidationResult<Vec<NormalizedRequestPatchRule>> {
    if inputs.len() > MAX_REQUEST_PATCH_RULES {
        return Err(RequestPatchValidationError::ParamInvalid(Some(format!(
            "request patch Variant exceeds {MAX_REQUEST_PATCH_RULES} rules"
        ))));
    }
    let mut identities: Vec<(RequestPatchPlacement, String)> = Vec::new();
    let mut normalized = Vec::with_capacity(inputs.len());

    for input in inputs {
        if input
            .description
            .as_ref()
            .is_some_and(|value| value.chars().count() > MAX_REQUEST_PATCH_DESCRIPTION_CHARS)
        {
            return Err(RequestPatchValidationError::ParamInvalid(Some(format!(
                "request patch rule description exceeds {MAX_REQUEST_PATCH_DESCRIPTION_CHARS} characters"
            ))));
        }
        let target = normalize_target(input.placement, &input.target)?;
        if identities.contains(&(input.placement, target.clone())) {
            return Err(RequestPatchValidationError::ParamInvalid(Some(format!(
                "duplicate active request patch rule target: {:?} {target}",
                input.placement
            ))));
        }
        identities.push((input.placement, target.clone()));
        match context {
            Some(context) => {
                validate_reserved_target_for_context(context, input.placement, &target)?
            }
            None => validate_reserved_target(input.placement, &target)?,
        }
        let value_json =
            validate_value_for_placement(input.placement, input.operation, &input.value_json)?;
        if input.placement == RequestPatchPlacement::Body
            && target == "/background"
            && input.operation == RequestPatchOperation::Set
        {
            let value = input
                .value_json
                .as_ref()
                .and_then(|v| v.as_ref())
                .and_then(Value::as_str);
            let valid = value.is_some_and(|value| {
                !value.is_empty()
                    && value.len() <= 128
                    && !value.chars().any(char::is_control)
                    && (context.is_some_and(|c| {
                        c.request_contract != ApiRequestContractId::OpenrouterImages
                    }) || matches!(value, "auto" | "transparent" | "opaque"))
            });
            if !valid {
                return Err(RequestPatchValidationError::ParamInvalid(Some(
                    "invalid background for the selected request contract".into(),
                )));
            }
        }
        normalized.push(NormalizedRequestPatchRule {
            placement: input.placement,
            target,
            operation: input.operation,
            value_json,
            description: input.description.clone(),
        });
    }

    if context
        .is_some_and(|context| context.request_contract == ApiRequestContractId::OpenrouterImages)
    {
        let selected = |target: &str| {
            normalized
                .iter()
                .find(|rule| {
                    rule.placement == RequestPatchPlacement::Body
                        && rule.target == target
                        && rule.operation == RequestPatchOperation::Set
                })
                .and_then(|rule| rule.value_json.as_deref())
        };
        if selected("/background") == Some("\"transparent\"")
            && selected("/output_format")
                .is_some_and(|format| !matches!(format, "\"png\"" | "\"webp\""))
        {
            return Err(RequestPatchValidationError::ParamInvalid(Some(
                "transparent background requires png or webp output_format".into(),
            )));
        }
    }

    for (left_index, left) in normalized.iter().enumerate() {
        for right in normalized.iter().skip(left_index + 1) {
            if left.placement == RequestPatchPlacement::Body
                && right.placement == RequestPatchPlacement::Body
                && is_body_ancestor_or_descendant(&left.target, &right.target)
            {
                return Err(RequestPatchValidationError::ParamInvalid(Some(format!(
                    "BODY targets '{}' and '{}' cannot coexist in one Variant",
                    left.target, right.target
                ))));
            }
        }
    }
    Ok(normalized)
}

fn validate_variant_shape(
    input: &RequestPatchVariantInput,
    suffix: &Option<String>,
    normalized_rules: &[NormalizedRequestPatchRule],
) -> RequestPatchValidationResult<()> {
    if (suffix.is_none() || !input.enabled) && input.expose_in_models {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "base or disabled request patch Variants cannot be exposed in models".to_string(),
        )));
    }
    if suffix.is_none() && normalized_rules.is_empty() {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "an empty base Variant is not persisted".to_string(),
        )));
    }
    if suffix.is_some() && input.model_id.is_none() && input.enabled && normalized_rules.is_empty()
    {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "an enabled Provider suffix Variant requires at least one Rule".to_string(),
        )));
    }
    if suffix.is_some() && input.model_id.is_some() && !input.enabled {
        return Ok(());
    }
    if suffix.is_some() && input.model_id.is_some() && input.enabled && normalized_rules.is_empty()
    {
        // The transaction-level validator checks the Provider suffix before write.
        return Ok(());
    }
    if normalized_rules.is_empty() {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "an enabled request patch Variant requires at least one Rule".to_string(),
        )));
    }
    Ok(())
}

pub fn normalize_variant_input(
    input: &RequestPatchVariantInput,
) -> RequestPatchValidationResult<(Option<String>, Vec<NormalizedRequestPatchRule>)> {
    BoundedPayload::try_encode(PayloadKind::RequestPatch, input).map_err(|error| {
        RequestPatchValidationError::ParamInvalid(Some(format!(
            "request patch Variant exceeds its canonical payload contract: {error}"
        )))
    })?;
    if input.provider_id <= 0 {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "request patch provider_id must be positive".to_string(),
        )));
    }
    if !input.request_contract.accepts_patch() {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "utility request contracts cannot have Request Patch variants".into(),
        )));
    }
    if input.model_id.is_some_and(|model_id| model_id <= 0) {
        return Err(RequestPatchValidationError::ParamInvalid(Some(
            "request patch model_id must be positive".to_string(),
        )));
    }
    let suffix = normalize_suffix(input.suffix.as_deref())?;
    let normalized_rules = normalize_rules_for_context(
        &input.rules,
        RequestPatchProtectionContext {
            request_contract: input.request_contract,

            multipart: false,
        },
    )?;
    validate_variant_shape(input, &suffix, &normalized_rules)?;
    Ok((suffix, normalized_rules))
}

#[cfg(test)]
mod tests;
