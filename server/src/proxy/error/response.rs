use axum::{
    body::{Body, Bytes},
    http::{
        HeaderMap, HeaderName, HeaderValue, StatusCode,
        header::{CACHE_CONTROL, CONTENT_TYPE, RETRY_AFTER, WWW_AUTHENTICATE},
    },
    response::Response,
};
use serde::Serialize;
use std::sync::Arc;

use crate::logging::{RequestCompletionError, RequestCompletionFacts};
use {
    crate::proxy::{
        request_context::{ProxyRequestContext, RequestId, X_REQUEST_ID},
        response_materializer::MaterializedHttpResponse,
    },
    cyder_domain::enums::{ActualResponseMode, DownstreamProtocol, RequestRecordStatus},
};

use super::{
    CreditBalanceResponseDetail, ProxyError, ProxyErrorCode, upstream::UpstreamErrorPayload,
};

const ANTHROPIC_REQUEST_ID: HeaderName = HeaderName::from_static("request-id");
const X_CONTENT_TYPE_OPTIONS: HeaderName = HeaderName::from_static("x-content-type-options");

#[derive(Debug)]
pub(crate) struct ProtocolErrorResponseAdapter {
    downstream_protocol: DownstreamProtocol,
    request_id: RequestId,
    request_context: Option<Arc<ProxyRequestContext>>,
}

impl ProtocolErrorResponseAdapter {
    pub(crate) const fn new(
        downstream_protocol: DownstreamProtocol,
        request_id: RequestId,
    ) -> Self {
        Self {
            downstream_protocol,
            request_id,
            request_context: None,
        }
    }

    pub(crate) fn for_request(
        downstream_protocol: DownstreamProtocol,
        request_context: Arc<ProxyRequestContext>,
    ) -> Self {
        Self {
            downstream_protocol,
            request_id: request_context.request_id.clone(),
            request_context: Some(request_context),
        }
    }

    pub(crate) fn proxy_error_response(&self, error: ProxyError) -> Response<Body> {
        self.try_proxy_error_response(&error)
            .expect("closed protocol error envelope serialization must succeed")
            .into_response()
    }

    pub(crate) fn try_proxy_error_response(
        &self,
        error: &ProxyError,
    ) -> Result<MaterializedHttpResponse, ProtocolErrorResponseBuildError> {
        self.complete_early_proxy_error(error);
        crate::logging::log_proxy_error_event(
            "proxy.error_response",
            self.downstream_protocol,
            &error,
        );
        let fact = ProtocolResponseFact {
            status: error.status_code(),
            code: error.code().as_str(),
            category: proxy_error_category(error.code(), self.downstream_protocol),
            message: error.public_message(),
            upstream_error: error.upstream_error(),
            credit_balance: error.response_hints().credit_balance(),
        };
        self.try_render(fact, error.response_hints().retry_after(), HeaderMap::new())
    }

    pub(crate) fn router_rejection_response(&self, rejection: RouterRejection) -> Response<Body> {
        self.router_rejection_response_with_headers(rejection, HeaderMap::new())
    }

    /// HTTP-only local directory 404. Its caller owns terminal observation;
    /// there is deliberately no persistent ProxyErrorCode for this case.
    pub(crate) fn local_model_not_found_response(&self) -> Response<Body> {
        let category = match self.downstream_protocol {
            DownstreamProtocol::Openai | DownstreamProtocol::Responses => "invalid_request_error",
            DownstreamProtocol::Anthropic => "not_found_error",
            DownstreamProtocol::Gemini => "NOT_FOUND",
        };
        self.render(
            ProtocolResponseFact {
                status: StatusCode::NOT_FOUND,
                code: "model_not_found",
                category,
                message: "Model not found.",
                upstream_error: None,
                credit_balance: None,
            },
            None,
            HeaderMap::new(),
        )
    }

