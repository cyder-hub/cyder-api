//! OpenRouter image generation and reference-image editing.
//!
//! One upstream `POST /images` JSON contract serves both operations. The
//! downstream Images request is parsed by the shared typed layer; this module
//! only owns the platform's own spec vocabulary, its single-route materializer
//! and the closed extension contract. It never downloads a reference, never
//! uploads bytes to obtain a URL, never resolves a `file_id`, never simulates a
//! mask and never splits one request into several dispatches.

use std::collections::BTreeSet;

use base64::Engine as _;
use bytes::Bytes;
use serde_json::{Map, Value};
use thiserror::Error;

use crate::images::{
    ImageReference, ImagesOperation, ImagesRequest, MaterializedImagesRequest, MultipartAttachment,
};

/// The platform's declared resolution tiers.
const RESOLUTION_TIERS: [&str; 4] = ["512", "1K", "2K", "4K"];

/// The platform's declared aspect-ratio enum, taken from the API schema rather
/// than from a shorter guide example.
const ASPECT_RATIOS: [&str; 24] = [
    "1:1", "1:2", "1:4", "1:8", "2:1", "2:3", "2.35:1", "3:2", "3:4", "4:1", "4:3", "4:5", "5:2",
    "5:4", "8:1", "9:16", "16:9", "9:19.5", "19.5:9", "9:20", "20:9", "9:21", "21:9", "auto",
];

const QUALITIES: [&str; 6] = ["auto", "low", "medium", "high", "xhigh", "max"];
const BACKGROUNDS: [&str; 3] = ["auto", "transparent", "opaque"];
const OUTPUT_FORMATS: [&str; 4] = ["png", "jpeg", "webp", "svg"];

/// The image API declares these routing keys. Anything else is not forwarded.
const PROVIDER_ROUTING_KEYS: [&str; 6] = [
    "only",
    "order",
    "ignore",
    "sort",
    "allow_fallbacks",
    "options",
];

/// Closed extension contract. A field outside this list is refused instead of
/// being forwarded to the platform.
const OPTIONAL_EXTENSION_KEYS: [&str; 6] = [
    "resolution",
    "aspect_ratio",
    "output_compression",
    "seed",
    "provider",
    "response_format",
];

pub const MAX_OPENROUTER_INPUT_REFERENCES: usize = 16;
pub const MAX_OPENROUTER_IMAGES: u32 = 10;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum OpenrouterImagesError {
    #[error("the OpenRouter images request has an invalid shape")]
    InvalidShape,
    #[error("the OpenRouter images request carries an unknown extension field")]
    UnknownExtension,
    #[error("the OpenRouter images request uses an unsupported spec value")]
    UnsupportedSpec,
    #[error("the OpenRouter images request has a conflicting size specification")]
    ConflictingSize,
    #[error("the OpenRouter images request exceeds the declared reference limit")]
    TooManyReferences,
    #[error("a mask has no OpenRouter representation")]
    MaskNotRepresentable,
    #[error("a platform file reference would require an extra call")]
    FileIdNotRepresentable,
    #[error("a gateway-hosted result URL is not available")]
    HostedUrlUnavailable,
    #[error("a reference image has no usable inline media type")]
    UnusableReference,
    #[error("the OpenRouter images response has an invalid shape")]
    InvalidResponse,
    #[error("an OpenRouter image payload is not usable bytes")]
    UnusableImagePayload,
    #[error("the OpenRouter images usage is invalid")]
    InvalidUsage,
}

fn known_enum(value: &str, allowed: &[&str]) -> bool {
    allowed.contains(&value)
}

fn controlled(value: &str) -> bool {
    value.is_empty() || value.len() > 128 || value.chars().any(char::is_control)
}

/// `WIDTHxHEIGHT` with both segments positive integers and no leading zeros.
fn explicit_pixel_size(value: &str) -> Option<(u32, u32)> {
    let (width, height) = value.split_once('x')?;
    let parse = |segment: &str| -> Option<u32> {
        if segment.is_empty()
            || !segment.bytes().all(|byte| byte.is_ascii_digit())
            || (segment.len() > 1 && segment.starts_with('0'))
        {
            return None;
        }
        segment.parse::<u32>().ok().filter(|value| *value > 0)
    };
    Some((parse(width)?, parse(height)?))
}

fn is_tier_size(value: &str) -> bool {
    known_enum(value, &RESOLUTION_TIERS)
}

fn validate_materialized_spec_fields(
    object: &Map<String, Value>,
) -> Result<(), OpenrouterImagesError> {
    let model = object
        .get("model")
        .and_then(Value::as_str)
        .ok_or(OpenrouterImagesError::InvalidShape)?;
    if model.trim().is_empty() || model.chars().any(char::is_control) {
        return Err(OpenrouterImagesError::InvalidShape);
    }
    if !object.get("prompt").is_some_and(Value::is_string) {
        return Err(OpenrouterImagesError::InvalidShape);
    }
    match object.get("n") {
        None => {}
        Some(value) => match value.as_u64() {
            Some(n) if (1..=MAX_OPENROUTER_IMAGES as u64).contains(&n) => {}
            _ => return Err(OpenrouterImagesError::UnsupportedSpec),
        },
    }
    if let Some(value) = object.get("size") {
        let value = value
            .as_str()
            .ok_or(OpenrouterImagesError::UnsupportedSpec)?;
        if controlled(value) || (!is_tier_size(value) && explicit_pixel_size(value).is_none()) {
            return Err(OpenrouterImagesError::UnsupportedSpec);
        }
    }
    for (name, allowed) in [
        ("resolution", RESOLUTION_TIERS.as_slice()),
        ("aspect_ratio", ASPECT_RATIOS.as_slice()),
        ("quality", QUALITIES.as_slice()),
        ("background", BACKGROUNDS.as_slice()),
        ("output_format", OUTPUT_FORMATS.as_slice()),
    ] {
        if let Some(value) = object.get(name) {
            let value = value
                .as_str()
                .ok_or(OpenrouterImagesError::UnsupportedSpec)?;
            if !known_enum(value, allowed) {
                return Err(OpenrouterImagesError::UnsupportedSpec);
            }
        }
    }
    if object
        .get("output_compression")
        .is_some_and(|value| value.as_u64().is_none_or(|value| value > 100))
        || object
            .get("seed")
            .is_some_and(|value| value.as_i64().is_none())
        || object
            .get("stream")
            .is_some_and(|value| !value.is_boolean())
    {
        return Err(OpenrouterImagesError::UnsupportedSpec);
    }
    if let Some(size) = object.get("size").and_then(Value::as_str)
        && explicit_pixel_size(size).is_some()
        && (object.contains_key("resolution") || object.contains_key("aspect_ratio"))
    {
        return Err(OpenrouterImagesError::ConflictingSize);
    }
    if object.get("background").and_then(Value::as_str) == Some("transparent")
        && object
            .get("output_format")
            .and_then(Value::as_str)
            .is_some_and(|format| !matches!(format, "png" | "webp"))
    {
        return Err(OpenrouterImagesError::UnsupportedSpec);
    }
    if let Some(provider) = object.get("provider") {
        provider_object(provider)?;
    }
    Ok(())
}

