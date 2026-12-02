use crate::service::app_state::AppState;
use axum::{
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, header},
    middleware::Next,
    response::Response,
};
use std::sync::Arc;

#[derive(Clone, PartialEq, Eq)]
pub struct ManagementAuthContext {
    pub user_id: i64,
    pub role: cyder_domain::user::UserRole,
    pub token: String,
    pub secret_governance_approved: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BearerTokenError {
    Missing,
    Invalid,
}

pub fn extract_bearer_token_from_headers(headers: &HeaderMap) -> Result<&str, BearerTokenError> {
    let auth_header = headers
        .get(header::AUTHORIZATION)
        .ok_or(BearerTokenError::Missing)?
        .to_str()
        .map_err(|_| BearerTokenError::Invalid)?;

    let mut parts = auth_header.split_whitespace();
    let scheme = parts.next().ok_or(BearerTokenError::Invalid)?;
    let token = parts.next().ok_or(BearerTokenError::Invalid)?;

    if !scheme.eq_ignore_ascii_case("Bearer") || token.is_empty() || parts.next().is_some() {
        return Err(BearerTokenError::Invalid);
    }

    Ok(token)
}

pub async fn authorization_user_admin_middleware(
    State(app_state): State<Arc<AppState>>,
    mut req: Request,
    next: Next,
) -> Result<Response<Body>, Response<Body>> {
    use crate::service::auth::{UserReauthScope, UserSessionError};
    let token = extract_bearer_token_from_headers(req.headers())
        .map_err(|_| crate::controller::web_auth::session_error(UserSessionError::Invalid))?
        .to_owned();
    let permission = crate::controller::management_permissions::operation(
        req.method(),
        req.extensions()
            .get::<axum::extract::MatchedPath>()
            .map(|path| path.as_str()),
    );
    let (context, actor) = app_state
        .auth()
        .authorize_operation_actor(&token, permission)
        .await
        .map_err(crate::controller::web_auth::session_error)?;
    let mut authorization = ManagementAuthContext {
        user_id: context.user_id,
        role: context.role,
        token: token.clone(),
        secret_governance_approved: false,
    };
    if let Some(ticket) = req.headers().get("x-cyder-approval") {
        let approval = async {
            let ticket = ticket.to_str().map_err(|_| {
                crate::controller::web_auth::session_error(UserSessionError::Forbidden)
            })?;
            let ticket = crate::controller::web_auth::parse_uuid(ticket)?;
            app_state
                .auth()
                .consume_user_approval(&token, UserReauthScope::SecretGovernance, ticket)
                .await
                .map_err(crate::controller::web_auth::session_error)?;
            Ok::<_, Response<Body>>(())
        }
        .await;
        if let Err(response) = approval {
            return Err(response);
        }
        authorization.secret_governance_approved = true;
    }
    #[cfg(feature = "test-support")]
    app_state.operation_audit().observe_verified_actor(&actor);
    req.extensions_mut().insert(actor);
    req.extensions_mut().insert(authorization);
    Ok(next.run(req).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    fn headers(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, HeaderValue::from_str(value).unwrap());
        headers
    }
    #[test]
    fn authorization_header_requires_single_bearer_token() {
        assert_eq!(
            extract_bearer_token_from_headers(&HeaderMap::new()).unwrap_err(),
            BearerTokenError::Missing
        );
        assert_eq!(
            extract_bearer_token_from_headers(&headers("Token abc")).unwrap_err(),
            BearerTokenError::Invalid
        );
        assert_eq!(
            extract_bearer_token_from_headers(&headers("Bearer abc extra")).unwrap_err(),
            BearerTokenError::Invalid
        );
        assert_eq!(
            extract_bearer_token_from_headers(&headers("Bearer abc")).unwrap(),
            "abc"
        );
        assert_eq!(
            extract_bearer_token_from_headers(&headers("bearer abc")).unwrap(),
            "abc"
        );
    }
}
