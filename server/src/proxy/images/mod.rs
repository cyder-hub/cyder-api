use std::{
    collections::HashMap,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

use axum::{
    body::{Body, Bytes, HttpBody},
    extract::Request,
    http::{HeaderMap, header::CONTENT_TYPE},
    response::Response,
};
use hyper::body::{Frame, SizeHint};

use crate::service::app_state::AppState;
use crate::service::cache::types::CacheApiKey;
use cyder_domain::{enums::RequestOperation, request_evidence::ArtifactKindV4};
use cyder_transform::images::{
    ImagesOperation, ImagesRequest, ImagesRequestError, MultipartAttachment, MultipartImagesRequest,
};

use super::{
    ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility,
    cancellation::ProxyCancellationContext,
    pipeline::{OperationAdapter, ProxyPipelineContext},
    request::parse_raw_request,
    request_context::ProxyRequestContext,
    runtime::{facade::ImagesOrchestrationInput, route_resolver::ExecutionPlan},
};
use crate::service::image_admission::ImageGenerationLease;

pub(super) async fn images_proxy_handler(
    app_state: Arc<AppState>,
    query_params: HashMap<String, String>,
    request: Request<Body>,
    operation: RequestOperation,
) -> Result<Response<Body>, ProxyError> {
    OperationAdapter::images(operation)
        .execute(app_state, query_params, request)
        .await
}

#[derive(Clone, Debug)]
pub(super) struct ParsedImagesProxyRequest {
    request: ImagesRequest,
    raw_body: Bytes,
    attachments: Vec<MultipartAttachment>,
    content_type: String,
}

impl ParsedImagesProxyRequest {
    pub(super) fn request(&self) -> &ImagesRequest {
        &self.request
    }
}

pub(super) struct ImagesExecutionInput {
    pub cancellation: ProxyCancellationContext,
    pub api_key: Arc<CacheApiKey>,
    pub operation: RequestOperation,
    pub execution_plan: ExecutionPlan,
    pub original_headers: HeaderMap,
    pub request_context: Arc<ProxyRequestContext>,
    pub parsed_request: ParsedImagesProxyRequest,
}

fn parse_error(error: ImagesRequestError) -> ProxyError {
    ProxyError::gateway(
        ProxyErrorCode::InvalidRequestError,
        ExecutionStage::Parse,
        ResponseVisibility::NotVisible,
        Some(error.to_string()),
        format!("invalid Images request: {error}"),
    )
}

pub(super) async fn parse_images_downstream_request(
    context: &ProxyPipelineContext,
    request: Request<Body>,
    operation: RequestOperation,
) -> Result<ParsedImagesProxyRequest, ProxyError> {
    let content_type = request
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| parse_error(ImagesRequestError::UnsupportedContentType))?
        .to_owned();
    let evidence = context
        .request_context
        .evidence()
        .expect("authenticated request evidence should be attached");
    let outcome = parse_raw_request(
        request,
        context.app_state.max_body_size(),
        evidence.request_record_id(),
        context.app_state.artifact_writer().as_ref(),
    )
    .await?;
    let (raw_body, artifact_capture) = outcome.into_parts();
    if !evidence.record_artifact_capture(ArtifactKindV4::DownstreamRequest, artifact_capture) {
        crate::error_event!(
            "artifact.capture_slot_rejected",
            artifact_kind = ArtifactKindV4::DownstreamRequest.as_str(),
        );
    }
    let raw_body = raw_body?;
    let images_operation = match operation {
        RequestOperation::ImageGeneration => ImagesOperation::Generation,
        RequestOperation::ImageEdit => ImagesOperation::Edit,
        _ => return Err(parse_error(ImagesRequestError::InvalidShape)),
    };
    let (request, attachments) = if content_type
        .split(';')
        .next()
        .is_some_and(|value| value.trim() == "application/json")
    {
        (
            ImagesRequest::parse_json(images_operation, &raw_body).map_err(parse_error)?,
            Vec::new(),
        )
    } else if content_type.starts_with("multipart/form-data")
        && operation == RequestOperation::ImageEdit
    {
        let parsed = MultipartImagesRequest::parse_edit(&content_type, raw_body.clone())
            .map_err(parse_error)?;
        (parsed.request, parsed.attachments)
    } else {
        return Err(parse_error(ImagesRequestError::UnsupportedContentType));
    };
    Ok(ParsedImagesProxyRequest {
        request,
        raw_body,
        attachments,
        content_type,
    })
}

pub(super) async fn execute_images_proxy(
    app_state: Arc<AppState>,
    input: ImagesExecutionInput,
) -> Result<Response<Body>, ProxyError> {
    let ImagesExecutionInput {
        cancellation,
        api_key,
        operation,
        execution_plan,
        original_headers,
        request_context,
        parsed_request,
    } = input;
    super::runtime::facade::execute_images(
        app_state,
        ImagesOrchestrationInput {
            cancellation,
            api_key,
            operation,
            execution_plan,
            original_headers,
            request_context,
            request: parsed_request.request,
            raw_body: parsed_request.raw_body,
            attachments: parsed_request.attachments,
            content_type: parsed_request.content_type,
        },
    )
    .await
}

pub(super) fn hold_image_lease_until_body_completion(
    response: Response<Body>,
    lease: ImageGenerationLease,
) -> Response<Body> {
    let (parts, body) = response.into_parts();
    Response::from_parts(
        parts,
        Body::new(ImageLeaseBody {
            inner: Box::pin(body),
            lease: Some(lease),
        }),
    )
}

struct ImageLeaseBody {
    inner: Pin<Box<Body>>,
    lease: Option<ImageGenerationLease>,
}

impl HttpBody for ImageLeaseBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        let result = this.inner.as_mut().poll_frame(context);
        if matches!(&result, Poll::Ready(None) | Poll::Ready(Some(Err(_)))) {
            this.lease.take();
        }
        result
    }

    fn is_end_stream(&self) -> bool {
        self.inner.as_ref().is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.as_ref().size_hint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::image_admission::ImageGenerationAdmission;
    use futures::stream;

    #[tokio::test]
    async fn image_leases_remain_held_until_body_completion_or_drop() {
        let admission = ImageGenerationAdmission::new(4);
        let mut responses = (0..4)
            .map(|_| {
                let lease = admission.try_acquire().expect("one of four image slots");
                hold_image_lease_until_body_completion(
                    Response::new(Body::from(Bytes::from_static(b"image"))),
                    lease,
                )
            })
            .collect::<Vec<_>>();

        assert_eq!(admission.active(), 4);
        assert!(admission.try_acquire().is_err());

        let completed = responses.pop().expect("response").into_body();
        assert_eq!(
            axum::body::to_bytes(completed, 16).await.unwrap(),
            Bytes::from_static(b"image")
        );
        assert_eq!(admission.active(), 3);

        drop(responses);
        assert_eq!(admission.active(), 0);
    }

    #[tokio::test]
    async fn image_lease_is_released_when_the_body_errors() {
        let admission = ImageGenerationAdmission::new(1);
        let lease = admission.try_acquire().unwrap();
        let failing = stream::once(async {
            Err::<Bytes, std::io::Error>(std::io::Error::other("synthetic body failure"))
        });
        let response = hold_image_lease_until_body_completion(
            Response::new(Body::from_stream(failing)),
            lease,
        );

        assert!(
            axum::body::to_bytes(response.into_body(), 16)
                .await
                .is_err()
        );
        assert_eq!(admission.active(), 0);
    }
}
