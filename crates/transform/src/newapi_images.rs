//! New API's public OpenAI Images JSON/multipart relay surface.
//! The gateway preserves only bounded fields on that same request contract.
use cyder_domain::usage::observation::UsageProducerProfile;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::collections::BTreeMap;

use bytes::Bytes;
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};

use crate::images::{
    ImageReference, ImagesOperation, ImagesRequest, ImagesRequestError, ImagesResponseError,
    MaterializedImagesRequest, MultipartAttachment, NativeImagesResponse,
    materialize_openai_images_request,
};

const MAX_IMAGES: u32 = 128;

pub fn materialize_newapi_images_request(
    request: &ImagesRequest,
    upstream_model: &str,
    attachments: &[MultipartAttachment],
) -> Result<MaterializedImagesRequest, ImagesRequestError> {
    if upstream_model.trim().is_empty()
        || upstream_model.chars().any(char::is_control)
        || request.n.is_some_and(|n| !(1..=MAX_IMAGES).contains(&n))
        || request
            .images
            .iter()
            .chain(request.mask.iter())
            .any(|reference| matches!(reference, ImageReference::FileId(_)))
    {
        return Err(ImagesRequestError::InvalidShape);
    }
    if attachments.iter().any(|part| {
        part.content_type.as_deref().is_none_or(|mime| {
            crate::transform::media::classify_inline_mime(mime)
                != Some(crate::transform::media::InlineMediaKind::Image)
                || crate::xai_images::detected_image_mime(&part.body)
                    .is_none_or(|actual| !crate::xai_images::mime_matches(mime, actual))
        })
    }) {
        return Err(ImagesRequestError::InvalidReference);
    }
    let extensions = validated_extensions(request)?;
    if attachments.is_empty() {
        let mut body = Map::new();
        body.insert("model".into(), Value::String(upstream_model.to_owned()));
        body.insert("prompt".into(), Value::String(request.prompt.clone()));
        if request.operation == ImagesOperation::Edit {
            let images = request
                .images
                .iter()
                .map(reference_json)
                .collect::<Result<Vec<_>, _>>()?;
            body.insert("image".into(), Value::Array(images));
            if let Some(mask) = request.mask.as_ref() {
                body.insert("mask".into(), reference_json(mask)?);
            }
        }
        for (name, value) in [
            ("n", request.n.map(Value::from)),
            ("size", request.size.clone().map(Value::String)),
            ("quality", request.quality.clone().map(Value::String)),
            (
                "output_format",
                request.output_format.clone().map(Value::String),
            ),
            ("background", request.background.clone().map(Value::String)),
            ("stream", request.stream.map(Value::Bool)),
        ] {
            if let Some(value) = value {
                body.insert(name.into(), value);
            }
        }
        body.extend(extensions);
        return serde_json::to_vec(&Value::Object(body))
            .map(Bytes::from)
            .map(|body| MaterializedImagesRequest {
                content_type: "application/json".into(),
                body,
            })
            .map_err(|_| ImagesRequestError::InvalidShape);
    }
    // The common multipart builder keeps local bytes as bytes and preserves
    // their order. Insert channel fields before its final boundary, with each
    // value represented by its original scalar JSON spelling.
    let mut materialized = materialize_openai_images_request(request, upstream_model, attachments)?;
    let boundary = materialized
        .content_type
        .strip_prefix("multipart/form-data; boundary=")
        .ok_or(ImagesRequestError::InvalidShape)?;
    let trailer = format!("--{boundary}--\r\n");
    if !materialized.body.ends_with(trailer.as_bytes()) {
        return Err(ImagesRequestError::InvalidShape);
    }
    let mut body = materialized.body[..materialized.body.len() - trailer.len()].to_vec();
    for (name, value) in extensions {
        let text = match value {
            Value::String(value) => value,
            other => {
                serde_json::to_string(&other).map_err(|_| ImagesRequestError::InvalidExtension)?
            }
        };
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{text}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(trailer.as_bytes());
    materialized.body = Bytes::from(body);
    Ok(materialized)
}

fn reference_json(reference: &ImageReference) -> Result<Value, ImagesRequestError> {
    match reference {
        ImageReference::RemoteUrl(value) if crate::transform::media::is_valid_http_url(value) => {
            Ok(Value::String(value.clone()))
        }
        ImageReference::DataUrl(value) if crate::xai_images::valid_image_data_url(value) => {
            Ok(Value::String(value.clone()))
        }
        _ => Err(ImagesRequestError::InvalidReference),
    }
}

fn validated_extensions(request: &ImagesRequest) -> Result<Map<String, Value>, ImagesRequestError> {
    let mut result = Map::new();
    let multipart = request.extensions.is_multipart_text();
    for (name, raw) in request.extensions.iter() {
        let value = if multipart {
            let text = raw.as_str().ok_or(ImagesRequestError::InvalidExtension)?;
            match name {
                "watermark" | "watermark_enabled" | "prompt_extend" => {
                    serde_json::from_str::<bool>(text)
                        .map(Value::Bool)
                        .map_err(|_| ImagesRequestError::InvalidExtension)?
                }
                "partial_images" | "output_compression" | "seed" => {
                    serde_json::from_str::<u64>(text)
                        .map(Value::from)
                        .map_err(|_| ImagesRequestError::InvalidExtension)?
                }
                "extra_fields" => serde_json::from_str::<Value>(text)
                    .map_err(|_| ImagesRequestError::InvalidExtension)?,
                _ => Value::String(text.to_owned()),
            }
        } else {
            raw.clone()
        };
        let valid = match name {
            "response_format" => matches!(value.as_str(), Some("url" | "b64_json")),
            "style" | "user" | "moderation" | "input_fidelity" | "user_id" => {
                value.as_str().is_some_and(bounded_text)
            }
            "watermark" | "watermark_enabled" | "prompt_extend" => value.is_boolean(),
            "partial_images" => value.as_u64().is_some_and(|n| n <= MAX_IMAGES.into()),
            "output_compression" => value.as_u64().is_some_and(|n| n <= 100),
            "seed" => value.as_u64().is_some(),
            "extra_fields" => value.as_object().is_some_and(|fields| {
                fields.len() <= 16 && fields.keys().all(|key| bounded_text(key))
            }),
            _ => false,
        };
        if !valid {
            return Err(ImagesRequestError::InvalidExtension);
        }
        result.insert(name.to_owned(), value);
    }
    Ok(result)
}

fn bounded_text(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= crate::images::MAX_IMAGES_TEXT_FIELD_BYTES
        && !value.chars().any(char::is_control)
}

pub fn validate_materialized_newapi_images_request(
    body: &Value,
    operation: ImagesOperation,
) -> Result<(), ImagesRequestError> {
    let bytes = serde_json::to_vec(body).map_err(|_| ImagesRequestError::InvalidShape)?;
    let request = ImagesRequest::parse_json(operation, &bytes)?;
    materialize_newapi_images_request(&request, &request.model, &[]).map(|_| ())
}

pub fn parse_newapi_images_response(
    body: &[u8],
) -> Result<NativeImagesResponse, ImagesResponseError> {
    let mut raw: Value =
        serde_json::from_slice(body).map_err(|_| ImagesResponseError::InvalidJson)?;
    if let Some(items) = raw.get_mut("data").and_then(Value::as_array_mut) {
        for item in items {
            if let Some(fields) = item.as_object_mut() {
                for carrier in ["url", "b64_json"] {
                    if fields.get(carrier).and_then(Value::as_str) == Some("") {
                        fields.remove(carrier);
                    }
                }
            }
        }
    }
    let response: NativeImagesResponse =
        serde_json::from_value(raw.clone()).map_err(|_| ImagesResponseError::InvalidJson)?;
    let response = response.validate()?;
    let items = raw["data"]
        .as_array()
        .ok_or(ImagesResponseError::InvalidTerminalResponse)?;
    if response.data.len() > MAX_IMAGES as usize
        || response.data.iter().zip(items).any(|(image, item)| {
            if let Some(url) = image.url.as_deref() {
                return !crate::transform::media::is_valid_http_url(url);
            }
            !image.b64_json.as_deref().is_some_and(|encoded| {
                STANDARD.decode(encoded).is_ok_and(|bytes| {
                    crate::xai_images::detected_image_mime(&bytes).is_some_and(|actual| {
                        item.get("media_type")
                            .or_else(|| item.get("mime_type"))
                            .is_none_or(|declared| {
                                declared.as_str().is_some_and(|declared| {
                                    crate::xai_images::mime_matches(declared, actual)
                                })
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

pub fn project_newapi_terminal_sse(
    response: &NativeImagesResponse,
    operation: ImagesOperation,
) -> Result<Bytes, ImagesResponseError> {
    let event = match operation {
        ImagesOperation::Generation => "image_generation.completed",
        ImagesOperation::Edit => "image_edit.completed",
    };
    let body = serde_json::to_string(&serde_json::json!({
        "type":event,
        "created":response.created,
        "data":response.data,
    }))
    .map_err(|_| ImagesResponseError::InvalidTerminalResponse)?;
    Ok(Bytes::from(format!(
        "event: {event}\ndata: {body}\n\ndata: [DONE]\n\n"
    )))
}

pub fn validate_newapi_chat_images(value: &Value) -> Result<usize, ImagesResponseError> {
    let images = crate::openrouter_images::chat_native_images(value)
        .map_err(|_| ImagesResponseError::InvalidTerminalResponse)?;
    for image in &images {
        match image {
            crate::openrouter_images::ChatNativeImage::Inline { mime_type, data } => {
                let bytes = STANDARD
                    .decode(data)
                    .map_err(|_| ImagesResponseError::InvalidTerminalResponse)?;
                let actual = crate::xai_images::detected_image_mime(&bytes)
                    .ok_or(ImagesResponseError::InvalidTerminalResponse)?;
                if !crate::xai_images::mime_matches(mime_type, actual) {
                    return Err(ImagesResponseError::InvalidTerminalResponse);
                }
            }
            crate::openrouter_images::ChatNativeImage::Remote { url } => {
                if !crate::transform::media::is_valid_http_url(url) {
                    return Err(ImagesResponseError::InvalidTerminalResponse);
                }
            }
        }
    }
    Ok(images.len())
}

#[derive(Default)]
pub struct NewApiImagesStreamReducer {
    operation: Option<ImagesOperation>,
    final_images: BTreeMap<String, crate::images::NativeImageOutput>,
    preview_count: u64,
    terminal: bool,
    failed: bool,
    terminal_digest: Option<[u8; 32]>,
}

impl NewApiImagesStreamReducer {
    pub fn observe_event(&mut self, body: &[u8]) -> Result<(), ImagesResponseError> {
        if self.terminal {
            let digest: [u8; 32] = Sha256::digest(body).into();
            return if self.terminal_digest == Some(digest) {
                Ok(())
            } else {
                Err(ImagesResponseError::InvalidStreamEvent)
            };
        }
        let value: Value =
            serde_json::from_slice(body).map_err(|_| ImagesResponseError::InvalidJson)?;
        if value.get("error").is_some()
            || value.get("type").and_then(Value::as_str) == Some("error")
        {
            self.terminal = true;
            self.failed = true;
            self.terminal_digest = Some(Sha256::digest(body).into());
            return Ok(());
        }
        if value.get("type").is_none() && value.get("usage").is_some() {
            return if value.as_object().is_some_and(|fields| fields.len() == 1)
                && value.get("usage").is_some_and(Value::is_object)
            {
                Ok(())
            } else {
                Err(ImagesResponseError::InvalidStreamEvent)
            };
        }
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .ok_or(ImagesResponseError::InvalidStreamEvent)?;
        let (prefix, stage) = kind
            .split_once('.')
            .ok_or(ImagesResponseError::InvalidStreamEvent)?;
        let operation = match prefix {
            "image_generation" => ImagesOperation::Generation,
            "image_edit" => ImagesOperation::Edit,
            _ => return Err(ImagesResponseError::InvalidStreamEvent),
        };
        if self
            .operation
            .replace(operation)
            .is_some_and(|old| old != operation)
        {
            return Err(ImagesResponseError::InvalidStreamEvent);
        }
        match stage {
            "partial_image" | "preview" => {
                self.preview_count = self
                    .preview_count
                    .checked_add(1)
                    .ok_or(ImagesResponseError::Overflow)?;
            }
            "final_image" | "completed" => {
                let images = match value.get("data") {
                    Some(Value::Array(data)) => data.clone(),
                    Some(_) => return Err(ImagesResponseError::InvalidStreamEvent),
                    None if value.get("url").is_some() || value.get("b64_json").is_some() => {
                        vec![value.clone()]
                    }
                    None => Vec::new(),
                };
                if stage == "final_image" && images.is_empty() {
                    return Err(ImagesResponseError::InvalidStreamEvent);
                }
                for (index, image) in images.into_iter().enumerate() {
                    let encoded =
                        serde_json::to_vec(&serde_json::json!({"created":0,"data":[image]}))
                            .map_err(|_| ImagesResponseError::InvalidStreamEvent)?;
                    let parsed = parse_newapi_images_response(&encoded)?;
                    let image = parsed.data.into_iter().next().unwrap();
                    let payload = image.url.as_deref().or(image.b64_json.as_deref()).unwrap();
                    let digest = Sha256::digest(payload.as_bytes());
                    let key = value
                        .get("output_index")
                        .and_then(Value::as_u64)
                        .map(|index| format!("output:{index}"))
                        .unwrap_or_else(|| format!("result:{index}:{digest:x}"));
                    if let Some(previous) = self.final_images.insert(key, image.clone()) {
                        if previous != image {
                            return Err(ImagesResponseError::InvalidStreamEvent);
                        }
                    }
                    if self.final_images.len() > MAX_IMAGES as usize {
                        return Err(ImagesResponseError::InvalidStreamEvent);
                    }
                }
            }
            "done" => {
                if self.final_images.is_empty() {
                    return Err(ImagesResponseError::InvalidStreamEvent);
                }
                self.terminal = true;
                self.terminal_digest = Some(Sha256::digest(body).into());
            }
            "failed" => {
                self.terminal = true;
                self.failed = true;
                self.terminal_digest = Some(Sha256::digest(body).into());
            }
            _ => return Err(ImagesResponseError::InvalidStreamEvent),
        }
        Ok(())
    }

    pub fn observe_done_sentinel(&mut self) -> Result<(), ImagesResponseError> {
        if self.failed || self.final_images.is_empty() {
            return Err(ImagesResponseError::InvalidStreamEvent);
        }
        self.terminal = true;
        Ok(())
    }

    pub fn valid_terminal(&self) -> bool {
        self.terminal && !self.failed && !self.final_images.is_empty()
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    pub fn final_count(&self) -> usize {
        self.final_images.len()
    }

    pub fn preview_count(&self) -> u64 {
        self.preview_count
    }

    pub fn usage_observation(
        &self,
        identity: cyder_domain::usage::observation::UsageComponentIdentity,
        image_spec: Option<&cyder_domain::usage::observation::ImageSpec>,
    ) -> Result<cyder_domain::usage::observation::UsageComponentObservation, ImagesResponseError>
    {
        use cyder_domain::usage::observation::{
            IMAGE_OUTPUT_FINAL, ImageResultClass, ImageResultIdentity, ImageResultSource,
            UsageAccountingRole, UsageComponentObservation, UsageObservationSemantics,
            UsageQuantitySource,
        };
        if !self.terminal || self.final_images.is_empty() {
            return Err(ImagesResponseError::InvalidStreamEvent);
        }
        let mut usage =
            UsageComponentObservation::new(identity, UsageProducerProfile::OpenAiImages)
                .map_err(|_| ImagesResponseError::InvalidUsage)?;
        usage
            .observe_quantity(
                IMAGE_OUTPUT_FINAL,
                self.final_images.len() as u64,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .map_err(|_| ImagesResponseError::InvalidUsage)?;
        for key in self.final_images.keys() {
            usage
                .observe_image_result(
                    ImageResultIdentity::new("newapi.images.stream", key.clone())
                        .map_err(|_| ImagesResponseError::InvalidUsage)?,
                    ImageResultClass::Final,
                    ImageResultSource::ProviderResponse,
                    image_spec.cloned(),
                    true,
                    false,
                )
                .map_err(|_| ImagesResponseError::InvalidUsage)?;
        }
        usage.observe_terminal();
        Ok(usage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=";

    #[test]
    fn newapi_chat_native_image_validation_counts_only_usable_carriers() {
        let response = serde_json::json!({"choices":[{"message":{"images":[
            {"type":"image_url","image_url":{"url":format!("data:image/png;base64,{PNG}")}},
            {"type":"image_url","image_url":{"url":"https://example.invalid/image.png"}}
        ]}}]});
        assert_eq!(super::validate_newapi_chat_images(&response).unwrap(), 2);
        let invalid = serde_json::json!({"choices":[{"message":{"images":[
            {"type":"image_url","image_url":{"url":"data:image/png;base64,QUE="}}
        ]}}]});
        assert!(super::validate_newapi_chat_images(&invalid).is_err());
    }

    #[test]
    fn newapi_json_image_extension_keeps_false_and_zero() {
        let request = ImagesRequest::parse_json(ImagesOperation::Generation, br#"{"model":"m","prompt":"p","n":128,"stream":false,"partial_images":0,"watermark":false,"output_compression":0,"response_format":"url"}"#).unwrap();
        let wire = materialize_newapi_images_request(&request, "native", &[]).unwrap();
        let wire: Value = serde_json::from_slice(&wire.body).unwrap();
        assert_eq!(wire["model"], "native");
        for name in ["stream", "watermark"] {
            assert_eq!(wire[name], false);
        }
        for name in ["partial_images", "output_compression"] {
            assert_eq!(wire[name], 0);
        }
        assert_eq!(wire["n"], 128);
    }

    #[test]
    fn newapi_images_request_bounds_and_mask() {
        let request = ImagesRequest::parse_json(ImagesOperation::Edit,
            format!(r#"{{"model":"m","prompt":"edit","image":["https://example.invalid/a.png","data:image/png;base64,{PNG}"],"mask":"https://example.invalid/m.png","n":128,"extra_fields":{{"seed":0}},"stream":false}}"#).as_bytes()).unwrap();
        let wire = materialize_newapi_images_request(&request, "native", &[]).unwrap();
        let body: Value = serde_json::from_slice(&wire.body).unwrap();
        assert_eq!(body["image"].as_array().unwrap().len(), 2);
        assert_eq!(body["mask"], "https://example.invalid/m.png");
        assert_eq!(body["extra_fields"]["seed"], 0);
        assert_eq!(body["stream"], false);
        for n in [129, u32::MAX] {
            let request = ImagesRequest::parse_json(
                ImagesOperation::Generation,
                format!(r#"{{"model":"m","prompt":"draw","n":{n}}}"#).as_bytes(),
            )
            .unwrap();
            assert!(materialize_newapi_images_request(&request, "native", &[]).is_err());
        }
        let file = ImagesRequest::parse_json(
            ImagesOperation::Edit,
            br#"{"model":"m","prompt":"edit","image":"file-1"}"#,
        )
        .unwrap();
        assert!(materialize_newapi_images_request(&file, "native", &[]).is_err());
    }

    #[test]
    fn newapi_images_stream_counts_only_final_images_and_rejects_missing_terminal() {
        let mut reducer = NewApiImagesStreamReducer::default();
        reducer.observe_event(br#"{"type":"image_generation.partial_image","partial_image_index":0,"b64_json":"cHJldmlldw=="}"#).unwrap();
        assert_eq!(reducer.preview_count(), 1);
        assert_eq!(reducer.final_count(), 0);
        assert!(!reducer.valid_terminal());
        let completed = format!(
            r#"{{"type":"image_generation.completed","data":[{{"b64_json":"{PNG}"}},{{"url":"https://example.invalid/b.png"}}]}}"#
        );
        reducer.observe_event(completed.as_bytes()).unwrap();
        reducer.observe_event(completed.as_bytes()).unwrap();
        assert_eq!(reducer.final_count(), 2);
        assert!(!reducer.valid_terminal());
        reducer.observe_done_sentinel().unwrap();
        assert!(reducer.valid_terminal());
        assert!(
            reducer
                .observe_event(br#"{"type":"error","error":{"message":"late"}}"#)
                .is_err()
        );
        let mut error = NewApiImagesStreamReducer::default();
        error
            .observe_event(br#"{"type":"error","error":{"message":"failed"}}"#)
            .unwrap();
        assert!(error.failed());
        assert!(!error.valid_terminal());
        let mut incomplete = NewApiImagesStreamReducer::default();
        incomplete
            .observe_event(
                br#"{"type":"image_generation.partial_image","b64_json":"cHJldmlldw=="}"#,
            )
            .unwrap();
        assert!(incomplete.observe_done_sentinel().is_err());
    }

    #[test]
    fn newapi_images_accepts_empty_alternate_carriers_but_rejects_two_usable_ones() {
        let response = serde_json::json!({"created":1,"data":[
            {"url":"","b64_json":PNG},
            {"url":"https://example.invalid/image.png","b64_json":""}
        ]});
        let parsed = parse_newapi_images_response(&serde_json::to_vec(&response).unwrap()).unwrap();
        assert_eq!(parsed.data.len(), 2);
        assert_eq!(parsed.data[0].url, None);
        assert_eq!(parsed.data[1].b64_json, None);
        for data in [
            serde_json::json!({"url":"","b64_json":""}),
            serde_json::json!({"url":"https://example.invalid/image.png","b64_json":PNG}),
        ] {
            let response = serde_json::json!({"created":1,"data":[data]});
            assert!(parse_newapi_images_response(&serde_json::to_vec(&response).unwrap()).is_err());
        }
    }

    #[test]
    fn newapi_images_stream_keeps_multiple_completions_and_usage_only_frames() {
        let mut reducer = NewApiImagesStreamReducer::default();
        reducer.observe_event(br#"{"type":"image_generation.completed","output_index":0,"url":"https://example.invalid/one.png"}"#).unwrap();
        reducer
            .observe_event(br#"{"usage":{"input_tokens":3,"output_tokens":4,"total_tokens":7}}"#)
            .unwrap();
        assert_eq!(reducer.final_count(), 1);
        assert!(!reducer.valid_terminal());
        let second = format!(
            r#"{{"type":"image_generation.completed","output_index":1,"b64_json":"{PNG}","url":""}}"#
        );
        reducer.observe_event(second.as_bytes()).unwrap();
        assert_eq!(reducer.final_count(), 2);
        assert!(!reducer.valid_terminal());
        reducer.observe_done_sentinel().unwrap();
        assert!(reducer.valid_terminal());
        assert!(reducer.observe_event(br#"{"usage":{}}"#).is_err());
    }
}
