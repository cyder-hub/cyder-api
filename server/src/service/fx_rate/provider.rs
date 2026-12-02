use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum FxProviderError {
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

impl FxProviderError {}
