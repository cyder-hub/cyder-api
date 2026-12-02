//! CLIProxyAPI-owned independent Images contract.
//!
//! The generic Images parser only retains bounded extension candidates. This
//! module is the sole consumer that authorizes CLIProxyAPI image extensions.
use cyder_domain::usage::observation::UsageProducerProfile;

use std::collections::{BTreeMap, BTreeSet};

use bytes::Bytes;
use serde_json::Value;

use crate::images::{
    ImageReference, ImagesRequest, ImagesRequestError, ImagesResponseError,
    MaterializedImagesRequest, MultipartAttachment, NativeImagesResponse,
    materialize_openai_images_request, observe_native_images_usage,
};

pub fn materialize_cliproxyapi_images_request(
    request: &ImagesRequest,
    upstream_model: &str,
    attachments: &[MultipartAttachment],
) -> Result<MaterializedImagesRequest, ImagesRequestError> {
    validate_references(request)?;
    let extensions = validate_extensions(request)?;
    let mut materialized = materialize_openai_images_request(request, upstream_model, attachments)?;
    if attachments.is_empty() {
        let mut body = serde_json::from_slice::<Value>(&materialized.body)
            .map_err(|_| ImagesRequestError::InvalidShape)?;
        let object = body
            .as_object_mut()
            .ok_or(ImagesRequestError::InvalidShape)?;
        object.remove("image");
        if !request.images.is_empty() {
            object.insert(
                "images".into(),
                Value::Array(
                    request
                        .images
                        .iter()
                        .map(|reference| {
                            Ok(serde_json::json!({"image_url": reference_value(reference)?}))
                        })
                        .collect::<Result<Vec<_>, ImagesRequestError>>()?,
                ),
            );
        }
        if let Some(mask) = request.mask.as_ref() {
            object.insert(
                "mask".into(),
                serde_json::json!({"image_url": reference_value(mask)?}),
            );
        }
        for (name, value) in extensions {
            object.insert(name.to_owned(), value.clone());
        }
        materialized.body = serde_json::to_vec(&body)
            .map(Bytes::from)
            .map_err(|_| ImagesRequestError::InvalidShape)?;
        return Ok(materialized);
    }

    let boundary = materialized
        .content_type
        .strip_prefix("multipart/form-data; boundary=")
        .ok_or(ImagesRequestError::InvalidBoundary)?;
    let closing = format!("--{boundary}--\r\n");
    if !materialized.body.ends_with(closing.as_bytes()) {
        return Err(ImagesRequestError::InvalidBoundary);
    }
    let mut body = materialized.body[..materialized.body.len() - closing.len()].to_vec();
    for (name, value) in extensions {
        let text = value.as_str().ok_or(ImagesRequestError::InvalidExtension)?;
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{text}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(closing.as_bytes());
    materialized.body = Bytes::from(body);
    Ok(materialized)
}

pub fn validate_materialized_cliproxyapi_images_request(
    body: &Value,
    operation: crate::images::ImagesOperation,
) -> Result<(), ImagesRequestError> {
    let encoded = serde_json::to_vec(body).map_err(|_| ImagesRequestError::InvalidShape)?;
    let request = ImagesRequest::parse_json(operation, &encoded)?;
    validate_references(&request)?;
    validate_extensions(&request)?;
    Ok(())
}

fn validate_references(request: &ImagesRequest) -> Result<(), ImagesRequestError> {
    if request
        .images
        .iter()
        .chain(request.mask.iter())
        .any(|reference| matches!(reference, ImageReference::FileId(_)))
    {
        return Err(ImagesRequestError::InvalidReference);
    }
    Ok(())
}

fn reference_value(reference: &ImageReference) -> Result<&str, ImagesRequestError> {
    match reference {
        ImageReference::RemoteUrl(value) | ImageReference::DataUrl(value) => Ok(value),
        ImageReference::FileId(_) | ImageReference::MultipartPart(_) => {
            Err(ImagesRequestError::InvalidReference)
        }
    }
}

fn validate_extensions(
    request: &ImagesRequest,
) -> Result<BTreeMap<&str, &Value>, ImagesRequestError> {
    let mut accepted = BTreeMap::new();
    let multipart_text = request.extensions.is_multipart_text();
    for (name, value) in request.extensions.iter() {
        if is_gateway_control(name) || name == "batch_size" {
            return Err(ImagesRequestError::InvalidExtension);
        }
        let normalized;
        match name {
            "seed" => {
                normalized = Value::from(
                    extension_u64(value, multipart_text)
                        .ok_or(ImagesRequestError::InvalidExtension)?,
                );
            }
            "negative_prompt" => {
                validate_text(value, true)?;
                normalized = (*value).clone();
            }
            "num_inference_steps" => {
                normalized = Value::from(
                    extension_u64(value, multipart_text)
                        .ok_or(ImagesRequestError::InvalidExtension)?,
                );
            }
            "guidance_scale" | "cfg" => {
                normalized = Value::from(
                    extension_f64(value, multipart_text)
                        .ok_or(ImagesRequestError::InvalidExtension)?,
                );
            }
            "response_format" => {
                normalized = (*value).clone();
            }
            _ => {
                validate_text(value, false)?;
                accepted.insert(name, value);
                continue;
            }
        }
        let target = format!("/{name}");
        cyder_domain::channel::validate_channel_parameter_value(
            cyder_domain::channel::ChannelType::Cliproxyapi,
            match request.operation {
                crate::images::ImagesOperation::Generation => {
                    cyder_domain::channel::ApiRequestContractId::ImagesGenerations
                }
                crate::images::ImagesOperation::Edit => {
                    cyder_domain::channel::ApiRequestContractId::ImagesEdits
                }
            },
            &target,
            &normalized,
        )
        .map_err(|_| ImagesRequestError::InvalidExtension)?;
        accepted.insert(name, value);
    }
    Ok(accepted)
}

fn extension_u64(value: &Value, multipart_text: bool) -> Option<u64> {
    value.as_u64().or_else(|| {
        multipart_text
            .then(|| value.as_str()?.parse().ok())
            .flatten()
    })
}

fn extension_f64(value: &Value, multipart_text: bool) -> Option<f64> {
    value.as_f64().or_else(|| {
        multipart_text
            .then(|| value.as_str()?.parse().ok())
            .flatten()
    })
}

fn validate_text(value: &Value, allow_empty: bool) -> Result<(), ImagesRequestError> {
    let value = value.as_str().ok_or(ImagesRequestError::InvalidExtension)?;
    if (!allow_empty && value.is_empty()) || value.chars().any(char::is_control) {
        return Err(ImagesRequestError::InvalidExtension);
    }
    Ok(())
}

fn is_gateway_control(name: &str) -> bool {
    matches!(
        name,
        "api_key"
            | "authorization"
            | "base_url"
            | "endpoint"
            | "headers"
            | "host"
            | "method"
            | "path"
            | "proxy"
            | "url"
    )
}

#[derive(Clone, Debug)]
pub struct CliproxyapiImagesResponse {
    native: NativeImagesResponse,
}

impl CliproxyapiImagesResponse {
    pub fn parse(body: &[u8]) -> Result<Self, ImagesResponseError> {
        let native = NativeImagesResponse::parse(body)?;
        if native.data.iter().any(|output| {
            output.b64_json.as_deref().is_some_and(str::is_empty)
                || output
                    .url
                    .as_deref()
                    .is_some_and(|url| !valid_url_carrier(url))
        }) {
            return Err(ImagesResponseError::InvalidTerminalResponse);
        }
        Ok(Self { native })
    }

    pub fn output_count(&self) -> usize {
        self.native.data.len()
    }

    pub fn usage_observation(
        &self,
        identity: cyder_domain::usage::observation::UsageComponentIdentity,
        image_spec: Option<&cyder_domain::usage::observation::ImageSpec>,
    ) -> Result<cyder_domain::usage::observation::UsageComponentObservation, ImagesResponseError>
    {
        let mut observation = observe_native_images_usage(
            identity,
            cyder_domain::usage::observation::UsageProducerProfile::OpenAiImages,
            &self.native,
            image_spec,
        )?;
        if let Some(quantity) = self
            .native
            .usage
            .as_ref()
            .and_then(|usage| usage.get("image_tokens"))
            .and_then(Value::as_u64)
        {
            observe_output_image_tokens(&mut observation, quantity)?;
        }
        Ok(observation)
    }
}

fn valid_url_carrier(value: &str) -> bool {
    !value.is_empty()
        && (value.starts_with("https://")
            || value.starts_with("http://")
            || value.starts_with("data:"))
}

#[derive(Clone, Debug)]
pub struct CliproxyapiImagesStreamReducer {
    kind: Option<&'static str>,
    final_ids: BTreeSet<FinalImageIdentity>,
    terminal_seen: bool,
    preview_events: u64,
    image_tokens: Option<u64>,
    image_tokens_valid: bool,
}

impl CliproxyapiImagesStreamReducer {
    pub fn observe_json(&mut self, body: &[u8]) -> Result<(), ImagesResponseError> {
        let value: Value =
            serde_json::from_slice(body).map_err(|_| ImagesResponseError::InvalidJson)?;
        let event = value
            .get("type")
            .and_then(Value::as_str)
            .ok_or(ImagesResponseError::InvalidStreamEvent)?;
        let (kind, stage) = event
            .split_once('.')
            .ok_or(ImagesResponseError::InvalidStreamEvent)?;
        let kind = match kind {
            "image_generation" => "image_generation",
            "image_edit" => "image_edit",
            _ => return Err(ImagesResponseError::InvalidStreamEvent),
        };
        if self
            .kind
            .replace(kind)
            .is_some_and(|previous| previous != kind)
        {
            return Err(ImagesResponseError::InvalidStreamEvent);
        }
        match stage {
            "partial_image" | "preview" => {
                self.preview_events = self
                    .preview_events
                    .checked_add(1)
                    .ok_or(ImagesResponseError::Overflow)?;
            }
            "final_image" => self.observe_final(&value, false)?,
            "completed" => {
                self.observe_final(&value, true)?;
                self.observe_terminal_usage(&value);
                self.terminal_seen = true;
            }
            "done" => {
                self.observe_terminal_usage(&value);
                self.terminal_seen = true;
            }
            "failed" => self.terminal_seen = true,
            _ => return Err(ImagesResponseError::InvalidStreamEvent),
        }
        Ok(())
    }

    pub fn total_final_images(&self) -> usize {
        self.final_ids.len()
    }

    pub fn preview_events(&self) -> u64 {
        self.preview_events
    }

    pub fn terminal_seen(&self) -> bool {
        self.terminal_seen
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
        if !self.terminal_seen {
            return Err(ImagesResponseError::InvalidStreamEvent);
        }
        let mut observation =
            UsageComponentObservation::new(identity, UsageProducerProfile::OpenAiImages)
                .map_err(|_| ImagesResponseError::InvalidUsage)?;
        observation
            .observe_quantity(
                IMAGE_OUTPUT_FINAL,
                self.final_ids.len() as u64,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .map_err(|_| ImagesResponseError::InvalidUsage)?;
        if self.image_tokens_valid
            && let Some(quantity) = self.image_tokens
        {
            observe_output_image_tokens(&mut observation, quantity)?;
        }
        for id in &self.final_ids {
            observation
                .observe_image_result(
                    ImageResultIdentity::new("cliproxyapi.images.stream", id.usage_id())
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

    fn observe_final(
        &mut self,
        value: &Value,
        allow_array: bool,
    ) -> Result<(), ImagesResponseError> {
        if allow_array && let Some(outputs) = value.get("data").and_then(Value::as_array) {
            if outputs.is_empty() {
                return Err(ImagesResponseError::InvalidStreamEvent);
            }
            for (index, output) in outputs.iter().enumerate() {
                let identity = final_identity(output, Some(index))?;
                if let FinalImageIdentity::CarrierHash { hash, .. } = &identity {
                    self.final_ids.remove(&FinalImageIdentity::CarrierHash {
                        index: None,
                        hash: hash.clone(),
                    });
                }
                self.final_ids.insert(identity);
            }
            return Ok(());
        }
        let identity = final_identity(value, None)?;
        if let FinalImageIdentity::CarrierHash { hash, index: None } = &identity
            && self.final_ids.iter().any(|existing| {
                matches!(
                    existing,
                    FinalImageIdentity::CarrierHash {
                        hash: existing_hash,
                        index: Some(_),
                    } if existing_hash == hash
                )
            })
        {
            return Ok(());
        }
        self.final_ids.insert(identity);
        Ok(())
    }

    fn observe_terminal_usage(&mut self, value: &Value) {
        let Some(raw) = value.pointer("/usage/image_tokens") else {
            return;
        };
        let Some(next) = raw.as_u64() else {
            self.image_tokens_valid = false;
            self.image_tokens = None;
            return;
        };
        if self.image_tokens.is_some_and(|previous| next < previous) {
            self.image_tokens_valid = false;
            self.image_tokens = None;
            return;
        }
        if self.image_tokens_valid {
            self.image_tokens = Some(next);
        }
    }
}

impl Default for CliproxyapiImagesStreamReducer {
    fn default() -> Self {
        Self {
            kind: None,
            final_ids: BTreeSet::new(),
            terminal_seen: false,
            preview_events: 0,
            image_tokens: None,
            image_tokens_valid: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum FinalImageIdentity {
    ProviderId(String),
    OutputIndex(u64),
    CarrierHash { index: Option<usize>, hash: String },
}

impl FinalImageIdentity {
    fn usage_id(&self) -> String {
        match self {
            Self::ProviderId(id) => id.clone(),
            Self::OutputIndex(index) => format!("output:{index}"),
            Self::CarrierHash { index: None, hash } => format!("sha256:{hash}"),
            Self::CarrierHash {
                index: Some(index),
                hash,
            } => format!("{index}:sha256:{hash}"),
        }
    }
}

fn final_identity(
    value: &Value,
    index: Option<usize>,
) -> Result<FinalImageIdentity, ImagesResponseError> {
    let carrier = match (
        value.get("b64_json").and_then(Value::as_str),
        value.get("url").and_then(Value::as_str),
    ) {
        (Some(value), None) if !value.is_empty() => value,
        (None, Some(value)) if valid_url_carrier(value) => value,
        _ => return Err(ImagesResponseError::InvalidStreamEvent),
    };
    if let Some(id) = value
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    {
        return Ok(FinalImageIdentity::ProviderId(id.to_owned()));
    }
    if let Some(index) = value.get("output_index").and_then(Value::as_u64) {
        return Ok(FinalImageIdentity::OutputIndex(index));
    }
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(carrier.as_bytes());
    let hash = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(FinalImageIdentity::CarrierHash { index, hash })
}

fn observe_output_image_tokens(
    observation: &mut cyder_domain::usage::observation::UsageComponentObservation,
    quantity: u64,
) -> Result<(), ImagesResponseError> {
    use cyder_domain::usage::observation::{
        UsageAccountingRole, UsageCache, UsageDirection, UsageMeasure, UsageModality,
        UsageObservationScope, UsageObservationSemantics, UsagePurpose, UsageQuantityKey,
        UsageQuantitySource,
    };
    observation
        .observe_quantity(
            UsageQuantityKey {
                measure: UsageMeasure::Token,
                direction: UsageDirection::Output,
                modality: UsageModality::Image,
                cache: UsageCache::NotApplicable,
                purpose: UsagePurpose::Standard,
                scope: UsageObservationScope::Component,
            },
            quantity,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .map_err(|_| ImagesResponseError::InvalidUsage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::images::{ImagesOperation, MultipartImagesRequest};

    fn identity() -> cyder_domain::usage::observation::UsageComponentIdentity {
        cyder_domain::usage::observation::UsageComponentIdentity::new(
            1,
            cyder_domain::usage::observation::UsageComponentRole::Primary,
            cyder_domain::model::BillingScene::ImageGeneration,
            10,
            20,
            30,
            "public",
            "native",
        )
        .unwrap()
    }

    #[test]
    fn json_extensions_and_reference_carriers_are_preserved_without_fetching() {
        let request = ImagesRequest::parse_json(
            ImagesOperation::Edit,
            br#"{"model":"public","prompt":"edit","images":[{"image_url":"https://images.invalid/input.png"},{"image_url":"data:image/png;base64,AA=="}],"mask":{"image_url":"data:image/png;base64,MA=="},"seed":7,"negative_prompt":"blur","num_inference_steps":25,"guidance_scale":7.5,"cfg":3,"response_format":"url","vendor_note":"keep"}"#,
        )
        .unwrap();
        let output = materialize_cliproxyapi_images_request(&request, "native", &[]).unwrap();
        let body: Value = serde_json::from_slice(&output.body).unwrap();
        assert_eq!(body["model"], "native");
        assert!(body.get("image").is_none());
        assert_eq!(
            body["images"][0]["image_url"],
            "https://images.invalid/input.png"
        );
        assert_eq!(body["images"][1]["image_url"], "data:image/png;base64,AA==");
        assert_eq!(body["mask"]["image_url"], "data:image/png;base64,MA==");
        assert_eq!(body["vendor_note"], "keep");
    }

    #[test]
    fn owned_controls_bad_types_file_ids_and_gateway_controls_are_rejected() {
        for body in [
            br#"{"model":"m","prompt":"p","batch_size":2}"#.as_slice(),
            br#"{"model":"m","prompt":"p","seed":-1}"#.as_slice(),
            br#"{"model":"m","prompt":"p","num_inference_steps":0}"#.as_slice(),
            br#"{"model":"m","prompt":"p","response_format":"bytes"}"#.as_slice(),
            br#"{"model":"m","prompt":"p","authorization":"secret"}"#.as_slice(),
        ] {
            let request = ImagesRequest::parse_json(ImagesOperation::Generation, body).unwrap();
            assert!(materialize_cliproxyapi_images_request(&request, "native", &[]).is_err());
        }
        let request = ImagesRequest::parse_json(
            ImagesOperation::Edit,
            br#"{"model":"m","prompt":"p","images":[{"file_id":"file-1"}]}"#,
        )
        .unwrap();
        assert!(materialize_cliproxyapi_images_request(&request, "native", &[]).is_err());
    }

    #[test]
    fn final_materialized_payload_revalidates_patched_controls() {
        for body in [
            serde_json::json!({"model":"native","prompt":"p","seed":-1}),
            serde_json::json!({"model":"native","prompt":"p","num_inference_steps":0}),
            serde_json::json!({"model":"native","prompt":"p","response_format":"bytes"}),
        ] {
            assert!(
                validate_materialized_cliproxyapi_images_request(
                    &body,
                    ImagesOperation::Generation
                )
                .is_err(),
                "{body}"
            );
        }
        validate_materialized_cliproxyapi_images_request(
            &serde_json::json!({
                "model":"native",
                "prompt":"p",
                "seed":0,
                "num_inference_steps":1,
                "response_format":"b64_json"
            }),
            ImagesOperation::Generation,
        )
        .unwrap();
    }

    #[test]
    fn multipart_extension_is_preserved_but_unknown_file_is_rejected() {
        let fixture = include_str!(
            "transform/testdata/cliproxy_siliconflow_sources/cliproxyapi-images-multipart.http"
        );
        let (_, body) = fixture.split_once("\n\n").unwrap();
        let raw = Bytes::from(body.replace('\n', "\r\n"));
        let parsed = MultipartImagesRequest::parse_edit(
            "multipart/form-data; boundary=cyder-synthetic",
            raw,
        )
        .unwrap();
        let output =
            materialize_cliproxyapi_images_request(&parsed.request, "native", &parsed.attachments)
                .unwrap();
        assert!(
            output
                .body
                .windows(b"opaque_text_extension".len())
                .any(|window| window == b"opaque_text_extension")
        );
        assert!(
            output
                .body
                .windows(b"keep-native".len())
                .any(|window| window == b"keep-native")
        );
        assert_eq!(parsed.attachments.len(), 3);
    }

    #[test]
    fn response_and_stream_keep_carriers_and_count_only_unique_finals() {
        let response = CliproxyapiImagesResponse::parse(include_bytes!(
            "transform/testdata/cliproxy_siliconflow_sources/cliproxyapi-images-response.json"
        ))
        .unwrap();
        assert_eq!(response.output_count(), 3);
        assert!(response.usage_observation(identity(), None).is_ok());

        let mut reducer = CliproxyapiImagesStreamReducer::default();
        reducer
            .observe_json(br#"{"type":"image_generation.partial_image","partial_image_index":0,"b64_json":"preview"}"#)
            .unwrap();
        assert_eq!(reducer.total_final_images(), 0);
        let completed = br#"{"type":"image_generation.completed","id":"one","b64_json":"final","usage":{"images":1,"image_tokens":240}}"#;
        reducer.observe_json(completed).unwrap();
        reducer.observe_json(completed).unwrap();
        assert_eq!(reducer.preview_events(), 1);
        assert_eq!(reducer.total_final_images(), 1);
        assert!(reducer.terminal_seen());
        assert!(reducer.usage_observation(identity(), None).is_ok());
    }

    #[test]
    fn cumulative_completed_arrays_do_not_double_count_and_bad_urls_fail() {
        let mut reducer = CliproxyapiImagesStreamReducer::default();
        reducer.observe_json(br#"{"type":"image_edit.completed","data":[{"id":"a","url":"https://images.invalid/a"},{"id":"b","url":"data:image/png;base64,AA=="}]}"#).unwrap();
        reducer.observe_json(br#"{"type":"image_edit.completed","data":[{"id":"a","url":"https://images.invalid/a"},{"id":"b","url":"data:image/png;base64,AA=="}]}"#).unwrap();
        assert_eq!(reducer.total_final_images(), 2);
        assert!(
            CliproxyapiImagesResponse::parse(br#"{"created":1,"data":[{"url":"file:///tmp/a"}]}"#)
                .is_err()
        );
    }

    #[test]
    fn identifier_free_individual_and_cumulative_finals_share_one_identity() {
        let mut reducer = CliproxyapiImagesStreamReducer::default();
        reducer
            .observe_json(br#"{"type":"image_generation.final_image","b64_json":"same-image"}"#)
            .unwrap();
        assert_eq!(reducer.total_final_images(), 1);

        reducer
            .observe_json(
                br#"{"type":"image_generation.completed","data":[{"b64_json":"same-image"}]}"#,
            )
            .unwrap();
        assert_eq!(reducer.total_final_images(), 1);

        // Array positions remain distinct when the provider legitimately emits
        // the same carrier more than once.
        reducer
            .observe_json(
                br#"{"type":"image_generation.completed","data":[{"b64_json":"same-image"},{"b64_json":"same-image"}]}"#,
            )
            .unwrap();
        assert_eq!(reducer.total_final_images(), 2);
    }
}
