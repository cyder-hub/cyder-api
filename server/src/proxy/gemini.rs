use std::sync::Arc;

use axum::{body::Body, extract::Request, response::Response};

use super::{
    ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility,
    pipeline::{AuthenticationStrategy, OperationAdapter},
    request_query::ProxyQuery,
    utility::UtilityOperation,
};
use {
    crate::service::app_state::AppState,
    cyder_domain::enums::{DownstreamProtocol, RequestOperation},
};

const GEMINI_CONVERSATION_ACTIONS: [&str; 2] = ["generateContent", "streamGenerateContent"];
const GEMINI_UTILITY_ACTIONS: [&str; 1] = ["countTokens"];

pub(super) async fn handle_gemini_request(
    app_state: Arc<AppState>,
    path_segment: String,
    query_params: ProxyQuery,
    request: Request<Body>,
) -> Result<Response<Body>, ProxyError> {
    let prepared = parse_gemini_model_action(&path_segment).and_then(|(model_name, action)| {
        if GEMINI_UTILITY_ACTIONS.contains(&action) {
            Ok(OperationAdapter::fixed_model_utility(
                AuthenticationStrategy::Gemini,
                UtilityOperation {
                    name: action.to_string(),
                    request_operation: RequestOperation::CountTokens,
                    downstream_protocol: DownstreamProtocol::Gemini,
                    downstream_path: action.to_string(),
                },
                model_name.to_string(),
            ))
        } else if GEMINI_CONVERSATION_ACTIONS.contains(&action) {
            Ok(OperationAdapter::fixed_generation(
                AuthenticationStrategy::Gemini,
                DownstreamProtocol::Gemini,
                model_name.to_string(),
                action == "streamGenerateContent",
            ))
        } else {
            Err(invalid_gemini_action("unknown action"))
        }
    });

    OperationAdapter::pending_gemini(prepared)
        .execute(app_state, query_params, request)
        .await
}

fn parse_gemini_model_action(path_segment: &str) -> Result<(&str, &str), ProxyError> {
    let (model, action) = path_segment
        .rsplit_once(':')
        .ok_or_else(|| invalid_gemini_action("missing action separator"))?;
    if model.is_empty()
        || model.split('/').any(str::is_empty)
        || model.chars().any(char::is_control)
    {
        return Err(invalid_gemini_action("invalid model ID shape"));
    }
    if action.is_empty() || action.chars().any(char::is_control) {
        return Err(invalid_gemini_action("invalid action shape"));
    }
    Ok((model, action))
}

fn invalid_gemini_action(reason: &'static str) -> ProxyError {
    ProxyError::gateway(
        ProxyErrorCode::InvalidRequestError,
        ExecutionStage::Parse,
        ResponseVisibility::NotVisible,
        Some("The Gemini model action is invalid.".to_owned()),
        reason,
    )
}

#[cfg(test)]
mod tests {
    use super::parse_gemini_model_action;
    use crate::proxy::ProxyErrorCode;

    #[test]
    fn parses_gemini_model_action_segment() {
        let (model, action) =
            parse_gemini_model_action("models/gemini-2.5-pro:variant:countTokens").unwrap();
        assert_eq!(model, "models/gemini-2.5-pro:variant");
        assert_eq!(action, "countTokens");
    }

    #[test]
    fn rejects_invalid_gemini_model_action_segment() {
        let error = parse_gemini_model_action("models/gemini-2.5-pro").unwrap_err();
        assert_eq!(error.code(), ProxyErrorCode::InvalidRequestError);
    }
}
