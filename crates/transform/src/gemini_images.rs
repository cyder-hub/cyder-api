//! Native Gemini GenerateContent image-output admission and reduction.
use cyder_domain::usage::observation::UsageProducerProfile;

use std::collections::BTreeMap;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GeminiOutputIntent {
    TextOnly,
    IncludesImage,
}

pub fn classify_gemini_output_intent(
    request: &Value,
    model_default_includes_image: bool,
) -> Result<GeminiOutputIntent, GeminiImageError> {
    let modalities = request
        .pointer("/generationConfig/responseModalities")
        .or_else(|| request.pointer("/generation_config/response_modalities"));
    let Some(modalities) = modalities else {
        return Ok(if model_default_includes_image {
            GeminiOutputIntent::IncludesImage
        } else {
            GeminiOutputIntent::TextOnly
        });
    };
    let values = modalities
        .as_array()
        .filter(|values| !values.is_empty())
        .ok_or(GeminiImageError::InvalidResponseModalities)?;
    let mut text = false;
    let mut image = false;
    for value in values {
        match value.as_str() {
            Some("TEXT" | "text") if !text => text = true,
            Some("IMAGE" | "image") if !image => image = true,
            _ => return Err(GeminiImageError::InvalidResponseModalities),
        }
    }
    Ok(if image {
        GeminiOutputIntent::IncludesImage
    } else {
        GeminiOutputIntent::TextOnly
    })
}

