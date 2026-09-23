use axum::body::Bytes;
use base64::{Engine, engine::general_purpose::STANDARD};
use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiIdentity, ChannelType},
    enums::{RequestOperation, UpstreamProtocol},
    model_diagnostics::{DIAGNOSTIC_TEMPLATE_VERSION, DiagnosticCaseId},
};
use serde_json::{Value, json};
use thiserror::Error;

use super::execution::DiagnosticBufferedResponse;
use crate::service::request_evidence::RequestCompletionReceipt;

const RED_PIXEL_PNG_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACAQMAAABIeJ9nAAAAA1BMVEX/AAAZ4gk3AAAADElEQVQI12NgYGAAAAAEAAEnNCcKAAAAAElFTkSuQmCC";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageSizing {
    ExplicitKnownSmall,
    InterfaceDefault,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ImageDiagnosticTemplate {
    pub(crate) template_version: u32,
    pub(crate) case_id: DiagnosticCaseId,
    pub(crate) operation: RequestOperation,
    pub(crate) sizing: ImageSizing,
    pub(crate) content_type: String,
    pub(crate) body: Bytes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub(crate) enum ImageTemplateError {
    #[error("the diagnostic case is not an Images operation")]
    UnsupportedCase,
    #[error("the selected API does not implement the Images operation")]
    UnsupportedApi,
    #[error("the embedded ImageEdit fixture could not be materialized")]
    EmbeddedFixtureInvalid,
}

pub(crate) fn build_image_template(
    api: ChannelApiIdentity,
    case_id: DiagnosticCaseId,
    requested_model: &str,
) -> Result<ImageDiagnosticTemplate, ImageTemplateError> {
    let operation = match case_id {
        DiagnosticCaseId::ImageGeneration => RequestOperation::ImageGeneration,
        DiagnosticCaseId::ImageEdit => RequestOperation::ImageEdit,
        _ => return Err(ImageTemplateError::UnsupportedCase),
    };
    if !api
        .definition()
        .map_err(|_| ImageTemplateError::UnsupportedApi)?
        .implements_operation(operation)
    {
        return Err(ImageTemplateError::UnsupportedApi);
    }
    let sizing = if api.channel_type == ChannelType::Openai {
        ImageSizing::ExplicitKnownSmall
    } else {
        ImageSizing::InterfaceDefault
    };
    let (content_type, body) = if operation == RequestOperation::ImageGeneration {
        let mut request = json!({
            "model":requested_model,
            "prompt":"Create one simple solid red square."
        });
        if sizing == ImageSizing::ExplicitKnownSmall {
            request["size"] = Value::String("1024x1024".to_string());
            request["n"] = Value::from(1);
        }
        (
            "application/json".to_string(),
            Bytes::from(serde_json::to_vec(&request).expect("static Images template is JSON")),
        )
    } else {
        let image = STANDARD
            .decode(RED_PIXEL_PNG_BASE64)
            .map_err(|_| ImageTemplateError::EmbeddedFixtureInvalid)?;
        let boundary = "cyder-diagnostic-image-edit-v1";
        let mut body = Vec::new();
        append_text_part(&mut body, boundary, "model", requested_model);
        append_text_part(&mut body, boundary, "prompt", "Keep the square red.");
        append_file_part(
            &mut body,
            boundary,
            "image[]",
            "red.png",
            "image/png",
            &image,
        );
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        (
            format!("multipart/form-data; boundary={boundary}"),
            Bytes::from(body),
        )
    };
    Ok(ImageDiagnosticTemplate {
        template_version: DIAGNOSTIC_TEMPLATE_VERSION,
        case_id,
        operation,
        sizing,
        content_type,
        body,
    })
}

fn append_text_part(body: &mut Vec<u8>, boundary: &str, name: &str, value: &str) {
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        )
        .as_bytes(),
    );
}