fn provider_object(value: &Value) -> Result<&Map<String, Value>, OpenrouterImagesError> {
    let Some(object) = value.as_object() else {
        return Err(OpenrouterImagesError::UnsupportedSpec);
    };
    for key in object.keys() {
        if !known_enum(key, &PROVIDER_ROUTING_KEYS) {
            return Err(OpenrouterImagesError::UnknownExtension);
        }
    }
    if let Some(only) = object.get("only")
        && !only.is_null()
        && !only
            .as_array()
            .is_some_and(|values| values.iter().all(Value::is_string))
    {
        return Err(OpenrouterImagesError::UnsupportedSpec);
    }
    for key in ["order", "ignore"] {
        if let Some(values) = object.get(key)
            && !values.is_null()
            && !values
                .as_array()
                .is_some_and(|values| values.iter().all(Value::is_string))
        {
            return Err(OpenrouterImagesError::UnsupportedSpec);
        }
    }
    if let Some(allow) = object.get("allow_fallbacks")
        && !allow.is_null()
        && !allow.is_boolean()
    {
        return Err(OpenrouterImagesError::UnsupportedSpec);
    }
    if let Some(sort) = object.get("sort")
        && !sort.is_null()
        && !sort.is_string()
        && !sort.is_object()
    {
        return Err(OpenrouterImagesError::UnsupportedSpec);
    }
    if let Some(options) = object.get("options")
        && !options.is_null()
        && !options.is_object()
    {
        return Err(OpenrouterImagesError::UnsupportedSpec);
    }
    Ok(object)
}

