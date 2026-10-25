use std::{net::IpAddr, sync::Arc};

use axum::{
    Extension, Json,
    extract::{DefaultBodyLimit, Request, State, rejection::JsonRejection},
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{
    ingress::client_identity::ClientIdentity,
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        auth::{
            BootstrapError, PasswordLoginResult, UserAuthTokenPair, UserMeView,
            UserReauthCredential, UserReauthScope, UserSessionError,
        },
    },
    utils::{HttpResult, auth::extract_bearer_token_from_headers},
};

const AUTH_REQUEST_HEADER: &str = "x-cyder-auth";
const COOKIE_PRODUCTION: &str = "__Secure-cyder_session";
const COOKIE_DEVELOPMENT: &str = "cyder_session_dev";
const COOKIE_PATH: &str = "/api/auth";
const REFRESH_ABSOLUTE_SEC: u64 = 30 * 24 * 3600;
const BODY_LIMIT: usize = 4096;

#[cfg(test)]
#[path = "../../../crates/database/tests/fixtures/user_login_baseline/mod.rs"]
mod fixture;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BootstrapRequest {
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PasswordLoginRequest {
    username: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TotpLoginRequest {
    login_challenge: String,
    totp_code: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryStartRequest {
    username: String,
    password: String,
    recovery_code: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetupConfirmRequest {
    setup_challenge: String,
    totp_code: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApprovalRequest {
    approval_ticket: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReauthRequest {
    scope: String,
    method: String,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    totp_code: Option<String>,
}

#[derive(Serialize)]
struct AuthenticatedResponse {
    access_token: String,
    subject: UserMeView,
    performance_log: crate::service::performance_log::client::ClientSettings,
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum PasswordLoginResponse {
    Authenticated {
        access_token: String,
        subject: UserMeView,
        performance_log: crate::service::performance_log::client::ClientSettings,
    },
    TotpRequired {
        login_challenge: String,
        expires_in: u64,
    },
}

#[derive(Serialize)]
struct SetupResponse {
    setup_challenge: String,
    manual_secret: String,
    otpauth_uri: String,
    expires_in: u64,
}

pub(crate) fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn error(status: StatusCode, code: usize, message: &'static str) -> Response {
    no_store((status, Json(json!({ "code": code, "msg": message }))).into_response())
}

pub(crate) fn invalid_request() -> Response {
    error(StatusCode::BAD_REQUEST, 1400, "invalid request")
}

pub(crate) fn session_error(error_value: UserSessionError) -> Response {
    let (status, code, message) = session_error_parts(error_value);
    error(status, code, message)
}

fn session_error_parts(error_value: UserSessionError) -> (StatusCode, usize, &'static str) {
    match error_value {
        UserSessionError::Invalid | UserSessionError::Replay => {
            (StatusCode::UNAUTHORIZED, 1410, "invalid login credential")
        }
        UserSessionError::Forbidden | UserSessionError::SecondFactorRequired => (
            StatusCode::FORBIDDEN,
            1411,
            "approval for the current account and action required",
        ),
        UserSessionError::PasswordPolicy => (StatusCode::BAD_REQUEST, 1412, "invalid password"),
        UserSessionError::Busy => (
            StatusCode::TOO_MANY_REQUESTS,
            1413,
            "authentication is busy",
        ),
        UserSessionError::Unavailable | UserSessionError::OutcomeUnknown => (
            StatusCode::SERVICE_UNAVAILABLE,
            1414,
            "authentication unavailable",
        ),
    }
}

pub(crate) fn self_query_error(status: StatusCode, code: usize, message: &'static str) -> Response {
    let safe = crate::service::self_account::SelfQueryError::from_code(code);
    no_store(
        (
            status,
            Json(json!({ "code": code, "msg": message, "error": safe })),
        )
            .into_response(),
    )
}

pub(crate) fn self_account_error(
    error_value: crate::service::self_account::SelfAccountError,
) -> Response {
    use crate::service::self_account::SelfAccountError;
    let (status, code, message) = match error_value {
        SelfAccountError::Session(error) => session_error_parts(error),
        SelfAccountError::NotFound => (StatusCode::NOT_FOUND, 1424, "resource not found"),
        SelfAccountError::Invalid => (StatusCode::BAD_REQUEST, 1400, "invalid request"),
        SelfAccountError::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            1425,
            "self account unavailable",
        ),
        SelfAccountError::QueryBusy => (
            StatusCode::SERVICE_UNAVAILABLE,
            1425,
            "personal query capacity exceeded",
        ),
        SelfAccountError::QueryTimeout => (
            StatusCode::SERVICE_UNAVAILABLE,
            1425,
            "personal query timed out",
        ),
    };
    self_query_error(status, code, message)
}

pub(crate) async fn self_subject(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<crate::service::self_account::SelfSubject, Response> {
    let access = bearer(headers)?;
    state
        .self_account()
        .subject(access)
        .await
        .map_err(self_account_error)
}

fn bootstrap_error(error_value: BootstrapError) -> Response {
    match error_value {
        BootstrapError::AlreadyInitialized | BootstrapError::NameConflict => error(
            StatusCode::CONFLICT,
            1420,
            "administrator already initialized",
        ),
        BootstrapError::PasswordPolicy => error(StatusCode::BAD_REQUEST, 1421, "invalid password"),
        BootstrapError::Busy => error(
            StatusCode::TOO_MANY_REQUESTS,
            1422,
            "authentication is busy",
        ),
        BootstrapError::Unavailable | BootstrapError::OutcomeUnknown => error(
            StatusCode::SERVICE_UNAVAILABLE,
            1423,
            "authentication unavailable",
        ),
    }
}

pub(crate) fn body<T>(value: Result<Json<T>, JsonRejection>) -> Result<T, Response> {
    value
        .map(|Json(value)| value)
        .map_err(|_| error(StatusCode::BAD_REQUEST, 1400, "invalid request"))
}

pub(crate) fn parse_uuid(value: &str) -> Result<Uuid, Response> {
    if value.len() > 36 {
        return Err(error(StatusCode::BAD_REQUEST, 1400, "invalid request"));
    }
    Uuid::parse_str(value).map_err(|_| error(StatusCode::BAD_REQUEST, 1400, "invalid request"))
}

pub(crate) fn bearer(headers: &HeaderMap) -> Result<&str, Response> {
    extract_bearer_token_from_headers(headers)
        .map_err(|_| error(StatusCode::UNAUTHORIZED, 1401, "access token required"))
}

pub(crate) fn authorize_secret_governance_command(
    _state: &AppState,
    context: &crate::utils::auth::ManagerAuthContext,
) -> Result<(), Response> {
    if context
        .role
        .allows(cyder_domain::user::UserOperation::SecretReveal)
        && context.secret_governance_approved
    {
        Ok(())
    } else {
        Err(error(
            StatusCode::FORBIDDEN,
            1411,
            "approval for this management session required",
        ))
    }
}

fn cookie_policy(state: &AppState) -> (&'static str, bool) {
    let secure = state
        .manager_auth_browser_origin()
        .and_then(|origin| origin.parse::<Uri>().ok())
        .and_then(|uri| uri.host().map(str::to_owned))
        .is_some_and(|host| !is_loopback_host(&host));
    (
        if secure {
            COOKIE_PRODUCTION
        } else {
            COOKIE_DEVELOPMENT
        },
        secure,
    )
}

fn is_loopback_host(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']);
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

fn set_cookie(state: &AppState, response: &mut Response, value: Option<&str>) {
    let (name, secure) = cookie_policy(state);
    let secure_suffix = if secure { "; Secure" } else { "" };
    let cookie = match value {
        Some(value) => format!(
            "{name}={value}; Path={COOKIE_PATH}; Max-Age={REFRESH_ABSOLUTE_SEC}; HttpOnly; SameSite=Strict{secure_suffix}"
        ),
        None => format!(
            "{name}=; Path={COOKIE_PATH}; Max-Age=0; HttpOnly; SameSite=Strict{secure_suffix}"
        ),
    };
    response.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie).expect("generated cookie must be header-safe"),
    );
}

fn mediator_cookie<'a>(state: &AppState, headers: &'a HeaderMap) -> Result<&'a str, Response> {
    let (cookie_name, _) = cookie_policy(state);
    let mut found = None;
    for header_value in headers.get_all(header::COOKIE) {
        let raw = header_value
            .to_str()
            .map_err(|_| error(StatusCode::UNAUTHORIZED, 1402, "invalid session cookie"))?;
        for cookie in raw.split(';') {
            if let Some((name, value)) = cookie.trim().split_once('=') {
                if name == cookie_name {
                    if value.is_empty() || found.replace(value).is_some() {
                        return Err(error(
                            StatusCode::UNAUTHORIZED,
                            1402,
                            "invalid session cookie",
                        ));
                    }
                }
            }
        }
    }
    found.ok_or_else(|| error(StatusCode::UNAUTHORIZED, 1402, "invalid session cookie"))
}

pub(crate) async fn authenticated_response(
    state: &AppState,
    tokens: UserAuthTokenPair,
) -> Result<Response, Response> {
    let subject = state
        .auth()
        .me(&tokens.access_token)
        .await
        .map_err(session_error)?;
    let mut response = no_store(
        HttpResult::new(AuthenticatedResponse {
            access_token: tokens.access_token,
            subject,
            performance_log: state.performance_log().client_settings(),
        })
        .into_response(),
    );
    set_cookie(state, &mut response, Some(&tokens.mediator_token));
    Ok(response)
}

async fn bootstrap_status(State(state): State<Arc<AppState>>) -> Response {
    match state.auth().bootstrap_status().await {
        Ok(initialized) => {
            no_store(HttpResult::new(json!({ "initialized": initialized })).into_response())
        }
        Err(error_value) => bootstrap_error(error_value),
    }
}

async fn bootstrap(
    State(state): State<Arc<AppState>>,
    request: Result<Json<BootstrapRequest>, JsonRejection>,
) -> Response {
    let request = match body(request) {
        Ok(request) => request,
        Err(response) => return response,
    };
    match state.auth().bootstrap_admin(&request.password).await {
        Ok(tokens) => authenticated_response(&state, tokens)
            .await
            .unwrap_or_else(|error| error),
        Err(error_value) => bootstrap_error(error_value),
    }
}

async fn login_password(
    State(state): State<Arc<AppState>>,
    Extension(client): Extension<ClientIdentity>,
    request: Result<Json<PasswordLoginRequest>, JsonRejection>,
) -> Response {
    let request = match body(request) {
        Ok(request) => request,
        Err(response) => return response,
    };
    match state
        .auth()
        .login_user_password(client.peer_addr.ip(), &request.username, &request.password)
        .await
    {
        Ok(PasswordLoginResult::Authenticated(tokens)) => {
            let subject = match state.auth().me(&tokens.access_token).await {
                Ok(subject) => subject,
                Err(error_value) => return session_error(error_value),
            };
            let mut response = no_store(
                HttpResult::new(PasswordLoginResponse::Authenticated {
                    access_token: tokens.access_token,
                    subject,
                    performance_log: state.performance_log().client_settings(),
                })
                .into_response(),
            );
            set_cookie(&state, &mut response, Some(&tokens.mediator_token));
            response
        }
        Ok(PasswordLoginResult::SecondFactorRequired(challenge)) => {
            let mut response = no_store(
                HttpResult::new(PasswordLoginResponse::TotpRequired {
                    login_challenge: challenge.challenge.to_string(),
                    expires_in: challenge.expires_in,
                })
                .into_response(),
            );
            set_cookie(&state, &mut response, None);
            response
        }
        Err(error_value) => session_error(error_value),
    }
}

async fn login_totp(
    State(state): State<Arc<AppState>>,
    Extension(client): Extension<ClientIdentity>,
    request: Result<Json<TotpLoginRequest>, JsonRejection>,
) -> Response {
    let request = match body(request) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let challenge = match parse_uuid(&request.login_challenge) {
        Ok(value) => value,
        Err(response) => return response,
    };
    match state
        .auth()
        .verify_user_totp_challenge(client.peer_addr.ip(), challenge, &request.totp_code)
        .await
    {
        Ok(tokens) => authenticated_response(&state, tokens)
            .await
            .unwrap_or_else(|error| error),
        Err(error_value) => session_error(error_value),
    }
}

async fn access(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let mediator = match mediator_cookie(&state, &headers) {
        Ok(token) => token,
        Err(response) => return response,
    };
    match state.auth().access_for_mediator(mediator).await {
        Ok(tokens) => authenticated_response(&state, tokens)
            .await
            .unwrap_or_else(|error| error),
        Err(error_value) => session_error(error_value),
    }
}

async fn logout(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let token = match bearer(&headers) {
        Ok(token) => token,
        Err(response) => return response,
    };
    match state.auth().logout(token).await {
        Ok(()) => {
            let mut response =
                no_store(HttpResult::new(json!({ "logged_out": true })).into_response());
            set_cookie(&state, &mut response, None);
            response
        }
        Err(error_value) => session_error(error_value),
    }
}

fn reauth_scope(value: &str) -> Result<UserReauthScope, Response> {
    match value {
        "logout_all" => Ok(UserReauthScope::LogoutAll),
        "change_password" => Ok(UserReauthScope::ChangePassword),
        "user_create" => Ok(UserReauthScope::UserCreate),
        "user_password_reset" => Ok(UserReauthScope::UserPasswordReset),
        "user_role_change" => Ok(UserReauthScope::UserRoleChange),
        "user_totp_clear" => Ok(UserReauthScope::UserTotpClear),
        "totp_manage" => Ok(UserReauthScope::TotpManage),
        "secret_governance" => Ok(UserReauthScope::SecretGovernance),
        _ => Err(error(StatusCode::BAD_REQUEST, 1400, "invalid request")),
    }
}

async fn reauth(
    State(state): State<Arc<AppState>>,
    Extension(client): Extension<ClientIdentity>,
    headers: HeaderMap,
    request: Result<Json<ReauthRequest>, JsonRejection>,
) -> Response {
    let access = match bearer(&headers) {
        Ok(access) => access,
        Err(response) => return response,
    };
    let request = match body(request) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let scope = match reauth_scope(&request.scope) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    let credential = match (
        request.method.as_str(),
        request.password.as_deref(),
        request.totp_code.as_deref(),
    ) {
        ("password", Some(password), None) => UserReauthCredential::Password(password),
        ("totp", None, Some(code)) => UserReauthCredential::Totp(code),
        _ => return error(StatusCode::BAD_REQUEST, 1400, "invalid request"),
    };
    match state
        .auth()
        .reauthenticate_user_ticket(client.peer_addr.ip(), access, scope, credential)
        .await
    {
        Ok(ticket) => no_store(
            HttpResult::new(json!({"approval_ticket": ticket.to_string(), "expires_in": 300}))
                .into_response(),
        ),
        Err(error_value) => session_error(error_value),
    }
}

async fn logout_all(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    request: Result<Json<ApprovalRequest>, JsonRejection>,
) -> Response {
    let access = match bearer(&headers) {
        Ok(access) => access,
        Err(response) => return response,
    };
    let request = match body(request) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let ticket = match parse_uuid(&request.approval_ticket) {
        Ok(ticket) => ticket,
        Err(response) => return response,
    };
    let approval = match state
        .auth()
        .consume_user_approval(access, UserReauthScope::LogoutAll, ticket)
        .await
    {
        Ok(approval) => approval,
        Err(error_value) => return session_error(error_value),
    };
    match state
        .auth()
        .logout_all_user_after_reauth(access, &approval)
        .await
    {
        Ok(revoked_sessions) => {
            let mut response = no_store(
                HttpResult::new(json!({"revoked_sessions": revoked_sessions})).into_response(),
            );
            set_cookie(&state, &mut response, None);
            response
        }
        Err(error_value) => session_error(error_value),
    }
}

fn setup_response(setup: crate::service::auth::UserTotpSetupView) -> Response {
    let response = no_store(
        HttpResult::new(SetupResponse {
            setup_challenge: setup.challenge.to_string(),
            manual_secret: setup.manual_secret.expose().to_owned(),
            otpauth_uri: setup.otpauth_uri.expose().to_owned(),
            expires_in: setup.expires_in,
        })
        .into_response(),
    );
    response
}

async fn recovery_start(
    State(state): State<Arc<AppState>>,
    Extension(client): Extension<ClientIdentity>,
    request: Result<Json<RecoveryStartRequest>, JsonRejection>,
) -> Response {
    let request = match body(request) {
        Ok(request) => request,
        Err(response) => return response,
    };
    match state
        .auth()
        .start_user_totp_recovery(
            client.peer_addr.ip(),
            &request.username,
            &request.password,
            &request.recovery_code,
        )
        .await
    {
        Ok(setup) => setup_response(setup),
        Err(error_value) => session_error(error_value),
    }
}

async fn totp_setup_start(
    State(state): State<Arc<AppState>>,
    Extension(client): Extension<ClientIdentity>,
    headers: HeaderMap,
    request: Result<Json<ApprovalRequest>, JsonRejection>,
) -> Response {
    let access = match bearer(&headers) {
        Ok(access) => access,
        Err(response) => return response,
    };
    let request = match body(request) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let ticket = match parse_uuid(&request.approval_ticket) {
        Ok(ticket) => ticket,
        Err(response) => return response,
    };
    let approval = match state
        .auth()
        .consume_user_approval(access, UserReauthScope::TotpManage, ticket)
        .await
    {
        Ok(approval) => approval,
        Err(error_value) => return session_error(error_value),
    };
    match state
        .auth()
        .begin_user_totp_setup(client.peer_addr.ip(), access, &approval)
        .await
    {
        Ok(setup) => setup_response(setup),
        Err(error_value) => session_error(error_value),
    }
}

async fn totp_setup_confirm(
    State(state): State<Arc<AppState>>,
    Extension(client): Extension<ClientIdentity>,
    request: Result<Json<SetupConfirmRequest>, JsonRejection>,
) -> Response {
    let request = match body(request) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let challenge = match parse_uuid(&request.setup_challenge) {
        Ok(challenge) => challenge,
        Err(response) => return response,
    };
    match state
        .auth()
        .confirm_user_totp_setup(client.peer_addr.ip(), challenge, &request.totp_code)
        .await
    {
        Ok(result) => {
            let subject = match state.auth().me(&result.tokens.access_token).await {
                Ok(subject) => subject,
                Err(error_value) => return session_error(error_value),
            };
            let mut response = no_store(HttpResult::new(json!({
                "access_token": result.tokens.access_token,
                "subject": subject,
                "performance_log": state.performance_log().client_settings(),
                "recovery_codes": result.recovery_codes.iter().map(|code| code.expose()).collect::<Vec<_>>()
            })).into_response());
            set_cookie(&state, &mut response, Some(&result.tokens.mediator_token));
            response
        }
        Err(error_value) => session_error(error_value),
    }
}

async fn totp_status(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let access = match bearer(&headers) {
        Ok(access) => access,
        Err(response) => return response,
    };
    match state.auth().user_totp_status(access).await {
        Ok(enabled) => no_store(HttpResult::new(json!({"enabled": enabled})).into_response()),
        Err(error_value) => session_error(error_value),
    }
}

async fn totp_disable(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    request: Result<Json<ApprovalRequest>, JsonRejection>,
) -> Response {
    let access = match bearer(&headers) {
        Ok(access) => access,
        Err(response) => return response,
    };
    let request = match body(request) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let ticket = match parse_uuid(&request.approval_ticket) {
        Ok(ticket) => ticket,
        Err(response) => return response,
    };
    let approval = match state
        .auth()
        .consume_user_approval(access, UserReauthScope::TotpManage, ticket)
        .await
    {
        Ok(approval) => approval,
        Err(error_value) => return session_error(error_value),
    };
    match state.auth().disable_user_totp(access, &approval).await {
        Ok(tokens) => authenticated_response(&state, tokens)
            .await
            .unwrap_or_else(|error| error),
        Err(error_value) => session_error(error_value),
    }
}

pub(crate) fn create_web_auth_router(state: Arc<AppState>) -> StateRouter {
    create_state_router().nest(
        "/auth",
        create_state_router()
            .route("/bootstrap/status", get(bootstrap_status))
            .route("/bootstrap", post(bootstrap))
            .route("/login/password", post(login_password))
            .route("/login/totp", post(login_totp))
            .route("/access", post(access))
            .route("/logout", post(logout))
            .route("/logout_all", post(logout_all))
            .route("/reauth", post(reauth))
            .route("/recovery/start", post(recovery_start))
            .route("/recovery/confirm", post(totp_setup_confirm))
            .route("/totp/status", get(totp_status))
            .route("/totp/enroll/start", post(totp_setup_start))
            .route("/totp/enroll/confirm", post(totp_setup_confirm))
            .route("/totp/replace/start", post(totp_setup_start))
            .route("/totp/replace/confirm", post(totp_setup_confirm))
            .route("/totp/disable", post(totp_disable))
            .layer(DefaultBodyLimit::max(BODY_LIMIT))
            .layer(middleware::from_fn_with_state(state, browser_boundary)),
    )
}

pub(crate) async fn browser_boundary(
    State(state): State<Arc<AppState>>,
    Extension(client): Extension<ClientIdentity>,
    request: Request,
    next: Next,
) -> Response {
    if matches!(
        *request.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    ) && !browser_origin_allowed(&state, &client, request.headers())
    {
        return error(StatusCode::FORBIDDEN, 1403, "browser origin rejected");
    }
    next.run(request).await
}

fn browser_origin_allowed(state: &AppState, client: &ClientIdentity, headers: &HeaderMap) -> bool {
    let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    if let Some(configured) = state.manager_auth_browser_origin() {
        if origin != configured
            || (configured.starts_with("http://") && !client.peer_addr.ip().is_loopback())
        {
            return false;
        }
    } else {
        let Ok(uri) = origin.parse::<Uri>() else {
            return false;
        };
        let (Some(scheme), Some(authority), Some(host)) =
            (uri.scheme_str(), uri.authority(), uri.host())
        else {
            return false;
        };
        if !matches!(scheme, "http" | "https")
            || origin != format!("{scheme}://{authority}")
            || !client.peer_addr.ip().is_loopback()
            || !is_loopback_host(host)
        {
            return false;
        }
    }
    headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        == Some("same-origin")
        && headers
            .get(AUTH_REQUEST_HEADER)
            .and_then(|value| value.to_str().ok())
            == Some("1")
        && headers
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .split(';')
                    .next()
                    .is_some_and(|type_name| type_name.trim() == "application/json")
            })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use cyder_database::{CandidateFailure, TestDatabase};
    use cyder_domain::credit::AccountCurrency;
    use tower::ServiceExt;

    fn client_identity() -> ClientIdentity {
        let peer_addr = std::net::SocketAddr::from(([127, 0, 0, 1], 31_000));
        ClientIdentity {
            client_ip: peer_addr.ip(),
            peer_addr,
            source: crate::ingress::client_identity::ClientIdentitySource::TcpPeer,
            trusted_proxy_hops: 0,
        }
    }

    fn request(method: Method, uri: &str, payload: Option<serde_json::Value>) -> Request<Body> {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::ORIGIN, "http://127.0.0.1:29528")
            .header("sec-fetch-site", "same-origin")
            .header(AUTH_REQUEST_HEADER, "1");
        let body = if let Some(payload) = payload {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(payload.to_string())
        } else {
            Body::empty()
        };
        let mut request = builder.body(body).unwrap();
        request.extensions_mut().insert(client_identity());
        request
    }

    async fn send(state: &Arc<AppState>, request: Request<Body>) -> Response {
        create_web_auth_router(Arc::clone(state))
            .merge(crate::controller::me::create_me_router(Arc::clone(state)))
            .with_state(Arc::clone(state))
            .oneshot(request)
            .await
            .unwrap()
    }

    async fn response_json(response: Response) -> serde_json::Value {
        let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    async fn assert_web_auth_bootstrap_login_me_and_logout_use_user_identity(
        database: TestDatabase,
    ) {
        fixture::install(
            &database,
            fixture::Case {
                with_users: false,
                initialized: false,
                totp: fixture::TotpCase::Disabled,
                admin_name_collision: false,
            },
        )
        .await;
        assert!(
            database
                .apply_candidate_user_login(
                    AccountCurrency::Usd,
                    1_800_000_000_000,
                    CandidateFailure::None
                )
                .unwrap()
        );
        drop(
            cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(
                database.database_url(),
                std::time::Duration::from_secs(5),
                database.runtime().id_generator().as_ref(),
                AccountCurrency::Usd,
            )
            .expect("web auth command fixture should use the current group schema"),
        );
        let state = Arc::new(AppState::new_for_test(database.clone()).await);
        let status = send(&state, request(Method::GET, "/auth/bootstrap/status", None)).await;
        assert_eq!(status.status(), StatusCode::OK);
        assert_eq!(response_json(status).await["data"]["initialized"], false);
        let bootstrap = send(
            &state,
            request(
                Method::POST,
                "/auth/bootstrap",
                Some(json!({
                    "password": "a sufficiently long admin password 123"
                })),
            ),
        )
        .await;
        assert_eq!(bootstrap.status(), StatusCode::OK);
        let cookie = bootstrap
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(cookie.starts_with("cyder_session_dev="));
        assert!(cookie.contains("Path=/api/auth"));
        assert!(cookie.contains("HttpOnly; SameSite=Strict"));
        let bootstrap_body = response_json(bootstrap).await;
        let access = bootstrap_body["data"]["access_token"].as_str().unwrap();
        assert_eq!(bootstrap_body["data"]["subject"]["role"], "admin");
        assert!(
            bootstrap_body["data"]["subject"]
                .get("credential_epoch")
                .is_none()
        );
        let mut me_request = request(Method::GET, "/me", None);
        me_request.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {access}")).unwrap(),
        );
        let me = send(&state, me_request).await;
        assert_eq!(me.status(), StatusCode::OK);
        assert_eq!(response_json(me).await["data"]["role"], "admin");
        let ordinary = state
            .auth()
            .create_user(crate::service::auth::CreateLoginUser {
                username: "ordinary_http".into(),
                nickname: "Ordinary".into(),
                currency: None,
                opening_balance_micros: 0,
            })
            .await
            .unwrap();
        let ordinary_login = send(
            &state,
            request(
                Method::POST,
                "/auth/login/password",
                Some(json!({"username": "ordinary_http", "password": ordinary.password.expose()})),
            ),
        )
        .await;
        assert_eq!(ordinary_login.status(), StatusCode::OK);
        let ordinary_body = response_json(ordinary_login).await;
        assert_eq!(ordinary_body["data"]["subject"]["role"], "user");
        let ordinary_access = ordinary_body["data"]["access_token"].as_str().unwrap();
        let manager = crate::controller::user::create_user_router()
            .layer(axum::middleware::from_fn_with_state(
                Arc::clone(&state),
                crate::utils::auth::authorization_user_admin_middleware,
            ))
            .with_state(Arc::clone(&state));
        for (method, path) in [
            (Method::GET, "/user/"),
            (Method::GET, "/user/1"),
            (Method::PUT, "/user/1"),
            (Method::GET, "/user/1/wallet"),
            (Method::POST, "/user/1/keys"),
        ] {
            let mut attempted = request(method, path, None);
            attempted.headers_mut().insert(
                header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {ordinary_access}")).unwrap(),
            );
            let denied = manager.clone().oneshot(attempted).await.unwrap();
            assert_eq!(denied.status(), StatusCode::FORBIDDEN, "{path}");
        }
        let mut admin_list = request(Method::GET, "/user/", None);
        admin_list.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {access}")).unwrap(),
        );
        assert_eq!(
            manager.clone().oneshot(admin_list).await.unwrap().status(),
            StatusCode::OK
        );
        let mut ordinary_me = request(Method::GET, "/me", None);
        ordinary_me.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {ordinary_access}")).unwrap(),
        );
        let ordinary_me = response_json(send(&state, ordinary_me).await).await;
        assert_eq!(ordinary_me["data"]["username"], "ordinary_http");
        for hidden in [
            "wallet",
            "api_keys",
            "password_verifier",
            "credential_epoch",
            "totp",
        ] {
            assert!(ordinary_me["data"].get(hidden).is_none(), "{hidden} leaked");
        }
        let mut change_password = request(
            Method::POST,
            "/me/password",
            Some(json!({
                "current_password": ordinary.password.expose(),
                "new_password": "A different long password 12345"
            })),
        );
        change_password.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {ordinary_access}")).unwrap(),
        );
        let changed = send(&state, change_password).await;
        assert_eq!(changed.status(), StatusCode::OK);
        assert_eq!(changed.headers()[header::CACHE_CONTROL], "no-store");
        let changed_body = response_json(changed).await;
        let new_access = changed_body["data"]["access_token"].as_str().unwrap();
        let mut old_user_me = request(Method::GET, "/me", None);
        old_user_me.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {ordinary_access}")).unwrap(),
        );
        assert_eq!(
            send(&state, old_user_me).await.status(),
            StatusCode::UNAUTHORIZED
        );
        let mut new_user_me = request(Method::GET, "/me", None);
        new_user_me.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {new_access}")).unwrap(),
        );
        assert_eq!(send(&state, new_user_me).await.status(), StatusCode::OK);
        let mut own_totp = request(Method::GET, "/auth/totp/status", None);
        own_totp.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {new_access}")).unwrap(),
        );
        let status = send(&state, own_totp).await;
        assert_eq!(status.status(), StatusCode::OK);
        assert_eq!(
            response_json(status).await["data"],
            json!({"enabled":false})
        );
        let mut missing_origin = request(
            Method::POST,
            "/auth/login/password",
            Some(json!({"username": "ordinary_http", "password": ordinary.password.expose()})),
        );
        missing_origin.headers_mut().remove(header::ORIGIN);
        assert_eq!(
            send(&state, missing_origin).await.status(),
            StatusCode::FORBIDDEN
        );
        let mut logout_request = request(Method::POST, "/auth/logout", Some(json!({})));
        logout_request.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {access}")).unwrap(),
        );
        let logout = send(&state, logout_request).await;
        assert_eq!(logout.status(), StatusCode::OK);
        assert!(
            logout
                .headers()
                .get(header::SET_COOKIE)
                .unwrap()
                .to_str()
                .unwrap()
                .contains("Max-Age=0")
        );
        let mut old_me_request = request(Method::GET, "/me", None);
        old_me_request.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {access}")).unwrap(),
        );
        assert_eq!(
            send(&state, old_me_request).await.status(),
            StatusCode::UNAUTHORIZED
        );
        database.runtime().close_and_drain().await;
    }

    #[tokio::test]
    async fn sqlite_web_auth_bootstrap_login_me_and_logout_use_user_identity() {
        let database = TestDatabase::new_sqlite_source16_default("web-auth-http.sqlite").await;
        assert_web_auth_bootstrap_login_me_and_logout_use_user_identity(database).await;
    }

    #[test]
    fn web_auth_openapi_matches_public_routes_and_browser_boundary() {
        let document: serde_yaml::Value =
            serde_yaml::from_str(include_str!("../../../docs/openapi/web-auth.openapi.yaml"))
                .unwrap();
        assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
        assert_eq!(
            document["x-cyder-mediator-cookie"]["path"].as_str(),
            Some(COOKIE_PATH)
        );
        assert_eq!(
            document["x-cyder-browser-boundary"]["requiredHeaders"]["X-Cyder-Auth"].as_str(),
            Some("1")
        );
        for (path, method) in [
            ("bootstrap/status", "get"),
            ("bootstrap", "post"),
            ("login/password", "post"),
            ("login/totp", "post"),
            ("access", "post"),
            ("logout", "post"),
            ("logout_all", "post"),
            ("reauth", "post"),
            ("recovery/start", "post"),
            ("recovery/confirm", "post"),
            ("totp/status", "get"),
            ("totp/enroll/start", "post"),
            ("totp/enroll/confirm", "post"),
            ("totp/replace/start", "post"),
            ("totp/replace/confirm", "post"),
            ("totp/disable", "post"),
        ] {
            let documented = format!("/api/auth/{path}");
            assert!(
                document["paths"][documented.as_str()][method].is_mapping(),
                "missing {method} {documented}"
            );
        }
        assert!(document["paths"]["/ai/manager/api/auth/login/password"].is_null());
        let recovery = &document["components"]["schemas"]["RecoveryStartRequest"];
        assert_eq!(recovery["additionalProperties"].as_bool(), Some(false));
        assert_eq!(
            recovery["required"],
            serde_yaml::to_value(["username", "password", "recovery_code"]).unwrap()
        );
        for invalid in [
            json!({"password": "synthetic", "recovery_code": "synthetic"}),
            json!({"username": "alice", "password": "synthetic", "recovery_code": "synthetic", "user_id": 7}),
        ] {
            assert!(serde_json::from_value::<RecoveryStartRequest>(invalid).is_err());
        }
    }

    #[tokio::test]
    #[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase2_test"]
    async fn postgres17_web_auth_bootstrap_login_me_and_logout_use_user_identity() {
        let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
        cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
        TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            cyder_database::test_support::phase2_source28_postgres::DATABASE,
            "postgres",
        );
        let database = TestDatabase::new_postgres_source16(&url).await;
        assert_web_auth_bootstrap_login_me_and_logout_use_user_identity(database).await;
    }
}