fn append_file_part(
    body: &mut Vec<u8>,
    boundary: &str,
    name: &str,
    filename: &str,
    content_type: &str,
    bytes: &[u8],
) {
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n");
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageResultForm {
    Url,
    Base64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageUsageObservation {
    Observed,
    NotObserved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ImageAssertion {
    pub(crate) form: ImageResultForm,
    pub(crate) usage: ImageUsageObservation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub(crate) enum ImageAssertionFailure {
    #[error("the HTTP response was not successful")]
    HttpFailure,
    #[error("the upstream reported an application-level image failure")]
    ApplicationFailure,
    #[error("the image response JSON is invalid")]
    InvalidJson,
    #[error("the image response does not contain exactly one valid image result")]
    InvalidImageResult,
    #[error("the conversation response does not contain exactly one output image")]
    InvalidConversationImageCount,
    #[error("the request completion graph has the wrong component count")]
    InvalidComponentCount,
}

pub(crate) fn assert_images_response(
    response: &DiagnosticBufferedResponse,
    receipt: &RequestCompletionReceipt,
) -> Result<ImageAssertion, ImageAssertionFailure> {
    if !response.status.is_success() {
        return Err(ImageAssertionFailure::HttpFailure);
    }
    let value: Value =
        serde_json::from_slice(&response.body).map_err(|_| ImageAssertionFailure::InvalidJson)?;
    if value.get("error").is_some() || value.get("errors").is_some() {
        return Err(ImageAssertionFailure::ApplicationFailure);
    }
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .filter(|data| data.len() == 1)
        .ok_or(ImageAssertionFailure::InvalidImageResult)?;
    let result = &data[0];
    let form = match (
        result.get("url").and_then(Value::as_str),
        result.get("b64_json").and_then(Value::as_str),
    ) {
        (Some(url), None)
            if (url.starts_with("https://") || url.starts_with("http://"))
                && url.len() <= 8_192 =>
        {
            ImageResultForm::Url
        }
        (None, Some(encoded))
            if STANDARD
                .decode(encoded)
                .is_ok_and(|bytes| !bytes.is_empty()) =>
        {
            ImageResultForm::Base64
        }
        _ => return Err(ImageAssertionFailure::InvalidImageResult),
    };
    if receipt.cost.component_count != 1 {
        return Err(ImageAssertionFailure::InvalidComponentCount);
    }
    let usage = if value.get("usage").is_some() {
        ImageUsageObservation::Observed
    } else {
        ImageUsageObservation::NotObserved
    };
    Ok(ImageAssertion { form, usage })
}

pub(crate) fn assert_conversation_image_response(
    api: ChannelApiIdentity,
    case_id: DiagnosticCaseId,
    response: &DiagnosticBufferedResponse,
    receipt: &RequestCompletionReceipt,
) -> Result<ImageUsageObservation, ImageAssertionFailure> {
    if !response.status.is_success() {
        return Err(ImageAssertionFailure::HttpFailure);
    }
    let value: Value =
        serde_json::from_slice(&response.body).map_err(|_| ImageAssertionFailure::InvalidJson)?;
    if value.get("error").is_some() || value.get("errors").is_some() {
        return Err(ImageAssertionFailure::ApplicationFailure);
    }
    let protocol = api
        .definition()
        .map_err(|_| ImageAssertionFailure::InvalidJson)?
        .request_contract
        .wire_protocol();
    if cyder_transform::materialized_response_output_image_count(&value, protocol) != Some(1) {
        return Err(ImageAssertionFailure::InvalidConversationImageCount);
    }
    let expected_components = match (case_id, api.definition().map(|api| api.request_contract)) {
        (
            DiagnosticCaseId::ConversationImageOutput | DiagnosticCaseId::HostedImageTool,
            Ok(ApiRequestContractId::Responses),
        ) => 2,
        _ => 1,
    };
    if receipt.cost.component_count != expected_components {
        return Err(ImageAssertionFailure::InvalidComponentCount);
    }
    Ok(if has_conversation_image_usage(protocol, &value) {
        ImageUsageObservation::Observed
    } else {
        ImageUsageObservation::NotObserved
    })
}

fn has_conversation_image_usage(protocol: UpstreamProtocol, value: &Value) -> bool {
    match protocol {
        UpstreamProtocol::Openai => value.get("usage").is_some(),
        UpstreamProtocol::Responses => {
            value.get("usage").is_some() || value.get("tool_usage").is_some()
        }
        UpstreamProtocol::Anthropic => value.get("usage").is_some(),
        UpstreamProtocol::Gemini => value.get("usageMetadata").is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::request_evidence::{
        RequestCompletionCost, RequestCompletionCostApplicability, RequestCompletionPersistence,
    };
    use axum::http::{HeaderMap, StatusCode};
    use cyder_domain::{
        channel::{ChannelApiId, ChannelType},
        enums::{ExecutionStage, RequestRecordStatus},
        model_diagnostics::{CostCompleteness, ExactPicos},
        request_evidence::RequestRecordId,
    };

    fn response(value: Value) -> DiagnosticBufferedResponse {
        DiagnosticBufferedResponse {
            status: StatusCode::OK,
            headers: HeaderMap::new(),
            body: Bytes::from(serde_json::to_vec(&value).unwrap()),
        }
    }

    fn receipt(components: u16) -> RequestCompletionReceipt {
        RequestCompletionReceipt {
            request_id: RequestRecordId::parse("00000000-0000-4000-8000-000000000001").unwrap(),
            request_status: RequestRecordStatus::Success,
            terminal_stage: ExecutionStage::DownstreamSend,
            cost: RequestCompletionCost {
                applicability: RequestCompletionCostApplicability::Applicable,
                currency: None,
                amount_picos: Some(ExactPicos::ZERO),
                completeness: CostCompleteness::Complete,
                component_count: components,
                unknown_component_count: 0,
                incomplete_component_count: 0,
                settlement_status: None,
            },
            usage: Default::default(),
            persistence: RequestCompletionPersistence::Inserted,
        }
    }

    #[test]
    fn r105_r109_image_templates_omit_unproven_size_and_tool_model() {
        for channel_type in [ChannelType::Xai, ChannelType::NewApi] {
            let generation = build_image_template(
                ChannelApiIdentity {
                    channel_type,
                    api_id: ChannelApiId::ImagesGenerations,
                },
                DiagnosticCaseId::ImageGeneration,
                "image-model",
            )
            .unwrap();
            assert_eq!(generation.template_version, 3);
            assert_eq!(generation.sizing, ImageSizing::InterfaceDefault);
            let body: Value = serde_json::from_slice(&generation.body).unwrap();
            assert_eq!(body["model"], "image-model");
            assert!(body.get("size").is_none());
            assert!(body.get("quality").is_none());
            assert!(body.get("n").is_none());
            let edit = build_image_template(
                ChannelApiIdentity {
                    channel_type,
                    api_id: ChannelApiId::ImagesEdits,
                },
                DiagnosticCaseId::ImageEdit,
                "image-model",
            )
            .unwrap();
            let body = String::from_utf8_lossy(&edit.body);
            assert!(body.contains("name=\"image[]\""));
            assert!(!body.contains("name=\"size\""));
            assert!(!body.contains("name=\"quality\""));
        }
    }

    #[test]
    fn templates_fix_one_image_and_distinguish_known_size_from_interface_default() {
        let openai = build_image_template(
            ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ImagesGenerations,
            },
            DiagnosticCaseId::ImageGeneration,
            "model",
        )
        .unwrap();
        assert_eq!(openai.sizing, ImageSizing::ExplicitKnownSmall);
        let body: Value = serde_json::from_slice(&openai.body).unwrap();
        assert_eq!(body["n"], 1);
        assert_eq!(body["size"], "1024x1024");

        let compatible = build_image_template(
            ChannelApiIdentity {
                channel_type: ChannelType::OpenaiCompatible,
                api_id: ChannelApiId::ImagesGenerations,
            },
            DiagnosticCaseId::ImageGeneration,
            "model",
        )
        .unwrap();
        assert_eq!(compatible.sizing, ImageSizing::InterfaceDefault);
        let body: Value = serde_json::from_slice(&compatible.body).unwrap();
        assert!(body.get("size").is_none());

        let edit = build_image_template(
            ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ImagesEdits,
            },
            DiagnosticCaseId::ImageEdit,
            "model",
        )
        .unwrap();
        assert!(
            edit.content_type
                .starts_with("multipart/form-data; boundary=")
        );
        assert!(
            edit.body
                .windows(8)
                .any(|window| window == b"\x89PNG\r\n\x1a\n")
        );
    }

    #[test]
    fn image_result_forms_and_missing_usage_are_explicit() {
        assert_eq!(
            assert_images_response(
                &response(json!({"data":[{"url":"https://images.invalid/result.png"}]})),
                &receipt(1)
            )
            .unwrap(),
            ImageAssertion {
                form: ImageResultForm::Url,
                usage: ImageUsageObservation::NotObserved,
            }
        );
        assert_eq!(
            assert_images_response(
                &response(json!({"data":[{"b64_json":"UE5H"}],"usage":{"images":1}})),
                &receipt(1)
            )
            .unwrap(),
            ImageAssertion {
                form: ImageResultForm::Base64,
                usage: ImageUsageObservation::Observed,
            }
        );
        assert_eq!(
            assert_images_response(
                &response(json!({"data":[{"b64_json":"not base64"}]})),
                &receipt(1)
            ),
            Err(ImageAssertionFailure::InvalidImageResult)
        );
        assert_eq!(
            assert_images_response(
                &response(json!({"error":{"message":"generation failed"}})),
                &receipt(1)
            ),
            Err(ImageAssertionFailure::ApplicationFailure)
        );
    }

    #[test]
    fn native_conversation_and_hosted_image_counts_require_the_right_components() {
        let gemini_api = ChannelApiIdentity {
            channel_type: ChannelType::Gemini,
            api_id: ChannelApiId::GenerateContent,
        };
        let gemini = response(json!({
            "candidates":[{"content":{"parts":[{"inlineData":{"mimeType":"image/png","data":"UE5H"}}]},"finishReason":"STOP"}],
            "usageMetadata":{"totalTokenCount":2}
        }));
        assert_eq!(
            assert_conversation_image_response(
                gemini_api,
                DiagnosticCaseId::ConversationImageOutput,
                &gemini,
                &receipt(1),
            ),
            Ok(ImageUsageObservation::Observed)
        );

        let responses_api = ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::Responses,
        };
        let hosted = response(json!({
            "status":"completed",
            "output":[{"type":"image_generation_call","id":"call-1","status":"completed","result":"UE5H"}],
            "usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2},
            "tool_usage":{"image_gen":{"images":1}}
        }));
        assert_eq!(
            assert_conversation_image_response(
                responses_api,
                DiagnosticCaseId::HostedImageTool,
                &hosted,
                &receipt(2),
            ),
            Ok(ImageUsageObservation::Observed)
        );
        assert_eq!(
            assert_conversation_image_response(
                responses_api,
                DiagnosticCaseId::HostedImageTool,
                &hosted,
                &receipt(1),
            ),
            Err(ImageAssertionFailure::InvalidComponentCount)
        );
        assert_eq!(
            assert_conversation_image_response(
                responses_api,
                DiagnosticCaseId::ConversationImageOutput,
                &hosted,
                &receipt(2),
            ),
            Ok(ImageUsageObservation::Observed),
        );
    }

    #[test]
    fn r105_r109_newapi_chat_image_assertion_uses_native_carrier() {
        let api = ChannelApiIdentity {
            channel_type: ChannelType::NewApi,
            api_id: ChannelApiId::ChatCompletions,
        };
        let output = response(json!({
            "choices":[{"message":{"role":"assistant","content":null,"images":[{
                "image_url":{"url":"https://images.invalid/generated.png"}
            }]},"finish_reason":"stop"}],
            "usage":{"prompt_tokens":1,"completion_tokens":1}
        }));
        assert_eq!(
            assert_conversation_image_response(
                api,
                DiagnosticCaseId::ConversationImageOutput,
                &output,
                &receipt(1),
            ),
            Ok(ImageUsageObservation::Observed)
        );
    }
}
