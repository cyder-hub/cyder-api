use std::{sync::Arc, time::Duration};

use axum::http::HeaderMap;
use chrono::Utc;
use cyder_database::{
    error::PersistenceError,
    provider::{
        ProviderBalanceCredentialTarget, ProviderBalanceQueryRepository, ProviderBalanceQueryTarget,
    },
};
use cyder_domain::{
    cost::rate_card::CurrencyCode,
    provider::balance::{
        CompiledBalanceExpression, ProviderBalanceAmount, ProviderBalanceExpressionError,
        ProviderBalanceQueryConfig,
    },
};
use futures::future::join_all;
use reqwest::header::{ACCEPT, HeaderValue};
use serde::Serialize;
use tokio::{
    sync::watch,
    time::{Instant, sleep, timeout_at},
};

use crate::{
    config::NonStreamResponseConfig,
    service::{
        app_state::AppState,
        lifecycle::{LifecycleSnapshot, ShutdownPhase},
        provider_credential::{
            ProviderCredentialError, apply_provider_credential_auth_header,
            resolve_stored_provider_credential_for_auth,
        },
        upstream_response::{
            UpstreamHttpErrorKind, UpstreamResponseReadError, apply_upstream_accept_encoding,
            read_complete_response_body,
        },
    },
};

use super::{PROVIDER_BALANCE_BODY_LIMIT_BYTES, ProviderBalanceService};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ProviderBalanceQueryStatus {
    Success,
    Partial,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ProviderBalanceQueryErrorCode {
    CredentialUnavailable,
    ProxyNotConfigured,
    AuthFailed,
    Timeout,
    ConnectError,
    UpstreamHttpError,
    ResponseTooLarge,
    UnsupportedEncoding,
    InvalidJson,
    ExpressionError,
    Cancelled,
    InternalError,
    SumOverflow,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ProviderBalanceQueryError {
    pub(crate) code: ProviderBalanceQueryErrorCode,
    pub(crate) message: &'static str,
    pub(crate) http_status: Option<u16>,
}

impl ProviderBalanceQueryError {
    const fn new(code: ProviderBalanceQueryErrorCode, message: &'static str) -> Self {
        Self {
            code,
            message,
            http_status: None,
        }
    }

    const fn upstream_status(status: u16) -> Self {
        Self {
            code: ProviderBalanceQueryErrorCode::UpstreamHttpError,
            message: "upstream returned a non-success status",
            http_status: Some(status),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ProviderBalanceKeyResult {
    pub(crate) credential_id: i64,
    pub(crate) description: Option<String>,
    pub(crate) key_prefix: String,
    pub(crate) key_last4: String,
    pub(crate) balance: Option<String>,
    pub(crate) attempted_at: i64,
    pub(crate) completed_at: i64,
    pub(crate) duration_ms: i64,
    pub(crate) error: Option<ProviderBalanceQueryError>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ProviderBalanceItemResult {
    pub(crate) provider_id: i64,
    pub(crate) provider_revision: i64,
    pub(crate) currency: CurrencyCode,
    pub(crate) status: ProviderBalanceQueryStatus,
    pub(crate) balance: Option<String>,
    pub(crate) success_count: u32,
    pub(crate) failure_count: u32,
    pub(crate) keys: Vec<ProviderBalanceKeyResult>,
    pub(crate) error: Option<ProviderBalanceQueryError>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ProviderBalanceBatchResult {
    pub(crate) started_at: i64,
    pub(crate) completed_at: i64,
    pub(crate) items: Vec<ProviderBalanceItemResult>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ProviderBalanceServiceError {
    #[error("Provider balance target preparation failed")]
    PreparationFailed,
    #[error("Provider balance queries are unavailable while the service is shutting down")]
    ShuttingDown,
    #[error("Provider balance queries require a process restart after Portable Config Apply")]
    RestartRequired,
}

struct PreparedProvider {
    target: ProviderBalanceQueryTarget,
    expression: Arc<CompiledBalanceExpression>,
}

struct KeyExecutionResult {
    public: ProviderBalanceKeyResult,
    amount: Option<ProviderBalanceAmount>,
}

impl ProviderBalanceService {
    pub(crate) async fn query_all(
        &self,
        app_state: &Arc<AppState>,
    ) -> Result<ProviderBalanceBatchResult, ProviderBalanceServiceError> {
        self.ensure_available(app_state)?;
        let started_at = unix_millis();
        let mut lifecycle = app_state.subscribe_lifecycle();
        let targets = tokio::select! {
            biased;
            _ = wait_for_cancellation(app_state, &mut lifecycle) => {
                return Err(self.unavailable_error(app_state));
            }
            result = ProviderBalanceQueryRepository::list_targets(app_state.database()) => {
                result.map_err(|_| ProviderBalanceServiceError::PreparationFailed)?
            }
        };
        self.ensure_available(app_state)?;

        let prepared = targets
            .into_iter()
            .map(|target| {
                let expression = target
                    .config
                    .compile_expression()
                    .map_err(|_| ProviderBalanceServiceError::PreparationFailed)?;
                Ok(PreparedProvider {
                    target,
                    expression: Arc::new(expression),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;

        let items = join_all(
            prepared
                .into_iter()
                .map(|provider| self.query_provider(Arc::clone(app_state), provider)),
        )
        .await;
        let completed_at = unix_millis().max(started_at);
        Ok(ProviderBalanceBatchResult {
            started_at,
            completed_at,
            items,
        })
    }

    fn ensure_available(&self, app_state: &AppState) -> Result<(), ProviderBalanceServiceError> {
        if app_state.portable_config_runtime().restart_required() {
            return Err(ProviderBalanceServiceError::RestartRequired);
        }
        if app_state.lifecycle_snapshot().phase != ShutdownPhase::Running {
            return Err(ProviderBalanceServiceError::ShuttingDown);
        }
        Ok(())
    }

    fn unavailable_error(&self, app_state: &AppState) -> ProviderBalanceServiceError {
        if app_state.portable_config_runtime().restart_required() {
            ProviderBalanceServiceError::RestartRequired
        } else {
            ProviderBalanceServiceError::ShuttingDown
        }
    }

    async fn query_provider(
        &self,
        app_state: Arc<AppState>,
        prepared: PreparedProvider,
    ) -> ProviderBalanceItemResult {
        let ProviderBalanceQueryTarget {
            provider_id,
            provider_revision,
            config,
            credentials,
        } = prepared.target;
        let executions = join_all(credentials.into_iter().map(|credential| {
            self.query_key(
                Arc::clone(&app_state),
                provider_id,
                config.clone(),
                Arc::clone(&prepared.expression),
                credential,
            )
        }))
        .await;

        summarize_provider(provider_id, provider_revision, config.currency, executions)
    }

    async fn query_key(
        &self,
        app_state: Arc<AppState>,
        provider_id: i64,
        config: ProviderBalanceQueryConfig,
        expression: Arc<CompiledBalanceExpression>,
        credential: ProviderBalanceCredentialTarget,
    ) -> KeyExecutionResult {
        let mut lifecycle = app_state.subscribe_lifecycle();
        let permit = tokio::select! {
            biased;
            _ = wait_for_cancellation(&app_state, &mut lifecycle) => {
                return cancelled_key(credential);
            }
            permit = Arc::clone(&self.semaphore).acquire_owned() => {
                match permit {
                    Ok(permit) => permit,
                    Err(_) => return failed_key(credential, ProviderBalanceQueryError::new(
                        ProviderBalanceQueryErrorCode::InternalError,
                        "balance query concurrency control is unavailable",
                    )),
                }
            }
        };

        if app_state.portable_config_runtime().restart_required()
            || app_state.lifecycle_snapshot().phase != ShutdownPhase::Running
        {
            drop(permit);
            return cancelled_key(credential);
        }

        let attempted_at = unix_millis();
        let started = Instant::now();
        let deadline = started + self.key_timeout;
        let mut lifecycle = app_state.subscribe_lifecycle();
        let outcome = tokio::select! {
            biased;
            _ = wait_for_cancellation(&app_state, &mut lifecycle) => {
                Err(ProviderBalanceQueryError::new(
                    ProviderBalanceQueryErrorCode::Cancelled,
                    "balance query was cancelled",
                ))
            }
            result = timeout_at(
                deadline,
                execute_key(
                    &app_state,
                    provider_id,
                    &config,
                    expression.as_ref(),
                    &credential,
                    deadline,
                ),
            ) => {
                match result {
                    Ok(result) => result,
                    Err(_) => Err(ProviderBalanceQueryError::new(
                        ProviderBalanceQueryErrorCode::Timeout,
                        "balance query timed out",
                    )),
                }
            }
        };
        drop(permit);

        let completed_at = unix_millis().max(attempted_at);
        let duration_ms = duration_millis(started.elapsed());
        match outcome {
            Ok(amount) => KeyExecutionResult {
                public: ProviderBalanceKeyResult {
                    credential_id: credential.credential_id,
                    description: credential.description,
                    key_prefix: credential.key_prefix,
                    key_last4: credential.key_last4,
                    balance: Some(amount.normalized_string()),
                    attempted_at,
                    completed_at,
                    duration_ms,
                    error: None,
                },
                amount: Some(amount),
            },
            Err(error) => KeyExecutionResult {
                public: ProviderBalanceKeyResult {
                    credential_id: credential.credential_id,
                    description: credential.description,
                    key_prefix: credential.key_prefix,
                    key_last4: credential.key_last4,
                    balance: None,
                    attempted_at,
                    completed_at,
                    duration_ms,
                    error: Some(error),
                },
                amount: None,
            },
        }
    }
}

async fn execute_key(
    app_state: &Arc<AppState>,
    provider_id: i64,
    config: &ProviderBalanceQueryConfig,
    expression: &CompiledBalanceExpression,
    credential: &ProviderBalanceCredentialTarget,
    deadline: Instant,
) -> Result<ProviderBalanceAmount, ProviderBalanceQueryError> {
    let stored = ProviderBalanceQueryRepository::load_available_credential(
        app_state.database(),
        provider_id,
        credential.credential_id,
    )
    .await
    .map_err(map_persistence_error)?
    .ok_or_else(|| {
        ProviderBalanceQueryError::new(
            ProviderBalanceQueryErrorCode::CredentialUnavailable,
            "provider credential is no longer available",
        )
    })?;
    let client = app_state
        .infra()
        .auxiliary_client(config.use_proxy)
        .await
        .map_err(|_| {
            ProviderBalanceQueryError::new(
                ProviderBalanceQueryErrorCode::ProxyNotConfigured,
                "global proxy is not configured",
            )
        })?;
    let credential = resolve_stored_provider_credential_for_auth(
        &stored,
        config.auth_type,
        client.as_ref(),
        app_state.secret_encryption(),
        &balance_body_limits(),
        deadline,
    )
    .await
    .map_err(map_credential_error)?;

    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    apply_upstream_accept_encoding(&mut headers, false);
    apply_provider_credential_auth_header(&mut headers, config.auth_type, &credential)
        .map_err(map_credential_error)?;
    let response = client
        .get(&config.url)
        .headers(headers)
        .send()
        .await
        .map_err(map_send_error)?;
    let status = response.status();
    if !status.is_success() {
        return Err(ProviderBalanceQueryError::upstream_status(status.as_u16()));
    }
    let body = timeout_at(
        deadline,
        read_complete_response_body(response, &balance_body_limits()),
    )
    .await
    .map_err(|_| {
        ProviderBalanceQueryError::new(
            ProviderBalanceQueryErrorCode::Timeout,
            "balance response timed out",
        )
    })?
    .map_err(map_body_error)?;
    let body = std::str::from_utf8(&body.bytes).map_err(|_| {
        ProviderBalanceQueryError::new(
            ProviderBalanceQueryErrorCode::InvalidJson,
            "balance response is not valid JSON",
        )
    })?;
    if Instant::now() >= deadline {
        return Err(ProviderBalanceQueryError::new(
            ProviderBalanceQueryErrorCode::Timeout,
            "balance query timed out",
        ));
    }
    let amount = expression.evaluate(body).map_err(map_expression_error)?;
    if Instant::now() >= deadline {
        return Err(ProviderBalanceQueryError::new(
            ProviderBalanceQueryErrorCode::Timeout,
            "balance query timed out",
        ));
    }
    Ok(amount)
}

fn summarize_provider(
    provider_id: i64,
    provider_revision: i64,
    currency: CurrencyCode,
    executions: Vec<KeyExecutionResult>,
) -> ProviderBalanceItemResult {
    let success_count = executions
        .iter()
        .filter(|execution| execution.amount.is_some())
        .count();
    let failure_count = executions.len().saturating_sub(success_count);
    let mut total = ProviderBalanceAmount::ZERO;
    let mut overflow = false;
    for amount in executions.iter().filter_map(|execution| execution.amount) {
        match total.checked_add(amount) {
            Ok(next) => total = next,
            Err(_) => {
                overflow = true;
                break;
            }
        }
    }
    let (status, balance, error) = if overflow {
        (
            ProviderBalanceQueryStatus::Failed,
            None,
            Some(ProviderBalanceQueryError::new(
                ProviderBalanceQueryErrorCode::SumOverflow,
                "provider balance sum overflowed",
            )),
        )
    } else if success_count == 0 {
        (ProviderBalanceQueryStatus::Failed, None, None)
    } else if failure_count == 0 {
        (
            ProviderBalanceQueryStatus::Success,
            Some(total.normalized_string()),
            None,
        )
    } else {
        (
            ProviderBalanceQueryStatus::Partial,
            Some(total.normalized_string()),
            None,
        )
    };
    ProviderBalanceItemResult {
        provider_id,
        provider_revision,
        currency,
        status,
        balance,
        success_count: u32::try_from(success_count).unwrap_or(u32::MAX),
        failure_count: u32::try_from(failure_count).unwrap_or(u32::MAX),
        keys: executions
            .into_iter()
            .map(|execution| execution.public)
            .collect(),
        error,
    }
}

fn cancelled_key(credential: ProviderBalanceCredentialTarget) -> KeyExecutionResult {
    failed_key(
        credential,
        ProviderBalanceQueryError::new(
            ProviderBalanceQueryErrorCode::Cancelled,
            "balance query was cancelled",
        ),
    )
}

fn failed_key(
    credential: ProviderBalanceCredentialTarget,
    error: ProviderBalanceQueryError,
) -> KeyExecutionResult {
    let now = unix_millis();
    KeyExecutionResult {
        public: ProviderBalanceKeyResult {
            credential_id: credential.credential_id,
            description: credential.description,
            key_prefix: credential.key_prefix,
            key_last4: credential.key_last4,
            balance: None,
            attempted_at: now,
            completed_at: now,
            duration_ms: 0,
            error: Some(error),
        },
        amount: None,
    }
}

fn map_persistence_error(_error: PersistenceError) -> ProviderBalanceQueryError {
    ProviderBalanceQueryError::new(
        ProviderBalanceQueryErrorCode::InternalError,
        "provider credential state could not be read",
    )
}

fn map_credential_error(error: ProviderCredentialError) -> ProviderBalanceQueryError {
    let (code, message) = match error {
        ProviderCredentialError::CredentialUnavailable
        | ProviderCredentialError::NoEnabledCredential => (
            ProviderBalanceQueryErrorCode::CredentialUnavailable,
            "provider credential is unavailable",
        ),
        ProviderCredentialError::ProxyRequiredButNotConfigured => (
            ProviderBalanceQueryErrorCode::ProxyNotConfigured,
            "global proxy is not configured",
        ),
        ProviderCredentialError::VertexTokenUnavailable
        | ProviderCredentialError::InvalidAuthHeader => (
            ProviderBalanceQueryErrorCode::AuthFailed,
            "provider authentication could not be prepared",
        ),
        ProviderCredentialError::DeadlineExceeded => (
            ProviderBalanceQueryErrorCode::Timeout,
            "balance query timed out",
        ),
        ProviderCredentialError::RuntimeStateUnavailable
        | ProviderCredentialError::UnsupportedProtocol => (
            ProviderBalanceQueryErrorCode::InternalError,
            "provider authentication failed internally",
        ),
    };
    ProviderBalanceQueryError::new(code, message)
}

fn map_send_error(error: reqwest::Error) -> ProviderBalanceQueryError {
    match UpstreamHttpErrorKind::from_reqwest(&error) {
        UpstreamHttpErrorKind::Timeout => ProviderBalanceQueryError::new(
            ProviderBalanceQueryErrorCode::Timeout,
            "balance request timed out",
        ),
        UpstreamHttpErrorKind::Connect => ProviderBalanceQueryError::new(
            ProviderBalanceQueryErrorCode::ConnectError,
            "upstream connection failed",
        ),
        _ => ProviderBalanceQueryError::new(
            ProviderBalanceQueryErrorCode::InternalError,
            "balance request failed",
        ),
    }
}

fn map_body_error(error: UpstreamResponseReadError) -> ProviderBalanceQueryError {
    match error {
        UpstreamResponseReadError::Timeout { .. } => ProviderBalanceQueryError::new(
            ProviderBalanceQueryErrorCode::Timeout,
            "balance response timed out",
        ),
        UpstreamResponseReadError::InvalidContentEncoding
        | UpstreamResponseReadError::InvalidGzip => ProviderBalanceQueryError::new(
            ProviderBalanceQueryErrorCode::UnsupportedEncoding,
            "balance response encoding is unsupported or invalid",
        ),
        UpstreamResponseReadError::RawBodyLimitExceeded { .. }
        | UpstreamResponseReadError::DecodedBodyLimitExceeded { .. } => {
            ProviderBalanceQueryError::new(
                ProviderBalanceQueryErrorCode::ResponseTooLarge,
                "balance response exceeded the size limit",
            )
        }
        UpstreamResponseReadError::Transport { kind }
            if kind == UpstreamHttpErrorKind::Timeout.as_str() =>
        {
            ProviderBalanceQueryError::new(
                ProviderBalanceQueryErrorCode::Timeout,
                "balance response timed out",
            )
        }
        UpstreamResponseReadError::Transport { kind }
            if kind == UpstreamHttpErrorKind::Connect.as_str() =>
        {
            ProviderBalanceQueryError::new(
                ProviderBalanceQueryErrorCode::ConnectError,
                "upstream connection failed",
            )
        }
        UpstreamResponseReadError::InvalidContentLength
        | UpstreamResponseReadError::Transport { .. } => ProviderBalanceQueryError::new(
            ProviderBalanceQueryErrorCode::InternalError,
            "balance response could not be read",
        ),
    }
}

fn map_expression_error(error: ProviderBalanceExpressionError) -> ProviderBalanceQueryError {
    match error {
        ProviderBalanceExpressionError::InvalidJson
        | ProviderBalanceExpressionError::JsonDepthLimitExceeded => ProviderBalanceQueryError::new(
            ProviderBalanceQueryErrorCode::InvalidJson,
            "balance response is not valid supported JSON",
        ),
        _ => ProviderBalanceQueryError::new(
            ProviderBalanceQueryErrorCode::ExpressionError,
            "balance expression could not be evaluated",
        ),
    }
}

async fn wait_for_cancellation(
    app_state: &AppState,
    lifecycle: &mut watch::Receiver<LifecycleSnapshot>,
) {
    tokio::select! {
        _ = wait_for_lifecycle_stop(lifecycle) => {}
        _ = wait_for_restart_required(app_state) => {}
    }
}

async fn wait_for_lifecycle_stop(lifecycle: &mut watch::Receiver<LifecycleSnapshot>) {
    loop {
        if lifecycle.borrow().phase != ShutdownPhase::Running {
            return;
        }
        if lifecycle.changed().await.is_err() {
            return;
        }
    }
}

async fn wait_for_restart_required(app_state: &AppState) {
    while !app_state.portable_config_runtime().restart_required() {
        sleep(Duration::from_millis(10)).await;
    }
}

const fn balance_body_limits() -> NonStreamResponseConfig {
    NonStreamResponseConfig {
        raw_body_limit_bytes: PROVIDER_BALANCE_BODY_LIMIT_BYTES,
        decoded_body_limit_bytes: PROVIDER_BALANCE_BODY_LIMIT_BYTES,
    }
}

fn unix_millis() -> i64 {
    Utc::now().timestamp_millis().max(0)
}

fn duration_millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}
