//! Typed downstream Images request and bounded multipart parsing.
use cyder_domain::usage::observation::UsageProducerProfile;

use std::collections::{BTreeMap, BTreeSet};

use bytes::Bytes;
use serde::{Deserialize, Serialize, de};
use thiserror::Error;

pub const MAX_IMAGES_MULTIPART_PARTS: usize = 64;
pub const MAX_IMAGES_MULTIPART_HEADER_BYTES: usize = 16 * 1024;
pub const MAX_IMAGES_TEXT_FIELD_BYTES: usize = 16 * 1024;
pub const MAX_IMAGES_EXTENSION_FIELDS: usize = 32;
pub const MAX_IMAGES_EXTENSION_KEY_BYTES: usize = 128;
pub const MAX_IMAGES_EXTENSION_VALUE_BYTES: usize = 16 * 1024;
pub const MAX_IMAGES_EXTENSION_TOTAL_BYTES: usize = 64 * 1024;

/// Opaque candidate fields survive downstream parsing so the selected channel
/// can apply its own closed extension contract. This carrier is deliberately
/// bounded and does not itself authorize any field.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ImagesRequestExtensions {
    fields: BTreeMap<String, serde_json::Value>,
    multipart_text: bool,
}

impl ImagesRequestExtensions {
    pub fn get(&self, name: &str) -> Option<&serde_json::Value> {
        self.fields.get(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &serde_json::Value)> {
        self.fields
            .iter()
            .map(|(name, value)| (name.as_str(), value))
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    pub fn is_multipart_text(&self) -> bool {
        self.multipart_text
    }

    fn try_from_fields(
        fields: BTreeMap<String, serde_json::Value>,
        multipart_text: bool,
    ) -> Result<Self, ImagesRequestError> {
        if fields.len() > MAX_IMAGES_EXTENSION_FIELDS {
            return Err(ImagesRequestError::TooManyOrLargeExtensions);
        }
        let mut total = 0usize;
        for (name, value) in &fields {
            if name.is_empty()
                || name.len() > MAX_IMAGES_EXTENSION_KEY_BYTES
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
            {
                return Err(ImagesRequestError::InvalidExtension);
            }
            let value_len = serde_json::to_vec(value)
                .map_err(|_| ImagesRequestError::InvalidExtension)?
                .len();
            if value_len > MAX_IMAGES_EXTENSION_VALUE_BYTES {
                return Err(ImagesRequestError::TooManyOrLargeExtensions);
            }
            total = total
                .checked_add(name.len())
                .and_then(|total| total.checked_add(value_len))
                .ok_or(ImagesRequestError::TooManyOrLargeExtensions)?;
        }
        if total > MAX_IMAGES_EXTENSION_TOTAL_BYTES {
            return Err(ImagesRequestError::TooManyOrLargeExtensions);
        }
        Ok(Self {
            fields,
            multipart_text,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ImagesOperation {
    Generation,
    Edit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ImageReference {
    RemoteUrl(String),
    DataUrl(String),
    FileId(String),
    MultipartPart(usize),
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
enum JsonImageReference {
    String(String),
    Object(JsonImageReferenceObject),
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct JsonImageReferenceObject {
    #[serde(default)]
    image_url: Option<String>,
    #[serde(default)]
    file_id: Option<String>,
}

impl JsonImageReference {
    fn normalize(self) -> Result<ImageReference, ImagesRequestError> {
        let value = match self {
            Self::String(value) => {
                if value.starts_with("https://") || value.starts_with("http://") {
                    return bounded_reference(value, ImageReference::RemoteUrl);
                }
                if value.starts_with("data:") {
                    return bounded_reference(value, ImageReference::DataUrl);
                }
                return bounded_reference(value, ImageReference::FileId);
            }
            Self::Object(value) => {
                let count =
                    usize::from(value.image_url.is_some()) + usize::from(value.file_id.is_some());
                if count != 1 {
                    return Err(ImagesRequestError::InvalidReference);
                }
                if let Some(value) = value.image_url {
                    if value.starts_with("https://") || value.starts_with("http://") {
                        return bounded_reference(value, ImageReference::RemoteUrl);
                    }
                    if value.starts_with("data:") {
                        return bounded_reference(value, ImageReference::DataUrl);
                    }
                    return Err(ImagesRequestError::InvalidReference);
                }
                value.file_id.expect("exactly one reference field")
            }
        };
        bounded_reference(value, ImageReference::FileId)
    }
}

fn bounded_reference(
    value: String,
    build: impl FnOnce(String) -> ImageReference,
) -> Result<ImageReference, ImagesRequestError> {
    if value.is_empty() || value.len() > 16 * 1024 * 1024 || value.chars().any(char::is_control) {
        Err(ImagesRequestError::InvalidReference)
    } else {
        Ok(build(value))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct JsonImagesRequest {
    model: String,
    prompt: String,
    #[serde(default)]
    image: Option<serde_json::Value>,
    #[serde(default)]
    images: Option<serde_json::Value>,
    #[serde(default)]
    mask: Option<JsonImageReference>,
    #[serde(default)]
    n: Option<u32>,
    #[serde(default)]
    size: Option<String>,
    #[serde(default)]
    quality: Option<String>,
    #[serde(default)]
    output_format: Option<String>,
    #[serde(default)]
    background: Option<String>,
    #[serde(default)]
    stream: Option<bool>,
    #[serde(flatten)]
    extensions: BTreeMap<String, serde_json::Value>,
}

struct UniqueJsonObject(serde_json::Map<String, serde_json::Value>);

impl<'de> Deserialize<'de> for UniqueJsonObject {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct UniqueObjectVisitor;

        impl<'de> de::Visitor<'de> for UniqueObjectVisitor {
            type Value = UniqueJsonObject;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON object with unique top-level fields")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: de::MapAccess<'de>,
            {
                let mut fields = serde_json::Map::new();
                while let Some(name) = map.next_key::<String>()? {
                    if fields.contains_key(&name) {
                        return Err(de::Error::custom(format!(
                            "duplicate top-level field {name}"
                        )));
                    }
                    fields.insert(name, map.next_value()?);
                }
                Ok(UniqueJsonObject(fields))
            }
        }

        deserializer.deserialize_map(UniqueObjectVisitor)
    }
}

fn parse_unique_json_object(
    body: &[u8],
) -> Result<serde_json::Map<String, serde_json::Value>, ImagesRequestError> {
    let mut deserializer = serde_json::Deserializer::from_slice(body);
    let object = UniqueJsonObject::deserialize(&mut deserializer)
        .map_err(|_| ImagesRequestError::InvalidJson)?;
    deserializer
        .end()
        .map_err(|_| ImagesRequestError::InvalidJson)?;
    Ok(object.0)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ImagesRequest {
    pub operation: ImagesOperation,
    pub model: String,
    pub prompt: String,
    pub images: Vec<ImageReference>,
    pub mask: Option<ImageReference>,
    pub n: Option<u32>,
    pub size: Option<String>,
    pub quality: Option<String>,
    pub output_format: Option<String>,
    pub background: Option<String>,
    pub stream: Option<bool>,
    pub extensions: ImagesRequestExtensions,
}

impl ImagesRequest {
    pub fn parse_json(operation: ImagesOperation, body: &[u8]) -> Result<Self, ImagesRequestError> {
        let object = parse_unique_json_object(body)?;
        let input = serde_json::from_value::<JsonImagesRequest>(serde_json::Value::Object(object))
            .map_err(|_| ImagesRequestError::InvalidJson)?;
        if input.image.is_some() && input.images.is_some() {
            return Err(ImagesRequestError::ConflictingImageFields);
        }
        let images = match input.image.or(input.images) {
            None => Vec::new(),
            Some(serde_json::Value::Array(values)) => values
                .into_iter()
                .map(|value| {
                    serde_json::from_value::<JsonImageReference>(value)
                        .map_err(|_| ImagesRequestError::InvalidReference)?
                        .normalize()
                })
                .collect::<Result<Vec<_>, _>>()?,
            Some(value) => vec![
                serde_json::from_value::<JsonImageReference>(value)
                    .map_err(|_| ImagesRequestError::InvalidReference)?
                    .normalize()?,
            ],
        };
        let mask = input.mask.map(JsonImageReference::normalize).transpose()?;
        Self::validated(
            operation,
            input.model,
            input.prompt,
            images,
            mask,
            input.n,
            input.size,
            input.quality,
            input.output_format,
            input.background,
            input.stream,
            ImagesRequestExtensions::try_from_fields(input.extensions, false)?,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn validated(
        operation: ImagesOperation,
        model: String,
        prompt: String,
        images: Vec<ImageReference>,
        mask: Option<ImageReference>,
        n: Option<u32>,
        size: Option<String>,
        quality: Option<String>,
        output_format: Option<String>,
        background: Option<String>,
        stream: Option<bool>,
        extensions: ImagesRequestExtensions,
    ) -> Result<Self, ImagesRequestError> {
        if model.trim().is_empty()
            || model.trim() != model
            || model.len() > 512
            || prompt.trim().is_empty()
            || prompt.len() > MAX_IMAGES_TEXT_FIELD_BYTES
            || n == Some(0)
            || images.len() > 32
            || matches!(operation, ImagesOperation::Generation)
                && (!images.is_empty() || mask.is_some())
            || matches!(operation, ImagesOperation::Edit) && images.is_empty()
            || mask.is_some() && !matches!(operation, ImagesOperation::Edit)
        {
            return Err(ImagesRequestError::InvalidShape);
        }
        for value in [&size, &quality, &output_format, &background] {
            if value.as_ref().is_some_and(|value| {
                value.is_empty() || value.len() > 128 || value.chars().any(char::is_control)
            }) {
                return Err(ImagesRequestError::InvalidShape);
            }
        }
        Ok(Self {
            operation,
            model,
            prompt,
            images,
            mask,
            n,
            size,
            quality,
            output_format,
            background,
            stream,
            extensions,
        })
    }
}

#[derive(Clone, Debug)]
pub struct MultipartImagesRequest {
    pub request: ImagesRequest,
    /// Shares the original request allocation; each item is a `Bytes::slice`.
    pub attachments: Vec<MultipartAttachment>,
}

#[derive(Clone, Debug)]
pub struct MultipartAttachment {
    pub field_name: String,
    pub filename: String,
    pub content_type: Option<String>,
    pub body: Bytes,
}

impl MultipartImagesRequest {
    pub fn parse_edit(content_type: &str, raw: Bytes) -> Result<Self, ImagesRequestError> {
        let boundary = parse_boundary(content_type)?;
        let parts = parse_parts(&raw, &boundary)?;
        let mut scalars = BTreeMap::new();
        let mut attachments = Vec::new();
        let mut image_style = None;
        let mut image_refs = Vec::new();
        let mut mask_ref = None;
        let mut extension_fields = BTreeMap::new();
        for part in parts {
            match part.filename {
                Some(filename) => {
                    if !matches!(part.name.as_str(), "image" | "image[]" | "mask") {
                        return Err(ImagesRequestError::UnknownFileField);
                    }
                    if part.body.is_empty() || filename.is_empty() {
                        return Err(ImagesRequestError::EmptyRequiredField);
                    }
                    if part.name == "image" || part.name == "image[]" {
                        if image_style
                            .replace(part.name.clone())
                            .is_some_and(|old| old != part.name)
                        {
                            return Err(ImagesRequestError::ConflictingImageFields);
                        }
                    } else if mask_ref.is_some() {
                        return Err(ImagesRequestError::DuplicateField);
                    }
                    let index = attachments.len();
                    attachments.push(MultipartAttachment {
                        field_name: part.name.clone(),
                        filename,
                        content_type: part.content_type,
                        body: part.body,
                    });
                    if part.name == "mask" {
                        mask_ref = Some(ImageReference::MultipartPart(index));
                    } else {
                        image_refs.push(ImageReference::MultipartPart(index));
                    }
                }
                None => {
                    if !matches!(
                        part.name.as_str(),
                        "model"
                            | "prompt"
                            | "n"
                            | "size"
                            | "quality"
                            | "output_format"
                            | "background"
                            | "stream"
                    ) {
                        if extension_fields
                            .insert(
                                part.name,
                                serde_json::Value::String(
                                    std::str::from_utf8(&part.body)
                                        .map_err(|_| ImagesRequestError::InvalidUtf8)?
                                        .to_owned(),
                                ),
                            )
                            .is_some()
                        {
                            return Err(ImagesRequestError::DuplicateField);
                        }
                    } else if scalars.insert(part.name, part.body).is_some() {
                        return Err(ImagesRequestError::DuplicateField);
                    }
                }
            }
        }
        let text = |name: &str| -> Result<Option<String>, ImagesRequestError> {
            scalars
                .get(name)
                .map(|value| {
                    if value.is_empty() || value.len() > MAX_IMAGES_TEXT_FIELD_BYTES {
                        return Err(ImagesRequestError::EmptyRequiredField);
                    }
                    std::str::from_utf8(value)
                        .map(str::to_owned)
                        .map_err(|_| ImagesRequestError::InvalidUtf8)
                })
                .transpose()
        };
        let model = text("model")?.ok_or(ImagesRequestError::EmptyRequiredField)?;
        let prompt = text("prompt")?.ok_or(ImagesRequestError::EmptyRequiredField)?;
        let n = text("n")?
            .map(|value| value.parse())
            .transpose()
            .map_err(|_| ImagesRequestError::InvalidShape)?;
        let stream = text("stream")?
            .map(|value| match value.as_str() {
                "true" => Ok(true),
                "false" => Ok(false),
                _ => Err(ImagesRequestError::InvalidShape),
            })
            .transpose()?;
        let request = ImagesRequest::validated(
            ImagesOperation::Edit,
            model,
            prompt,
            image_refs,
            mask_ref,
            n,
            text("size")?,
            text("quality")?,
            text("output_format")?,
            text("background")?,
            stream,
            ImagesRequestExtensions::try_from_fields(extension_fields, true)?,
        )?;
        Ok(Self {
            request,
            attachments,
        })
    }
}

struct RawPart {
    name: String,
    filename: Option<String>,
    content_type: Option<String>,
    body: Bytes,
}

fn parse_boundary(content_type: &str) -> Result<Vec<u8>, ImagesRequestError> {
    let mut segments = content_type.split(';').map(str::trim);
    if segments.next() != Some("multipart/form-data") {
        return Err(ImagesRequestError::UnsupportedContentType);
    }
    let boundary = segments
        .find_map(|segment| segment.strip_prefix("boundary="))
        .map(|value| value.trim_matches('"'))
        .filter(|value| {
            !value.is_empty()
                && value.len() <= 70
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic() && byte != b'"')
        })
        .ok_or(ImagesRequestError::InvalidBoundary)?;
    Ok(boundary.as_bytes().to_vec())
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|offset| from + offset)
}

fn parse_parts(raw: &Bytes, boundary: &[u8]) -> Result<Vec<RawPart>, ImagesRequestError> {
    let marker = [b"--".as_slice(), boundary].concat();
    if !raw.starts_with(&marker) {
        return Err(ImagesRequestError::InvalidBoundary);
    }
    let mut cursor = marker.len();
    let mut parts = Vec::new();
    loop {
        if raw.get(cursor..cursor + 2) == Some(b"--") {
            if raw
                .get(cursor + 2..)
                .is_some_and(|tail| tail.is_empty() || tail == b"\r\n")
            {
                return Ok(parts);
            }
            return Err(ImagesRequestError::InvalidBoundary);
        }
        if raw.get(cursor..cursor + 2) != Some(b"\r\n") {
            return Err(ImagesRequestError::InvalidBoundary);
        }
        cursor += 2;
        let header_end = find(raw, b"\r\n\r\n", cursor).ok_or(ImagesRequestError::InvalidPart)?;
        if header_end - cursor > MAX_IMAGES_MULTIPART_HEADER_BYTES
            || parts.len() >= MAX_IMAGES_MULTIPART_PARTS
        {
            return Err(ImagesRequestError::TooManyOrLargeParts);
        }
        let headers = std::str::from_utf8(&raw[cursor..header_end])
            .map_err(|_| ImagesRequestError::InvalidUtf8)?;
        let (name, filename, content_type) = parse_part_headers(headers)?;
        let body_start = header_end + 4;
        let next_marker = [b"\r\n--".as_slice(), boundary].concat();
        let body_end =
            find(raw, &next_marker, body_start).ok_or(ImagesRequestError::InvalidBoundary)?;
        parts.push(RawPart {
            name,
            filename,
            content_type,
            body: raw.slice(body_start..body_end),
        });
        cursor = body_end + 2 + marker.len();
    }
}

fn parse_part_headers(
    headers: &str,
) -> Result<(String, Option<String>, Option<String>), ImagesRequestError> {
    let mut disposition = None;
    let mut content_type = None;
    for line in headers.split("\r\n") {
        let (name, value) = line
            .split_once(':')
            .ok_or(ImagesRequestError::InvalidPart)?;
        match name.to_ascii_lowercase().as_str() {
            "content-disposition" if disposition.replace(value.trim()).is_none() => {}
            "content-type" if content_type.replace(value.trim().to_owned()).is_none() => {}
            _ => return Err(ImagesRequestError::InvalidPart),
        }
    }
    let disposition = disposition.ok_or(ImagesRequestError::InvalidPart)?;
    let mut tokens = disposition.split(';').map(str::trim);
    if tokens.next() != Some("form-data") {
        return Err(ImagesRequestError::InvalidPart);
    }
    let mut name = None;
    let mut filename = None;
    for token in tokens {
        if let Some(value) = token.strip_prefix("name=") {
            if name.replace(value.trim_matches('"').to_owned()).is_some() {
                return Err(ImagesRequestError::InvalidPart);
            }
        } else if let Some(value) = token.strip_prefix("filename=") {
            if filename
                .replace(value.trim_matches('"').to_owned())
                .is_some()
            {
                return Err(ImagesRequestError::InvalidPart);
            }
        } else {
            return Err(ImagesRequestError::InvalidPart);
        }
    }
    let name = name
        .filter(|value| !value.is_empty())
        .ok_or(ImagesRequestError::InvalidPart)?;
    Ok((name, filename, content_type))
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ImagesRequestError {
    #[error("invalid Images JSON request")]
    InvalidJson,
    #[error("invalid Images request shape")]
    InvalidShape,
    #[error("invalid image reference")]
    InvalidReference,
    #[error("unsupported Images content type")]
    UnsupportedContentType,
    #[error("invalid multipart boundary")]
    InvalidBoundary,
    #[error("invalid multipart part")]
    InvalidPart,
    #[error("multipart request contains too many parts or oversized headers")]
    TooManyOrLargeParts,
    #[error("multipart text is not UTF-8")]
    InvalidUtf8,
    #[error("duplicate single-value multipart field")]
    DuplicateField,
    #[error("image and image[] cannot be mixed")]
    ConflictingImageFields,
    #[error("unknown multipart file field")]
    UnknownFileField,
    #[error("invalid Images extension field")]
    InvalidExtension,
    #[error("Images extensions exceed their field or byte limit")]
    TooManyOrLargeExtensions,
    #[error("required multipart field is empty or missing")]
    EmptyRequiredField,
}

#[derive(Clone, Debug)]
pub struct MaterializedImagesRequest {
    pub content_type: String,
    pub body: Bytes,
}

pub fn materialize_openai_images_request(
    request: &ImagesRequest,
    upstream_model: &str,
    attachments: &[MultipartAttachment],
) -> Result<MaterializedImagesRequest, ImagesRequestError> {
    if upstream_model.trim().is_empty() || upstream_model.chars().any(char::is_control) {
        return Err(ImagesRequestError::InvalidShape);
    }
    if attachments.is_empty() {
        let references = request
            .images
            .iter()
            .map(reference_json)
            .collect::<Result<Vec<_>, _>>()?;
        let mut value = serde_json::Map::new();
        value.insert(
            "model".into(),
            serde_json::Value::String(upstream_model.into()),
        );
        value.insert(
            "prompt".into(),
            serde_json::Value::String(request.prompt.clone()),
        );
        if !references.is_empty() {
            value.insert("image".into(), serde_json::Value::Array(references));
        }
        if let Some(mask) = &request.mask {
            value.insert("mask".into(), reference_json(mask)?);
        }
        insert_optional(&mut value, "n", request.n.map(serde_json::Value::from));
        insert_optional(
            &mut value,
            "size",
            request.size.clone().map(serde_json::Value::String),
        );
        insert_optional(
            &mut value,
            "quality",
            request.quality.clone().map(serde_json::Value::String),
        );
        insert_optional(
            &mut value,
            "output_format",
            request.output_format.clone().map(serde_json::Value::String),
        );
        insert_optional(
            &mut value,
            "background",
            request.background.clone().map(serde_json::Value::String),
        );
        insert_optional(
            &mut value,
            "stream",
            request.stream.map(serde_json::Value::Bool),
        );
        let body = serde_json::to_vec(&serde_json::Value::Object(value))
            .map(Bytes::from)
            .map_err(|_| ImagesRequestError::InvalidShape)?;
        return Ok(MaterializedImagesRequest {
            content_type: "application/json".into(),
            body,
        });
    }
    if request.operation != ImagesOperation::Edit
        || request
            .images
            .iter()
            .chain(request.mask.iter())
            .any(|reference| !matches!(reference, ImageReference::MultipartPart(_)))
    {
        return Err(ImagesRequestError::InvalidShape);
    }
    let boundary = multipart_output_boundary(request, upstream_model, attachments);
    let mut body = Vec::new();
    push_text_part(&mut body, &boundary, "model", upstream_model);
    push_text_part(&mut body, &boundary, "prompt", &request.prompt);
    if let Some(value) = request.n {
        push_text_part(&mut body, &boundary, "n", &value.to_string());
    }
    if let Some(value) = &request.size {
        push_text_part(&mut body, &boundary, "size", value);
    }
    if let Some(value) = &request.quality {
        push_text_part(&mut body, &boundary, "quality", value);
    }
    if let Some(value) = &request.output_format {
        push_text_part(&mut body, &boundary, "output_format", value);
    }
    if let Some(value) = &request.background {
        push_text_part(&mut body, &boundary, "background", value);
    }
    if let Some(value) = request.stream {
        push_text_part(
            &mut body,
            &boundary,
            "stream",
            if value { "true" } else { "false" },
        );
    }
    let referenced = request
        .images
        .iter()
        .chain(request.mask.iter())
        .filter_map(|reference| match reference {
            ImageReference::MultipartPart(index) => Some(*index),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    if referenced.len() != attachments.len()
        || referenced.iter().any(|index| *index >= attachments.len())
    {
        return Err(ImagesRequestError::InvalidShape);
    }
    for index in referenced {
        let attachment = &attachments[index];
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\n",
                attachment.field_name,
                safe_filename(&attachment.filename)?
            )
            .as_bytes(),
        );
        if let Some(content_type) = &attachment.content_type {
            if content_type.chars().any(|character| character.is_control()) {
                return Err(ImagesRequestError::InvalidPart);
            }
            body.extend_from_slice(format!("Content-Type: {content_type}\r\n").as_bytes());
        }
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(&attachment.body);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    Ok(MaterializedImagesRequest {
        content_type: format!("multipart/form-data; boundary={boundary}"),
        body: Bytes::from(body),
    })
}

fn insert_optional(
    map: &mut serde_json::Map<String, serde_json::Value>,
    key: &str,
    value: Option<serde_json::Value>,
) {
    if let Some(value) = value {
        map.insert(key.to_owned(), value);
    }
}

fn reference_json(reference: &ImageReference) -> Result<serde_json::Value, ImagesRequestError> {
    match reference {
        ImageReference::RemoteUrl(value)
        | ImageReference::DataUrl(value)
        | ImageReference::FileId(value) => Ok(serde_json::Value::String(value.clone())),
        ImageReference::MultipartPart(_) => Err(ImagesRequestError::InvalidShape),
    }
}

fn multipart_output_boundary(
    request: &ImagesRequest,
    upstream_model: &str,
    attachments: &[MultipartAttachment],
) -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(upstream_model.as_bytes());
    if let Ok(request) = serde_json::to_vec(request) {
        digest.update(request);
    }
    for attachment in attachments {
        digest.update(&attachment.body);
    }
    let hex = digest
        .finalize()
        .iter()
        .take(12)
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("cyder-{hex}")
}

fn push_text_part(body: &mut Vec<u8>, boundary: &str, name: &str, value: &str) {
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        )
        .as_bytes(),
    );
}

fn safe_filename(value: &str) -> Result<&str, ImagesRequestError> {
    if value.is_empty()
        || value
            .chars()
            .any(|character| character.is_control() || matches!(character, '"' | '\\'))
    {
        Err(ImagesRequestError::InvalidPart)
    } else {
        Ok(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct NativeImageOutput {
    #[serde(default)]
    pub b64_json: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub revised_prompt: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct NativeImagesResponse {
    pub created: i64,
    pub data: Vec<NativeImageOutput>,
    #[serde(default)]
    pub usage: Option<serde_json::Value>,
}

impl NativeImagesResponse {
    pub fn parse(body: &[u8]) -> Result<Self, ImagesResponseError> {
        let value =
            serde_json::from_slice::<Self>(body).map_err(|_| ImagesResponseError::InvalidJson)?;
        value.validate()
    }

    pub(crate) fn validate(self) -> Result<Self, ImagesResponseError> {
        if self.created < 0
            || self.data.is_empty()
            || self
                .data
                .iter()
                .any(|output| output.b64_json.is_some() == output.url.is_some())
        {
            return Err(ImagesResponseError::InvalidTerminalResponse);
        }
        Ok(self)
    }
}

pub fn observe_native_images_usage(
    identity: cyder_domain::usage::observation::UsageComponentIdentity,
    profile: cyder_domain::usage::observation::UsageProducerProfile,
    response: &NativeImagesResponse,
    image_spec: Option<&cyder_domain::usage::observation::ImageSpec>,
) -> Result<cyder_domain::usage::observation::UsageComponentObservation, ImagesResponseError> {
    observe_native_images_usage_inner(identity, profile, response, image_spec, false)
}

pub fn observe_xai_images_usage(
    identity: cyder_domain::usage::observation::UsageComponentIdentity,
    response: &NativeImagesResponse,
    image_spec: Option<&cyder_domain::usage::observation::ImageSpec>,
) -> Result<cyder_domain::usage::observation::UsageComponentObservation, ImagesResponseError> {
    observe_native_images_usage_inner(
        identity,
        cyder_domain::usage::observation::UsageProducerProfile::OpenAiImages,
        response,
        image_spec,
        true,
    )
}

fn observe_native_images_usage_inner(
    identity: cyder_domain::usage::observation::UsageComponentIdentity,
    profile: cyder_domain::usage::observation::UsageProducerProfile,
    response: &NativeImagesResponse,
    image_spec: Option<&cyder_domain::usage::observation::ImageSpec>,
    xai: bool,
) -> Result<cyder_domain::usage::observation::UsageComponentObservation, ImagesResponseError> {
    use cyder_domain::usage::observation::{
        IMAGE_OUTPUT_FINAL, ImageResultClass, ImageResultIdentity, ImageResultSource,
        TOKEN_INPUT_STANDARD, UsageAccountingRole, UsageCache, UsageDirection, UsageMeasure,
        UsageModality, UsageObservationScope, UsageObservationSemantics, UsagePurpose,
        UsageQuantityKey, UsageQuantitySource,
    };
    let mut observation =
        cyder_domain::usage::observation::UsageComponentObservation::new(identity, profile)
            .map_err(|_| ImagesResponseError::InvalidUsage)?;
    observation
        .observe_quantity(
            IMAGE_OUTPUT_FINAL,
            u64::try_from(response.data.len()).map_err(|_| ImagesResponseError::Overflow)?,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .map_err(|_| ImagesResponseError::InvalidUsage)?;
    if let Some(usage) = response.usage.as_ref() {
        let input_image = UsageQuantityKey {
            measure: UsageMeasure::Token,
            direction: UsageDirection::Input,
            modality: UsageModality::Image,
            cache: UsageCache::Uncached,
            purpose: UsagePurpose::Standard,
            scope: UsageObservationScope::Component,
        };
        let input_all = UsageQuantityKey {
            modality: UsageModality::All,
            cache: UsageCache::Aggregate,
            ..TOKEN_INPUT_STANDARD
        };
        let input_provider_total = UsageQuantityKey {
            purpose: UsagePurpose::ProviderTotal,
            ..input_all
        };
        let output_image = UsageQuantityKey {
            measure: UsageMeasure::Token,
            direction: UsageDirection::Output,
            modality: UsageModality::Image,
            cache: UsageCache::NotApplicable,
            purpose: UsagePurpose::Standard,
            scope: UsageObservationScope::Component,
        };
        let input_total = usage
            .get("input_tokens")
            .and_then(serde_json::Value::as_u64);
        let input_details = usage.get("input_tokens_details");
        let input_text = input_details
            .and_then(|details| details.get("text_tokens"))
            .and_then(serde_json::Value::as_u64);
        let input_images = input_details
            .and_then(|details| details.get("image_tokens"))
            .and_then(serde_json::Value::as_u64);

        if input_text.is_some() || input_images.is_some() {
            if let Some(total) = input_total {
                observation
                    .observe_quantity(
                        input_provider_total,
                        total,
                        UsageQuantitySource::ProviderReported,
                        UsageAccountingRole::ReconciliationTotal,
                        UsageObservationSemantics::TerminalAbsolute,
                    )
                    .map_err(|_| ImagesResponseError::InvalidUsage)?;
            }
            if let Some(text) = input_text {
                observation
                    .observe_quantity(
                        TOKEN_INPUT_STANDARD,
                        text,
                        UsageQuantitySource::ProviderReported,
                        UsageAccountingRole::Chargeable,
                        UsageObservationSemantics::TerminalAbsolute,
                    )
                    .map_err(|_| ImagesResponseError::InvalidUsage)?;
            }
            if let Some(images) = input_images {
                observation
                    .observe_quantity(
                        input_image,
                        images,
                        UsageQuantitySource::ProviderReported,
                        UsageAccountingRole::Chargeable,
                        UsageObservationSemantics::TerminalAbsolute,
                    )
                    .map_err(|_| ImagesResponseError::InvalidUsage)?;
            }
            match (input_total, input_text, input_images) {
                (Some(total), Some(text), Some(images))
                    if text.checked_add(images) != Some(total) =>
                {
                    return Err(ImagesResponseError::InvalidUsage);
                }
                (Some(_), Some(_), None) => observation
                    .derive_residual(
                        input_provider_total,
                        &[TOKEN_INPUT_STANDARD],
                        input_image,
                        UsageAccountingRole::Chargeable,
                    )
                    .map_err(|_| ImagesResponseError::InvalidUsage)?,
                (Some(_), None, Some(_)) => observation
                    .derive_residual(
                        input_provider_total,
                        &[input_image],
                        TOKEN_INPUT_STANDARD,
                        UsageAccountingRole::Chargeable,
                    )
                    .map_err(|_| ImagesResponseError::InvalidUsage)?,
                _ => {}
            }
        } else if let Some(total) = input_total {
            observation
                .observe_quantity(
                    input_all,
                    total,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .map_err(|_| ImagesResponseError::InvalidUsage)?;
        }
        if xai {
            observe_xai_output_tokens(&mut observation, usage, output_image)?;
        } else if let Some(quantity) = usage
            .get("output_tokens")
            .and_then(serde_json::Value::as_u64)
        {
            observation
                .observe_quantity(
                    output_image,
                    quantity,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .map_err(|_| ImagesResponseError::InvalidUsage)?;
        }
    }
    for (index, _) in response.data.iter().enumerate() {
        observation
            .observe_image_result(
                ImageResultIdentity::new("openai.images.data", (index + 1).to_string())
                    .map_err(|_| ImagesResponseError::InvalidUsage)?,
                ImageResultClass::Final,
                ImageResultSource::ProviderResponse,
                image_spec.cloned(),
                true,
                false,
            )
            .map_err(|_| ImagesResponseError::InvalidUsage)?;
    }
    observation.observe_terminal();
    Ok(observation)
}

fn observe_xai_output_tokens(
    observation: &mut cyder_domain::usage::observation::UsageComponentObservation,
    usage: &serde_json::Value,
    output_image: cyder_domain::usage::observation::UsageQuantityKey,
) -> Result<(), ImagesResponseError> {
    use cyder_domain::usage::observation::{
        TOKEN_OUTPUT_STANDARD, UsageAccountingRole, UsageCache, UsageModality,
        UsageObservationSemantics, UsagePurpose, UsageQuantityKey, UsageQuantitySource,
        UsageUnknownReason,
    };
    let total = usage
        .get("output_tokens")
        .and_then(serde_json::Value::as_u64);
    let details = usage.get("output_tokens_details");
    let image = details
        .and_then(|value| value.get("image_tokens"))
        .and_then(serde_json::Value::as_u64);
    let text = details
        .and_then(|value| value.get("text_tokens"))
        .and_then(serde_json::Value::as_u64);
    let reasoning = details
        .and_then(|value| value.get("reasoning_tokens"))
        .and_then(serde_json::Value::as_u64);
    let reported = UsageQuantitySource::ProviderReported;
    let chargeable = UsageAccountingRole::Chargeable;
    let terminal = UsageObservationSemantics::TerminalAbsolute;
    let output_all = UsageQuantityKey {
        modality: UsageModality::All,
        cache: UsageCache::Aggregate,
        ..TOKEN_OUTPUT_STANDARD
    };
    let output_provider_total = UsageQuantityKey {
        purpose: UsagePurpose::ProviderTotal,
        ..output_all
    };
    let reasoning_detail = UsageQuantityKey {
        purpose: UsagePurpose::Reasoning,
        ..TOKEN_OUTPUT_STANDARD
    };

    if image.is_none() && text.is_none() && reasoning.is_none() {
        if let Some(total) = total {
            observation
                .observe_quantity(output_all, total, reported, chargeable, terminal)
                .map_err(|_| ImagesResponseError::InvalidUsage)?;
        }
        return Ok(());
    }
    if let Some(total) = total {
        observation
            .observe_quantity(
                output_provider_total,
                total,
                reported,
                UsageAccountingRole::ReconciliationTotal,
                terminal,
            )
            .map_err(|_| ImagesResponseError::InvalidUsage)?;
    }
    if let Some(reasoning) = reasoning {
        observation
            .observe_quantity(
                reasoning_detail,
                reasoning,
                reported,
                UsageAccountingRole::Detail,
                terminal,
            )
            .map_err(|_| ImagesResponseError::InvalidUsage)?;
    }
    if let Some(image) = image {
        observation
            .observe_quantity(output_image, image, reported, chargeable, terminal)
            .map_err(|_| ImagesResponseError::InvalidUsage)?;
    }

    let text_with_reasoning = match (text, reasoning) {
        (Some(text), Some(reasoning)) => text.checked_add(reasoning),
        _ => None,
    };
    if let (Some(total), Some(image)) = (total, image) {
        let remaining = total.checked_sub(image);
        let known_text_minimum = text.unwrap_or(0).checked_add(reasoning.unwrap_or(0));
        let conflicting = match (remaining, known_text_minimum) {
            (Some(remaining), Some(minimum)) if text.is_some() && reasoning.is_some() => {
                remaining != minimum
            }
            (Some(remaining), Some(minimum)) => minimum > remaining,
            _ => true,
        };
        if conflicting {
            for key in [TOKEN_OUTPUT_STANDARD, output_image] {
                observation
                    .mark_unknown(key, chargeable, UsageUnknownReason::ConflictingObservation)
                    .map_err(|_| ImagesResponseError::InvalidUsage)?;
            }
        } else {
            observation
                .derive_residual(
                    output_provider_total,
                    &[output_image],
                    TOKEN_OUTPUT_STANDARD,
                    chargeable,
                )
                .map_err(|_| ImagesResponseError::InvalidUsage)?;
        }
    } else if let Some(text_with_reasoning) = text_with_reasoning {
        observation
            .observe_quantity(
                TOKEN_OUTPUT_STANDARD,
                text_with_reasoning,
                UsageQuantitySource::CalculatedResidual,
                chargeable,
                terminal,
            )
            .map_err(|_| ImagesResponseError::InvalidUsage)?;
        if total.is_some() {
            observation
                .derive_residual(
                    output_provider_total,
                    &[TOKEN_OUTPUT_STANDARD],
                    output_image,
                    chargeable,
                )
                .map_err(|_| ImagesResponseError::InvalidUsage)?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeImagesStreamKind {
    Generation,
    Edit,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeImagesStreamReducer {
    kind: Option<NativeImagesStreamKind>,
    final_ids: BTreeSet<String>,
    terminal_seen: bool,
    preview_events: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeImagesStreamObservation {
    pub new_final_images: u64,
    pub total_final_images: u64,
    pub preview_events: u64,
    pub terminal: bool,
}

impl NativeImagesStreamReducer {
    pub fn observe_json(
        &mut self,
        body: &[u8],
    ) -> Result<NativeImagesStreamObservation, ImagesResponseError> {
        let value: serde_json::Value =
            serde_json::from_slice(body).map_err(|_| ImagesResponseError::InvalidJson)?;
        let event = value
            .get("type")
            .and_then(serde_json::Value::as_str)
            .ok_or(ImagesResponseError::InvalidStreamEvent)?;
        let (kind, stage) = event
            .split_once('.')
            .ok_or(ImagesResponseError::InvalidStreamEvent)?;
        let kind = match kind {
            "image_generation" => NativeImagesStreamKind::Generation,
            "image_edit" => NativeImagesStreamKind::Edit,
            _ => return Err(ImagesResponseError::InvalidStreamEvent),
        };
        if self
            .kind
            .replace(kind)
            .is_some_and(|previous| previous != kind)
        {
            return Err(ImagesResponseError::InvalidStreamEvent);
        }
        let mut new_final_images = 0;
        match stage {
            "partial_image" | "preview" => {
                self.preview_events = self
                    .preview_events
                    .checked_add(1)
                    .ok_or(ImagesResponseError::Overflow)?
            }
            "completed" | "final_image" => {
                let id = native_stream_image_identity(&value)?;
                new_final_images = u64::from(self.final_ids.insert(id));
                if stage == "completed" {
                    self.terminal_seen = true;
                }
            }
            "done" => self.terminal_seen = true,
            "failed" => self.terminal_seen = true,
            _ => return Err(ImagesResponseError::InvalidStreamEvent),
        }
        Ok(NativeImagesStreamObservation {
            new_final_images,
            total_final_images: self.final_ids.len() as u64,
            preview_events: self.preview_events,
            terminal: self.terminal_seen,
        })
    }

    pub fn usage_observation(
        &self,
        identity: cyder_domain::usage::observation::UsageComponentIdentity,
        image_spec: Option<&cyder_domain::usage::observation::ImageSpec>,
    ) -> Result<cyder_domain::usage::observation::UsageComponentObservation, ImagesResponseError>
    {
        use cyder_domain::usage::observation::{
            IMAGE_OUTPUT_FINAL, ImageResultClass, ImageResultIdentity, ImageResultSource,
            UsageAccountingRole, UsageObservationSemantics, UsageQuantitySource,
        };
        if !self.terminal_seen {
            return Err(ImagesResponseError::InvalidStreamEvent);
        }
        let mut usage = cyder_domain::usage::observation::UsageComponentObservation::new(
            identity,
            UsageProducerProfile::OpenAiImages,
        )
        .map_err(|_| ImagesResponseError::InvalidUsage)?;
        usage
            .observe_quantity(
                IMAGE_OUTPUT_FINAL,
                self.final_ids.len() as u64,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .map_err(|_| ImagesResponseError::InvalidUsage)?;
        for id in &self.final_ids {
            usage
                .observe_image_result(
                    ImageResultIdentity::new("openai.images.stream", id.clone())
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

fn native_stream_image_identity(value: &serde_json::Value) -> Result<String, ImagesResponseError> {
    if let Some(id) = value
        .get("id")
        .and_then(serde_json::Value::as_str)
        .filter(|id| !id.is_empty())
    {
        return Ok(id.to_owned());
    }
    if let Some(index) = value
        .get("output_index")
        .and_then(serde_json::Value::as_u64)
    {
        return Ok(format!("output:{index}"));
    }
    let payload = value
        .get("b64_json")
        .or_else(|| value.get("url"))
        .or_else(|| value.get("result"))
        .and_then(serde_json::Value::as_str)
        .filter(|payload| !payload.is_empty())
        .ok_or(ImagesResponseError::InvalidStreamEvent)?;
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(payload.as_bytes());
    Ok(format!(
        "sha256:{}",
        digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    ))
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ImagesResponseError {
    #[error("invalid Images response JSON")]
    InvalidJson,
    #[error("invalid Images terminal response")]
    InvalidTerminalResponse,
    #[error("invalid Images stream event")]
    InvalidStreamEvent,
    #[error("Images stream counter overflow")]
    Overflow,
    #[error("invalid Images usage observation")]
    InvalidUsage,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_generation_and_edit_have_distinct_shapes_and_reference_kinds() {
        let generation = ImagesRequest::parse_json(
            ImagesOperation::Generation,
            br#"{"model":"image-1","prompt":"draw","n":1}"#,
        )
        .unwrap();
        assert!(generation.images.is_empty());
        let edit = ImagesRequest::parse_json(ImagesOperation::Edit, br#"{"model":"image-1","prompt":"edit","images":[{"image_url":"https://example.test/a.png"},{"file_id":"file-1"}],"mask":{"image_url":"data:image/png;base64,AA=="}}"#).unwrap();
        assert!(matches!(edit.images[0], ImageReference::RemoteUrl(_)));
        assert!(matches!(edit.images[1], ImageReference::FileId(_)));
        assert!(matches!(edit.mask, Some(ImageReference::DataUrl(_))));
        assert!(
            ImagesRequest::parse_json(
                ImagesOperation::Generation,
                br#"{"model":"image-1","prompt":"draw","images":{"file_id":"file-1"}}"#
            )
            .is_err()
        );
        assert!(
            ImagesRequest::parse_json(
                ImagesOperation::Edit,
                br#"{"model":"image-1","prompt":"edit"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn json_extension_carrier_is_bounded_and_duplicate_fields_are_rejected() {
        let request = ImagesRequest::parse_json(
            ImagesOperation::Generation,
            br#"{"model":"image-1","prompt":"draw","vendor_note":"kept for channel validation"}"#,
        )
        .unwrap();
        assert_eq!(
            request.extensions.get("vendor_note"),
            Some(&serde_json::json!("kept for channel validation"))
        );
        for body in [
            br#"{"model":"image-1","model":"image-2","prompt":"draw"}"#.as_slice(),
            br#"{"model":"image-1","prompt":"draw","seed":1,"seed":2}"#.as_slice(),
            br#"{"model":"image-1","prompt":"draw","stream":"true"}"#.as_slice(),
            br#"{"model":"image-1","prompt":"draw","n":1.5}"#.as_slice(),
        ] {
            assert!(matches!(
                ImagesRequest::parse_json(ImagesOperation::Generation, body),
                Err(ImagesRequestError::InvalidJson)
            ));
        }
        let oversized = serde_json::to_vec(&serde_json::json!({
            "model": "image-1",
            "prompt": "draw",
            "vendor_note": "x".repeat(MAX_IMAGES_EXTENSION_VALUE_BYTES + 1),
        }))
        .unwrap();
        assert!(matches!(
            ImagesRequest::parse_json(ImagesOperation::Generation, &oversized),
            Err(ImagesRequestError::TooManyOrLargeExtensions)
        ));
    }

    fn multipart(parts: &[(&str, Option<&str>, &[u8])]) -> Bytes {
        let mut body = Vec::new();
        for (name, filename, value) in parts {
            body.extend_from_slice(b"--bound\r\nContent-Disposition: form-data; name=\"");
            body.extend_from_slice(name.as_bytes());
            body.extend_from_slice(b"\"");
            if let Some(filename) = filename {
                body.extend_from_slice(b"; filename=\"");
                body.extend_from_slice(filename.as_bytes());
                body.extend_from_slice(b"\"\r\nContent-Type: image/png");
            }
            body.extend_from_slice(b"\r\n\r\n");
            body.extend_from_slice(value);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(b"--bound--\r\n");
        Bytes::from(body)
    }

    #[test]
    fn multipart_edit_shares_attachment_bytes_and_rejects_ambiguous_fields() {
        let raw = multipart(&[
            ("model", None, b"image-1"),
            ("prompt", None, b"edit"),
            ("image[]", Some("a.png"), b"PNG-A"),
            ("image[]", Some("b.png"), b"PNG-B"),
            ("mask", Some("m.png"), b"MASK"),
        ]);
        let parsed =
            MultipartImagesRequest::parse_edit("multipart/form-data; boundary=bound", raw.clone())
                .unwrap();
        assert_eq!(parsed.attachments.len(), 3);
        assert_eq!(parsed.attachments[0].body, Bytes::from_static(b"PNG-A"));
        assert!(parsed.attachments[0].body.as_ptr() >= raw.as_ptr());
        let mixed = multipart(&[
            ("model", None, b"image-1"),
            ("prompt", None, b"edit"),
            ("image", Some("a.png"), b"A"),
            ("image[]", Some("b.png"), b"B"),
        ]);
        assert!(matches!(
            MultipartImagesRequest::parse_edit("multipart/form-data; boundary=bound", mixed),
            Err(ImagesRequestError::ConflictingImageFields)
        ));
    }

    #[test]
    fn multipart_rejects_duplicate_scalars_unknown_files_empty_required_and_bad_boundary() {
        let cases = [
            multipart(&[
                ("model", None, b"image-1"),
                ("model", None, b"image-2"),
                ("prompt", None, b"edit"),
                ("image", Some("a.png"), b"A"),
            ]),
            multipart(&[
                ("model", None, b"image-1"),
                ("prompt", None, b"edit"),
                ("other", Some("a.png"), b"A"),
            ]),
            multipart(&[
                ("model", None, b""),
                ("prompt", None, b"edit"),
                ("image", Some("a.png"), b"A"),
            ]),
        ];
        for body in cases {
            assert!(
                MultipartImagesRequest::parse_edit("multipart/form-data; boundary=bound", body)
                    .is_err()
            );
        }
        assert!(MultipartImagesRequest::parse_edit("multipart/form-data", Bytes::new()).is_err());
    }

    #[test]
    fn native_materialization_rewrites_model_and_preserves_shared_attachment_bytes() {
        let generation = ImagesRequest::parse_json(
            ImagesOperation::Generation,
            br#"{"model":"public","prompt":"draw","n":1,"stream":true}"#,
        )
        .unwrap();
        let materialized =
            materialize_openai_images_request(&generation, "native-image", &[]).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&materialized.body).unwrap();
        assert_eq!(value["model"], "native-image");
        assert_eq!(value["stream"], true);

        let raw = multipart(&[
            ("model", None, b"public"),
            ("prompt", None, b"edit"),
            ("image", Some("a.png"), b"PNG-A"),
        ]);
        let edit =
            MultipartImagesRequest::parse_edit("multipart/form-data; boundary=bound", raw).unwrap();
        let materialized =
            materialize_openai_images_request(&edit.request, "native-edit", &edit.attachments)
                .unwrap();
        assert!(
            materialized
                .content_type
                .starts_with("multipart/form-data; boundary=")
        );
        assert!(
            materialized
                .body
                .windows(7)
                .any(|window| window == b"PNG-A\r\n")
        );
        assert!(
            materialized
                .body
                .windows(11)
                .any(|window| window == b"native-edit")
        );
    }

    #[test]
    fn native_response_and_stream_count_only_unique_final_outputs() {
        let response = NativeImagesResponse::parse(
            br#"{"created":1,"data":[{"b64_json":"AA=="},{"url":"https://example.test/b.png"}],"usage":{"images":2}}"#,
        )
        .unwrap();
        assert_eq!(response.data.len(), 2);
        let identity = cyder_domain::usage::observation::UsageComponentIdentity::new(
            1,
            cyder_domain::usage::observation::UsageComponentRole::Primary,
            cyder_domain::model::BillingScene::ImageGeneration,
            10,
            20,
            30,
            "public",
            "native",
        )
        .unwrap();
        assert!(
            observe_native_images_usage(
                identity.clone(),
                cyder_domain::usage::observation::UsageProducerProfile::OpenAiImages,
                &response,
                None,
            )
            .is_ok()
        );
        assert!(
            NativeImagesResponse::parse(
                br#"{"created":1,"data":[{"b64_json":"AA==","url":"https://example.test/a"}]}"#
            )
            .is_err()
        );

        for prefix in ["image_generation", "image_edit"] {
            let mut reducer = NativeImagesStreamReducer::default();
            let event = |stage: &str, id: Option<&str>| {
                serde_json::to_vec(
                    &serde_json::json!({"type":format!("{prefix}.{stage}"), "id":id}),
                )
                .unwrap()
            };
            assert_eq!(
                reducer
                    .observe_json(&event("preview", None))
                    .unwrap()
                    .new_final_images,
                0
            );
            assert_eq!(
                reducer
                    .observe_json(&event("final_image", Some("one")))
                    .unwrap()
                    .new_final_images,
                1
            );
            assert_eq!(
                reducer
                    .observe_json(&event("final_image", Some("one")))
                    .unwrap()
                    .new_final_images,
                0
            );
            let terminal = reducer.observe_json(&event("done", None)).unwrap();
            assert_eq!(terminal.total_final_images, 1);
            assert!(terminal.terminal);

            let mut completed = NativeImagesStreamReducer::default();
            let completed_event = serde_json::to_vec(&serde_json::json!({
                "type": format!("{prefix}.completed"),
                "b64_json": "AA=="
            }))
            .unwrap();
            let terminal = completed.observe_json(&completed_event).unwrap();
            assert_eq!(terminal.total_final_images, 1);
            assert!(terminal.terminal);
            assert!(completed.usage_observation(identity.clone(), None).is_ok());
        }
    }

    #[test]
    fn native_image_usage_preserves_text_and_image_token_modalities() {
        use cyder_domain::usage::observation::{
            RequestUsageObservation, UsageAccountingRole, UsageCache, UsageDirection,
            UsageFactFinality, UsageMeasure, UsageModality, UsageObservationScope, UsagePurpose,
            UsageQuantityKey,
        };
        let response = NativeImagesResponse::parse(
            br#"{"created":1,"data":[{"b64_json":"AA=="}],"usage":{"input_tokens":30,"input_tokens_details":{"text_tokens":10,"image_tokens":20},"output_tokens":40}}"#,
        )
        .unwrap();
        let identity = cyder_domain::usage::observation::UsageComponentIdentity::new(
            1,
            cyder_domain::usage::observation::UsageComponentRole::Primary,
            cyder_domain::model::BillingScene::ImageEdit,
            10,
            20,
            30,
            "public",
            "native",
        )
        .unwrap();
        let component = observe_native_images_usage(
            identity,
            cyder_domain::usage::observation::UsageProducerProfile::OpenAiImages,
            &response,
            None,
        )
        .unwrap();
        let mut request = RequestUsageObservation::default();
        request.add_component(component).unwrap();
        let fact = request.freeze(UsageFactFinality::Final).unwrap();
        let quantities = fact.components()[0].quantities();
        let quantity = |direction, modality, role| {
            quantities
                .iter()
                .find(|quantity| {
                    quantity.key
                        == UsageQuantityKey {
                            measure: UsageMeasure::Token,
                            direction,
                            modality,
                            cache: if direction == UsageDirection::Input {
                                UsageCache::Uncached
                            } else {
                                UsageCache::NotApplicable
                            },
                            purpose: UsagePurpose::Standard,
                            scope: UsageObservationScope::Component,
                        }
                        && quantity.accounting_role == role
                })
                .and_then(|quantity| quantity.value.quantity())
        };
        assert_eq!(
            quantity(
                UsageDirection::Input,
                UsageModality::Text,
                UsageAccountingRole::Chargeable
            ),
            Some(10)
        );
        assert_eq!(
            quantity(
                UsageDirection::Input,
                UsageModality::Image,
                UsageAccountingRole::Chargeable
            ),
            Some(20)
        );
        assert_eq!(
            quantity(
                UsageDirection::Output,
                UsageModality::Image,
                UsageAccountingRole::Chargeable
            ),
            Some(40)
        );
    }

    #[test]
    fn xai_image_usage_partitions_output_instead_of_charging_aggregate_as_image() {
        use cyder_domain::usage::observation::{
            RequestUsageObservation, UsageAccountingRole, UsageCache, UsageComponentIdentity,
            UsageComponentRole, UsageDirection, UsageFactFinality, UsageMeasure, UsageModality,
            UsageObservationScope, UsagePurpose, UsageQuantityKey,
        };
        let identity = || {
            UsageComponentIdentity::new(
                1,
                UsageComponentRole::Primary,
                cyder_domain::model::BillingScene::ImageGeneration,
                10,
                20,
                30,
                "public",
                "native",
            )
            .unwrap()
        };
        let key = |modality, purpose| UsageQuantityKey {
            measure: UsageMeasure::Token,
            direction: UsageDirection::Output,
            modality,
            cache: if modality == UsageModality::All {
                UsageCache::Aggregate
            } else {
                UsageCache::NotApplicable
            },
            purpose,
            scope: UsageObservationScope::Component,
        };
        let quantity = |component: &cyder_domain::usage::observation::UsageComponent,
                        key: UsageQuantityKey,
                        role: UsageAccountingRole| {
            component
                .quantities()
                .iter()
                .find(|value| value.key == key && value.accounting_role == role)
                .and_then(|value| value.value.quantity())
        };
        let response = NativeImagesResponse::parse(br#"{"created":1,"data":[{"url":"https://example.invalid/image.png"}],"usage":{"output_tokens":40,"output_tokens_details":{"text_tokens":10,"reasoning_tokens":5,"image_tokens":25}}}"#).unwrap();
        let component = observe_xai_images_usage(identity(), &response, None).unwrap();
        let mut request = RequestUsageObservation::default();
        request.add_component(component).unwrap();
        let fact = request.freeze(UsageFactFinality::Final).unwrap();
        let component = &fact.components()[0];
        assert_eq!(
            quantity(
                component,
                key(UsageModality::Image, UsagePurpose::Standard),
                UsageAccountingRole::Chargeable
            ),
            Some(25)
        );
        assert_eq!(
            quantity(
                &component,
                key(UsageModality::Text, UsagePurpose::Standard),
                UsageAccountingRole::Chargeable
            ),
            Some(15)
        );
        assert_eq!(
            quantity(
                &component,
                key(UsageModality::Text, UsagePurpose::Reasoning),
                UsageAccountingRole::Detail
            ),
            Some(5)
        );
        assert_eq!(
            quantity(
                &component,
                key(UsageModality::All, UsagePurpose::ProviderTotal),
                UsageAccountingRole::ReconciliationTotal
            ),
            Some(40)
        );

        let response = NativeImagesResponse::parse(br#"{"created":1,"data":[{"url":"https://example.invalid/image.png"}],"usage":{"output_tokens":40}}"#).unwrap();
        let component = observe_xai_images_usage(identity(), &response, None).unwrap();
        let mut request = RequestUsageObservation::default();
        request.add_component(component).unwrap();
        let fact = request.freeze(UsageFactFinality::Final).unwrap();
        let component = &fact.components()[0];
        assert_eq!(
            quantity(
                &component,
                key(UsageModality::Image, UsagePurpose::Standard),
                UsageAccountingRole::Chargeable
            ),
            None
        );
        assert_eq!(
            quantity(
                &component,
                key(UsageModality::All, UsagePurpose::Standard),
                UsageAccountingRole::Chargeable
            ),
            Some(40)
        );

        let response = NativeImagesResponse::parse(br#"{"created":1,"data":[{"url":"https://example.invalid/image.png"}],"usage":{"output_tokens":40,"output_tokens_details":{"text_tokens":20,"image_tokens":25}}}"#).unwrap();
        let component = observe_xai_images_usage(identity(), &response, None).unwrap();
        let mut request = RequestUsageObservation::default();
        request.add_component(component).unwrap();
        let fact = request.freeze(UsageFactFinality::Final).unwrap();
        let component = &fact.components()[0];
        assert_eq!(
            quantity(
                component,
                key(UsageModality::Image, UsagePurpose::Standard),
                UsageAccountingRole::Chargeable
            ),
            None
        );
        assert_eq!(
            quantity(
                component,
                key(UsageModality::Text, UsagePurpose::Standard),
                UsageAccountingRole::Chargeable
            ),
            None
        );
    }
}
