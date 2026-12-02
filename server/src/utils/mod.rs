use axum::{
    Json,
    body::Bytes,
    response::{IntoResponse, Response},
};
use serde::Serialize;

pub mod auth;
pub mod sse;

#[derive(Debug, Serialize)]
pub struct HttpResult<T> {
    pub code: usize,
    pub data: T,
}

impl<T> HttpResult<T> {
    pub fn new(data: T) -> HttpResult<T> {
        HttpResult { code: 0, data }
    }
}

impl<T> IntoResponse for HttpResult<T>
where
    T: Serialize,
{
    fn into_response(self) -> Response {
        let _performance = cyder_database::runtime::observation::DatabaseObservationScope::phase(
            cyder_database::runtime::observation::DatabaseObservationPhase::Serialize,
        );
        Json(self).into_response()
    }
}

pub fn split_chunks(input: Bytes) -> (Vec<Bytes>, Bytes) {
    let mut lines = Vec::new();
    let mut start = 0;

    while let Some(pos) = input[start..].iter().position(|&b| b == b'\n') {
        let end = start + pos;
        lines.push(input.slice(start..end));
        start = end + 1; // Move past the newline character
    }

    let remainder = if start < input.len() {
        input.slice(start..)
    } else {
        Bytes::new()
    };

    (lines, remainder)
}