/// Build one inline data URL from bounded multipart bytes. The MIME allowlist is
/// the gateway's existing inline image set, so SVG is never admitted as an
/// input here or anywhere else.
fn inline_reference_url(attachment: &MultipartAttachment) -> Result<String, OpenrouterImagesError> {
    let Some(content_type) = attachment.content_type.as_deref() else {
        return Err(OpenrouterImagesError::UnusableReference);
    };
    if crate::transform::media::classify_inline_mime(content_type)
        != Some(crate::transform::media::InlineMediaKind::Image)
    {
        return Err(OpenrouterImagesError::UnusableReference);
    }
    if attachment.body.is_empty() {
        return Err(OpenrouterImagesError::UnusableReference);
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(&attachment.body);
    Ok(format!("data:{content_type};base64,{encoded}"))
}

fn reference_part(url: String) -> Value {
    serde_json::json!({ "type": "image_url", "image_url": { "url": url } })
}

fn validate_input_reference_url(url: &str) -> Result<(), OpenrouterImagesError> {
    if url.is_empty() || url.len() > MAX_CHAT_IMAGE_URL_BYTES || url.chars().any(char::is_control) {
        return Err(OpenrouterImagesError::UnusableReference);
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        let authority = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .expect("scheme checked above");
        if authority.is_empty() || authority.starts_with('/') {
            return Err(OpenrouterImagesError::UnusableReference);
        }
        let parsed =
            reqwest::Url::parse(url).map_err(|_| OpenrouterImagesError::UnusableReference)?;
        if parsed.host_str().is_none() {
            return Err(OpenrouterImagesError::UnusableReference);
        }
        return Ok(());
    }
    let data_url = crate::transform::media::parse_base64_data_url(url)
        .ok_or(OpenrouterImagesError::UnusableReference)?;
    if data_url.has_parameters
        || crate::transform::media::classify_inline_mime(data_url.mime_type)
            != Some(crate::transform::media::InlineMediaKind::Image)
    {
        return Err(OpenrouterImagesError::UnusableReference);
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(data_url.data)
        .map_err(|_| OpenrouterImagesError::UnusableReference)?;
    if decoded.is_empty() || decoded.len() > MAX_OPENROUTER_IMAGE_BYTES {
        return Err(OpenrouterImagesError::UnusableReference);
    }
    Ok(())
}

fn collect_references(
    request: &ImagesRequest,
    attachments: &[MultipartAttachment],
) -> Result<Vec<Value>, OpenrouterImagesError> {
    if request.operation == ImagesOperation::Generation {
        if !request.images.is_empty() {
            return Err(OpenrouterImagesError::InvalidShape);
        }
        return Ok(Vec::new());
    }
    if request.images.is_empty() {
        return Err(OpenrouterImagesError::InvalidShape);
    }
    if request.images.len() > MAX_OPENROUTER_INPUT_REFERENCES {
        return Err(OpenrouterImagesError::TooManyReferences);
    }
    let mut used = BTreeSet::new();
    let mut references = Vec::with_capacity(request.images.len());
    for reference in &request.images {
        let url = match reference {
            ImageReference::RemoteUrl(value) | ImageReference::DataUrl(value) => value.clone(),
            ImageReference::FileId(_) => return Err(OpenrouterImagesError::FileIdNotRepresentable),
            ImageReference::MultipartPart(index) => {
                let attachment = attachments
                    .get(*index)
                    .ok_or(OpenrouterImagesError::InvalidShape)?;
                used.insert(*index);
                inline_reference_url(attachment)?
            }
        };
        validate_input_reference_url(&url)?;
        references.push(reference_part(url));
    }
    // Every attached part must be referenced exactly once; an unreferenced
    // upload would silently change the request.
    if used.len() != attachments.len() {
        return Err(OpenrouterImagesError::InvalidShape);
    }
    Ok(references)
}

pub fn materialize_openrouter_images_request(
    request: &ImagesRequest,
    upstream_model: &str,
    attachments: &[MultipartAttachment],
) -> Result<MaterializedImagesRequest, OpenrouterImagesError> {
    if upstream_model.trim().is_empty() || upstream_model.chars().any(char::is_control) {
        return Err(OpenrouterImagesError::InvalidShape);
    }
    if request.mask.is_some() {
        return Err(OpenrouterImagesError::MaskNotRepresentable);
    }
    let n = match request.n {
        None => None,
        Some(value) if (1..=MAX_OPENROUTER_IMAGES).contains(&value) => Some(value),
        Some(_) => return Err(OpenrouterImagesError::UnsupportedSpec),
    };

    let mut value = Map::new();
    value.insert("model".into(), Value::String(upstream_model.into()));
    value.insert("prompt".into(), Value::String(request.prompt.clone()));
    if let Some(n) = n {
        value.insert("n".into(), Value::from(n));
    }
    if let Some(size) = request.size.as_deref() {
        if controlled(size) {
            return Err(OpenrouterImagesError::InvalidShape);
        }
        if !is_tier_size(size) && explicit_pixel_size(size).is_none() {
            return Err(OpenrouterImagesError::UnsupportedSpec);
        }
        value.insert("size".into(), Value::String(size.to_owned()));
    }
    if let Some(quality) = request.quality.as_deref() {
        if !known_enum(quality, &QUALITIES) {
            return Err(OpenrouterImagesError::UnsupportedSpec);
        }
        value.insert("quality".into(), Value::String(quality.to_owned()));
    }
    if let Some(background) = request.background.as_deref() {
        if !known_enum(background, &BACKGROUNDS) {
            return Err(OpenrouterImagesError::UnsupportedSpec);
        }
        value.insert("background".into(), Value::String(background.to_owned()));
    }
    if let Some(output_format) = request.output_format.as_deref() {
        if !known_enum(output_format, &OUTPUT_FORMATS) {
            return Err(OpenrouterImagesError::UnsupportedSpec);
        }
        value.insert(
            "output_format".into(),
            Value::String(output_format.to_owned()),
        );
    }
    if let Some(stream) = request.stream {
        value.insert("stream".into(), Value::Bool(stream));
    }

    let mut resolution = None;
    let mut aspect_ratio = None;
    for (name, extension) in request.extensions.iter() {
        if !known_enum(name, &OPTIONAL_EXTENSION_KEYS) {
            return Err(OpenrouterImagesError::UnknownExtension);
        }
        match name {
            "resolution" => {
                let Some(text) = extension.as_str() else {
                    return Err(OpenrouterImagesError::UnsupportedSpec);
                };
                if !known_enum(text, &RESOLUTION_TIERS) {
                    return Err(OpenrouterImagesError::UnsupportedSpec);
                }
                resolution = Some(text.to_owned());
            }
            "aspect_ratio" => {
                let Some(text) = extension.as_str() else {
                    return Err(OpenrouterImagesError::UnsupportedSpec);
                };
                if !known_enum(text, &ASPECT_RATIOS) {
                    return Err(OpenrouterImagesError::UnsupportedSpec);
                }
                aspect_ratio = Some(text.to_owned());
            }
            "output_compression" => {
                let Some(number) = extension.as_u64() else {
                    return Err(OpenrouterImagesError::UnsupportedSpec);
                };
                if number > 100 {
                    return Err(OpenrouterImagesError::UnsupportedSpec);
                }
                value.insert("output_compression".into(), Value::from(number));
            }
            "seed" => {
                let Some(number) = extension.as_i64() else {
                    return Err(OpenrouterImagesError::UnsupportedSpec);
                };
                value.insert("seed".into(), Value::from(number));
            }
            "provider" => {
                let provider = provider_object(extension)?;
                value.insert("provider".into(), Value::Object(provider.clone()));
            }
            "response_format" => match extension.as_str() {
                None | Some("b64_json") => {}
                Some("url") => return Err(OpenrouterImagesError::HostedUrlUnavailable),
                Some(_) => return Err(OpenrouterImagesError::UnsupportedSpec),
            },
            _ => return Err(OpenrouterImagesError::UnknownExtension),
        }
    }

    // An explicit pixel size is authoritative: the platform rejects a
    // mismatched tier or ratio, so the gateway refuses instead of clipping.
    if let Some(size) = request.size.as_deref()
        && explicit_pixel_size(size).is_some()
    {
        if resolution.is_some() || aspect_ratio.is_some() {
            return Err(OpenrouterImagesError::ConflictingSize);
        }
    }
    if let Some(resolution) = resolution {
        value.insert("resolution".into(), Value::String(resolution));
    }
    if let Some(aspect_ratio) = aspect_ratio {
        value.insert("aspect_ratio".into(), Value::String(aspect_ratio));
    }
    if value.get("background").and_then(Value::as_str) == Some("transparent")
        && value
            .get("output_format")
            .and_then(Value::as_str)
            .is_some_and(|format| !matches!(format, "png" | "webp"))
    {
        return Err(OpenrouterImagesError::UnsupportedSpec);
    }
    validate_materialized_spec_fields(&value)?;

    let references = collect_references(request, attachments)?;
    if !references.is_empty() {
        value.insert("input_references".into(), Value::Array(references));
    }

    let body = serde_json::to_vec(&Value::Object(value))
        .map(Bytes::from)
        .map_err(|_| OpenrouterImagesError::InvalidShape)?;
    Ok(MaterializedImagesRequest {
        content_type: "application/json".into(),
        body,
    })
}

/// Re-check the materialized request after Patch. A Patch may not introduce a
/// mask, a file reference, a hosted-URL request, a second route or another
/// channel's spec vocabulary.
pub fn validate_materialized_openrouter_images_request(
    body: &Value,
    operation: ImagesOperation,
) -> Result<(), OpenrouterImagesError> {
    let Some(object) = body.as_object() else {
        return Err(OpenrouterImagesError::InvalidShape);
    };
    for key in object.keys() {
        let known = matches!(
            key.as_str(),
            "model"
                | "prompt"
                | "n"
                | "size"
                | "resolution"
                | "aspect_ratio"
                | "quality"
                | "background"
                | "output_format"
                | "output_compression"
                | "seed"
                | "provider"
                | "stream"
                | "input_references"
        );
        if !known {
            return Err(OpenrouterImagesError::UnknownExtension);
        }
    }
    for forbidden in [
        "mask",
        "file_id",
        "file",
        "image",
        "images",
        "response_format",
    ] {
        if object.contains_key(forbidden) {
            return Err(match forbidden {
                "mask" => OpenrouterImagesError::MaskNotRepresentable,
                "file_id" | "file" => OpenrouterImagesError::FileIdNotRepresentable,
                _ => OpenrouterImagesError::UnsupportedSpec,
            });
        }
    }
    validate_materialized_spec_fields(object)?;
    let references = object.get("input_references");
    match (operation, references) {
        (ImagesOperation::Generation, None) => {}
        (ImagesOperation::Generation, Some(_)) => {
            return Err(OpenrouterImagesError::InvalidShape);
        }
        (ImagesOperation::Edit, Some(Value::Array(values))) => {
            if values.is_empty() || values.len() > MAX_OPENROUTER_INPUT_REFERENCES {
                return Err(OpenrouterImagesError::InvalidShape);
            }
            for value in values {
                let url = value.pointer("/image_url/url").and_then(Value::as_str);
                if value.get("type").and_then(Value::as_str) != Some("image_url") || url.is_none() {
                    return Err(OpenrouterImagesError::InvalidShape);
                }
                validate_input_reference_url(url.expect("checked above"))?;
            }
        }
        (ImagesOperation::Edit, _) => return Err(OpenrouterImagesError::InvalidShape),
    }
    Ok(())
}

/// What a Chat Completions request asked the model to produce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatOutputIntent {
    TextOnly,
    IncludesImage,
}

/// Read the platform's `modalities` carrier. OpenRouter only returns chat image
/// output when the request asks for it, so an omitted field is text-only and a
/// malformed or unknown value is refused instead of guessed.
pub fn classify_chat_output_intent(
    body: &Value,
) -> Result<ChatOutputIntent, OpenrouterImagesError> {
    let Some(modalities) = body.get("modalities") else {
        return Ok(ChatOutputIntent::TextOnly);
    };
    let values = modalities
        .as_array()
        .filter(|values| !values.is_empty())
        .ok_or(OpenrouterImagesError::InvalidResponse)?;
    let mut text = false;
    let mut image = false;
    for value in values {
        match value.as_str() {
            Some("text" | "TEXT") if !text => text = true,
            Some("image" | "IMAGE") if !image => image = true,
            _ => return Err(OpenrouterImagesError::InvalidResponse),
        }
    }
    Ok(if image {
        ChatOutputIntent::IncludesImage
    } else {
        ChatOutputIntent::TextOnly
    })
}

/// One platform chat image carrier: either bounded inline bytes or a remote
/// reference. The gateway never downloads the reference and never rewrites the
/// payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatNativeImage {
    Inline { mime_type: String, data: String },
    Remote { url: String },
}

