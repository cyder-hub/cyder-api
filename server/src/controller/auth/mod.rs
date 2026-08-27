use std::{
    net::IpAddr,
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

use axum::{
    Extension, Json,
    extract::{DefaultBodyLimit, Request, State, rejection::JsonRejection},
    http::{
        HeaderMap, HeaderValue, StatusCode, Uri,
        header::{CONTENT_TYPE, COOKIE, ORIGIN, RETRY_AFTER, SET_COOKIE},
    },
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::domain::auth::{BootstrapStatus, ManagerSecretGovernanceReauth, ManagerTotpPublicState};
use crate::ingress::client_identity::ClientIdentity;
use crate::service::admin::auth::{
    AccessTokenError, AuthTokenPair, BootstrapError, BootstrapStatusError, LoginPasswordError,
    LoginPasswordResult, LogoutError, ManagerReauthCredential, ManagerTotpLifecycleResult,
    ManagerTotpSetup, ManagerTotpVerificationError, RotatePasswordError,
};
use crate::service::app_state::{AppState, StateRouter, create_state_router};
use crate::utils::{
    HttpResult,
    auth::{
        AccessGuardError, ManagerAuthContext, ManagerMediatorContext, decode_mediator_token,
        validate_access_headers,
    },
};

mod error;

use error::*;

const AUTH_BODY_LIMIT_BYTES: usize = 4 * 1024;
const MANAGER_AUTH_REQUEST_HEADER: &str = "x-cyder-manager-auth";
const MANAGER_AUTH_REQUEST_HEADER_VALUE: &str = "1";
const SEC_FETCH_SITE: &str = "sec-fetch-site";
const PRODUCTION_MEDIATOR_COOKIE: &str = "__Secure-cyder_manager_session";
const DEVELOPMENT_MEDIATOR_COOKIE: &str = "cyder_manager_session_dev";
pub(crate) const MANAGER_TOTP_CODE_HEADER: &str = "x-cyder-totp-code";
const MAX_CHALLENGE_INPUT_BYTES: usize = 36;
const MAX_RECOVERY_CODE_INPUT_BYTES: usize = 64;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PasswordRequest {
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RotatePasswordRequest {
    current_password: String,
    new_password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoginTotpRequest {
    login_challenge: String,
    totp_code: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryStartRequest {
    password: String,
    recovery_code: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryConfirmRequest {
    recovery_challenge: String,
    totp_code: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CurrentPasswordRequest {
    current_password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetupConfirmRequest {
    setup_challenge: String,
    totp_code: String,
}

#[derive(Deserialize)]
#[serde(tag = "method", rename_all = "snake_case", deny_unknown_fields)]
enum ManagerReauthRequest {
    Password { password: String },
    Totp { totp_code: String },
}

#[derive(Serialize)]
struct BootstrapStatusResponse {
    state: &'static str,
}

#[derive(Serialize)]
struct ManagerReauthResponse {
    scope: &'static str,
    method: &'static str,
    verified_until: i64,
}

#[derive(Serialize)]
struct AuthAccessResponse {
    access_token: String,
    totp_state: &'static str,
    reauth: Option<ManagerReauthResponse>,
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum LoginPasswordResponse {
    Authenticated {
        access_token: String,
        totp_state: &'static str,
        reauth: Option<ManagerReauthResponse>,
    },
    TotpRequired {
        login_challenge: String,
        expires_in: u64,
    },
}

#[derive(Serialize)]
struct ManagerTotpSetupResponse {
    setup_challenge: String,
    manual_secret: String,
    otpauth_uri: String,
    expires_in: u64,
}

#[derive(Serialize)]
struct ManagerTotpRecoverySetupResponse {
    recovery_challenge: String,
    manual_secret: String,
    otpauth_uri: String,
    expires_in: u64,
}

#[derive(Serialize)]
struct ManagerTotpLifecycleResponse {
    access_token: String,
    totp_state: &'static str,
    reauth: Option<ManagerReauthResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_codes: Option<Vec<String>>,
}

#[derive(Serialize)]
struct ManagerTotpStatusResponse {
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    enabled_at: Option<i64>,
}

#[derive(Serialize)]
struct LogoutAllResponse {
    revoked_sessions: usize,
}

impl AuthAccessResponse {
    fn new(value: &AuthTokenPair, totp_state: ManagerTotpPublicState) -> Self {
        Self {
            access_token: value.access_token.clone(),
            totp_state: manager_totp_state_name(totp_state),
            reauth: value.reauth.map(manager_reauth_response),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MediatorCookiePolicy {
    name: &'static str,
    path: String,
    secure: bool,
}

fn configured_origin_is_production(browser_origin: Option<&str>) -> bool {
    browser_origin
        .and_then(|origin| origin.parse::<Uri>().ok())
        .and_then(|uri| uri.host().map(str::to_string))
        .is_some_and(|host| !is_loopback_host(&host))
}

fn is_loopback_host(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']);
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .map(|address| address.is_loopback())
            .unwrap_or(false)
}

fn mediator_cookie_policy_for(
    browser_origin: Option<&str>,
    base_path: &str,
) -> MediatorCookiePolicy {
    let secure = configured_origin_is_production(browser_origin);
    MediatorCookiePolicy {
        name: if secure {
            PRODUCTION_MEDIATOR_COOKIE
        } else {
            DEVELOPMENT_MEDIATOR_COOKIE
        },
        path: format!("{}/manager/api/auth", base_path.trim_end_matches('/')),
        secure,
    }
}

fn mediator_cookie_policy_for_app(app_state: &AppState) -> MediatorCookiePolicy {
    mediator_cookie_policy_for(
        app_state.manager_auth_browser_origin().as_deref(),
        &app_state.base_path(),
    )
}

fn mediator_cookie_value_for(
    policy: &MediatorCookiePolicy,
    token: &str,
    expires_at: i64,
) -> HeaderValue {
    let now = crate::utils::auth::get_current_timestamp();
    let max_age = expires_at.saturating_sub(now).max(0);
    let expires = UNIX_EPOCH + Duration::from_secs(expires_at.max(0) as u64);
    let secure = if policy.secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{}={token}; Path={}; Max-Age={max_age}; Expires={}; HttpOnly; SameSite=Strict{secure}",
        policy.name,
        policy.path,
        httpdate::fmt_http_date(expires),
    ))
    .expect("manager mediator cookie fields are header-safe")
}

fn mediator_cookie_value(app_state: &AppState, token: &str, expires_at: i64) -> HeaderValue {
    mediator_cookie_value_for(
        &mediator_cookie_policy_for_app(app_state),
        token,
        expires_at,
    )
}

fn deleted_mediator_cookie_value_for(policy: &MediatorCookiePolicy) -> HeaderValue {
    let secure = if policy.secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{}=; Path={}; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT; HttpOnly; SameSite=Strict{secure}",
        policy.name,
        policy.path,
    ))
    .expect("manager mediator cookie deletion fields are header-safe")
}

fn delete_mediator_cookie_for(app_state: &AppState, headers: &mut HeaderMap) {
    headers.append(
        SET_COOKIE,
        deleted_mediator_cookie_value_for(&mediator_cookie_policy_for_app(app_state)),
    );
}

fn token_response(
    app_state: &AppState,
    pair: AuthTokenPair,
    totp_state: ManagerTotpPublicState,
) -> Response {
    let mut response = HttpResult::new(AuthAccessResponse::new(&pair, totp_state)).into_response();
    response.headers_mut().append(
        SET_COOKIE,
        mediator_cookie_value(app_state, &pair.mediator_token, pair.mediator_expires_at),
    );
    response
}

fn access_response(
    access_token: String,
    totp_state: ManagerTotpPublicState,
    reauth: Option<ManagerSecretGovernanceReauth>,
) -> Response {
    HttpResult::new(AuthAccessResponse {
        access_token,
        totp_state: manager_totp_state_name(totp_state),
        reauth: reauth.map(manager_reauth_response),
    })
    .into_response()
}

fn login_password_authenticated_response(
    app_state: &AppState,
    pair: AuthTokenPair,
    totp_state: ManagerTotpPublicState,
) -> Response {
    let mut response = HttpResult::new(LoginPasswordResponse::Authenticated {
        access_token: pair.access_token.clone(),
        totp_state: manager_totp_state_name(totp_state),
        reauth: pair.reauth.map(manager_reauth_response),
    })
    .into_response();
    response.headers_mut().append(
        SET_COOKIE,
        mediator_cookie_value(app_state, &pair.mediator_token, pair.mediator_expires_at),
    );
    response
}

fn login_password_challenge_response(
    app_state: &AppState,
    challenge: crate::service::admin::auth::ManagerLoginTotpChallenge,
) -> Response {
    let mut response = HttpResult::new(LoginPasswordResponse::TotpRequired {
        login_challenge: challenge.challenge.to_string(),
        expires_in: challenge.expires_in,
    })
    .into_response();
    delete_mediator_cookie_for(app_state, response.headers_mut());
    response
}

fn manager_totp_setup_response(setup: ManagerTotpSetup) -> ManagerTotpSetupResponse {
    ManagerTotpSetupResponse {
        setup_challenge: setup.challenge.to_string(),
        manual_secret: setup.manual_secret.expose().to_string(),
        otpauth_uri: setup.otpauth_uri.expose().to_string(),
        expires_in: setup.expires_in,
    }
}

fn manager_totp_recovery_setup_response(
    setup: ManagerTotpSetup,
) -> ManagerTotpRecoverySetupResponse {
    ManagerTotpRecoverySetupResponse {
        recovery_challenge: setup.challenge.to_string(),
        manual_secret: setup.manual_secret.expose().to_string(),
        otpauth_uri: setup.otpauth_uri.expose().to_string(),
        expires_in: setup.expires_in,
    }
}

fn manager_totp_lifecycle_response(
    app_state: &AppState,
    result: ManagerTotpLifecycleResult,
) -> Response {
    let recovery_codes = result
        .recovery_codes
        .as_ref()
        .map(|codes| codes.expose().map(str::to_string).collect::<Vec<String>>());
    let mut response = HttpResult::new(ManagerTotpLifecycleResponse {
        access_token: result.tokens.access_token.clone(),
        totp_state: manager_totp_state_name(result.state),
        reauth: result.tokens.reauth.map(manager_reauth_response),
        recovery_codes,
    })
    .into_response();
    response.headers_mut().append(
        SET_COOKIE,
        mediator_cookie_value(
            app_state,
            &result.tokens.mediator_token,
            result.tokens.mediator_expires_at,
        ),
    );
    response
}

fn manager_reauth_response(reauth: ManagerSecretGovernanceReauth) -> ManagerReauthResponse {
    ManagerReauthResponse {
        scope: "secret_governance",
        method: reauth.evidence.as_str(),
        verified_until: reauth.verified_until,
    }
}

fn manager_totp_state_name(state: ManagerTotpPublicState) -> &'static str {
    match state {
        ManagerTotpPublicState::Disabled => "disabled",
        ManagerTotpPublicState::Enabled { .. } => "enabled",
        ManagerTotpPublicState::Unavailable { .. } => "unavailable",
    }
}

fn manager_totp_status_response(state: ManagerTotpPublicState) -> ManagerTotpStatusResponse {
    let enabled_at = match state {
        ManagerTotpPublicState::Disabled => None,
        ManagerTotpPublicState::Enabled { enabled_at } => Some(enabled_at),
        ManagerTotpPublicState::Unavailable { enabled_at } => enabled_at,
    };
    ManagerTotpStatusResponse {
        state: manager_totp_state_name(state),
        enabled_at,
    }
}

pub(crate) fn required_manager_totp_code(headers: &HeaderMap) -> Result<&str, Response> {
    optional_manager_totp_code(headers)?
        .ok_or_else(|| ManagerTotpHttpError::Required.into_response())
}

fn optional_manager_totp_code(headers: &HeaderMap) -> Result<Option<&str>, Response> {
    let mut values = headers.get_all(MANAGER_TOTP_CODE_HEADER).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(ManagerTotpHttpError::RequestInvalid.into_response());
    }
    value
        .to_str()
        .map(Some)
        .map_err(|_| ManagerTotpHttpError::RequestInvalid.into_response())
}

pub(crate) fn manager_totp_error_response(error: ManagerTotpVerificationError) -> Response {
    ManagerTotpHttpError::from(error).into_response()
}

pub(crate) fn authorize_secret_governance_command(
    app_state: &AppState,
    auth_context: &ManagerAuthContext,
) -> Result<(), Response> {
    app_state
        .admin()
        .auth
        .authorize_secret_governance(auth_context)
        .map(|_| ())
        .map_err(manager_totp_error_response)
}

fn parse_manager_totp_challenge(value: &str) -> Result<Uuid, Response> {
    if value.len() > MAX_CHALLENGE_INPUT_BYTES {
        return Err(ManagerTotpHttpError::RequestInvalid.into_response());
    }
    Uuid::parse_str(value).map_err(|_| ManagerTotpHttpError::RequestInvalid.into_response())
}

fn extract_mediator_context(
    app_state: &AppState,
    headers: &HeaderMap,
) -> Result<ManagerMediatorContext, AccessHttpError> {
    let cookie_name = mediator_cookie_policy_for_app(app_state).name;
    let mut token = None;
    for header_value in headers.get_all(COOKIE) {
        let raw = header_value
            .to_str()
            .map_err(|_| AccessHttpError::Invalid)?;
        for cookie in raw.split(';') {
            let Some((name, value)) = cookie.trim().split_once('=') else {
                continue;
            };
            if name == cookie_name {
                if token.replace(value).is_some() || value.is_empty() {
                    return Err(AccessHttpError::Invalid);
                }
            }
        }
    }
    decode_mediator_token(token.ok_or(AccessHttpError::Invalid)?)
        .map_err(|_| AccessHttpError::Invalid)
}

fn browser_origin_allowed(
    headers: &HeaderMap,
    client_identity: &ClientIdentity,
    configured_browser_origin: Option<&str>,
) -> bool {
    let Some(origin) = headers.get(ORIGIN).and_then(|value| value.to_str().ok()) else {
        return false;
    };
    if let Some(configured_origin) = configured_browser_origin {
        if origin != configured_origin {
            return false;
        }
        if configured_origin.starts_with("http://") && !client_identity.peer_addr.ip().is_loopback()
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
            || !client_identity.peer_addr.ip().is_loopback()
            || !is_loopback_host(host)
        {
            return false;
        }
    }

    headers
        .get(SEC_FETCH_SITE)
        .and_then(|value| value.to_str().ok())
        == Some("same-origin")
        && headers
            .get(MANAGER_AUTH_REQUEST_HEADER)
            .and_then(|value| value.to_str().ok())
            == Some(MANAGER_AUTH_REQUEST_HEADER_VALUE)
        && headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .split(';')
                    .next()
                    .is_some_and(|media_type| media_type.trim() == "application/json")
            })
}

async fn manager_auth_browser_boundary(
    State(app_state): State<Arc<AppState>>,
    Extension(client_identity): Extension<ClientIdentity>,
    request: Request,
    next: Next,
) -> Result<Response, BrowserBoundaryHttpError> {
    if request.method() != axum::http::Method::POST {
        return Ok(next.run(request).await);
    }
    if !browser_origin_allowed(
        request.headers(),
        &client_identity,
        app_state.manager_auth_browser_origin().as_deref(),
    ) {
        return Err(BrowserBoundaryHttpError);
    }
    Ok(next.run(request).await)
}

async fn bootstrap_status(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<BootstrapStatusResponse>, BootstrapStatusHttpError> {
    let state = app_state
        .admin()
        .auth
        .bootstrap_status()
        .map_err(|BootstrapStatusError::Unavailable| BootstrapStatusHttpError::Unavailable)?;
    let state = match state {
        BootstrapStatus::Uninitialized => "uninitialized",
        BootstrapStatus::Ready => "ready",
    };
    Ok(HttpResult::new(BootstrapStatusResponse { state }))
}

async fn bootstrap(
    State(app_state): State<Arc<AppState>>,
    request: Result<Json<PasswordRequest>, JsonRejection>,
) -> Result<Response, BootstrapHttpError> {
    let Json(request) = request.map_err(|_| BootstrapHttpError::InvalidRequest)?;
    app_state
        .admin()
        .auth
        .bootstrap(&request.password)
        .await
        .map_err(BootstrapHttpError::from)
        .map(|tokens| token_response(&app_state, tokens, ManagerTotpPublicState::Disabled))
}

async fn login_password(
    State(app_state): State<Arc<AppState>>,
    Extension(client_identity): Extension<ClientIdentity>,
    request: Result<Json<PasswordRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let Json(request) = request.map_err(|_| LoginHttpError::InvalidRequest.into_response())?;
    match app_state
        .admin()
        .auth
        .login_password(client_identity.client_ip, &request.password)
        .await
        .map_err(|error| LoginHttpError::from(error).into_response())?
    {
        LoginPasswordResult::Authenticated(tokens) => Ok(login_password_authenticated_response(
            &app_state,
            tokens,
            ManagerTotpPublicState::Disabled,
        )),
        LoginPasswordResult::TotpRequired(challenge) => {
            Ok(login_password_challenge_response(&app_state, challenge))
        }
    }
}

async fn login_totp(
    State(app_state): State<Arc<AppState>>,
    Extension(client_identity): Extension<ClientIdentity>,
    request: Result<Json<LoginTotpRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let Json(request) =
        request.map_err(|_| ManagerTotpHttpError::RequestInvalid.into_response())?;
    let login_challenge = parse_manager_totp_challenge(&request.login_challenge)?;
    let tokens = app_state
        .admin()
        .auth
        .login_totp(
            client_identity.client_ip,
            login_challenge,
            &request.totp_code,
        )
        .await
        .map_err(manager_totp_error_response)?;
    let state = app_state
        .admin()
        .auth
        .totp_status()
        .map_err(manager_totp_error_response)?;
    if !matches!(state, ManagerTotpPublicState::Enabled { .. }) {
        return Err(ManagerTotpHttpError::StateConflict.into_response());
    }
    Ok(token_response(&app_state, tokens, state))
}

async fn reauthenticate(
    State(app_state): State<Arc<AppState>>,
    Extension(client_identity): Extension<ClientIdentity>,
    headers: HeaderMap,
    request: Result<Json<ManagerReauthRequest>, JsonRejection>,
) -> Result<HttpResult<ManagerReauthResponse>, Response> {
    let (auth_context, _) = require_access_and_mediator(&app_state, &headers)?;
    let Json(request) =
        request.map_err(|_| ManagerTotpHttpError::RequestInvalid.into_response())?;
    let reauth = match request {
        ManagerReauthRequest::Password { password } => {
            app_state
                .admin()
                .auth
                .reauthenticate_secret_governance(
                    &auth_context,
                    client_identity.client_ip,
                    ManagerReauthCredential::Password(&password),
                )
                .await
        }
        ManagerReauthRequest::Totp { totp_code } => {
            app_state
                .admin()
                .auth
                .reauthenticate_secret_governance(
                    &auth_context,
                    client_identity.client_ip,
                    ManagerReauthCredential::Totp(&totp_code),
                )
                .await
        }
    }
    .map_err(manager_totp_error_response)?;
    Ok(HttpResult::new(manager_reauth_response(reauth)))
}

async fn recovery_start(
    State(app_state): State<Arc<AppState>>,
    Extension(client_identity): Extension<ClientIdentity>,
    request: Result<Json<RecoveryStartRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let Json(request) =
        request.map_err(|_| ManagerTotpHttpError::RequestInvalid.into_response())?;
    if request.recovery_code.len() > MAX_RECOVERY_CODE_INPUT_BYTES {
        return Err(ManagerTotpHttpError::RequestInvalid.into_response());
    }
    let setup = app_state
        .admin()
        .auth
        .start_totp_recovery(
            client_identity.client_ip,
            &request.password,
            &request.recovery_code,
        )
        .await
        .map_err(manager_totp_error_response)?;
    let mut response = HttpResult::new(manager_totp_recovery_setup_response(setup)).into_response();
    delete_mediator_cookie_for(&app_state, response.headers_mut());
    Ok(response)
}

async fn recovery_confirm(
    State(app_state): State<Arc<AppState>>,
    Extension(client_identity): Extension<ClientIdentity>,
    request: Result<Json<RecoveryConfirmRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let Json(request) =
        request.map_err(|_| ManagerTotpHttpError::RequestInvalid.into_response())?;
    let recovery_challenge = parse_manager_totp_challenge(&request.recovery_challenge)?;
    app_state
        .admin()
        .auth
        .confirm_totp_recovery(
            client_identity.client_ip,
            recovery_challenge,
            &request.totp_code,
        )
        .await
        .map(|result| manager_totp_lifecycle_response(&app_state, result))
        .map_err(manager_totp_error_response)
}

async fn totp_status(
    State(app_state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<HttpResult<ManagerTotpStatusResponse>, Response> {
    require_access_and_mediator(&app_state, &headers)?;
    app_state
        .admin()
        .auth
        .totp_status()
        .map(manager_totp_status_response)
        .map(HttpResult::new)
        .map_err(manager_totp_error_response)
}

async fn totp_enroll_start(
    State(app_state): State<Arc<AppState>>,
    Extension(client_identity): Extension<ClientIdentity>,
    headers: HeaderMap,
    request: Result<Json<CurrentPasswordRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let (auth_context, _) = require_access_and_mediator(&app_state, &headers)?;
    let Json(request) =
        request.map_err(|_| ManagerTotpHttpError::RequestInvalid.into_response())?;
    app_state
        .admin()
        .auth
        .start_totp_enrollment(
            &auth_context,
            client_identity.client_ip,
            &request.current_password,
        )
        .await
        .map(manager_totp_setup_response)
        .map(HttpResult::new)
        .map(IntoResponse::into_response)
        .map_err(manager_totp_error_response)
}

async fn totp_enroll_confirm(
    State(app_state): State<Arc<AppState>>,
    Extension(client_identity): Extension<ClientIdentity>,
    headers: HeaderMap,
    request: Result<Json<SetupConfirmRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let (auth_context, _) = require_access_and_mediator(&app_state, &headers)?;
    let Json(request) =
        request.map_err(|_| ManagerTotpHttpError::RequestInvalid.into_response())?;
    let setup_challenge = parse_manager_totp_challenge(&request.setup_challenge)?;
    app_state
        .admin()
        .auth
        .confirm_totp_enrollment(
            &auth_context,
            client_identity.client_ip,
            setup_challenge,
            &request.totp_code,
        )
        .await
        .map(|result| manager_totp_lifecycle_response(&app_state, result))
        .map_err(manager_totp_error_response)
}

async fn totp_replace_start(
    State(app_state): State<Arc<AppState>>,
    Extension(client_identity): Extension<ClientIdentity>,
    headers: HeaderMap,
    request: Result<Json<CurrentPasswordRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let (auth_context, _) = require_access_and_mediator(&app_state, &headers)?;
    let Json(request) =
        request.map_err(|_| ManagerTotpHttpError::RequestInvalid.into_response())?;
    let totp_code = required_manager_totp_code(&headers)?;
    app_state
        .admin()
        .auth
        .start_totp_replacement(
            &auth_context,
            client_identity.client_ip,
            &request.current_password,
            totp_code,
        )
        .await
        .map(manager_totp_setup_response)
        .map(HttpResult::new)
        .map(IntoResponse::into_response)
        .map_err(manager_totp_error_response)
}

async fn totp_replace_confirm(
    State(app_state): State<Arc<AppState>>,
    Extension(client_identity): Extension<ClientIdentity>,
    headers: HeaderMap,
    request: Result<Json<SetupConfirmRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let (auth_context, _) = require_access_and_mediator(&app_state, &headers)?;
    let Json(request) =
        request.map_err(|_| ManagerTotpHttpError::RequestInvalid.into_response())?;
    let setup_challenge = parse_manager_totp_challenge(&request.setup_challenge)?;
    app_state
        .admin()
        .auth
        .confirm_totp_replacement(
            &auth_context,
            client_identity.client_ip,
            setup_challenge,
            &request.totp_code,
        )
        .await
        .map(|result| manager_totp_lifecycle_response(&app_state, result))
        .map_err(manager_totp_error_response)
}

async fn totp_disable(
    State(app_state): State<Arc<AppState>>,
    Extension(client_identity): Extension<ClientIdentity>,
    headers: HeaderMap,
    request: Result<Json<CurrentPasswordRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let (auth_context, _) = require_access_and_mediator(&app_state, &headers)?;
    let Json(request) =
        request.map_err(|_| ManagerTotpHttpError::RequestInvalid.into_response())?;
    let totp_code = required_manager_totp_code(&headers)?;
    app_state
        .admin()
        .auth
        .disable_totp(
            &auth_context,
            client_identity.client_ip,
            &request.current_password,
            totp_code,
        )
        .await
        .map(|result| manager_totp_lifecycle_response(&app_state, result))
        .map_err(manager_totp_error_response)
}

async fn rotate_password(
    State(app_state): State<Arc<AppState>>,
    Extension(client_identity): Extension<ClientIdentity>,
    headers: HeaderMap,
    request: Result<Json<RotatePasswordRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let (auth_context, _) = require_access_and_mediator(&app_state, &headers)?;
    let Json(request) =
        request.map_err(|_| RotatePasswordHttpError::InvalidNewPassword.into_response())?;
    let totp_code = optional_manager_totp_code(&headers)?;
    app_state
        .admin()
        .auth
        .rotate_password(
            &auth_context,
            client_identity.client_ip,
            totp_code,
            &request.current_password,
            &request.new_password,
        )
        .await
        .map_err(|error| rotate_password_error_response(&app_state, error))
        .and_then(|tokens| {
            app_state
                .admin()
                .auth
                .totp_status()
                .map(|state| token_response(&app_state, tokens, state))
                .map_err(manager_totp_error_response)
        })
}

async fn access(
    State(app_state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let mediator = extract_mediator_context(&app_state, &headers)
        .map_err(|error| access_error_response(&app_state, error))?;
    let access_token = app_state
        .admin()
        .auth
        .access_for_session(mediator.login_instance_id, mediator.credential_epoch)
        .await
        .map_err(AccessHttpError::from)
        .map_err(|error| access_error_response(&app_state, error))?;
    let totp_state = app_state
        .admin()
        .auth
        .totp_status()
        .map_err(|_| access_error_response(&app_state, AccessHttpError::Unavailable))?;
    let reauth = if matches!(totp_state, ManagerTotpPublicState::Unavailable { .. }) {
        None
    } else {
        app_state
            .admin()
            .auth
            .secret_governance_reauth_for_session(
                mediator.login_instance_id,
                mediator.credential_epoch,
            )
            .map_err(AccessHttpError::from)
            .map_err(|error| access_error_response(&app_state, error))?
    };
    Ok(access_response(access_token, totp_state, reauth))
}

async fn logout(State(app_state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Ok(mediator) = extract_mediator_context(&app_state, &headers) else {
        return logout_success_response(&app_state);
    };
    match app_state
        .admin()
        .auth
        .logout_session(mediator.login_instance_id, mediator.credential_epoch)
        .await
    {
        Ok(()) => logout_success_response(&app_state),
        Err(error) => {
            let mut response = LogoutHttpError::from(error).into_response();
            delete_mediator_cookie_for(&app_state, response.headers_mut());
            response
        }
    }
}

async fn logout_all(
    State(app_state): State<Arc<AppState>>,
    Extension(client_identity): Extension<ClientIdentity>,
    headers: HeaderMap,
    request: Result<Json<CurrentPasswordRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let (auth_context, _) = require_access_and_mediator(&app_state, &headers)?;
    let Json(request) =
        request.map_err(|_| ManagerTotpHttpError::RequestInvalid.into_response())?;
    let totp_code = optional_manager_totp_code(&headers)?;
    let revoked_sessions = app_state
        .admin()
        .auth
        .logout_all(
            &auth_context,
            client_identity.client_ip,
            &request.current_password,
            totp_code,
        )
        .await
        .map_err(manager_totp_error_response)?;
    let mut response = HttpResult::new(LogoutAllResponse { revoked_sessions }).into_response();
    delete_mediator_cookie_for(&app_state, response.headers_mut());
    Ok(response)
}

fn require_access_and_mediator(
    app_state: &AppState,
    headers: &HeaderMap,
) -> Result<(ManagerAuthContext, ManagerMediatorContext), Response> {
    let mediator = extract_mediator_context(app_state, headers)
        .map_err(|error| access_error_response(app_state, error))?;
    let access = validate_access_headers(app_state, headers).map_err(|error| {
        let clear_cookie = matches!(
            error,
            AccessGuardError::CredentialMismatch | AccessGuardError::SessionInvalid
        );
        let mut response = error.into_response();
        if clear_cookie {
            delete_mediator_cookie_for(app_state, response.headers_mut());
        }
        response
    })?;
    if access.login_instance_id != mediator.login_instance_id
        || access.credential_epoch != mediator.credential_epoch
        || access.manager_id != mediator.manager_id
        || access.manager_subject != mediator.manager_subject
    {
        return Err(access_error_response(app_state, AccessHttpError::Invalid));
    }
    Ok((access, mediator))
}

fn access_error_response(app_state: &AppState, error: AccessHttpError) -> Response {
    let clear_cookie = !matches!(error, AccessHttpError::Unavailable);
    let mut response = error.into_response();
    if clear_cookie {
        delete_mediator_cookie_for(app_state, response.headers_mut());
    }
    response
}

fn rotate_password_error_response(app_state: &AppState, error: RotatePasswordError) -> Response {
    if let RotatePasswordError::Totp(error) = error {
        return manager_totp_error_response(error);
    }
    let clear_cookie = matches!(error, RotatePasswordError::EpochConflict);
    let http_error = match error {
        RotatePasswordError::InvalidCurrentPassword => {
            RotatePasswordHttpError::InvalidCurrentPassword
        }
        RotatePasswordError::PasswordPolicy(_) => RotatePasswordHttpError::InvalidNewPassword,
        RotatePasswordError::SamePassword => RotatePasswordHttpError::SamePassword,
        RotatePasswordError::Busy => RotatePasswordHttpError::Busy,
        RotatePasswordError::EpochConflict => RotatePasswordHttpError::EpochConflict,
        RotatePasswordError::Unavailable | RotatePasswordError::Storage => {
            RotatePasswordHttpError::Unavailable
        }
        RotatePasswordError::Totp(_) => unreachable!("handled above"),
    };
    let mut response = http_error.into_response();
    if clear_cookie {
        delete_mediator_cookie_for(app_state, response.headers_mut());
    }
    response
}

fn logout_success_response(app_state: &AppState) -> Response {
    let mut response = HttpResult::new(()).into_response();
    delete_mediator_cookie_for(app_state, response.headers_mut());
    response
}

pub(super) fn create_auth_router(app_state: Arc<AppState>) -> StateRouter {
    create_state_router().nest(
        "/auth",
        create_state_router()
            .route("/bootstrap/status", get(bootstrap_status))
            .route("/bootstrap", post(bootstrap))
            .route("/login/password", post(login_password))
            .route("/login/totp", post(login_totp))
            .route("/reauth", post(reauthenticate))
            .route("/recovery/start", post(recovery_start))
            .route("/recovery/confirm", post(recovery_confirm))
            .route("/totp/status", get(totp_status))
            .route("/totp/enroll/start", post(totp_enroll_start))
            .route("/totp/enroll/confirm", post(totp_enroll_confirm))
            .route("/totp/replace/start", post(totp_replace_start))
            .route("/totp/replace/confirm", post(totp_replace_confirm))
            .route("/totp/disable", post(totp_disable))
            .route("/access", post(access))
            .route("/password/rotate", post(rotate_password))
            .route("/logout", post(logout))
            .route("/logout_all", post(logout_all))
            .layer(middleware::from_fn_with_state(
                app_state,
                manager_auth_browser_boundary,
            ))
            .layer(DefaultBodyLimit::max(AUTH_BODY_LIMIT_BYTES)),
    )
}

#[cfg(test)]
mod tests;
