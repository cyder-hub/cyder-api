use super::*;
use crate::controller::web_auth::self_account_error;
use axum::extract::{Query, rejection::QueryRejection};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CreditQuery {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TransactionsQuery {
    cursor: Option<String>,
    limit: Option<i64>,
}

pub(super) async fn summary(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<CreditQuery>, QueryRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    if query.is_err() {
        return invalid_request();
    }
    let service = state.self_account().clone();
    match state
        .metrics()
        .read_personal(move || async move { service.credit_summary(&subject).await })
        .await
    {
        Ok(value) => no_store(HttpResult::new(value).into_response()),
        Err(error) => self_account_error(error),
    }
}

pub(super) async fn transactions(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<TransactionsQuery>, QueryRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    let query = match query {
        Ok(Query(value)) => value,
        Err(_) => return invalid_request(),
    };
    let service = state.self_account().clone();
    match state
        .metrics()
        .read_personal(move || async move {
            service
                .credit_transactions(&subject, query.cursor.as_deref(), query.limit.unwrap_or(50))
                .await
        })
        .await
    {
        Ok(value) => no_store(HttpResult::new(value).into_response()),
        Err(error) => self_account_error(error),
    }
}

pub(super) async fn cycles(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<TransactionsQuery>, QueryRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(v) => v,
        Err(e) => return e,
    };
    let query = match query {
        Ok(Query(v)) => v,
        Err(_) => return invalid_request(),
    };
    let service = state.self_account().clone();
    match state
        .metrics()
        .read_personal(move || async move {
            service
                .credit_cycles(&subject, query.cursor.as_deref(), query.limit.unwrap_or(50))
                .await
        })
        .await
    {
        Ok(v) => no_store(HttpResult::new(v).into_response()),
        Err(e) => self_account_error(e),
    }
}

pub(super) async fn changes(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<TransactionsQuery>, QueryRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    let query = match query {
        Ok(Query(value)) => value,
        Err(_) => return invalid_request(),
    };
    let service = state.self_account().clone();
    match state
        .metrics()
        .read_personal(move || async move {
            service
                .credit_changes(&subject, query.cursor.as_deref(), query.limit.unwrap_or(50))
                .await
        })
        .await
    {
        Ok(value) => no_store(HttpResult::new(value).into_response()),
        Err(error) => self_account_error(error),
    }
}