/// Every native chat image in one response body or one stream frame. Only the
/// platform's own carrier path is read; an entry that is not an image part is
/// refused rather than silently dropped.
pub fn chat_native_images(body: &Value) -> Result<Vec<ChatNativeImage>, OpenrouterImagesError> {
    let Some(choices) = body.get("choices").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut images = Vec::new();
    for choice in choices {
        let carrier = choice
            .pointer("/message/images")
            .or_else(|| choice.pointer("/delta/images"));
        let Some(carrier) = carrier else {
            continue;
        };
        let entries = carrier
            .as_array()
            .ok_or(OpenrouterImagesError::InvalidResponse)?;
        for entry in entries {
            if entry.get("type").and_then(Value::as_str) != Some("image_url") {
                return Err(OpenrouterImagesError::InvalidResponse);
            }
            let url = entry
                .pointer("/image_url/url")
                .and_then(Value::as_str)
                .filter(|url| !url.is_empty())
                .ok_or(OpenrouterImagesError::InvalidResponse)?;
            images.push(chat_native_image(url)?);
        }
    }
    Ok(images)
}

fn chat_native_image(url: &str) -> Result<ChatNativeImage, OpenrouterImagesError> {
    if url.len() > MAX_CHAT_IMAGE_URL_BYTES {
        return Err(OpenrouterImagesError::UnusableImagePayload);
    }
    if let Some(data_url) = crate::transform::media::parse_base64_data_url(url) {
        if data_url.has_parameters {
            return Err(OpenrouterImagesError::UnusableImagePayload);
        }
        if !usable_image_media_type(data_url.mime_type) {
            return Err(OpenrouterImagesError::UnusableImagePayload);
        }
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(data_url.data)
            .map_err(|_| OpenrouterImagesError::UnusableImagePayload)?;
        if decoded.is_empty() || decoded.len() > MAX_OPENROUTER_IMAGE_BYTES {
            return Err(OpenrouterImagesError::UnusableImagePayload);
        }
        return Ok(ChatNativeImage::Inline {
            mime_type: data_url.mime_type.to_owned(),
            data: data_url.data.to_owned(),
        });
    }
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err(OpenrouterImagesError::UnusableImagePayload);
    }
    Ok(ChatNativeImage::Remote {
        url: url.to_owned(),
    })
}

/// A chat image carrier is one URL; the bound keeps a hostile body from
/// inflating memory through the URL field itself.
pub const MAX_CHAT_IMAGE_URL_BYTES: usize = 16 * 1024 * 1024;

