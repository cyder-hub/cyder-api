use serde_json::Value;

use super::{
    ApiRequestContractId as Contract, ChannelParameterRuleId as RuleId, ChannelParameterViolation,
};

type Rule = (&'static str, RuleId, fn(&Value) -> bool);
use RuleId::{
    OllamaCloudForcedToolChoice as ForcedTool, OllamaCloudRemoteImage as RemoteImage,
    OllamaCloudStructuredOutput as Structured, OllamaCloudUnsupportedTool as Tool,
    OllamaCloudUnsupportedToolReplay as Replay,
};

const CHAT: &[Rule] = &[
    ("/response_format/type", Structured, json_schema),
    ("/tool_choice", ForcedTool, required),
    ("/tool_choice/type", ForcedTool, named_tool),
    ("/tool_choice/allowed_tools/mode", ForcedTool, required),
    (
        "/tool_choice/allowed_tools/tools/*/type",
        Tool,
        non_function,
    ),
    ("/function_call/name", ForcedTool, present),
    ("/web_search_options", Tool, present),
    ("/tools/*/type", Tool, non_function),
    ("/messages/*/tool_calls/*/type", Replay, non_function),
    ("/messages/*/content/*/image_url", RemoteImage, remote_url),
    (
        "/messages/*/content/*/image_url/url",
        RemoteImage,
        remote_url,
    ),
];

const RESPONSES: &[Rule] = &[
    ("/text/format/type", Structured, json_schema),
    ("/tool_choice", ForcedTool, required),
    ("/tool_choice/type", ForcedTool, |v| {
        v.as_str().is_some_and(|kind| kind != "allowed_tools")
    }),
    ("/tool_choice/mode", ForcedTool, required),
    ("/tool_choice/tools/*/type", Tool, non_function),
    ("/tools/*/type", Tool, non_function),
    ("/input/*/type", Replay, |v| {
        v.as_str().is_some_and(|kind| {
            !matches!(kind, "function_call" | "function_call_output")
                && (kind.ends_with("_call")
                    || kind.ends_with("_call_output")
                    || kind.starts_with("mcp_"))
        })
    }),
    ("/input/*/content/*", RemoteImage, |part| {
        part["type"] == "input_image"
            && (remote_url(&part["image_url"]) || present(&part["file_id"]))
    }),
    ("/input/*/output/*", RemoteImage, |part| {
        matches!(part["type"].as_str(), Some("image" | "input_image"))
            && (remote_url(&part["image_url"])
                || remote_url(&part["file_url"])
                || present(&part["file_id"]))
    }),
];

const MESSAGES: &[Rule] = &[
    ("/output_config/format/type", Structured, json_schema),
    ("/output_format/type", Structured, json_schema),
    ("/tool_choice/type", ForcedTool, |v| {
        matches!(v.as_str(), Some("any" | "tool"))
    }),
    ("/tools/*/type", Tool, |v| {
        v.as_str().is_some_and(|kind| kind != "custom")
    }),
    ("/tools/*/defer_loading", Tool, |v| {
        v.as_bool() == Some(true)
    }),
    ("/mcp_servers/*", Tool, present),
    ("/messages/*/content/*/type", Replay, |v| {
        v.as_str().is_some_and(|kind| {
            kind == "server_tool_use" || kind.ends_with("_tool_result") || kind.starts_with("mcp_")
        })
    }),
    ("/messages/*/content/*", RemoteImage, anthropic_remote_image),
    (
        "/messages/*/content/*/content/*",
        RemoteImage,
        anthropic_remote_image,
    ),
];

const GEMINI: &[Rule] = &[
    ("/generationConfig/responseSchema", Structured, present),
    ("/generationConfig/responseJsonSchema", Structured, present),
    (
        "/generationConfig/responseFormat/text/schema",
        Structured,
        present,
    ),
    ("/toolConfig/functionCallingConfig/mode", ForcedTool, |v| {
        v == "ANY"
    }),
    ("/tools/*", Tool, |v| {
        v.as_object()
            .is_some_and(|tool| tool.keys().any(|key| key != "functionDeclarations"))
    }),
    ("/contents/*/parts/*/executableCode", Replay, present),
    ("/contents/*/parts/*/codeExecutionResult", Replay, present),
    ("/contents/*/parts/*/fileData", RemoteImage, |v| {
        v["mimeType"]
            .as_str()
            .is_some_and(|mime| mime.starts_with("image/"))
            && present(&v["fileUri"])
    }),
];

fn json_schema(value: &Value) -> bool {
    value == "json_schema"
}
fn required(value: &Value) -> bool {
    value == "required"
}
fn present(value: &Value) -> bool {
    !value.is_null()
}
fn named_tool(value: &Value) -> bool {
    matches!(value.as_str(), Some("function" | "custom"))
}
fn non_function(value: &Value) -> bool {
    value.as_str().is_some_and(|kind| kind != "function")
}

fn remote_url(value: &Value) -> bool {
    value
        .as_str()
        .and_then(|url| url.trim_start().split_once(':'))
        .is_some_and(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
        })
}