    pub(crate) fn router_rejection_response_with_headers(
        &self,
        rejection: RouterRejection,
        standard_headers: HeaderMap,
    ) -> Response<Body> {
        self.complete_router_rejection(rejection);
        crate::debug_event!(
            "proxy.router_rejection_response",
            request_id = self.request_id.as_str(),
            downstream_protocol = downstream_protocol_name(self.downstream_protocol),
            error_code = rejection.code(),
            error_http_status = rejection.status_code().as_u16(),
        );
        let fact = ProtocolResponseFact {
            status: rejection.status_code(),
            code: rejection.code(),
            category: rejection.category(self.downstream_protocol),
            message: rejection.public_message(),
            upstream_error: None,
            credit_balance: None,
        };
        self.render(fact, None, standard_headers)
    }

    fn render(
        &self,
        fact: ProtocolResponseFact<'_>,
        retry_after: Option<super::RetryAfterSeconds>,
        standard_headers: HeaderMap,
    ) -> Response<Body> {
        self.try_render(fact, retry_after, standard_headers)
            .expect("closed protocol response serialization must succeed")
            .into_response()
    }

    fn try_render(
        &self,
        fact: ProtocolResponseFact<'_>,
        retry_after: Option<super::RetryAfterSeconds>,
        mut standard_headers: HeaderMap,
    ) -> Result<MaterializedHttpResponse, ProtocolErrorResponseBuildError> {
        let envelope = match self.downstream_protocol {
            DownstreamProtocol::Openai | DownstreamProtocol::Responses => {
                ProtocolEnvelope::OpenAi(OpenAiEnvelope {
                    error: OpenAiError {
                        message: fact.message,
                        error_type: fact.category,
                        param: None,
                        code: fact.code,
                        credit_balance: fact.credit_balance.map(Into::into),
                    },
                    upstream_error: fact.upstream_error,
                })
            }
            DownstreamProtocol::Anthropic => ProtocolEnvelope::Anthropic(AnthropicEnvelope {
                response_type: "error",
                error: AnthropicError {
                    error_type: fact.category,
                    message: fact.message,
                    code: fact.code,
                    credit_balance: fact.credit_balance.map(Into::into),
                },
                request_id: self.request_id.as_str(),
                upstream_error: fact.upstream_error,
            }),
            DownstreamProtocol::Gemini => ProtocolEnvelope::Gemini(GeminiEnvelope {
                error: GeminiError {
                    code: fact.status.as_u16(),
                    message: fact.message,
                    status: fact.category,
                    details: gemini_error_details(
                        self.request_id.as_str(),
                        fact.code,
                        fact.credit_balance,
                    ),
                },
                upstream_error: fact.upstream_error,
            }),
        };

        let body = serde_json::to_vec(&envelope)
            .map(Bytes::from)
            .map_err(|_| ProtocolErrorResponseBuildError)?;
        self.apply_headers(&mut standard_headers, fact.status, retry_after);
        Ok(MaterializedHttpResponse::new(
            fact.status,
            standard_headers,
            body,
        ))
    }

    fn apply_headers(
        &self,
        headers: &mut HeaderMap,
        status: StatusCode,
        retry_after: Option<super::RetryAfterSeconds>,
    ) {
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
        headers.insert(
            &X_REQUEST_ID,
            HeaderValue::from_str(self.request_id.as_str())
                .expect("canonical request id must be a valid header value"),
        );

        if self.downstream_protocol == DownstreamProtocol::Anthropic {
            headers.insert(
                ANTHROPIC_REQUEST_ID,
                HeaderValue::from_str(self.request_id.as_str())
                    .expect("canonical request id must be a valid header value"),
            );
        }

        if status == StatusCode::UNAUTHORIZED
            && matches!(
                self.downstream_protocol,
                DownstreamProtocol::Openai
                    | DownstreamProtocol::Responses
                    | DownstreamProtocol::Anthropic
            )
        {
            headers.insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }

        if let Some(retry_after) = retry_after {
            headers.insert(
                RETRY_AFTER,
                HeaderValue::from_str(&retry_after.get().to_string())
                    .expect("non-zero retry-after seconds must be a valid header value"),
            );
        }
    }