/// One delivered result. `b64_json` is the platform's base64 payload and
/// `media_type` is the platform's own declaration, kept exactly as reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenrouterImageOutput {
    pub b64_json: String,
    pub media_type: Option<String>,
}

/// The platform's buffered `/images` response.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenrouterImagesResponse {
    pub created: i64,
    pub data: Vec<OpenrouterImageOutput>,
    pub usage: Option<Value>,
}

/// The platform's declared MIME values are short; anything longer is not a
/// media type this contract can carry.
pub const MAX_OPENROUTER_MEDIA_TYPE_BYTES: usize = 64;

/// Decoded per-image ceiling. The upstream body is already bounded by the
/// transport read budget; this bounds one decoded payload so a single result
/// cannot expand past the image event budget the SSE path also honours.
pub const MAX_OPENROUTER_IMAGE_BYTES: usize = 32 * 1024 * 1024;

/// A syntactic `image/subtype` test. The value is never rewritten, so an
/// unexpected-but-well-formed platform value is carried through instead of
/// being replaced by a guess.
fn usable_image_media_type(value: &str) -> bool {
    if value.is_empty()
        || value.len() > MAX_OPENROUTER_MEDIA_TYPE_BYTES
        || !value.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return false;
    }
    let Some((kind, subtype)) = value.split_once('/') else {
        return false;
    };
    kind.eq_ignore_ascii_case("image")
        && !subtype.is_empty()
        && !subtype.contains('/')
        && subtype
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
}

fn svg_media_type(media_type: &str) -> bool {
    media_type
        .split_once('/')
        .is_some_and(|(_, subtype)| subtype.to_ascii_lowercase().starts_with("svg"))
}

impl OpenrouterImagesResponse {
    /// Decode one buffered response. A payload whose declared format could not
    /// be determined keeps `media_type = None`; the gateway never substitutes
    /// the requested `output_format` or a default PNG for it.
    pub fn parse(body: &[u8]) -> Result<Self, OpenrouterImagesError> {
        let value = serde_json::from_slice::<Value>(body)
            .map_err(|_| OpenrouterImagesError::InvalidResponse)?;
        let object = value
            .as_object()
            .ok_or(OpenrouterImagesError::InvalidResponse)?;
        let created = object
            .get("created")
            .and_then(Value::as_i64)
            .filter(|created| *created >= 0)
            .ok_or(OpenrouterImagesError::InvalidResponse)?;
        let data = object
            .get("data")
            .and_then(Value::as_array)
            .filter(|data| !data.is_empty())
            .ok_or(OpenrouterImagesError::InvalidResponse)?;
        let mut outputs = Vec::with_capacity(data.len());
        for item in data {
            let item = item
                .as_object()
                .ok_or(OpenrouterImagesError::InvalidResponse)?;
            let encoded = item
                .get("b64_json")
                .and_then(Value::as_str)
                .filter(|encoded| !encoded.is_empty())
                .ok_or(OpenrouterImagesError::InvalidResponse)?;
            let media_type = match item.get("media_type") {
                None | Some(Value::Null) => None,
                Some(Value::String(media_type)) if usable_image_media_type(media_type) => {
                    Some(media_type.clone())
                }
                Some(_) => return Err(OpenrouterImagesError::UnusableImagePayload),
            };
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|_| OpenrouterImagesError::UnusableImagePayload)?;
            if decoded.is_empty() || decoded.len() > MAX_OPENROUTER_IMAGE_BYTES {
                return Err(OpenrouterImagesError::UnusableImagePayload);
            }
            // SVG travels as base64-encoded UTF-8 markup. Its encoding and size
            // are checked here; the document itself is never parsed, expanded,
            // sanitized or rewritten.
            if media_type.as_deref().is_some_and(svg_media_type) {
                let text = std::str::from_utf8(&decoded)
                    .map_err(|_| OpenrouterImagesError::UnusableImagePayload)?;
                if !text.contains("<svg") {
                    return Err(OpenrouterImagesError::UnusableImagePayload);
                }
            }
            outputs.push(OpenrouterImageOutput {
                b64_json: encoded.to_owned(),
                media_type,
            });
        }
        Ok(Self {
            created,
            data: outputs,
            usage: object.get("usage").cloned(),
        })
    }

    pub fn output_count(&self) -> usize {
        self.data.len()
    }

    /// Downstream projection for the gateway's Images contract. Each payload
    /// keeps its own `b64_json` and the platform's real `media_type`; the
    /// generic image DTO never round-trips this body, so no MIME is dropped or
    /// invented. The platform usage object is carried verbatim.
    pub fn project_openai(&self, created: i64) -> Result<Bytes, OpenrouterImagesError> {
        let data = self
            .data
            .iter()
            .map(|output| {
                let mut item = Map::new();
                item.insert("b64_json".into(), Value::String(output.b64_json.clone()));
                if let Some(media_type) = output.media_type.as_ref() {
                    item.insert("media_type".into(), Value::String(media_type.clone()));
                }
                Value::Object(item)
            })
            .collect::<Vec<_>>();
        let mut object = Map::new();
        object.insert("created".into(), Value::from(created));
        object.insert("data".into(), Value::Array(data));
        if let Some(usage) = self.usage.as_ref() {
            object.insert("usage".into(), usage.clone());
        }
        serde_json::to_vec(&Value::Object(object))
            .map(Bytes::from)
            .map_err(|_| OpenrouterImagesError::InvalidResponse)
    }

    /// Downstream Images terminal SSE for a platform that ignored `stream:true`
    /// and answered with one buffered JSON body. One `completed` event per
    /// delivered image carries the original bytes, the real media type and the
    /// platform timestamp; the cumulative usage travels on the last event, and
    /// no preview or progress frame is invented.
    pub fn project_terminal_sse(&self) -> Result<Bytes, OpenrouterImagesError> {
        let mut body = Vec::new();
        for (index, output) in self.data.iter().enumerate() {
            let mut event = Map::new();
            event.insert(
                "type".into(),
                Value::String("image_generation.completed".into()),
            );
            event.insert("b64_json".into(), Value::String(output.b64_json.clone()));
            event.insert("created".into(), Value::from(self.created));
            if let Some(media_type) = output.media_type.as_ref() {
                event.insert("media_type".into(), Value::String(media_type.clone()));
            }
            if index + 1 == self.data.len()
                && let Some(usage) = self.usage.as_ref()
            {
                event.insert("usage".into(), usage.clone());
            }
            body.extend_from_slice(b"data: ");
            body.extend_from_slice(
                serde_json::to_string(&Value::Object(event))
                    .map_err(|_| OpenrouterImagesError::InvalidResponse)?
                    .as_bytes(),
            );
            body.extend_from_slice(b"\n\n");
        }
        body.extend_from_slice(b"data: [DONE]\n\n");
        Ok(Bytes::from(body))
    }

    /// Usage observation for this buffered response.
    pub fn usage_observation(
        &self,
        identity: cyder_domain::usage::observation::UsageComponentIdentity,
        image_spec: Option<&cyder_domain::usage::observation::ImageSpec>,
    ) -> Result<cyder_domain::usage::observation::UsageComponentObservation, OpenrouterImagesError>
    {
        let mut observation = new_image_generation_observation(identity)?;
        observe_final_image_count(&mut observation, self.data.len())?;
        observe_usage(&mut observation, self.usage.as_ref())?;
        for index in 0..self.data.len() {
            observe_final_image_result(
                &mut observation,
                "openrouter.images.data",
                index,
                cyder_domain::usage::observation::ImageResultSource::ProviderResponse,
                image_spec,
            )?;
        }
        observation.observe_terminal();
        Ok(observation)
    }
}

