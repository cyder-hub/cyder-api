//! xAI's synchronous JSON Images contract. Source URLs are passed through;
//! local multipart bytes are encoded without fetching or uploading anything.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::images::{
    ImageReference, ImagesOperation, ImagesRequest, ImagesRequestError, ImagesResponseError,
    MaterializedImagesRequest, MultipartAttachment, NativeImagesResponse,
};
use crate::transform::media::{InlineMediaKind, classify_inline_mime, parse_base64_data_url};

const ASPECT_RATIOS: &[&str] = &[
    "1:1", "16:9", "9:16", "4:3", "3:4", "3:2", "2:3", "2:1", "1:2", "19.5:9", "9:19.5", "20:9",
    "9:20", "21:9", "5:2",
];

pub fn materialize_xai_images_request(
    request: &ImagesRequest,
    upstream_model: &str,
    attachments: &[MultipartAttachment],
) -> Result<MaterializedImagesRequest, ImagesRequestError> {
    if upstream_model.trim().is_empty()
        || upstream_model.chars().any(char::is_control)
        || request.mask.is_some()
        || request.background.is_some()
        || request.output_format.is_some()
        || request.stream == Some(true)
        || request.n.is_some_and(|n| !(1..=10).contains(&n))
        || request.size.as_deref().is_some_and(|size| size != "auto")
        || request
            .quality
            .as_deref()
            .is_some_and(|quality| !matches!(quality, "low" | "medium" | "auto"))
    {
        return Err(ImagesRequestError::InvalidShape);
    }
    match request.operation {
        ImagesOperation::Generation if !request.images.is_empty() || !attachments.is_empty() => {
            return Err(ImagesRequestError::InvalidShape);
        }
        ImagesOperation::Edit if !(1..=5).contains(&request.images.len()) => {
            return Err(ImagesRequestError::InvalidShape);
        }
        _ => {}
    }

    let mut body = Map::new();
    body.insert("model".into(), Value::String(upstream_model.to_owned()));
    body.insert("prompt".into(), Value::String(request.prompt.clone()));
    if let Some(n) = request.n {
        body.insert("n".into(), Value::from(n));
    }
    if let Some(quality) = request.quality.as_ref() {
        body.insert("quality".into(), Value::String(quality.clone()));
    }
    let mut aspect_ratio = None;
    let mut resolution = None;
    let mut response_format = None;
    for (name, value) in request.extensions.iter() {
        // Multipart text fields are strings; JSON fields must also be strings.
        let Some(value) = value.as_str() else {
            return Err(ImagesRequestError::InvalidExtension);
        };
        match name {
            "aspect_ratio" if value == "auto" || ASPECT_RATIOS.contains(&value) => {
                aspect_ratio = Some(value);
            }
            "resolution" if matches!(value, "1k" | "2k") => resolution = Some(value),
            "response_format" if matches!(value, "url" | "b64_json") => {
                response_format = Some(value);
            }
            _ => return Err(ImagesRequestError::InvalidExtension),
        }
    }
    if request.operation == ImagesOperation::Edit
        && request.images.len() == 1
        && aspect_ratio.is_some_and(|value| value != "auto")
    {
        return Err(ImagesRequestError::InvalidExtension);
    }
    for (name, value) in [
        ("aspect_ratio", aspect_ratio),
        ("resolution", resolution),
        ("response_format", response_format),
    ] {
        if let Some(value) = value.filter(|value| *value != "auto") {
            body.insert(name.into(), Value::String(value.to_owned()));
        }
    }

    let mut referenced = Vec::new();
    let images = request
        .images
        .iter()
        .map(|reference| {
            let url = match reference {
                ImageReference::RemoteUrl(url)
                    if crate::transform::media::is_valid_http_url(url) =>
                {
                    url.clone()
                }
                ImageReference::DataUrl(url) if valid_image_data_url(url) => url.clone(),
                ImageReference::MultipartPart(index) => {
                    let part = attachments
                        .get(*index)
                        .ok_or(ImagesRequestError::InvalidReference)?;
                    let mime = part
                        .content_type
                        .as_deref()
                        .filter(|mime| classify_inline_mime(mime) == Some(InlineMediaKind::Image))
                        .ok_or(ImagesRequestError::InvalidReference)?;
                    if part.body.is_empty() {
                        return Err(ImagesRequestError::InvalidReference);
                    }
                    if detected_image_mime(&part.body)
                        .is_none_or(|actual| !mime_matches(mime, actual))
                    {
                        return Err(ImagesRequestError::InvalidReference);
                    }
                    referenced.push(*index);
                    format!("data:{mime};base64,{}", STANDARD.encode(&part.body))
                }
                _ => return Err(ImagesRequestError::InvalidReference),
            };
            Ok(serde_json::json!({"url": url}))
        })
        .collect::<Result<Vec<_>, ImagesRequestError>>()?;
    referenced.sort_unstable();
    referenced.dedup();
    if referenced.len() != attachments.len()
        || referenced
            .iter()
            .enumerate()
            .any(|(expected, actual)| expected != *actual)
    {
        return Err(ImagesRequestError::InvalidReference);
    }
    if request.operation == ImagesOperation::Edit {
        if images.len() == 1 {
            body.insert("image".into(), images.into_iter().next().unwrap());
        } else {
            body.insert("images".into(), Value::Array(images));
        }
    }
    serde_json::to_vec(&Value::Object(body))
        .map(Bytes::from)
        .map(|body| MaterializedImagesRequest {
            content_type: "application/json".into(),
            body,
        })
        .map_err(|_| ImagesRequestError::InvalidShape)
}

