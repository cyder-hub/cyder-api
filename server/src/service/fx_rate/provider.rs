use std::sync::Arc;

use async_trait::async_trait;
use chrono::NaiveDate;
use reqwest::Client;
use thiserror::Error;

use {
    cyder_domain::enums::{FxObservationKind, FxRateProvider},
    cyder_domain::fx::FxObservationCandidate,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FxProviderObservation {
    candidate: FxObservationCandidate,
    published_at: i64,
    effective_at: i64,
    raw_sha256: [u8; 32],
}

impl FxProviderObservation {
    pub(super) fn try_new(
        candidate: FxObservationCandidate,
        published_at: i64,
        effective_at: i64,
        raw_sha256: [u8; 32],
    ) -> Result<Self, FxProviderError> {
        if candidate.kind() != FxObservationKind::Automatic
            || published_at < 0
            || published_at > candidate.observed_at_ms()
            || effective_at < 0
        {
            return Err(FxProviderError::InvalidObservation);
        }
        Ok(Self {
            candidate,
            published_at,
            effective_at,
            raw_sha256,
        })
    }

    pub(crate) fn into_parts(self) -> (FxObservationCandidate, i64, i64, [u8; 32]) {
        (
            self.candidate,
            self.published_at,
            self.effective_at,
            self.raw_sha256,
        )
    }

    #[cfg(test)]
    pub(crate) fn candidate(&self) -> &FxObservationCandidate {
        &self.candidate
    }
}

#[async_trait]
pub(crate) trait FxRateProviderAdapter: Send + Sync {
    fn provider(&self) -> FxRateProvider;

    async fn fetch(
        &self,
        client: Arc<Client>,
        fetched_at: i64,
        server_local_date: NaiveDate,
    ) -> Result<FxProviderObservation, FxProviderError>;
}

#[derive(Clone)]
pub(super) struct FxRateProviderRegistry {
    adapters: Vec<Arc<dyn FxRateProviderAdapter>>,
}

impl FxRateProviderRegistry {
    pub(super) fn try_new(
        adapters: Vec<Arc<dyn FxRateProviderAdapter>>,
    ) -> Result<Self, FxProviderError> {
        if adapters.is_empty() {
            return Err(FxProviderError::Registry);
        }
        for (index, adapter) in adapters.iter().enumerate() {
            if adapters[..index]
                .iter()
                .any(|existing| existing.provider() == adapter.provider())
            {
                return Err(FxProviderError::Registry);
            }
        }
        Ok(Self { adapters })
    }

    pub(super) fn get(
        &self,
        provider: FxRateProvider,
    ) -> Result<Arc<dyn FxRateProviderAdapter>, FxProviderError> {
        self.adapters
            .iter()
            .find(|adapter| adapter.provider() == provider)
            .map(Arc::clone)
            .ok_or(FxProviderError::ProviderUnavailable)
    }
}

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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use cyder_domain::{cost::rate_card::CurrencyCode, fx::FxRatio};

    struct Stub(FxRateProvider);

    #[async_trait]
    impl FxRateProviderAdapter for Stub {
        fn provider(&self) -> FxRateProvider {
            self.0
        }

        async fn fetch(
            &self,
            _client: Arc<Client>,
            _fetched_at: i64,
            _server_local_date: NaiveDate,
        ) -> Result<FxProviderObservation, FxProviderError> {
            Err(FxProviderError::Transport)
        }
    }

    #[test]
    fn registry_rejects_empty_and_duplicate_provider_entries() {
        assert!(matches!(
            FxRateProviderRegistry::try_new(Vec::new()),
            Err(FxProviderError::Registry)
        ));
        assert!(matches!(
            FxRateProviderRegistry::try_new(vec![
                Arc::new(Stub(FxRateProvider::Ecb)),
                Arc::new(Stub(FxRateProvider::Ecb)),
            ]),
            Err(FxProviderError::Registry)
        ));
        let registry =
            FxRateProviderRegistry::try_new(vec![Arc::new(Stub(FxRateProvider::Ecb))]).unwrap();
        assert_eq!(
            registry.get(FxRateProvider::Ecb).unwrap().provider(),
            FxRateProvider::Ecb
        );
    }

    #[test]
    fn provider_observation_rejects_noncanonical_adapter_output() {
        let date = NaiveDate::from_ymd_opt(2026, 8, 25).unwrap();
        let legs = [
            ("CNY", FxRatio::try_new(7, 1).unwrap()),
            ("USD", FxRatio::try_new(1, 1).unwrap()),
            ("JPY", FxRatio::try_new(150, 1).unwrap()),
            ("GBP", FxRatio::try_new(4, 5).unwrap()),
        ]
        .into_iter()
        .map(|(currency, ratio)| (CurrencyCode::parse(currency).unwrap(), ratio))
        .collect::<BTreeMap<_, _>>();
        let candidate = FxObservationCandidate::ecb(date, date, 100, &legs).unwrap();
        assert!(FxProviderObservation::try_new(candidate.clone(), 100, 100, [1; 32]).is_ok());
        assert!(matches!(
            FxProviderObservation::try_new(candidate, 101, 100, [1; 32]),
            Err(FxProviderError::InvalidObservation)
        ));
    }
}