/// One shared component observation for the OpenRouter images operations.
fn new_image_generation_observation(
    identity: cyder_domain::usage::observation::UsageComponentIdentity,
) -> Result<cyder_domain::usage::observation::UsageComponentObservation, OpenrouterImagesError> {
    cyder_domain::usage::observation::UsageComponentObservation::new(
        identity,
        cyder_domain::usage::observation::UsageProducerProfile::OpenAiImages,
    )
    .map_err(|_| OpenrouterImagesError::InvalidUsage)
}

fn observe_final_image_count(
    observation: &mut cyder_domain::usage::observation::UsageComponentObservation,
    count: usize,
) -> Result<(), OpenrouterImagesError> {
    use cyder_domain::usage::observation::{
        IMAGE_OUTPUT_FINAL, UsageAccountingRole, UsageObservationSemantics, UsageQuantitySource,
    };
    observation
        .observe_quantity(
            IMAGE_OUTPUT_FINAL,
            u64::try_from(count).map_err(|_| OpenrouterImagesError::InvalidUsage)?,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .map_err(|_| OpenrouterImagesError::InvalidUsage)
}

fn observe_final_image_result(
    observation: &mut cyder_domain::usage::observation::UsageComponentObservation,
    namespace: &str,
    ordinal: usize,
    source: cyder_domain::usage::observation::ImageResultSource,
    image_spec: Option<&cyder_domain::usage::observation::ImageSpec>,
) -> Result<(), OpenrouterImagesError> {
    use cyder_domain::usage::observation::{ImageResultClass, ImageResultIdentity};
    observation
        .observe_image_result(
            ImageResultIdentity::new(namespace, (ordinal + 1).to_string())
                .map_err(|_| OpenrouterImagesError::InvalidUsage)?,
            ImageResultClass::Final,
            source,
            image_spec.cloned(),
            true,
            false,
        )
        .map_err(|_| OpenrouterImagesError::InvalidUsage)
}

/// The platform's token partition for one image operation. Only the paths this
/// contract owns are read; `cost`/`cost_details` are ignored, so they can never
/// change a token fact.
struct OpenrouterImageUsage {
    prompt: u64,
    completion: u64,
    cached: Option<u64>,
    cache_write: Option<u64>,
}

impl OpenrouterImageUsage {
    fn read(usage: &Value) -> Result<Self, OpenrouterImagesError> {
        let read = |path: &str| -> Result<Option<u64>, OpenrouterImagesError> {
            match usage.pointer(path) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::Number(number)) => number
                    .as_u64()
                    .map(Some)
                    .ok_or(OpenrouterImagesError::InvalidUsage),
                Some(_) => Err(OpenrouterImagesError::InvalidUsage),
            }
        };
        let prompt = read("/prompt_tokens")?.ok_or(OpenrouterImagesError::InvalidUsage)?;
        let completion = read("/completion_tokens")?.ok_or(OpenrouterImagesError::InvalidUsage)?;
        let total = read("/total_tokens")?.ok_or(OpenrouterImagesError::InvalidUsage)?;
        // `total_tokens` is declared as the sum of the two fields; a conflicting
        // platform value is refused instead of being zeroed.
        if prompt.checked_add(completion) != Some(total) {
            return Err(OpenrouterImagesError::InvalidUsage);
        }
        let cached = read("/prompt_tokens_details/cached_tokens")?;
        let cache_write = read("/prompt_tokens_details/cache_write_tokens")?;
        let reasoning = read("/completion_tokens_details/reasoning_tokens")?;
        // Details are partitions of their parent, never extra quantities.
        if cached.is_some_and(|value| value > prompt)
            || cache_write.is_some_and(|value| value > prompt)
            || reasoning.is_some_and(|value| value > completion)
            || matches!((cached, cache_write), (Some(read), Some(write)) if read + write > prompt)
        {
            return Err(OpenrouterImagesError::InvalidUsage);
        }
        Ok(Self {
            prompt,
            completion,
            cached,
            cache_write,
        })
    }

    /// Validate one platform usage object without observing anything, so a
    /// malformed cumulative usage fails before it can be applied.
    fn validate(usage: &Value) -> Result<(), OpenrouterImagesError> {
        Self::read(usage).map(|_| ())
    }

    fn observe(
        &self,
        observation: &mut cyder_domain::usage::observation::UsageComponentObservation,
    ) -> Result<(), OpenrouterImagesError> {
        use cyder_domain::usage::observation::{
            UsageAccountingRole, UsageCache, UsageDirection, UsageMeasure, UsageModality,
            UsageObservationScope, UsageObservationSemantics, UsagePurpose, UsageQuantityKey,
            UsageQuantitySource,
        };
        let quantity = |modality, cache, purpose| UsageQuantityKey {
            measure: UsageMeasure::Token,
            direction: UsageDirection::Input,
            modality,
            cache,
            purpose,
            scope: UsageObservationScope::Component,
        };
        let input_total = quantity(
            UsageModality::All,
            UsageCache::Aggregate,
            UsagePurpose::Standard,
        );
        let input_uncached = quantity(
            UsageModality::All,
            UsageCache::Uncached,
            UsagePurpose::Standard,
        );
        let input_cache_read =
            quantity(UsageModality::All, UsageCache::Read, UsagePurpose::Standard);
        let input_cache_write = quantity(
            UsageModality::All,
            UsageCache::Write,
            UsagePurpose::Standard,
        );
        let output_image = UsageQuantityKey {
            measure: UsageMeasure::Token,
            direction: UsageDirection::Output,
            modality: UsageModality::Image,
            cache: UsageCache::NotApplicable,
            purpose: UsagePurpose::Standard,
            scope: UsageObservationScope::Component,
        };
        if self.cached.is_some() || self.cache_write.is_some() {
            let provider_total = UsageQuantityKey {
                purpose: UsagePurpose::ProviderTotal,
                ..input_total
            };
            observation
                .observe_quantity(
                    provider_total,
                    self.prompt,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::ReconciliationTotal,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .map_err(|_| OpenrouterImagesError::InvalidUsage)?;
            let mut members = Vec::new();
            if let Some(cached) = self.cached {
                observation
                    .observe_quantity(
                        input_cache_read,
                        cached,
                        UsageQuantitySource::ProviderReported,
                        UsageAccountingRole::Chargeable,
                        UsageObservationSemantics::TerminalAbsolute,
                    )
                    .map_err(|_| OpenrouterImagesError::InvalidUsage)?;
                members.push(input_cache_read);
            }
            if let Some(cache_write) = self.cache_write {
                observation
                    .observe_quantity(
                        input_cache_write,
                        cache_write,
                        UsageQuantitySource::ProviderReported,
                        UsageAccountingRole::Chargeable,
                        UsageObservationSemantics::TerminalAbsolute,
                    )
                    .map_err(|_| OpenrouterImagesError::InvalidUsage)?;
                members.push(input_cache_write);
            }
            observation
                .derive_residual(
                    provider_total,
                    &members,
                    input_uncached,
                    UsageAccountingRole::Chargeable,
                )
                .map_err(|_| OpenrouterImagesError::InvalidUsage)?;
        } else {
            observation
                .observe_quantity(
                    input_total,
                    self.prompt,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .map_err(|_| OpenrouterImagesError::InvalidUsage)?;
        }
        observation
            .observe_quantity(
                output_image,
                self.completion,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .map_err(|_| OpenrouterImagesError::InvalidUsage)?;
        // `reasoning_tokens` is a contained partition of the completion. The
        // OpenAiImages producer profile has no reasoning quantity, so it is
        // validated with its parent and never charged as an extra token fact.
        Ok(())
    }
}

fn observe_usage(
    observation: &mut cyder_domain::usage::observation::UsageComponentObservation,
    usage: Option<&Value>,
) -> Result<(), OpenrouterImagesError> {
    match usage {
        Some(usage) => OpenrouterImageUsage::read(usage)?.observe(observation),
        None => Ok(()),
    }
}

/// Every event a streamed OpenRouter image operation can emit. `partial_image`
/// and `text_chunk` are progress facts, `completed` is the terminal delivery,
/// and `error` ends the stream without inventing a result.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenrouterImagesStreamReducer {
    previews: BTreeSet<u32>,
    finals: BTreeSet<String>,
    text_events: BTreeSet<(String, String)>,
    text_bytes: usize,
    usage: Option<Value>,
    terminal: bool,
    failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenrouterImagesStreamObservation {
    pub new_final_images: u64,
    pub total_final_images: u64,
    pub preview_events: u64,
    pub text_events: u64,
    pub terminal: bool,
    pub failed: bool,
}

/// One partial image fragment is small; a provider that streams markup sends
/// many bounded fragments rather than one unbounded payload.
pub const MAX_OPENROUTER_TEXT_CHUNK_BYTES: usize = 16 * 1024;
/// Progress facts are tracked, not stored: the caps keep a hostile stream from
/// growing gateway memory while still deduplicating everything a real stream
/// needs.
pub const MAX_OPENROUTER_STREAM_PREVIEWS: usize = 256;
pub const MAX_OPENROUTER_STREAM_TEXT_EVENTS: usize = 4096;
pub const MAX_OPENROUTER_STREAM_TEXT_BYTES: usize = 8 * 1024 * 1024;

fn payload_identity(encoded: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(encoded.as_bytes());
    digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
}

fn stream_media_type(event: &Value) -> Result<Option<String>, OpenrouterImagesError> {
    match event.get("media_type") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(media_type)) if usable_image_media_type(media_type) => {
            Ok(Some(media_type.clone()))
        }
        Some(_) => Err(OpenrouterImagesError::UnusableImagePayload),
    }
}