pub(crate) fn valid_image_data_url(url: &str) -> bool {
    parse_base64_data_url(url).is_some_and(|data| {
        !data.has_parameters
            && classify_inline_mime(data.mime_type) == Some(InlineMediaKind::Image)
            && STANDARD.decode(data.data).is_ok_and(|bytes| {
                detected_image_mime(&bytes)
                    .is_some_and(|actual| mime_matches(data.mime_type, actual))
            })
    })
}

pub(crate) fn detected_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

pub(crate) fn mime_matches(declared: &str, actual: &str) -> bool {
    declared == actual || declared == "image/jpg" && actual == "image/jpeg"
}

/// Accept only complete, usable terminal images. An absent MIME stays absent;
/// the gateway never invents a pixel size or a response content type.
pub fn parse_xai_images_response(body: &[u8]) -> Result<NativeImagesResponse, ImagesResponseError> {
    #[derive(Deserialize)]
    struct XaiImagesResponse {
        #[serde(default)]
        created: Option<i64>,
        data: Vec<crate::images::NativeImageOutput>,
        #[serde(default)]
        usage: Option<Value>,
    }
    let native: XaiImagesResponse =
        serde_json::from_slice(body).map_err(|_| ImagesResponseError::InvalidJson)?;
    let response = NativeImagesResponse {
        created: native.created.unwrap_or(0),
        data: native.data,
        usage: native.usage,
    }
    .validate()?;
    let raw: Value = serde_json::from_slice(body).map_err(|_| ImagesResponseError::InvalidJson)?;
    let items = raw["data"]
        .as_array()
        .ok_or(ImagesResponseError::InvalidTerminalResponse)?;
    if response.data.len() > 10
        || response.data.iter().zip(items).any(|(image, item)| {
            if let Some(url) = image.url.as_deref() {
                return !crate::transform::media::is_valid_http_url(url);
            }
            !image.b64_json.as_deref().is_some_and(|encoded| {
                STANDARD.decode(encoded).is_ok_and(|bytes| {
                    detected_image_mime(&bytes).is_some_and(|actual| {
                        item.get("media_type")
                            .filter(|value| !value.is_null())
                            .or_else(|| item.get("mime_type"))
                            .filter(|value| !value.is_null())
                            .is_none_or(|declared| {
                                declared
                                    .as_str()
                                    .is_some_and(|value| mime_matches(value, actual))
                            })
                    })
                })
            })
        })
    {
        return Err(ImagesResponseError::InvalidTerminalResponse);
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(operation: ImagesOperation, value: Value) -> ImagesRequest {
        ImagesRequest::parse_json(operation, &serde_json::to_vec(&value).unwrap()).unwrap()
    }

    #[test]
    fn r105_r109_xai_image_fixture_materializes_and_counts_actual_output() {
        let fixture: Value = serde_json::from_slice(include_bytes!(
            "transform/testdata/r105_r109/xai-image-edit-request.json"
        ))
        .unwrap();
        let request = ImagesRequest::parse_json(
            ImagesOperation::Edit,
            &serde_json::to_vec(&fixture["source"]).unwrap(),
        )
        .unwrap();
        let wire = materialize_xai_images_request(&request, &request.model, &[]).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&wire.body).unwrap(),
            fixture["materialized"]
        );
        let fixture: Value = serde_json::from_slice(include_bytes!(
            "transform/testdata/r105_r109/xai-images-response.json"
        ))
        .unwrap();
        let response =
            parse_xai_images_response(&serde_json::to_vec(&fixture["response"]).unwrap()).unwrap();
        assert_eq!(
            response.data.len(),
            fixture["expected"]["actual_final_images"].as_u64().unwrap() as usize
        );
    }

    #[test]
    fn r105_r109_xai_image_request_boundaries_and_conflicting_fields() {
        for n in [1, 10] {
            let input = request(
                ImagesOperation::Generation,
                serde_json::json!({"model":"m","prompt":"draw","n":n}),
            );
            assert!(materialize_xai_images_request(&input, "upstream", &[]).is_ok());
        }
        for n in [0, 11] {
            let raw = serde_json::json!({"model":"m","prompt":"draw","n":n});
            match ImagesRequest::parse_json(
                ImagesOperation::Generation,
                &serde_json::to_vec(&raw).unwrap(),
            ) {
                Ok(input) => {
                    assert!(materialize_xai_images_request(&input, "upstream", &[]).is_err())
                }
                Err(_) => assert_eq!(n, 0),
            }
        }
        for count in [1, 2, 5] {
            let input = request(
                ImagesOperation::Edit,
                serde_json::json!({"model":"m","prompt":"edit","images":vec!["https://example.invalid/a.png"; count]}),
            );
            let wire = materialize_xai_images_request(&input, "upstream", &[]).unwrap();
            let wire: Value = serde_json::from_slice(&wire.body).unwrap();
            assert_eq!(
                wire[if count == 1 { "image" } else { "images" }].is_object(),
                count == 1
            );
        }
        let six = request(
            ImagesOperation::Edit,
            serde_json::json!({"model":"m","prompt":"edit","images":vec!["https://example.invalid/a.png"; 6]}),
        );
        assert!(materialize_xai_images_request(&six, "upstream", &[]).is_err());
        assert_eq!(
            ImagesRequest::parse_json(
                ImagesOperation::Edit,
                br#"{"model":"m","prompt":"edit","image":"https://example.invalid/a.png","images":["https://example.invalid/b.png"]}"#,
            ),
            Err(ImagesRequestError::ConflictingImageFields)
        );
    }

    #[test]
    fn r105_r109_xai_image_response_requires_every_result_to_be_usable() {
        for body in [
            br#"{"created":1,"data":[]}"#.as_slice(),
            br#"{"created":1,"data":[{"url":"https://example.invalid/a.png"},{}]}"#,
            br#"{"created":1,"data":[{"url":"file:///private.png"}]}"#,
            br#"{"created":1,"data":[{"b64_json":"AA=="}]}"#,
        ] {
            assert!(parse_xai_images_response(body).is_err());
        }
    }

    #[test]
    fn xai_image_response_accepts_native_envelope_and_nullable_mime() {
        let response = parse_xai_images_response(
            br#"{"data":[{"url":"https://example.invalid/image.png"}],"usage":{"input_tokens":3}}"#,
        )
        .unwrap();
        assert_eq!(response.created, 0);
        assert_eq!(
            response.data[0].url.as_deref(),
            Some("https://example.invalid/image.png")
        );
        assert_eq!(response.usage.unwrap()["input_tokens"], 3);

        let body = serde_json::json!({
            "data":[{"b64_json":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=","mime_type":null}]
        });
        assert!(parse_xai_images_response(&serde_json::to_vec(&body).unwrap()).is_ok());
        let wrong = serde_json::json!({
            "data":[{"b64_json":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=","mime_type":"image/jpeg"}]
        });
        assert_eq!(
            parse_xai_images_response(&serde_json::to_vec(&wrong).unwrap()),
            Err(ImagesResponseError::InvalidTerminalResponse)
        );
    }
}
