use serde_json::Value;

use crate::SseEvent;
use crate::transform::response::{
    materialized_response_output_image_count,
    materialized_responses_stream_terminal_output_image_count,
};
use crate::wire_usage::WireUsageError;
use cyder_domain::enums::UpstreamProtocol;

/// Observes output-image occurrences from source-wire frames independently of
/// provider Usage parsing and downstream projection state.
pub(super) struct OutputImageStreamReducer {
    upstream_protocol: UpstreamProtocol,
    count: usize,
    observable: bool,
    overflowed: bool,
}

impl OutputImageStreamReducer {
    pub(super) const fn new(upstream_protocol: UpstreamProtocol) -> Self {
        Self {
            upstream_protocol,
            count: 0,
            observable: true,
            overflowed: false,
        }
    }

    pub(super) fn observe_event(&mut self, event: &SseEvent) {
        if event.data.is_empty()
            || (self.upstream_protocol == UpstreamProtocol::Openai && event.data == "[DONE]")
            || !event_may_contain_output_image(self.upstream_protocol, &event.data)
        {
            return;
        }

        match self.upstream_protocol {
            UpstreamProtocol::Openai => self.observe_openai_chunk(&event.data),
            UpstreamProtocol::Responses => self.observe_responses_event(&event.data),
            UpstreamProtocol::Anthropic => {}
            UpstreamProtocol::Gemini => self.observe_gemini_chunk(&event.data),
        }
    }

    pub(super) fn quantity(&self) -> Result<Option<i64>, WireUsageError> {
        if !self.observable {
            return Ok(None);
        }
        if self.overflowed {
            return Err(WireUsageError::ArithmeticOverflow);
        }
        i64::try_from(self.count)
            .map(Some)
            .map_err(|_| WireUsageError::ArithmeticOverflow)
    }

    fn observe_openai_chunk(&mut self, data: &str) {
        let Ok(value) = serde_json::from_str::<Value>(data) else {
            self.observable = false;
            return;
        };
        if value.get("error").is_some() {
            return;
        }
        let Some(choices) = value.get("choices").and_then(Value::as_array) else {
            self.observable = false;
            return;
        };

        let mut count = 0_usize;
        for choice in choices {
            let Some(delta) = choice.get("delta").and_then(Value::as_object) else {
                self.observable = false;
                return;
            };
            if let Some(images) = delta.get("images") {
                let Some(images) = images.as_array() else {
                    self.observable = false;
                    return;
                };
                for image in images {
                    let valid_url = image
                        .get("image_url")
                        .and_then(|image| image.get("url"))
                        .and_then(Value::as_str)
                        .is_some_and(|url| !url.is_empty());
                    if !valid_url {
                        self.observable = false;
                        return;
                    }
                    count = match count.checked_add(1) {
                        Some(count) => count,
                        None => {
                            self.overflowed = true;
                            return;
                        }
                    };
                }
            }
            let Some(content) = delta.get("content") else {
                continue;
            };
            let Some(parts) = content.as_array() else {
                if content.is_string() || content.is_null() {
                    continue;
                }
                self.observable = false;
                return;
            };
            for part in parts {
                if part.get("type").and_then(Value::as_str) == Some("image_url") {
                    let valid_url = part
                        .get("image_url")
                        .and_then(|image| image.get("url"))
                        .and_then(Value::as_str)
                        .is_some_and(|url| !url.is_empty());
                    if !valid_url {
                        self.observable = false;
                        return;
                    }
                    count = match count.checked_add(1) {
                        Some(count) => count,
                        None => {
                            self.overflowed = true;
                            return;
                        }
                    };
                }
            }
        }
        self.add(count);
    }

