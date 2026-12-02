use super::*;
use crate::service::self_account::statistics::chunks::{
    self, ModelsInput, ReadInput, ResolveInput,
};

async fn read<T, F>(state: &AppState, work: F) -> Response
where
    T: serde::Serialize + Send + 'static,
    F: std::future::Future<Output = Result<T, SelfAccountError>> + Send + 'static,
{
    match state
        .metrics()
        .read_statistics(move || async move {
            let value = work.await.map_err(|error| error.to_string())?;
            serde_json::to_value(value).map_err(|error| error.to_string())
        })
        .await
    {
        Ok(value) => no_store(HttpResult::new((*value).clone()).into_response()),
        Err(error) => query_error(error),
    }
}

pub(in crate::controller::me) async fn resolve(
    State(state): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    request: Result<Json<ResolveInput>, JsonRejection>,
) -> Response {
    if let Err(error) = self_subject(&state, &headers).await {
        return error;
    }
    if uri.query().is_some() {
        return invalid_request();
    }
    let request = match body(request) {
        Ok(value) => value,
        Err(error) => return error,
    };
    let (timezone, now) = match parameters(&state) {
        Ok(value) => value,
        Err(error) => return error,
    };
    match chunks::resolve(request, timezone, now) {
        Ok(value) => no_store(HttpResult::new(value).into_response()),
        Err(error) => self_account_error(error),
    }
}

pub(in crate::controller::me) async fn today(
    State(state): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    if uri.query().is_some() {
        return invalid_request();
    }
    let (timezone, now) = match parameters(&state) {
        Ok(value) => value,
        Err(error) => return error,
    };
    let service = state.self_account();
    read(&state, async move {
        service.statistics_today(&subject, timezone, now).await
    })
    .await
}

pub(in crate::controller::me) async fn lifetime(
    State(state): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    if uri.query().is_some() {
        return invalid_request();
    }
    let (timezone, now) = match parameters(&state) {
        Ok(value) => value,
        Err(error) => return error,
    };
    let service = state.self_account();
    read(&state, async move {
        service.statistics_lifetime(&subject, timezone, now).await
    })
    .await
}

pub(in crate::controller::me) async fn current(
    State(state): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    request: Result<Json<ReadInput>, JsonRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    if uri.query().is_some() {
        return invalid_request();
    }
    let request = match body(request) {
        Ok(value) => value,
        Err(error) => return error,
    };
    let (timezone, now) = match parameters(&state) {
        Ok(value) => value,
        Err(error) => return error,
    };
    let plan = match request.plan(&subject, timezone, now) {
        Ok(value) => value,
        Err(error) => return self_account_error(error),
    };
    let service = state.self_account();
    read(
        &state,
        async move { service.statistics_current(plan).await },
    )
    .await
}

pub(in crate::controller::me) async fn previous(
    State(state): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    request: Result<Json<ReadInput>, JsonRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    if uri.query().is_some() {
        return invalid_request();
    }
    let request = match body(request) {
        Ok(value) => value,
        Err(error) => return error,
    };
    let (timezone, now) = match parameters(&state) {
        Ok(value) => value,
        Err(error) => return error,
    };
    let plan = match request.plan(&subject, timezone, now) {
        Ok(value) => value,
        Err(error) => return self_account_error(error),
    };
    if let Err(error) = plan.previous_query() {
        return self_account_error(error);
    }
    let service = state.self_account();
    read(
        &state,
        async move { service.statistics_previous(plan).await },
    )
    .await
}

pub(in crate::controller::me) async fn models(
    State(state): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    request: Result<Json<ModelsInput>, JsonRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    if uri.query().is_some() {
        return invalid_request();
    }
    let request = match body(request) {
        Ok(value) => value,
        Err(error) => return error,
    };
    let (timezone, now) = match parameters(&state) {
        Ok(value) => value,
        Err(error) => return error,
    };
    let (plan, query) = match request.plan(&subject, timezone, now) {
        Ok(value) => value,
        Err(error) => return self_account_error(error),
    };
    let service = state.self_account();
    read(&state, async move {
        service.statistics_models(plan, query).await
    })
    .await
}
