//! Bounded, request-scoped Provider balance queries.

mod allowance;
mod query;

use std::{sync::Arc, time::Duration};

use tokio::sync::Semaphore;

pub(crate) use query::{ProviderBalanceBatchResult, ProviderBalanceServiceError};

#[cfg(test)]
use cyder_domain::provider::balance::{
    AllowanceErrorCode as ProviderBalanceQueryErrorCode,
    AllowanceItemResult as ProviderBalanceItemResult,
    AllowanceStatus as ProviderBalanceQueryStatus,
};

pub(crate) const PROVIDER_BALANCE_MAX_CONCURRENCY: usize = 16;
pub(crate) const PROVIDER_BALANCE_KEY_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const PROVIDER_BALANCE_BODY_LIMIT_BYTES: usize = 64 * 1024;

pub(crate) struct ProviderBalanceService {
    semaphore: Arc<Semaphore>,
    key_timeout: Duration,
    transport: Arc<dyn BalanceHttpTransport>,
}

impl ProviderBalanceService {
    pub(crate) fn new() -> Self {
        Self {
            semaphore: Arc::new(Semaphore::new(PROVIDER_BALANCE_MAX_CONCURRENCY)),
            key_timeout: PROVIDER_BALANCE_KEY_TIMEOUT,
            transport: Arc::new(FixedBalanceHttpTransport),
        }
    }

    #[cfg(test)]
    fn with_limits(max_concurrency: usize, key_timeout: Duration) -> Self {
        assert!(max_concurrency > 0);
        assert!(!key_timeout.is_zero());
        Self {
            semaphore: Arc::new(Semaphore::new(max_concurrency)),
            key_timeout,
            transport: Arc::new(FixedBalanceHttpTransport),
        }
    }

    #[cfg(test)]
    fn available_permits(&self) -> usize {
        self.semaphore.available_permits()
    }
}

#[cfg(test)]
pub(crate) mod tests;

#[async_trait::async_trait]
trait BalanceHttpTransport: Send + Sync {
    async fn send(
        &self,
        client: &reqwest::Client,
        url: reqwest::Url,
        headers: reqwest::header::HeaderMap,
    ) -> Result<reqwest::Response, reqwest::Error>;
}

struct FixedBalanceHttpTransport;

#[async_trait::async_trait]
impl BalanceHttpTransport for FixedBalanceHttpTransport {
    async fn send(
        &self,
        client: &reqwest::Client,
        url: reqwest::Url,
        headers: reqwest::header::HeaderMap,
    ) -> Result<reqwest::Response, reqwest::Error> {
        client.get(url).headers(headers).send().await
    }
}
