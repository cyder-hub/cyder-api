use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum FxProviderError {
    #[error("FX provider registry is invalid")]
    Registry,
    #[error("FX provider adapter is unavailable")]
    ProviderUnavailable,
    #[error("FX provider request timed out")]
    Timeout,
    #[error("FX provider request transport failed")]
    Transport,
    #[error("FX provider returned an unsafe or excessive redirect")]
    Redirect,
    #[error("FX provider returned a non-success status")]
    HttpStatus,
    #[error("FX provider returned an unsupported content type")]
    ContentType,
    #[error("FX provider returned an unsupported content encoding")]
    ContentEncoding,
    #[error("FX provider response exceeded its byte limit")]
    BodyTooLarge,
    #[error("FX provider response body could not be read")]
    Body,
    #[error("FX provider CSV schema or row is invalid")]
    InvalidCsv,
    #[error("FX provider response exceeded its series or observation limit")]
    ResponseLimit,
    #[error("FX provider supplied an invalid rate")]
    InvalidRate,
    #[error("FX provider response lacks USD or CNY readiness legs")]
    MissingAccountTarget,
    #[error("FX provider observation could not be normalized")]
    InvalidObservation,
}

impl FxProviderError {
    pub const fn safe_code(self) -> &'static str {
        match self {
            Self::Registry => "PROVIDER_REGISTRY_INVALID",
            Self::ProviderUnavailable => "PROVIDER_UNAVAILABLE",
            Self::Timeout => "FETCH_TIMEOUT",
            Self::Transport => "FETCH_TRANSPORT",
            Self::Redirect => "FETCH_REDIRECT",
            Self::HttpStatus => "FETCH_HTTP_STATUS",
            Self::ContentType => "FETCH_CONTENT_TYPE",
            Self::ContentEncoding => "FETCH_CONTENT_ENCODING",
            Self::BodyTooLarge => "FETCH_BODY_TOO_LARGE",
            Self::Body => "FETCH_BODY",
            Self::InvalidCsv => "PARSE_CSV",
            Self::ResponseLimit => "PARSE_LIMIT",
            Self::InvalidRate => "PARSE_RATE",
            Self::MissingAccountTarget => "PARSE_TARGET_MISSING",
            Self::InvalidObservation => "NORMALIZE_OBSERVATION",
        }
    }
}