    fn observe_responses_event(&mut self, data: &str) {
        if let Some(count) = materialized_responses_stream_terminal_output_image_count(data) {
            self.replace(count);
            return;
        }

        let Ok(value) = serde_json::from_str::<Value>(data) else {
            self.observable = false;
            return;
        };
        if value.get("type").and_then(Value::as_str) != Some("response.blob") {
            return;
        }
        let Some(blob) = value.get("data") else {
            self.observable = false;
            return;
        };
        if materialized_blob_is_image(blob) {
            self.add(1);
        }
    }

    fn observe_gemini_chunk(&mut self, data: &str) {
        let Ok(value) = serde_json::from_str::<Value>(data) else {
            self.observable = false;
            return;
        };
        if value.get("error").is_some() || value.get("candidates").is_none() {
            return;
        }
        match materialized_response_output_image_count(&value, UpstreamProtocol::Gemini) {
            Some(count) => self.add_i64(count),
            None => self.observable = false,
        }
    }

    fn replace(&mut self, count: i64) {
        match usize::try_from(count) {
            Ok(count) => {
                self.count = count;
                self.observable = true;
                self.overflowed = false;
            }
            Err(_) => self.overflowed = true,
        }
    }

    fn add_i64(&mut self, count: i64) {
        match usize::try_from(count) {
            Ok(count) => self.add(count),
            Err(_) => self.overflowed = true,
        }
    }

    fn add(&mut self, count: usize) {
        if self.overflowed {
            return;
        }
        match self.count.checked_add(count) {
            Some(total) => self.count = total,
            None => self.overflowed = true,
        }
    }
}

fn event_may_contain_output_image(protocol: UpstreamProtocol, data: &str) -> bool {
    match protocol {
        UpstreamProtocol::Openai => data.contains("\"image_url\""),
        UpstreamProtocol::Responses => {
            data.contains("\"response.blob\"")
                || data.contains("\"response.completed\"")
                || data.contains("\"response.incomplete\"")
                || data.contains("\"response.failed\"")
        }
        UpstreamProtocol::Anthropic => false,
        UpstreamProtocol::Gemini => [
            "\"inlineData\"",
            "\"inline_data\"",
            "\"fileData\"",
            "\"file_data\"",
        ]
        .into_iter()
        .any(|key| data.contains(key)),
    }
}

fn materialized_blob_is_image(data: &Value) -> bool {
    let kind = data.get("type").and_then(Value::as_str);
    if matches!(kind, Some("image" | "input_image" | "image_delta")) {
        return ["url", "image_url", "file_url", "file_id", "data"]
            .into_iter()
            .filter_map(|field| data.get(field))
            .any(|value| value.as_str().is_some_and(|value| !value.is_empty()));
    }
    let image_mime = data
        .get("mime_type")
        .or_else(|| data.get("mimeType"))
        .and_then(Value::as_str)
        .is_some_and(|mime_type| mime_type.starts_with("image/"));
    image_mime
        && data
            .get("data")
            .and_then(Value::as_str)
            .is_some_and(|data| !data.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_image_prefilter_skips_text_and_accepts_every_supported_image_shape() {
        assert!(!event_may_contain_output_image(
            UpstreamProtocol::Openai,
            r#"{"choices":[{"delta":{"content":"text"}}]}"#,
        ));
        assert!(event_may_contain_output_image(
            UpstreamProtocol::Openai,
            r#"{"choices":[{"delta":{"content":[{"type":"image_url"}]}}]}"#,
        ));
        assert!(event_may_contain_output_image(
            UpstreamProtocol::Responses,
            r#"{"type":"response.blob","data":{"type":"image"}}"#,
        ));
        assert!(event_may_contain_output_image(
            UpstreamProtocol::Responses,
            r#"{"type":"response.completed","response":{"output":[]}}"#,
        ));
        assert!(event_may_contain_output_image(
            UpstreamProtocol::Gemini,
            r#"{"candidates":[{"content":{"parts":[{"file_data":{}}]}}]}"#,
        ));
        assert!(!event_may_contain_output_image(
            UpstreamProtocol::Anthropic,
            r#"{"type":"content_block_delta"}"#,
        ));
    }
}