/// Decode one delivered payload and enforce the same encoding rules the
/// buffered response follows, including the SVG UTF-8 requirement.
fn validate_completed_payload(
    encoded: &str,
    media_type: Option<&str>,
) -> Result<(), OpenrouterImagesError> {
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| OpenrouterImagesError::UnusableImagePayload)?;
    if decoded.is_empty() || decoded.len() > MAX_OPENROUTER_IMAGE_BYTES {
        return Err(OpenrouterImagesError::UnusableImagePayload);
    }
    if media_type.is_some_and(svg_media_type) {
        let text = std::str::from_utf8(&decoded)
            .map_err(|_| OpenrouterImagesError::UnusableImagePayload)?;
        if !text.contains("<svg") {
            return Err(OpenrouterImagesError::UnusableImagePayload);
        }
    }
    Ok(())
}

impl OpenrouterImagesStreamReducer {
    pub fn observe_event(
        &mut self,
        event: &Value,
    ) -> Result<OpenrouterImagesStreamObservation, OpenrouterImagesError> {
        let event_type = event
            .get("type")
            .and_then(Value::as_str)
            .ok_or(OpenrouterImagesError::InvalidResponse)?;
        let (kind, stage) = event_type
            .split_once('.')
            .ok_or(OpenrouterImagesError::InvalidResponse)?;
        if !matches!(kind, "image_generation" | "image_edit") {
            return Err(OpenrouterImagesError::InvalidResponse);
        }
        let mut new_final_images = 0_u64;
        match stage {
            "partial_image" | "preview" => {
                // The preview ordinal is the platform's own stable index; a
                // replayed fragment is the same progress fact.
                let index = event
                    .get("partial_image_index")
                    .and_then(Value::as_u64)
                    .and_then(|index| u32::try_from(index).ok())
                    .ok_or(OpenrouterImagesError::InvalidResponse)?;
                let encoded = event
                    .get("b64_json")
                    .and_then(Value::as_str)
                    .filter(|encoded| !encoded.is_empty())
                    .ok_or(OpenrouterImagesError::InvalidResponse)?;
                validate_completed_payload(encoded, stream_media_type(event)?.as_deref())?;
                if self.previews.len() >= MAX_OPENROUTER_STREAM_PREVIEWS
                    && !self.previews.contains(&index)
                {
                    return Err(OpenrouterImagesError::InvalidResponse);
                }
                self.previews.insert(index);
            }
            "text_chunk" => {
                // Text-based formats (for example SVG) stream markup fragments.
                // They are progress facts: the terminal payload is what counts.
                let phase = event
                    .get("phase")
                    .and_then(Value::as_str)
                    .ok_or(OpenrouterImagesError::InvalidResponse)?;
                if !matches!(phase, "content" | "reasoning" | "draft") {
                    return Err(OpenrouterImagesError::InvalidResponse);
                }
                let text = event
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                    .ok_or(OpenrouterImagesError::InvalidResponse)?;
                if text.len() > MAX_OPENROUTER_TEXT_CHUNK_BYTES
                    || self
                        .text_bytes
                        .checked_add(text.len())
                        .is_none_or(|total| total > MAX_OPENROUTER_STREAM_TEXT_BYTES)
                {
                    return Err(OpenrouterImagesError::InvalidResponse);
                }
                let identity = (phase.to_owned(), payload_identity(text));
                if self.text_events.len() >= MAX_OPENROUTER_STREAM_TEXT_EVENTS
                    && !self.text_events.contains(&identity)
                {
                    return Err(OpenrouterImagesError::InvalidResponse);
                }
                self.text_bytes += text.len();
                self.text_events.insert(identity);
            }
            "completed" | "final_image" => {
                let encoded = event
                    .get("b64_json")
                    .and_then(Value::as_str)
                    .filter(|encoded| !encoded.is_empty())
                    .ok_or(OpenrouterImagesError::InvalidResponse)?;
                // `created` is required on the platform's `completed` event; the
                // provider's own timestamp is authoritative when it is present.
                if stage == "completed"
                    && !event
                        .get("created")
                        .and_then(Value::as_i64)
                        .is_some_and(|created| created >= 0)
                {
                    return Err(OpenrouterImagesError::InvalidResponse);
                }
                let media_type = stream_media_type(event)?;
                validate_completed_payload(encoded, media_type.as_deref())?;
                if let Some(usage) = event.get("usage").filter(|usage| !usage.is_null()) {
                    // Each completed event carries the cumulative usage of the
                    // request; only the last one is applied, exactly once.
                    OpenrouterImageUsage::validate(usage)?;
                    self.usage = Some(usage.clone());
                }
                new_final_images = u64::from(self.finals.insert(payload_identity(encoded)));
                self.terminal = true;
            }
            "done" => self.terminal = true,
            "failed" => {
                self.terminal = true;
                self.failed = true;
            }
            _ => return Err(OpenrouterImagesError::InvalidResponse),
        }
        Ok(self.observation(new_final_images))
    }

