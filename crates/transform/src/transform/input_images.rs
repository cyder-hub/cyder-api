use cyder_domain::channel::{ChannelApiIdentity, ChannelType};
use cyder_domain::enums::UpstreamProtocol;
use cyder_domain::usage::{UsageOperation, UsageProducerProfile, UsageProfileError};
use serde_json::Value;

use super::channel_usage::ChannelUsageError;

/// Counts image occurrences in an already validated final generation payload.
/// Tool arguments, business JSON, schema and metadata are never inspected.
/// This is dispatch input evidence; it does not estimate image token quantities.
pub fn materialized_channel_input_image_count(
    body: &Value,
    channel_api: &ChannelApiIdentity,
) -> Result<i64, ChannelUsageError> {
    let profile = UsageProducerProfile::for_channel_api(channel_api)?;
    if profile.operation() != UsageOperation::Generation {
        return Err(UsageProfileError::UnsupportedChannelApi {
            channel_api: *channel_api,
        }
        .into());
    }
    let deepseek = channel_api.channel_type == ChannelType::Deepseek;
    let protocol = profile.protocol();
    let items = match protocol {
        UpstreamProtocol::Openai | UpstreamProtocol::Anthropic => body.get("messages"),
        UpstreamProtocol::Responses => body.get("input"),
        UpstreamProtocol::Gemini => body.get("contents").or_else(|| {
            body.get("generateContentRequest")
                .and_then(|request| request.get("contents"))
        }),
    };
    let mut count = 0_i64;
    let mut add = || {
        count = count
            .checked_add(1)
            .ok_or(ChannelUsageError::ImageCountOverflow)?;
        Ok::<_, ChannelUsageError>(())
    };
    let is_image = |part: &Value| match protocol {
        UpstreamProtocol::Openai => {
            part["type"] == "image_url"
                || deepseek
                    && part["type"] == "file"
                    && super::media::is_valid_deepseek_inline_image_file(&part["file"])
        }
        UpstreamProtocol::Responses => part["type"] == "input_image",
        UpstreamProtocol::Anthropic => part["type"] == "image",
        UpstreamProtocol::Gemini => ["inlineData", "inline_data", "fileData", "file_data"]
            .into_iter()
            .filter_map(|key| part.get(key))
            .any(|blob| {
                blob.get("mimeType")
                    .or_else(|| blob.get("mime_type"))
                    .and_then(Value::as_str)
                    .is_some_and(|mime| mime.starts_with("image/"))
            }),
    };
    for item in items.and_then(Value::as_array).into_iter().flatten() {
        let parts = item.get("content").or_else(|| item.get("parts"));
        for part in parts.and_then(Value::as_array).into_iter().flatten() {
            if is_image(part) {
                add()?;
            }
            if deepseek && protocol == UpstreamProtocol::Anthropic && part["type"] == "tool_result"
            {
                for result_part in part
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if is_image(result_part) {
                        add()?;
                    }
                }
            }
        }
        if deepseek
            && protocol == UpstreamProtocol::Responses
            && matches!(
                item["type"].as_str(),
                Some("function_call_output" | "custom_tool_call_output")
            )
        {
            for part in item
                .get("output")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if is_image(part) {
                    add()?;
                }
            }
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::channel::ChannelApiId;
    use serde_json::json;

    #[test]
    fn deepseek_counts_final_image_occurrences_in_native_messages_and_tool_outputs_only() {
        for (api_id, body, count) in [
            (
                ChannelApiId::ChatCompletions,
                json!({"messages":[{"role":"user","content":[{"type":"image_url","image_url":{"url":"https://example.invalid/image.png"}},{"type":"file","file":{"file_data":"data:image/png;base64,aGVsbG8="}}]},{"role":"tool","content":[{"type":"image_url","image_url":{"url":"https://example.invalid/image.png"}}]}],"tools":[{"function":{"parameters":{"content":[{"type":"image_url"}]}}}]}),
                3,
            ),
            (
                ChannelApiId::Responses,
                json!({"input":[{"type":"message","content":[{"type":"input_image"}]},{"type":"function_call_output","output":[{"type":"input_image"},{"type":"input_image"}]},{"type":"custom_tool_call_output","output":[{"type":"input_image"}]},{"type":"function_call_output","output":"{\"type\":\"input_image\"}"},{"type":"function_call","arguments":{"content":[{"type":"input_image"}]}}]}),
                4,
            ),
            (
                ChannelApiId::Messages,
                json!({"messages":[{"role":"user","content":[{"type":"image"},{"type":"tool_result","content":[{"type":"image"},{"type":"image"}]}]}],"metadata":{"content":[{"type":"image"}]}}),
                3,
            ),
        ] {
            let identity = ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id,
            };
            assert_eq!(
                materialized_channel_input_image_count(&body, &identity).unwrap(),
                count
            );
            assert_eq!(
                materialized_channel_input_image_count(&json!({}), &identity).unwrap(),
                0
            );
        }
    }

    #[test]
    fn channel_image_counter_keeps_historical_wire_semantics_and_rejects_utility_identity() {
        let old = ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        };
        assert_eq!(materialized_channel_input_image_count(&json!({"messages":[{"content":[{"type":"file","file":{"file_data":"data:image/png;base64,aGVsbG8="}},{"type":"image_url"}]}]}),&old).unwrap(),1);
        let utility = ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::Embeddings,
        };
        assert!(materialized_channel_input_image_count(&json!({}), &utility).is_err());
    }
}