/// Validate native image bytes exposed by a New API Gemini response. A media
/// declaration must agree with the local bytes; URL lookup is never attempted.
pub fn validate_newapi_gemini_images(value: &Value) -> Result<usize, GeminiImageError> {
    if value.get("candidates").is_none() && value.get("usageMetadata").is_some() {
        return Ok(0);
    }
    let candidates = value
        .get("candidates")
        .and_then(Value::as_array)
        .ok_or(GeminiImageError::InvalidResponse)?;
    let mut count = 0;
    for candidate in candidates {
        let Some(parts) = candidate
            .pointer("/content/parts")
            .and_then(Value::as_array)
        else {
            continue;
        };
        for part in parts {
            let Some(inline) = part.get("inlineData").or_else(|| part.get("inline_data")) else {
                continue;
            };
            let mime = inline
                .get("mimeType")
                .or_else(|| inline.get("mime_type"))
                .and_then(Value::as_str)
                .ok_or(GeminiImageError::InvalidImagePart)?;
            if !mime.starts_with("image/") {
                continue;
            }
            let encoded = inline
                .get("data")
                .and_then(Value::as_str)
                .ok_or(GeminiImageError::InvalidImagePart)?;
            let bytes = STANDARD
                .decode(encoded)
                .map_err(|_| GeminiImageError::InvalidImagePart)?;
            let actual = crate::xai_images::detected_image_mime(&bytes)
                .ok_or(GeminiImageError::InvalidImagePart)?;
            if !crate::xai_images::mime_matches(mime, actual) {
                return Err(GeminiImageError::InvalidImagePart);
            }
            count += 1;
        }
    }
    Ok(count)
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Position {
    candidate: u32,
    part: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingImage {
    mime_type: String,
    data_sha256: String,
    spec: Option<cyder_domain::usage::observation::ImageSpec>,
    thought: bool,
    thought_signature: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GeminiNativeImageFact {
    pub candidate_index: u32,
    pub part_index: u32,
    pub mime_type: String,
    pub data_sha256: String,
    pub spec: Option<cyder_domain::usage::observation::ImageSpec>,
    pub thought: bool,
    pub thought_signature: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GeminiNativeImageReducer {
    pending: BTreeMap<Position, PendingImage>,
    finals: BTreeMap<Position, GeminiNativeImageFact>,
    preview_observations: u64,
    terminal_candidates: BTreeMap<u32, String>,
    prompt_tokens: Option<u64>,
    candidate_tokens: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GeminiNativeImageObservation {
    pub preview_observations: u64,
    pub final_image_count: u64,
    pub thought_image_count: u64,
    pub terminal_candidate_count: u64,
}

impl GeminiNativeImageReducer {
    pub fn observe_chunk(
        &mut self,
        value: &Value,
    ) -> Result<GeminiNativeImageObservation, GeminiImageError> {
        if let Some(usage) = value.get("usageMetadata") {
            self.prompt_tokens = usage
                .get("promptTokenCount")
                .and_then(Value::as_u64)
                .or(self.prompt_tokens);
            self.candidate_tokens = usage
                .get("candidatesTokenCount")
                .and_then(Value::as_u64)
                .or(self.candidate_tokens);
        }
        let candidates = value
            .get("candidates")
            .and_then(Value::as_array)
            .ok_or(GeminiImageError::InvalidResponse)?;
        for (fallback_index, candidate) in candidates.iter().enumerate() {
            let candidate_index = candidate
                .get("index")
                .and_then(Value::as_u64)
                .map(u32::try_from)
                .transpose()
                .map_err(|_| GeminiImageError::InvalidResponse)?
                .unwrap_or(u32::try_from(fallback_index).map_err(|_| GeminiImageError::Overflow)?);
            let parts = candidate
                .pointer("/content/parts")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let finish_reason = candidate.get("finishReason").and_then(Value::as_str);
            for (part_index, part) in parts.iter().enumerate() {
                let Some(inline) = part.get("inlineData").or_else(|| part.get("inline_data"))
                else {
                    continue;
                };
                let mime_type = inline
                    .get("mimeType")
                    .or_else(|| inline.get("mime_type"))
                    .and_then(Value::as_str)
                    .filter(|mime| mime.starts_with("image/"))
                    .ok_or(GeminiImageError::InvalidImagePart)?;
                let data = inline
                    .get("data")
                    .and_then(Value::as_str)
                    .filter(|data| !data.is_empty())
                    .ok_or(GeminiImageError::InvalidImagePart)?;
                let thought = part
                    .get("thought")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let thought_signature = part
                    .get("thoughtSignature")
                    .or_else(|| part.get("thought_signature"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if thought && thought_signature.as_deref().is_some_and(str::is_empty) {
                    return Err(GeminiImageError::InvalidImagePart);
                }
                let position = Position {
                    candidate: candidate_index,
                    part: u32::try_from(part_index).map_err(|_| GeminiImageError::Overflow)?,
                };
                let pending = PendingImage {
                    mime_type: mime_type.to_owned(),
                    data_sha256: sha256(data.as_bytes()),
                    spec: decoded_image_spec(data),
                    thought,
                    thought_signature,
                };
                self.pending.insert(position, pending);
                if finish_reason.is_none() {
                    self.preview_observations = self
                        .preview_observations
                        .checked_add(1)
                        .ok_or(GeminiImageError::Overflow)?;
                }
            }
            if let Some(finish_reason) = finish_reason {
                self.terminal_candidates
                    .insert(candidate_index, finish_reason.to_owned());
                let positions = self
                    .pending
                    .keys()
                    .filter(|position| position.candidate == candidate_index)
                    .cloned()
                    .collect::<Vec<_>>();
                for position in positions {
                    let image = self.pending.get(&position).expect("collected key exists");
                    self.finals
                        .entry(position.clone())
                        .or_insert_with(|| GeminiNativeImageFact {
                            candidate_index: position.candidate,
                            part_index: position.part,
                            mime_type: image.mime_type.clone(),
                            data_sha256: image.data_sha256.clone(),
                            spec: image.spec.clone(),
                            thought: image.thought,
                            thought_signature: image.thought_signature.clone(),
                        });
                }
            }
        }
        Ok(self.observation())
    }

    pub fn final_images(&self) -> impl Iterator<Item = &GeminiNativeImageFact> {
        self.finals.values().filter(|image| !image.thought)
    }

    pub fn observation(&self) -> GeminiNativeImageObservation {
        GeminiNativeImageObservation {
            preview_observations: self.preview_observations,
            final_image_count: self.finals.values().filter(|image| !image.thought).count() as u64,
            thought_image_count: self.finals.values().filter(|image| image.thought).count() as u64,
            terminal_candidate_count: self.terminal_candidates.len() as u64,
        }
    }

    pub fn usage_observation(
        &self,
        identity: cyder_domain::usage::observation::UsageComponentIdentity,
    ) -> Result<cyder_domain::usage::observation::UsageComponentObservation, GeminiImageError> {
        use cyder_domain::usage::observation::{
            IMAGE_OUTPUT_FINAL, ImageResultClass, ImageResultIdentity, ImageResultSource,
            TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD, UsageAccountingRole,
            UsageObservationSemantics, UsageQuantitySource,
        };
        if self.terminal_candidates.is_empty() {
            return Err(GeminiImageError::InvalidResponse);
        }
        let mut usage = cyder_domain::usage::observation::UsageComponentObservation::new(
            identity,
            UsageProducerProfile::GeminiConversation,
        )
        .map_err(|_| GeminiImageError::InvalidResponse)?;
        for (key, quantity) in [
            (TOKEN_INPUT_STANDARD, self.prompt_tokens),
            (TOKEN_OUTPUT_STANDARD, self.candidate_tokens),
        ] {
            if let Some(quantity) = quantity {
                usage
                    .observe_quantity(
                        key,
                        quantity,
                        UsageQuantitySource::ProviderReported,
                        UsageAccountingRole::Chargeable,
                        UsageObservationSemantics::TerminalAbsolute,
                    )
                    .map_err(|_| GeminiImageError::InvalidResponse)?;
            }
        }
        usage
            .observe_quantity(
                IMAGE_OUTPUT_FINAL,
                self.finals.values().filter(|image| !image.thought).count() as u64,
                UsageQuantitySource::GatewayObserved,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .map_err(|_| GeminiImageError::InvalidResponse)?;
        for (position, image) in &self.pending {
            let class = if image.thought {
                ImageResultClass::Thought
            } else if self.finals.contains_key(position) {
                ImageResultClass::Final
            } else {
                ImageResultClass::Preview
            };
            usage
                .observe_image_result(
                    ImageResultIdentity::new(
                        "gemini.candidate.part",
                        format!("{}:{}", position.candidate, position.part),
                    )
                    .map_err(|_| GeminiImageError::InvalidResponse)?,
                    class,
                    ImageResultSource::ProviderResponse,
                    image.spec.clone(),
                    true,
                    false,
                )
                .map_err(|_| GeminiImageError::InvalidResponse)?;
        }
        usage.observe_terminal();
        Ok(usage)
    }
}

fn decoded_image_spec(data: &str) -> Option<cyder_domain::usage::observation::ImageSpec> {
    use base64::Engine;
    use cyder_domain::{
        image_resource::{
            MAX_IMAGE_HEADER_PROBE_BYTES, checked_base64_encoded_len, probe_image_dimensions,
        },
        usage::observation::{ImageSpec, ImageSpecSource, ImageSpecValue},
    };
    let encoded_limit = checked_base64_encoded_len(MAX_IMAGE_HEADER_PROBE_BYTES).ok()?;
    let bytes = data.as_bytes();
    let mut prefix_len = bytes.len().min(encoded_limit);
    prefix_len -= prefix_len % 4;
    if prefix_len == 0 {
        return None;
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(&bytes[..prefix_len])
        .ok()?;
    let dimensions = probe_image_dimensions(&decoded).ok()??;
    Some(ImageSpec {
        width: Some(ImageSpecValue {
            value: dimensions.width,
            source: ImageSpecSource::DecodedHeader,
        }),
        height: Some(ImageSpecValue {
            value: dimensions.height,
            source: ImageSpecSource::DecodedHeader,
        }),
        resolution_tier: None,
        quality: None,
    })
}

fn sha256(value: &[u8]) -> String {
    Sha256::digest(value)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum GeminiImageError {
    #[error("Gemini response modalities are invalid")]
    InvalidResponseModalities,
    #[error("Gemini native image response is invalid")]
    InvalidResponse,
    #[error("Gemini native image part is invalid")]
    InvalidImagePart,
    #[error("Gemini native image reducer overflow")]
    Overflow,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn newapi_gemini_image_validation_counts_real_bytes_and_rejects_false_mime() {
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=";
        let valid = json!({"candidates":[{"content":{"parts":[{"inlineData":{"mimeType":"image/png","data":png}}]}}]});
        assert_eq!(validate_newapi_gemini_images(&valid).unwrap(), 1);
        let invalid = json!({"candidates":[{"content":{"parts":[{"inlineData":{"mimeType":"image/jpeg","data":png}}]}}]});
        assert!(validate_newapi_gemini_images(&invalid).is_err());
    }

    #[test]
    fn omitted_modalities_use_model_default_and_explicit_text_is_provable() {
        assert_eq!(
            classify_gemini_output_intent(&json!({}), true).unwrap(),
            GeminiOutputIntent::IncludesImage
        );
        assert_eq!(
            classify_gemini_output_intent(
                &json!({"generationConfig":{"responseModalities":["TEXT"]}}),
                true
            )
            .unwrap(),
            GeminiOutputIntent::TextOnly
        );
        assert_eq!(
            classify_gemini_output_intent(
                &json!({"generationConfig":{"responseModalities":["TEXT","IMAGE"]}}),
                false
            )
            .unwrap(),
            GeminiOutputIntent::IncludesImage
        );
        assert!(
            classify_gemini_output_intent(
                &json!({"generationConfig":{"responseModalities":["IMAGE","IMAGE"]}}),
                false
            )
            .is_err()
        );
    }

    #[test]
    fn stream_uses_stable_positions_and_counts_only_non_thought_terminal_images() {
        let mut reducer = GeminiNativeImageReducer::default();
        let preview = json!({"candidates":[{"index":0,"content":{"parts":[
            {"inlineData":{"mimeType":"image/png","data":"preview"}},
            {"thought":true,"thoughtSignature":"sig-1","inlineData":{"mimeType":"image/png","data":"thought"}}
        ]}}]});
        assert_eq!(
            reducer.observe_chunk(&preview).unwrap().final_image_count,
            0
        );
        let final_chunk = json!({"candidates":[{"index":0,"finishReason":"STOP","content":{"parts":[
            {"inlineData":{"mimeType":"image/png","data":"final"}},
            {"thought":true,"thoughtSignature":"sig-1","inlineData":{"mimeType":"image/png","data":"thought"}}
        ]}}],"usageMetadata":{"candidatesTokenCount":10}});
        let observation = reducer.observe_chunk(&final_chunk).unwrap();
        assert_eq!(
            (
                observation.final_image_count,
                observation.thought_image_count,
                observation.terminal_candidate_count
            ),
            (1, 1, 1)
        );
        assert_eq!(reducer.final_images().count(), 1);
        assert_eq!(
            reducer
                .observe_chunk(&final_chunk)
                .unwrap()
                .final_image_count,
            1
        );
        let identity = cyder_domain::usage::observation::UsageComponentIdentity::new(
            1,
            cyder_domain::usage::observation::UsageComponentRole::Primary,
            cyder_domain::model::BillingScene::Conversation,
            1,
            2,
            3,
            "public",
            "native",
        )
        .unwrap();
        let usage = reducer.usage_observation(identity).unwrap();
        let mut request = cyder_domain::usage::observation::RequestUsageObservation::default();
        request.add_component(usage).unwrap();
        let fact = request
            .freeze(cyder_domain::usage::observation::UsageFactFinality::Final)
            .unwrap();
        assert_eq!(fact.components()[0].image_results().len(), 2);
        assert_eq!(
            fact.components()[0]
                .image_results()
                .iter()
                .filter(|result| result.class
                    == cyder_domain::usage::observation::ImageResultClass::Thought)
                .count(),
            1
        );
        assert_eq!(
            fact.components()[0]
                .quantities()
                .iter()
                .find(
                    |quantity| quantity.key == cyder_domain::usage::observation::IMAGE_OUTPUT_FINAL
                )
                .and_then(|quantity| quantity.value.quantity()),
            Some(1)
        );
    }

    #[test]
    fn image_parts_require_image_mime_data_and_preserve_signature_association() {
        let mut reducer = GeminiNativeImageReducer::default();
        assert!(reducer.observe_chunk(&json!({"candidates":[{"finishReason":"STOP","content":{"parts":[{"inlineData":{"mimeType":"text/plain","data":"x"}}]}}]})).is_err());
        let valid = json!({"candidates":[{"finishReason":"STOP","content":{"parts":[{"thought":true,"thoughtSignature":"signature","inlineData":{"mimeType":"image/webp","data":"AA=="}}]}}]});
        reducer.observe_chunk(&valid).unwrap();
        assert_eq!(
            reducer
                .finals
                .values()
                .next()
                .unwrap()
                .thought_signature
                .as_deref(),
            Some("signature")
        );
    }

    #[test]
    fn terminal_candidate_preserves_unfinished_other_candidate_as_preview() {
        let mut reducer = GeminiNativeImageReducer::default();
        reducer
            .observe_chunk(&json!({"candidates":[
                {"index":0,"content":{"parts":[{"inlineData":{"mimeType":"image/png","data":"preview"}}]}},
                {"index":1,"finishReason":"STOP","content":{"parts":[]}}
            ]}))
            .unwrap();
        let identity = cyder_domain::usage::observation::UsageComponentIdentity::new(
            1,
            cyder_domain::usage::observation::UsageComponentRole::Primary,
            cyder_domain::model::BillingScene::Conversation,
            1,
            2,
            3,
            "public",
            "native",
        )
        .unwrap();
        let usage = reducer.usage_observation(identity).unwrap();
        let mut request = cyder_domain::usage::observation::RequestUsageObservation::default();
        request.add_component(usage).unwrap();
        let fact = request
            .freeze(cyder_domain::usage::observation::UsageFactFinality::Final)
            .unwrap();
        assert_eq!(fact.components()[0].image_results().len(), 1);
        assert_eq!(
            fact.components()[0].image_results()[0].class,
            cyder_domain::usage::observation::ImageResultClass::Preview
        );
        assert_eq!(fact.components()[0].final_image_count(), 0);
    }

    #[test]
    fn usage_results_preserve_decoded_image_dimensions() {
        use base64::Engine;
        let mut png = vec![0_u8; 24];
        png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        png[12..16].copy_from_slice(b"IHDR");
        png[16..20].copy_from_slice(&2_u32.to_be_bytes());
        png[20..24].copy_from_slice(&3_u32.to_be_bytes());
        let data = base64::engine::general_purpose::STANDARD.encode(png);
        let mut reducer = GeminiNativeImageReducer::default();
        reducer
            .observe_chunk(&json!({"candidates":[{
                "index": 0,
                "finishReason": "STOP",
                "content": {"parts":[{"inlineData":{"mimeType":"image/png","data":data}}]}
            }]}))
            .unwrap();
        let identity = cyder_domain::usage::observation::UsageComponentIdentity::new(
            1,
            cyder_domain::usage::observation::UsageComponentRole::Primary,
            cyder_domain::model::BillingScene::Conversation,
            1,
            2,
            3,
            "public",
            "native",
        )
        .unwrap();
        let usage = reducer.usage_observation(identity).unwrap();
        let mut request = cyder_domain::usage::observation::RequestUsageObservation::default();
        request.add_component(usage).unwrap();
        let fact = request
            .freeze(cyder_domain::usage::observation::UsageFactFinality::Final)
            .unwrap();
        let spec = fact.components()[0].image_results()[0]
            .spec
            .as_ref()
            .unwrap();
        assert_eq!(spec.width.as_ref().unwrap().value, 2);
        assert_eq!(spec.height.as_ref().unwrap().value, 3);
    }
}