    fn complete_early_proxy_error(&self, error: &ProxyError) {
        let Some(context) = self
            .request_context
            .as_ref()
            .filter(|context| context.evidence().is_none())
        else {
            return;
        };
        let route_metadata = context.route_metadata();
        context.observation().complete(&RequestCompletionFacts {
            request_status: if error.code().is_cancellation() {
                RequestRecordStatus::Cancelled
            } else {
                RequestRecordStatus::Error
            },
            stage: error.stage(),
            duration_ms: request_duration_ms(context),
            downstream_protocol: self.downstream_protocol,
            operation: route_metadata.and_then(|metadata| metadata.operation),
            requested_response_mode: route_metadata.map(|metadata| metadata.initial_stream_mode),
            actual_response_mode: Some(ActualResponseMode::NonStreaming),
            downstream_http_status: Some(error.status_code().as_u16()),
            response_visibility: Some(error.response_visibility()),
            upstream_protocol: None,
            error_code: Some(RequestCompletionError::Proxy(error.code())),
        });
    }

    fn complete_router_rejection(&self, rejection: RouterRejection) {
        let Some(context) = self
            .request_context
            .as_ref()
            .filter(|context| context.evidence().is_none())
        else {
            return;
        };
        context.observation().complete(&RequestCompletionFacts {
            request_status: RequestRecordStatus::Error,
            stage: crate::proxy::ExecutionStage::Receive,
            duration_ms: request_duration_ms(context),
            downstream_protocol: self.downstream_protocol,
            operation: None,
            requested_response_mode: None,
            actual_response_mode: Some(ActualResponseMode::NonStreaming),
            downstream_http_status: Some(rejection.status_code().as_u16()),
            response_visibility: Some(crate::proxy::ResponseVisibility::NotVisible),
            upstream_protocol: None,
            error_code: Some(match rejection {
                RouterRejection::RouteNotFound => RequestCompletionError::RouteNotFound,
                RouterRejection::MethodNotAllowed => RequestCompletionError::MethodNotAllowed,
            }),
        });
    }
}

fn request_duration_ms(context: &ProxyRequestContext) -> i64 {
    context
        .received_at_instant
        .elapsed()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProtocolErrorResponseBuildError;

struct ProtocolResponseFact<'a> {
    status: StatusCode,
    code: &'a str,
    category: &'a str,
    message: &'a str,
    upstream_error: Option<&'a UpstreamErrorPayload>,
    credit_balance: Option<CreditBalanceResponseDetail>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ProtocolEnvelope<'a> {
    OpenAi(OpenAiEnvelope<'a>),
    Anthropic(AnthropicEnvelope<'a>),
    Gemini(GeminiEnvelope<'a>),
}

#[derive(Serialize)]
struct OpenAiEnvelope<'a> {
    error: OpenAiError<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    upstream_error: Option<&'a UpstreamErrorPayload>,
}

#[derive(Serialize)]
struct OpenAiError<'a> {
    message: &'a str,
    #[serde(rename = "type")]
    error_type: &'a str,
    param: Option<&'a str>,
    code: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    credit_balance: Option<CreditBalanceDetail>,
}

#[derive(Serialize)]
struct AnthropicEnvelope<'a> {
    #[serde(rename = "type")]
    response_type: &'static str,
    error: AnthropicError<'a>,
    request_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    upstream_error: Option<&'a UpstreamErrorPayload>,
}

#[derive(Serialize)]
struct AnthropicError<'a> {
    #[serde(rename = "type")]
    error_type: &'a str,
    message: &'a str,
    code: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    credit_balance: Option<CreditBalanceDetail>,
}

#[derive(Serialize)]
struct GeminiEnvelope<'a> {
    error: GeminiError<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    upstream_error: Option<&'a UpstreamErrorPayload>,
}

#[derive(Serialize)]
struct GeminiError<'a> {
    code: u16,
    message: &'a str,
    status: &'a str,
    details: Vec<GeminiErrorDetail<'a>>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum GeminiErrorDetail<'a> {
    ErrorInfo(GoogleRpcErrorInfo<'a>),
    CreditBalance(GeminiCreditBalanceDetail),
}

#[derive(Serialize)]
struct GoogleRpcErrorInfo<'a> {
    #[serde(rename = "@type")]
    detail_type: &'static str,
    reason: String,
    domain: &'static str,
    metadata: GoogleRpcErrorInfoMetadata<'a>,
}

