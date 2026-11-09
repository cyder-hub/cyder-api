//! SiliconFlow-owned synchronous Images request and response contract.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use bytes::Bytes;
use serde_json::{Map, Value};

use crate::images::{
    ImageReference, ImagesOperation, ImagesRequest, ImagesRequestError, ImagesResponseError,
    MaterializedImagesRequest, MultipartAttachment, NativeImageOutput, NativeImagesResponse,
};

const MAX_SEED: u64 = 9_999_999_999;
const MAX_STEPS: u64 = 100;
const MAX_SCALE: f64 = 20.0;
const MIN_CFG: f64 = 0.1;

pub fn materialize_siliconflow_images_request(
    request: &ImagesRequest,
    upstream_model: &str,
    attachments: &[MultipartAttachment],
) -> Result<MaterializedImagesRequest, ImagesRequestError> {
    if upstream_model.trim().is_empty() || upstream_model.chars().any(char::is_control) {
        return Err(ImagesRequestError::InvalidShape);
    }
    if request.n.is_some_and(|value| value != 1)
        || request.stream == Some(true)
        || request.mask.is_some()
        || request.images.len() > 3
        || request.quality.is_some()
        || request.background.is_some()
        || request.output_format.is_some()
    {
        return Err(ImagesRequestError::InvalidShape);
    }
    let extensions = validate_extensions(request)?;
    let mut body = Map::new();
    body.insert("model".into(), Value::String(upstream_model.to_owned()));
    body.insert("prompt".into(), Value::String(request.prompt.clone()));
    if let Some(size) = request.size.as_ref() {
        body.insert("image_size".into(), Value::String(size.clone()));
    }
    let mut referenced_attachments = Vec::new();
    for (position, reference) in request.images.iter().enumerate() {
        let value = materialize_reference(reference, attachments, &mut referenced_attachments)?;
        body.insert(
            if position == 0 {
                "image".into()
            } else {
                format!("image{}", position + 1)
            },
            Value::String(value),
        );
    }
    referenced_attachments.sort_unstable();
    referenced_attachments.dedup();
    if referenced_attachments.len() != attachments.len()
        || referenced_attachments
            .iter()
            .enumerate()
            .any(|(expected, actual)| expected != *actual)
    {
        return Err(ImagesRequestError::InvalidReference);
    }
    for (name, value) in extensions {
        body.insert(name.to_owned(), value);
    }
    validate_materialized_siliconflow_request(&Value::Object(body.clone()), request.operation)?;
    serde_json::to_vec(&Value::Object(body))
        .map(Bytes::from)
        .map(|body| MaterializedImagesRequest {
            content_type: "application/json".into(),
            body,
        })
        .map_err(|_| ImagesRequestError::InvalidShape)
}

pub fn validate_materialized_siliconflow_request(
    body: &Value,
    operation: ImagesOperation,
) -> Result<(), ImagesRequestError> {
    let object = body.as_object().ok_or(ImagesRequestError::InvalidShape)?;
    if object.keys().any(|field| {
        !matches!(
            field.as_str(),
            "model"
                | "prompt"
                | "image"
                | "image2"
                | "image3"
                | "image_size"
                | "seed"
                | "negative_prompt"
                | "num_inference_steps"
                | "guidance_scale"
                | "cfg"
        )
    }) {
        return Err(ImagesRequestError::InvalidExtension);
    }
    if !object
        .get("model")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
        || !object
            .get("prompt")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
    {
        return Err(ImagesRequestError::InvalidShape);
    }
    let references = ["image", "image2", "image3"]
        .into_iter()
        .filter_map(|field| object.get(field))
        .collect::<Vec<_>>();
    if operation == ImagesOperation::Generation && !references.is_empty()
        || operation == ImagesOperation::Edit && references.is_empty()
        || object.contains_key("image2") && !object.contains_key("image")
        || object.contains_key("image3") && !object.contains_key("image2")
        || references.iter().any(|value| {
            !value
                .as_str()
                .is_some_and(valid_materialized_image_reference)
        })
    {
        return Err(ImagesRequestError::InvalidReference);
    }
    if object
        .get("image_size")
        .is_some_and(|value| !bounded_text(value, false))
        || object
            .get("negative_prompt")
            .is_some_and(|value| !bounded_text(value, true))
        || object
            .get("seed")
            .is_some_and(|value| !value.as_u64().is_some_and(|value| value <= MAX_SEED))
        || object.get("num_inference_steps").is_some_and(|value| {
            !value
                .as_u64()
                .is_some_and(|value| (1..=MAX_STEPS).contains(&value))
        })
        || object
            .get("guidance_scale")
            .is_some_and(|value| !bounded_number(value, 0.0, MAX_SCALE))
        || object
            .get("cfg")
            .is_some_and(|value| !bounded_number(value, MIN_CFG, MAX_SCALE))
    {
        return Err(ImagesRequestError::InvalidExtension);
    }
    Ok(())
}