    /// The stream-level `error` event ends the operation without a result.
    pub fn observe_error_event(&mut self) {
        self.terminal = true;
        self.failed = true;
    }

    fn observation(&self, new_final_images: u64) -> OpenrouterImagesStreamObservation {
        OpenrouterImagesStreamObservation {
            new_final_images,
            total_final_images: self.finals.len() as u64,
            preview_events: self.previews.len() as u64,
            text_events: self.text_events.len() as u64,
            terminal: self.terminal,
            failed: self.failed,
        }
    }

    pub fn total_final_images(&self) -> usize {
        self.finals.len()
    }

    pub fn preview_events(&self) -> usize {
        self.previews.len()
    }

    pub fn text_events(&self) -> usize {
        self.text_events.len()
    }

    pub fn terminal(&self) -> bool {
        self.terminal
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    /// Usage observation once the stream reached a terminal stage. Only the
    /// images actually delivered are counted, and the platform's cumulative
    /// usage is applied once.
    pub fn usage_observation(
        &self,
        identity: cyder_domain::usage::observation::UsageComponentIdentity,
        image_spec: Option<&cyder_domain::usage::observation::ImageSpec>,
    ) -> Result<cyder_domain::usage::observation::UsageComponentObservation, OpenrouterImagesError>
    {
        if !self.terminal {
            return Err(OpenrouterImagesError::InvalidResponse);
        }
        let mut observation = new_image_generation_observation(identity)?;
        observe_final_image_count(&mut observation, self.finals.len())?;
        observe_usage(&mut observation, self.usage.as_ref())?;
        // Identifier-free `completed` events carry no result ordinal; the
        // payload identity is the only stable, replay-proof ordinal available.
        for ordinal in 0..self.finals.len() {
            observe_final_image_result(
                &mut observation,
                "openrouter.images.stream",
                ordinal,
                cyder_domain::usage::observation::ImageResultSource::StreamEvent,
                image_spec,
            )?;
        }
        observation.observe_terminal();
        Ok(observation)
    }
}

#[cfg(test)]
mod tests;