#[derive(Serialize)]
struct GoogleRpcErrorInfoMetadata<'a> {
    request_id: &'a str,
    cyder_code: &'a str,
}

#[derive(Clone, Serialize)]
struct CreditBalanceDetail {
    currency: &'static str,
    available_amount_picos: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_replenishment_at: Option<i64>,
}

impl From<CreditBalanceResponseDetail> for CreditBalanceDetail {
    fn from(detail: CreditBalanceResponseDetail) -> Self {
        Self {
            currency: detail.currency(),
            available_amount_picos: detail.available_amount_picos().to_string(),
            next_replenishment_at: detail.next_replenishment_at(),
        }
    }
}

#[derive(Serialize)]
struct GeminiCreditBalanceDetail {
    #[serde(rename = "@type")]
    detail_type: &'static str,
    currency: &'static str,
    available_amount_picos: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_replenishment_at: Option<i64>,
}

fn gemini_error_details<'a>(
    request_id: &'a str,
    code: &'a str,
    credit_balance: Option<CreditBalanceResponseDetail>,
) -> Vec<GeminiErrorDetail<'a>> {
    let mut details = vec![GeminiErrorDetail::ErrorInfo(GoogleRpcErrorInfo {
        detail_type: "type.googleapis.com/google.rpc.ErrorInfo",
        reason: code.to_ascii_uppercase(),
        domain: "cyder.gateway",
        metadata: GoogleRpcErrorInfoMetadata {
            request_id,
            cyder_code: code,
        },
    })];
    if let Some(detail) = credit_balance {
        details.push(GeminiErrorDetail::CreditBalance(
            GeminiCreditBalanceDetail {
                detail_type: "type.googleapis.com/cyder.gateway.CreditBalance",
                currency: detail.currency(),
                available_amount_picos: detail.available_amount_picos().to_string(),
                next_replenishment_at: detail.next_replenishment_at(),
            },
        ));
    }
    details
}

const fn downstream_protocol_name(protocol: DownstreamProtocol) -> &'static str {
    match protocol {
        DownstreamProtocol::Openai => "openai",
        DownstreamProtocol::Responses => "responses",
        DownstreamProtocol::Anthropic => "anthropic",
        DownstreamProtocol::Gemini => "gemini",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RouterRejection {
    RouteNotFound,
    MethodNotAllowed,
}

impl RouterRejection {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 2] = [Self::RouteNotFound, Self::MethodNotAllowed];

    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::RouteNotFound => "route_not_found_error",
            Self::MethodNotAllowed => "method_not_allowed_error",
        }
    }

    pub(crate) const fn status_code(self) -> StatusCode {
        match self {
            Self::RouteNotFound => StatusCode::NOT_FOUND,
            Self::MethodNotAllowed => StatusCode::METHOD_NOT_ALLOWED,
        }
    }

    pub(crate) const fn public_message(self) -> &'static str {
        match self {
            Self::RouteNotFound => "The requested gateway route was not found.",
            Self::MethodNotAllowed => {
                "The requested HTTP method is not allowed for this gateway route."
            }
        }
    }

    pub(crate) const fn category(self, downstream_protocol: DownstreamProtocol) -> &'static str {
        match downstream_protocol {
            DownstreamProtocol::Openai => match self {
                Self::RouteNotFound | Self::MethodNotAllowed => "invalid_request_error",
            },
            DownstreamProtocol::Responses => match self {
                Self::RouteNotFound | Self::MethodNotAllowed => "invalid_request_error",
            },
            DownstreamProtocol::Anthropic => match self {
                Self::RouteNotFound => "not_found_error",
                Self::MethodNotAllowed => "invalid_request_error",
            },
            DownstreamProtocol::Gemini => match self {
                Self::RouteNotFound => "NOT_FOUND",
                Self::MethodNotAllowed => "UNIMPLEMENTED",
            },
        }
    }
}