fn validate_extensions(request: &ImagesRequest) -> Result<Vec<(&str, Value)>, ImagesRequestError> {
    let mut accepted = Vec::new();
    let multipart = request.extensions.is_multipart_text();
    for (name, value) in request.extensions.iter() {
        let normalized = match name {
            "seed" => Value::from(
                extension_u64(value, multipart)
                    .filter(|value| *value <= MAX_SEED)
                    .ok_or(ImagesRequestError::InvalidExtension)?,
            ),
            "negative_prompt" => {
                if !bounded_text(value, true) {
                    return Err(ImagesRequestError::InvalidExtension);
                }
                value.clone()
            }
            "num_inference_steps" => Value::from(
                extension_u64(value, multipart)
                    .filter(|value| (1..=MAX_STEPS).contains(value))
                    .ok_or(ImagesRequestError::InvalidExtension)?,
            ),
            "guidance_scale" => Value::from(
                extension_f64(value, multipart)
                    .filter(|value| (0.0..=MAX_SCALE).contains(value))
                    .ok_or(ImagesRequestError::InvalidExtension)?,
            ),
            "cfg" => Value::from(
                extension_f64(value, multipart)
                    .filter(|value| (MIN_CFG..=MAX_SCALE).contains(value))
                    .ok_or(ImagesRequestError::InvalidExtension)?,
            ),
            "response_format" if value.as_str() == Some("url") => continue,
            _ => return Err(ImagesRequestError::InvalidExtension),
        };
        accepted.push((name, normalized));
    }
    Ok(accepted)
}

fn materialize_reference(
    reference: &ImageReference,
    attachments: &[MultipartAttachment],
    referenced_attachments: &mut Vec<usize>,
) -> Result<String, ImagesRequestError> {
    match reference {
        ImageReference::RemoteUrl(value) if valid_http_url(value) => Ok(value.clone()),
        ImageReference::DataUrl(value) if valid_data_url(value) => Ok(value.clone()),
        ImageReference::MultipartPart(index) => {
            let attachment = attachments
                .get(*index)
                .ok_or(ImagesRequestError::InvalidReference)?;
            let mime = attachment
                .content_type
                .as_deref()
                .filter(|mime| mime.starts_with("image/") && !mime.chars().any(char::is_control))
                .ok_or(ImagesRequestError::InvalidReference)?;
            referenced_attachments.push(*index);
            Ok(format!(
                "data:{mime};base64,{}",
                STANDARD.encode(&attachment.body)
            ))
        }
        _ => Err(ImagesRequestError::InvalidReference),
    }
}

fn valid_materialized_image_reference(value: &str) -> bool {
    valid_http_url(value) || valid_data_url(value)
}

fn valid_http_url(value: &str) -> bool {
    !value.chars().any(char::is_control)
        && (value.starts_with("https://") || value.starts_with("http://"))
}

fn valid_data_url(value: &str) -> bool {
    crate::transform::media::parse_base64_data_url(value)
        .is_some_and(|data| data.mime_type.starts_with("image/") && !data.has_parameters)
}

fn bounded_text(value: &Value, allow_empty: bool) -> bool {
    value.as_str().is_some_and(|value| {
        (allow_empty || !value.is_empty())
            && value.len() <= crate::images::MAX_IMAGES_TEXT_FIELD_BYTES
            && !value.chars().any(char::is_control)
    })
}

fn bounded_number(value: &Value, minimum: f64, maximum: f64) -> bool {
    value
        .as_f64()
        .is_some_and(|value| value.is_finite() && (minimum..=maximum).contains(&value))
}

fn extension_u64(value: &Value, multipart: bool) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| multipart.then(|| value.as_str()?.parse().ok()).flatten())
}

