//! Exact, non-streaming Images to Gemini GenerateContent bridge.

use std::collections::BTreeMap;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use bytes::Bytes;
use serde_json::{Value, json};
use thiserror::Error;

use crate::images::{
    ImageReference, ImagesOperation, ImagesRequest, MultipartAttachment, NativeImageOutput,
    NativeImagesResponse,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeminiBridgeSizeMapping {
    pub aspect_ratio: String,
    pub image_size: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeminiImagesBridgeProfile {
    pub size_mappings: BTreeMap<String, GeminiBridgeSizeMapping>,
    pub output_format_mime: BTreeMap<String, String>,
    pub max_materialized_body_bytes: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GeminiImagesBridgeRequest {
    pub body: Value,
    pub expected_output_mime: Option<String>,
}

pub fn bridge_images_request_to_gemini(
    request: &ImagesRequest,
    attachments: &[MultipartAttachment],
    profile: &GeminiImagesBridgeProfile,
) -> Result<GeminiImagesBridgeRequest, GeminiImagesBridgeError> {
    if request.stream == Some(true) {
        return Err(GeminiImagesBridgeError::StreamingUnsupported);
    }
    if request.n.is_some_and(|n| n != 1) {
        return Err(GeminiImagesBridgeError::MultipleOutputsUnsupported);
    }
    if request.mask.is_some() {
        return Err(GeminiImagesBridgeError::MaskUnsupported);
    }
    if request
        .quality
        .as_deref()
        .is_some_and(|value| value != "auto")
    {
        return Err(GeminiImagesBridgeError::QualityUnsupported);
    }
    if request
        .background
        .as_deref()
        .is_some_and(|value| value != "auto")
    {
        return Err(GeminiImagesBridgeError::BackgroundUnsupported);
    }
    let expected_output_mime = request
        .output_format
        .as_ref()
        .map(|format| {
            profile
                .output_format_mime
                .get(format)
                .cloned()
                .ok_or(GeminiImagesBridgeError::OutputFormatUnsupported)
        })
        .transpose()?;
    let image_config = request
        .size
        .as_ref()
        .map(|size| {
            profile
                .size_mappings
                .get(size)
                .cloned()
                .ok_or(GeminiImagesBridgeError::SizeUnsupported)
        })
        .transpose()?;
    let mut parts = vec![json!({"text":request.prompt})];
    let mut encoded_reference_bytes = 0_usize;
    for reference in &request.images {
        let (mime_type, data) = local_inline_data(reference, attachments)?;
        encoded_reference_bytes = encoded_reference_bytes
            .checked_add(data.len())
            .ok_or(GeminiImagesBridgeError::MaterializedBodyTooLarge)?;
        if encoded_reference_bytes > profile.max_materialized_body_bytes {
            return Err(GeminiImagesBridgeError::MaterializedBodyTooLarge);
        }
        parts.push(json!({"inlineData":{"mimeType":mime_type,"data":data}}));
    }
    if request.operation == ImagesOperation::Edit && request.images.is_empty() {
        return Err(GeminiImagesBridgeError::LocalReferenceRequired);
    }
    let mut generation_config = serde_json::Map::new();
    generation_config.insert("responseModalities".into(), json!(["IMAGE"]));
    if let Some(mapping) = image_config {
        generation_config.insert(
            "imageConfig".into(),
            json!({"aspectRatio":mapping.aspect_ratio,"imageSize":mapping.image_size}),
        );
    }
    Ok(GeminiImagesBridgeRequest {
        body: json!({
            "contents":[{"role":"user","parts":parts}],
            "generationConfig":generation_config,
        }),
        expected_output_mime,
    })
}

fn local_inline_data(
    reference: &ImageReference,
    attachments: &[MultipartAttachment],
) -> Result<(String, String), GeminiImagesBridgeError> {
    match reference {
        ImageReference::MultipartPart(index) => {
            let attachment = attachments
                .get(*index)
                .ok_or(GeminiImagesBridgeError::InvalidAttachment)?;
            let mime = attachment
                .content_type
                .as_deref()
                .filter(|mime| mime.starts_with("image/"))
                .ok_or(GeminiImagesBridgeError::InvalidAttachment)?;
            Ok((mime.to_owned(), STANDARD.encode(&attachment.body)))
        }
        ImageReference::DataUrl(value) => {
            let (metadata, data) = value
                .split_once(',')
                .ok_or(GeminiImagesBridgeError::InvalidDataUrl)?;
            let mime = metadata
                .strip_prefix("data:")
                .and_then(|value| value.strip_suffix(";base64"))
                .filter(|mime| mime.starts_with("image/"))
                .ok_or(GeminiImagesBridgeError::InvalidDataUrl)?;
            STANDARD
                .decode(data)
                .map_err(|_| GeminiImagesBridgeError::InvalidDataUrl)?;
            Ok((mime.to_owned(), data.to_owned()))
        }
        ImageReference::RemoteUrl(_) | ImageReference::FileId(_) => {
            Err(GeminiImagesBridgeError::RemoteReferenceUnsupported)
        }
    }
}

pub fn project_gemini_bridge_response(
    response: &Value,
    expected_output_mime: Option<&str>,
) -> Result<Bytes, GeminiImagesBridgeError> {
    let candidates = response
        .get("candidates")
        .and_then(Value::as_array)
        .ok_or(GeminiImagesBridgeError::InvalidResponse)?;
    let mut outputs = Vec::new();
    for candidate in candidates {
        let terminal = candidate
            .get("finishReason")
            .and_then(Value::as_str)
            .is_some();
        if !terminal {
            continue;
        }
        for part in candidate
            .pointer("/content/parts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if part.get("thought").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let Some(inline) = part.get("inlineData").or_else(|| part.get("inline_data")) else {
                continue;
            };
            let mime = inline
                .get("mimeType")
                .or_else(|| inline.get("mime_type"))
                .and_then(Value::as_str)
                .filter(|mime| mime.starts_with("image/"))
                .ok_or(GeminiImagesBridgeError::UnusableResult)?;
            let data = inline
                .get("data")
                .and_then(Value::as_str)
                .ok_or(GeminiImagesBridgeError::UnusableResult)?;
            STANDARD
                .decode(data)
                .map_err(|_| GeminiImagesBridgeError::UnusableResult)?;
            if expected_output_mime.is_some_and(|expected| expected != mime) {
                return Err(GeminiImagesBridgeError::OutputFormatMismatch);
            }
            outputs.push(NativeImageOutput {
                b64_json: Some(data.to_owned()),
                url: None,
                revised_prompt: None,
            });
        }
    }
    if outputs.len() != 1 {
        return Err(GeminiImagesBridgeError::ResultCardinality);
    }
    let created = response
        .get("createTimeMillis")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    serde_json::to_vec(&NativeImagesResponse {
        created,
        data: outputs,
        usage: None,
    })
    .map(Bytes::from)
    .map_err(|_| GeminiImagesBridgeError::InvalidResponse)
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum GeminiImagesBridgeError {
    #[error("Gemini Images bridge does not support streaming")]
    StreamingUnsupported,
    #[error("Gemini Images bridge supports exactly one requested output")]
    MultipleOutputsUnsupported,
    #[error("Gemini Images bridge has no exact mask mapping")]
    MaskUnsupported,
    #[error("Gemini Images bridge has no exact quality mapping")]
    QualityUnsupported,
    #[error("Gemini Images bridge has no exact background mapping")]
    BackgroundUnsupported,
    #[error("Gemini Images bridge has no exact size mapping")]
    SizeUnsupported,
    #[error("Gemini Images bridge has no exact output format mapping")]
    OutputFormatUnsupported,
    #[error("Gemini Images bridge requires a local reference image")]
    LocalReferenceRequired,
    #[error("Gemini Images bridge does not fetch remote or stored references")]
    RemoteReferenceUnsupported,
    #[error("Gemini Images bridge attachment is invalid")]
    InvalidAttachment,
    #[error("Gemini Images bridge data URL is invalid")]
    InvalidDataUrl,
    #[error("Gemini Images bridge materialized body exceeds its limit")]
    MaterializedBodyTooLarge,
    #[error("Gemini Images bridge response is invalid")]
    InvalidResponse,
    #[error("Gemini Images bridge response image is unusable")]
    UnusableResult,
    #[error("Gemini Images bridge response count is not exactly one")]
    ResultCardinality,
    #[error("Gemini Images bridge response format differs from the requested exact format")]
    OutputFormatMismatch,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::images::ImagesRequest;

    fn profile() -> GeminiImagesBridgeProfile {
        GeminiImagesBridgeProfile {
            size_mappings: BTreeMap::from([(
                "1024x1024".into(),
                GeminiBridgeSizeMapping {
                    aspect_ratio: "1:1".into(),
                    image_size: "1K".into(),
                },
            )]),
            output_format_mime: BTreeMap::from([("png".into(), "image/png".into())]),
            max_materialized_body_bytes: 100 * 1024 * 1024,
        }
    }

    #[test]
    fn generation_maps_only_exact_nonstream_single_output_controls() {
        let request = ImagesRequest::parse_json(
            ImagesOperation::Generation,
            br#"{"model":"m","prompt":"draw","n":1,"size":"1024x1024","quality":"auto","background":"auto","output_format":"png","stream":false}"#,
        )
        .unwrap();
        let bridged = bridge_images_request_to_gemini(&request, &[], &profile()).unwrap();
        assert_eq!(
            bridged
                .body
                .pointer("/generationConfig/responseModalities/0"),
            Some(&json!("IMAGE"))
        );
        assert_eq!(
            bridged
                .body
                .pointer("/generationConfig/imageConfig/aspectRatio"),
            Some(&json!("1:1"))
        );
        for body in [
            br#"{"model":"m","prompt":"draw","n":2}"#.as_slice(),
            br#"{"model":"m","prompt":"draw","stream":true}"#.as_slice(),
            br#"{"model":"m","prompt":"draw","quality":"high"}"#.as_slice(),
            br#"{"model":"m","prompt":"draw","background":"transparent"}"#.as_slice(),
            br#"{"model":"m","prompt":"draw","size":"2048x2048"}"#.as_slice(),
        ] {
            let request = ImagesRequest::parse_json(ImagesOperation::Generation, body).unwrap();
            assert!(bridge_images_request_to_gemini(&request, &[], &profile()).is_err());
        }
    }

    #[test]
    fn edit_accepts_only_local_inline_references_and_rejects_mask_or_fetch() {
        let data = ImagesRequest::parse_json(
            ImagesOperation::Edit,
            br#"{"model":"m","prompt":"edit","images":[{"image_url":"data:image/png;base64,QUE="}]}"#,
        )
        .unwrap();
        assert!(bridge_images_request_to_gemini(&data, &[], &profile()).is_ok());
        for body in [
            br#"{"model":"m","prompt":"edit","images":[{"image_url":"https://example.test/a.png"}]}"#.as_slice(),
            br#"{"model":"m","prompt":"edit","images":[{"file_id":"file-1"}]}"#.as_slice(),
            br#"{"model":"m","prompt":"edit","images":[{"image_url":"data:image/png;base64,QUE="}],"mask":{"image_url":"data:image/png;base64,Qg=="}}"#.as_slice(),
        ] {
            let request = ImagesRequest::parse_json(ImagesOperation::Edit, body).unwrap();
            assert!(bridge_images_request_to_gemini(&request, &[], &profile()).is_err());
        }
    }

    #[test]
    fn projection_requires_exactly_one_non_thought_inline_image_and_preserves_base64() {
        let response = json!({"createTimeMillis":7,"candidates":[{"finishReason":"STOP","content":{"parts":[
            {"thought":true,"inlineData":{"mimeType":"image/png","data":"VEhPVUdIVA=="}},
            {"inlineData":{"mimeType":"image/png","data":"RklOQUw="}}
        ]}}]});
        let bytes = project_gemini_bridge_response(&response, Some("image/png")).unwrap();
        let projected: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(projected["data"][0]["b64_json"], "RklOQUw=");
        for invalid in [
            json!({"candidates":[{"finishReason":"STOP","content":{"parts":[]}}]}),
            json!({"candidates":[{"finishReason":"STOP","content":{"parts":[{"inlineData":{"mimeType":"image/png","data":"QQ=="}},{"inlineData":{"mimeType":"image/png","data":"Qg=="}}]}}]}),
            json!({"candidates":[{"finishReason":"STOP","content":{"parts":[{"inlineData":{"mimeType":"image/png","data":"***"}}]}}]}),
        ] {
            assert!(project_gemini_bridge_response(&invalid, None).is_err());
        }
    }
}