pub(crate) const fn proxy_error_category(
    code: ProxyErrorCode,
    downstream_protocol: DownstreamProtocol,
) -> &'static str {
    match downstream_protocol {
        DownstreamProtocol::Openai => openai_error_type(code),
        DownstreamProtocol::Responses => openai_error_type(code),
        DownstreamProtocol::Anthropic => anthropic_error_type(code),
        DownstreamProtocol::Gemini => gemini_error_status(code),
    }
}

const fn openai_error_type(code: ProxyErrorCode) -> &'static str {
    match code {
        ProxyErrorCode::AuthenticationError => "authentication_error",
        ProxyErrorCode::ApiKeyDisabledError
        | ProxyErrorCode::ApiKeyExpiredError
        | ProxyErrorCode::PermissionError => "permission_error",
        ProxyErrorCode::InvalidRequestError
        | ProxyErrorCode::SensitiveContentBlocked
        | ProxyErrorCode::SensitiveContentRuleConflict
        | ProxyErrorCode::SensitiveContentReplacementCollision
        | ProxyErrorCode::SensitiveContentLimitExceeded
        | ProxyErrorCode::UnsupportedCapabilityError
        | ProxyErrorCode::UpstreamInvalidRequestError
        | ProxyErrorCode::RequestBodyTooLargeError
        | ProxyErrorCode::UpstreamPayloadTooLargeError
        | ProxyErrorCode::ClientCancelledError => "invalid_request_error",
        ProxyErrorCode::RateLimitError
        | ProxyErrorCode::ConcurrencyLimitError
        | ProxyErrorCode::QuotaExhaustedError
        | ProxyErrorCode::CreditBalanceExhausted
        | ProxyErrorCode::UpstreamRateLimitError => "rate_limit_error",
        ProxyErrorCode::RequestPatchConflictError
        | ProxyErrorCode::SensitiveContentPolicyUnavailable
        | ProxyErrorCode::SensitiveContentBusy
        | ProxyErrorCode::SensitiveContentProcessingFailed
        | ProxyErrorCode::BillingServiceUnavailable
        | ProxyErrorCode::ConfigurationRestartRequiredError
        | ProxyErrorCode::GatewayShutdownError
        | ProxyErrorCode::ImageCapacityUnavailable
        | ProxyErrorCode::ServerError
        | ProxyErrorCode::ProtocolTransformError
        | ProxyErrorCode::ProviderConfigurationError
        | ProxyErrorCode::DownstreamSendError
        | ProxyErrorCode::UpstreamAuthenticationError
        | ProxyErrorCode::UpstreamUnexpectedStatusError
        | ProxyErrorCode::UpstreamConnectError
        | ProxyErrorCode::UpstreamRequestError
        | ProxyErrorCode::UpstreamResponseError
        | ProxyErrorCode::UpstreamServiceError
        | ProxyErrorCode::UpstreamTimeoutError => "server_error",
    }
}