fn extension_f64(value: &Value, multipart: bool) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| multipart.then(|| value.as_str()?.parse().ok()).flatten())
}

#[derive(Clone, Debug)]
pub struct SiliconflowImagesResponse {
    urls: Vec<String>,
}

impl SiliconflowImagesResponse {
    pub fn parse(body: &[u8]) -> Result<Self, ImagesResponseError> {
        let value: Value =
            serde_json::from_slice(body).map_err(|_| ImagesResponseError::InvalidJson)?;
        let images = value
            .get("images")
            .and_then(Value::as_array)
            .filter(|images| !images.is_empty())
            .ok_or(ImagesResponseError::InvalidTerminalResponse)?;
        let urls = images
            .iter()
            .map(|image| {
                image
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|url| valid_http_url(url))
                    .map(str::to_owned)
                    .ok_or(ImagesResponseError::InvalidTerminalResponse)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { urls })
    }

    pub fn output_count(&self) -> usize {
        self.urls.len()
    }

    /// Each observed member of the native images array keeps its own identity.
    /// A requested batch size and platform cost metadata cannot create results.
    pub fn usage_observation(
        &self,
        identity: cyder_domain::usage::observation::UsageComponentIdentity,
        image_spec: Option<&cyder_domain::usage::observation::ImageSpec>,
    ) -> Result<cyder_domain::usage::observation::UsageComponentObservation, ImagesResponseError>
    {
        use cyder_domain::usage::observation::*;
        let mut observation =
            UsageComponentObservation::new(identity, UsageProducerProfile::OpenAiImages)
                .map_err(|_| ImagesResponseError::InvalidUsage)?;
        observation
            .observe_quantity(
                IMAGE_OUTPUT_FINAL,
                u64::try_from(self.urls.len()).map_err(|_| ImagesResponseError::Overflow)?,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .map_err(|_| ImagesResponseError::InvalidUsage)?;
        for index in 0..self.urls.len() {
            observation
                .observe_image_result(
                    ImageResultIdentity::new("siliconflow.images", (index + 1).to_string())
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

    pub fn project_openai(
        &self,
        received_at_utc_seconds: i64,
    ) -> Result<Bytes, ImagesResponseError> {
        let response = NativeImagesResponse {
            created: received_at_utc_seconds.max(0),
            data: self
                .urls
                .iter()
                .map(|url| NativeImageOutput {
                    b64_json: None,
                    url: Some(url.clone()),
                    revised_prompt: None,
                })
                .collect(),
            usage: None,
        };
        serde_json::to_vec(&response)
            .map(Bytes::from)
            .map_err(|_| ImagesResponseError::InvalidTerminalResponse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::images::{ImagesOperation, ImagesRequest, MultipartImagesRequest};

    #[test]
    fn native_images_usage_retains_each_actual_result_without_inventing_tokens() {
        use cyder_domain::{
            model::BillingScene,
            usage::{
                observation::*,
                owners::{OwnerQuantity, normalize_request_usage},
            },
        };
        let response = SiliconflowImagesResponse::parse(include_bytes!(
            "transform/testdata/cliproxy_siliconflow_sources/siliconflow-images-response.json"
        ))
        .unwrap();
        let identity = UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::ImageGeneration,
            1,
            2,
            3,
            "public",
            "upstream",
        )
        .unwrap();
        let mut request = RequestUsageObservation::default();
        request
            .add_component(response.usage_observation(identity, None).unwrap())
            .unwrap();
        let facts = request.freeze(UsageFactFinality::Final).unwrap();
        assert_eq!(facts.components()[0].image_results().len(), 2);
        for image in facts.components()[0].image_results() {
            assert!(image.upstream_produced);
            assert!(!image.downstream_materialized);
            assert_eq!(image.source, ImageResultSource::ProviderResponse);
        }
        let native = normalize_request_usage(&facts).unwrap();
        let owner = native.primary().unwrap();
        assert_eq!(owner.body().images().len(), 2);
        assert_ne!(
            owner.body().images()[0].result_id,
            owner.body().images()[1].result_id
        );
        assert_eq!(
            owner.summary().known(OwnerQuantity::OutputImages).unwrap(),
            2
        );
        assert_eq!(owner.summary().known(OwnerQuantity::Output), None);
    }

    #[test]
    fn generation_maps_only_documented_fields_and_delivery_constraint() {
        let request = ImagesRequest::parse_json(
            ImagesOperation::Generation,
            br#"{"model":"public","prompt":"draw","n":1,"size":"1024x1024","seed":9999999999,"negative_prompt":"blur","num_inference_steps":100,"guidance_scale":20,"cfg":0.1,"response_format":"url","stream":false}"#,
        )
        .unwrap();
        let materialized =
            materialize_siliconflow_images_request(&request, "upstream", &[]).unwrap();
        let body: Value = serde_json::from_slice(&materialized.body).unwrap();
        assert_eq!(body["model"], "upstream");
        assert_eq!(body["image_size"], "1024x1024");
        assert_eq!(body["seed"], 9_999_999_999_u64);
        assert_eq!(body["num_inference_steps"], 100);
        assert!(body.get("n").is_none());
        assert!(body.get("response_format").is_none());
        assert!(body.get("stream").is_none());
    }

    #[test]
    fn edit_maps_three_ordered_references_and_local_bytes() {
        let boundary = "sf-boundary";
        let raw = Bytes::from(format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\npublic\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\nedit\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"image[]\"; filename=\"one.png\"\r\nContent-Type: image/png\r\n\r\nPNG\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"image[]\"; filename=\"two.jpg\"\r\nContent-Type: image/jpeg\r\n\r\nJPG\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"seed\"\r\n\r\n7\r\n--{boundary}--\r\n"
        ));
        let parsed = MultipartImagesRequest::parse_edit(
            &format!("multipart/form-data; boundary={boundary}"),
            raw,
        )
        .unwrap();
        let mut request = parsed.request;
        request.images.insert(
            0,
            ImageReference::RemoteUrl("https://example.test/ref.png".into()),
        );
        let materialized =
            materialize_siliconflow_images_request(&request, "upstream", &parsed.attachments)
                .unwrap();
        let body: Value = serde_json::from_slice(&materialized.body).unwrap();
        assert_eq!(body["image"], "https://example.test/ref.png");
        assert_eq!(body["image2"], "data:image/png;base64,UE5H");
        assert_eq!(body["image3"], "data:image/jpeg;base64,SlBH");
        assert_eq!(body["seed"], 7);
    }

    #[test]
    fn unsupported_controls_references_and_ranges_reject() {
        for body in [
            br#"{"model":"m","prompt":"p","n":2}"#.as_slice(),
            br#"{"model":"m","prompt":"p","stream":true}"#,
            br#"{"model":"m","prompt":"p","batch_size":1}"#,
            br#"{"model":"m","prompt":"p","quality":"hd"}"#,
            br#"{"model":"m","prompt":"p","response_format":"b64_json"}"#,
            br#"{"model":"m","prompt":"p","seed":10000000000}"#,
            br#"{"model":"m","prompt":"p","cfg":0}"#,
        ] {
            let request = ImagesRequest::parse_json(ImagesOperation::Generation, body).unwrap();
            assert!(materialize_siliconflow_images_request(&request, "upstream", &[]).is_err());
        }
        let request = ImagesRequest::parse_json(
            ImagesOperation::Edit,
            br#"{"model":"m","prompt":"p","images":[{"file_id":"file-1"}]}"#,
        )
        .unwrap();
        assert!(materialize_siliconflow_images_request(&request, "upstream", &[]).is_err());
    }

    #[test]
    fn response_projects_valid_urls_with_gateway_receipt_time() {
        let response = SiliconflowImagesResponse::parse(
            br#"{"images":[{"url":"https://images.example/one.png"}],"timings":{"inference":1.5}}"#,
        )
        .unwrap();
        assert_eq!(response.output_count(), 1);
        let projected: Value =
            serde_json::from_slice(&response.project_openai(1_700_000_000).unwrap()).unwrap();
        assert_eq!(projected["created"], 1_700_000_000_i64);
        assert_eq!(
            projected["data"][0]["url"],
            "https://images.example/one.png"
        );
        for invalid in [
            br#"{}"#.as_slice(),
            br#"{"images":[]}"#,
            br#"{"images":[{"url":""}]}"#,
            br#"{"images":[{"url":"data:image/png;base64,AA=="}]}"#,
        ] {
            assert!(SiliconflowImagesResponse::parse(invalid).is_err());
        }
    }
}