fn anthropic_remote_image(part: &Value) -> bool {
    part["type"] == "image" && part["source"]["type"] == "url"
}

fn rules(contract: Contract) -> &'static [Rule] {
    match contract {
        Contract::ChatCompletions => CHAT,
        Contract::Responses => RESPONSES,
        Contract::AnthropicMessages => MESSAGES,
        Contract::GeminiGenerateContent => GEMINI,
        _ => &[],
    }
}

fn inspect(
    value: &Value,
    mut path: std::str::Split<'_, char>,
    rejects: fn(&Value) -> bool,
) -> bool {
    match path.next() {
        None => rejects(value),
        Some("*") => value.as_array().is_some_and(|items| {
            items
                .iter()
                .any(|item| inspect(item, path.clone(), rejects))
        }),
        Some(field) => value
            .get(field)
            .is_some_and(|child| inspect(child, path, rejects)),
    }
}

/// Check the protocol positions before conversion and again on the final
/// contract. Image references must survive conversion as images. A source
/// format with URLs cannot be downgraded to text when the target needs Base64.
pub fn validate_ollama_cloud_request(
    contract: Contract,
    body: &Value,
    inline_images_only: bool,
) -> Result<(), ChannelParameterViolation> {
    for &(target, rule_id, rejects) in rules(contract) {
        if (inline_images_only || rule_id != RemoteImage)
            && inspect(body, target[1..].split('/'), rejects)
        {
            return Err(ChannelParameterViolation { rule_id, target });
        }
    }
    Ok(())
}

/// A standalone SET can be validated wherever it supplies the field or an
/// enclosing subtree. Rules depending on untouched siblings are evaluated
/// with the full post-Patch materialization.
pub(super) fn validate_patch_value(
    contract: Contract,
    target: &str,
    value: &Value,
) -> Result<(), ChannelParameterViolation> {
    let Some(target) = target.strip_prefix('/') else {
        return Ok(());
    };
    for &(path, rule_id, rejects) in rules(contract) {
        if rule_id == RemoteImage && contract == Contract::Responses {
            continue;
        }
        let mut segments = path[1..].split('/');
        let prefix_matches = target.split('/').all(|segment| {
            segments.next().is_some_and(|expected| {
                expected == segment || (expected == "*" && segment.parse::<usize>().is_ok())
            })
        });
        if prefix_matches && inspect(value, segments, rejects) {
            return Err(ChannelParameterViolation {
                rule_id,
                target: path,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        channel::{ChannelType, validate_channel_patch_parameter},
        enums::{RequestPatchOperation, RequestPatchPlacement},
    };
    use serde_json::json;

    #[test]
    fn ollama_cloud_patch_checks_protocol_positions_and_leaves_business_json_opaque() {
        for (contract, path, value, rule) in [
            (
                Contract::ChatCompletions,
                "/response_format",
                json!({"type":"json_schema"}),
                Structured,
            ),
            (
                Contract::Responses,
                "/text/format/type",
                json!("json_schema"),
                Structured,
            ),
            (
                Contract::AnthropicMessages,
                "/tool_choice/type",
                json!("any"),
                ForcedTool,
            ),
            (
                Contract::AnthropicMessages,
                "/mcp_servers/0",
                json!({"type":"url","name":"fixture","url":"https://example.test/mcp"}),
                Tool,
            ),
            (
                Contract::Responses,
                "/tools/1/type",
                json!("web_search_preview"),
                Tool,
            ),
            (
                Contract::Responses,
                "/input/0",
                json!({"type":"custom_tool_call_output"}),
                Replay,
            ),
            (
                Contract::ChatCompletions,
                "/messages/0/content/0/image_url/url",
                json!("https://example.test/image.png"),
                RemoteImage,
            ),
        ] {
            let violation = validate_channel_patch_parameter(
                ChannelType::OllamaCloud,
                contract,
                RequestPatchPlacement::Body,
                path,
                RequestPatchOperation::Set,
                Some(&value.to_string()),
            )
            .unwrap_err();
            assert_eq!(violation.rule_id, rule, "{contract:?}/{path}");
        }
        for (path, value) in [
            ("/text/format/type", json!("json_object")),
            (
                "/tools",
                json!([{"type":"function","name":"lookup","parameters":{"type":"object","properties":{"strict":{"type":"boolean"},"previous_response_id":{"type":"string"}}}}]),
            ),
            (
                "/tools/0/parameters/properties/type",
                json!({"type":"web_search_preview"}),
            ),
            (
                "/input/0/output",
                json!({"type":"custom_tool_call_output","previous_response_id":"opaque"}),
            ),
        ] {
            validate_channel_patch_parameter(
                ChannelType::OllamaCloud,
                Contract::Responses,
                RequestPatchPlacement::Body,
                path,
                RequestPatchOperation::Set,
                Some(&value.to_string()),
            )
            .unwrap();
        }
    }
}