const fn anthropic_error_type(code: ProxyErrorCode) -> &'static str {
    match code {
        ProxyErrorCode::AuthenticationError => "authentication_error",
        ProxyErrorCode::ApiKeyDisabledError
        | ProxyErrorCode::ApiKeyExpiredError
        | ProxyErrorCode::PermissionError => "permission_error",
        ProxyErrorCode::InvalidRequestError
        | ProxyErrorCode::SensitiveContentBlocked
        | ProxyErrorCode::SensitiveContentRuleConflict
        | ProxyErrorCode::SensitiveContentReplacementCollision
        | ProxyErrorCode::SensitiveContentLimitExceeded
        | ProxyErrorCode::UnsupportedCapabilityError
        | ProxyErrorCode::UpstreamInvalidRequestError
        | ProxyErrorCode::ClientCancelledError => "invalid_request_error",
        ProxyErrorCode::RequestBodyTooLargeError | ProxyErrorCode::UpstreamPayloadTooLargeError => {
            "request_too_large"
        }
        ProxyErrorCode::RateLimitError
        | ProxyErrorCode::ConcurrencyLimitError
        | ProxyErrorCode::QuotaExhaustedError
        | ProxyErrorCode::CreditBalanceExhausted
        | ProxyErrorCode::UpstreamRateLimitError => "rate_limit_error",
        ProxyErrorCode::RequestPatchConflictError
        | ProxyErrorCode::SensitiveContentPolicyUnavailable
        | ProxyErrorCode::SensitiveContentBusy
        | ProxyErrorCode::SensitiveContentProcessingFailed
        | ProxyErrorCode::BillingServiceUnavailable
        | ProxyErrorCode::ConfigurationRestartRequiredError
        | ProxyErrorCode::GatewayShutdownError
        | ProxyErrorCode::ImageCapacityUnavailable
        | ProxyErrorCode::ServerError
        | ProxyErrorCode::ProtocolTransformError
        | ProxyErrorCode::ProviderConfigurationError
        | ProxyErrorCode::DownstreamSendError
        | ProxyErrorCode::UpstreamAuthenticationError
        | ProxyErrorCode::UpstreamUnexpectedStatusError
        | ProxyErrorCode::UpstreamConnectError
        | ProxyErrorCode::UpstreamRequestError
        | ProxyErrorCode::UpstreamResponseError
        | ProxyErrorCode::UpstreamServiceError => "api_error",
        ProxyErrorCode::UpstreamTimeoutError => "timeout_error",
    }
}

const fn gemini_error_status(code: ProxyErrorCode) -> &'static str {
    match code {
        ProxyErrorCode::AuthenticationError => "UNAUTHENTICATED",
        ProxyErrorCode::ApiKeyDisabledError
        | ProxyErrorCode::ApiKeyExpiredError
        | ProxyErrorCode::PermissionError => "PERMISSION_DENIED",
        ProxyErrorCode::InvalidRequestError
        | ProxyErrorCode::SensitiveContentBlocked
        | ProxyErrorCode::SensitiveContentRuleConflict
        | ProxyErrorCode::SensitiveContentReplacementCollision
        | ProxyErrorCode::SensitiveContentLimitExceeded
        | ProxyErrorCode::UnsupportedCapabilityError
        | ProxyErrorCode::UpstreamInvalidRequestError
        | ProxyErrorCode::RequestBodyTooLargeError
        | ProxyErrorCode::UpstreamPayloadTooLargeError => "INVALID_ARGUMENT",
        ProxyErrorCode::RateLimitError
        | ProxyErrorCode::ConcurrencyLimitError
        | ProxyErrorCode::QuotaExhaustedError
        | ProxyErrorCode::CreditBalanceExhausted
        | ProxyErrorCode::UpstreamRateLimitError => "RESOURCE_EXHAUSTED",
        ProxyErrorCode::ClientCancelledError => "CANCELLED",
        ProxyErrorCode::RequestPatchConflictError
        | ProxyErrorCode::SensitiveContentProcessingFailed
        | ProxyErrorCode::ServerError
        | ProxyErrorCode::ProtocolTransformError
        | ProxyErrorCode::ProviderConfigurationError
        | ProxyErrorCode::DownstreamSendError => "INTERNAL",
        ProxyErrorCode::BillingServiceUnavailable
        | ProxyErrorCode::SensitiveContentPolicyUnavailable
        | ProxyErrorCode::SensitiveContentBusy
        | ProxyErrorCode::ConfigurationRestartRequiredError
        | ProxyErrorCode::GatewayShutdownError
        | ProxyErrorCode::ImageCapacityUnavailable => "UNAVAILABLE",
        ProxyErrorCode::UpstreamAuthenticationError
        | ProxyErrorCode::UpstreamUnexpectedStatusError
        | ProxyErrorCode::UpstreamConnectError
        | ProxyErrorCode::UpstreamRequestError
        | ProxyErrorCode::UpstreamResponseError => "UNKNOWN",
        ProxyErrorCode::UpstreamServiceError => "UNAVAILABLE",
        ProxyErrorCode::UpstreamTimeoutError => "DEADLINE_EXCEEDED",
    }
}

#[cfg(test)]
mod tests;
