use std::fmt;

use async_trait::async_trait;
use serde::Serialize;
use thiserror::Error;

use cyder_database::user::UserAccountSnapshot;
use {
    cyder_database::credit_account::CreditAccountSnapshot, cyder_domain::credit::AccountCurrency,
    cyder_domain::enums::CreditAccountStatus,
};

pub const CREDIT_RUNTIME_NAMESPACE: &str = "credit_balance:v2";
pub const CREDIT_RUNTIME_TRUST_WINDOW_MS: i64 = 5 * 60 * 1_000;
pub const CREDIT_RUNTIME_KEY_TTL_SECONDS: u64 = 10 * 60;
pub const CREDIT_RUNTIME_KEY_TTL_MS: i64 = 10 * 60 * 1_000;
pub const CREDIT_RUNTIME_LEASE_TTL_MS: i64 = CREDIT_RUNTIME_KEY_TTL_MS;
pub const CREDIT_RUNTIME_MUTATION_TTL_MS: i64 = CREDIT_RUNTIME_KEY_TTL_MS;

/// Projection changes are the primary ordering dimension. Account revision is
/// the tie-breaker for lifecycle-only changes such as currency and close.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct CreditRuntimeRevision {
    pub projection: i64,
    pub account: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditRuntimeFacts {
    pub account_id: i64,
    pub user_id: i64,
    pub currency: AccountCurrency,
    pub status: CreditAccountStatus,
    pub revision: CreditRuntimeRevision,
    pub available_amount_picos: i64,
    pub consumed_amount_picos: i64,
    pub unknown_exposure_count: u64,
    pub updated_at: i64,
}

impl CreditRuntimeFacts {
    pub fn from_account(account: &CreditAccountSnapshot) -> Self {
        Self {
            account_id: account.id,
            user_id: account.api_key_id,
            currency: account.currency,
            status: account.status,
            revision: CreditRuntimeRevision {
                projection: account.projection.revision,
                account: account.revision,
            },
            available_amount_picos: account.projection.available_amount_picos,
            consumed_amount_picos: account.projection.consumed_amount_picos,
            unknown_exposure_count: account.projection.unknown_exposure_count,
            updated_at: account.updated_at.max(account.projection.updated_at),
        }
    }

    pub fn from_user_account(
        account: &UserAccountSnapshot,
    ) -> Result<Self, CreditRuntimeStoreError> {
        let unknown_exposure_count =
            u64::try_from(account.unknown_exposure_count).map_err(|_| {
                CreditRuntimeStoreError::Integrity("negative User wallet unknown exposure".into())
            })?;
        let facts = Self {
            account_id: account.account_id,
            user_id: account.user.id(),
            currency: account.currency,
            status: account.account_status,
            revision: CreditRuntimeRevision {
                projection: account.balance_revision,
                account: account.account_revision,
            },
            available_amount_picos: account.available_amount_picos,
            consumed_amount_picos: account.consumed_amount_picos,
            unknown_exposure_count,
            updated_at: account.account_updated_at.max(account.balance_updated_at),
        };
        facts.validate()?;
        Ok(facts)
    }

    pub fn validate(&self) -> Result<(), CreditRuntimeStoreError> {
        if self.account_id <= 0
            || self.user_id <= 0
            || self.revision.projection < 0
            || self.revision.account < 0
            || self.consumed_amount_picos < 0
            || self.updated_at < 0
        {
            return Err(CreditRuntimeStoreError::Integrity(
                "invalid credit runtime facts".to_string(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditRuntimeSnapshot {
    #[serde(flatten)]
    pub facts: CreditRuntimeFacts,
    pub verified_at: i64,
    pub in_flight_count: u32,
}

impl CreditRuntimeSnapshot {
    pub fn trusted_at(&self, now_ms: i64) -> bool {
        now_ms >= self.verified_at && now_ms - self.verified_at <= CREDIT_RUNTIME_TRUST_WINDOW_MS
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditRuntimeReplaceOutcome {
    Inserted,
    Replaced,
    Refreshed,
    StaleIgnored,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CreditRuntimeAdmissionOutcome {
    Admitted(CreditRuntimeSnapshot),
    Missing,
    Untrusted(CreditRuntimeSnapshot),
    Exhausted(CreditRuntimeSnapshot),
    Closed(CreditRuntimeSnapshot),
    MutationBlocked(CreditRuntimeSnapshot),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CreditRuntimeMutationOutcome {
    Acquired(CreditRuntimeSnapshot),
    Missing,
    Untrusted(CreditRuntimeSnapshot),
    InFlight(CreditRuntimeSnapshot),
    Busy(CreditRuntimeSnapshot),
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CreditRuntimeStoreError {
    #[error("credit runtime backend unavailable: {0}")]
    Unavailable(String),
    #[error("credit runtime integrity violation: {0}")]
    Integrity(String),
}

#[async_trait]
pub trait CreditRuntimeStore: Send + Sync {
    fn backend_name(&self) -> &'static str;

    async fn replace_if_newer(
        &self,
        facts: CreditRuntimeFacts,
        verified_at: i64,
    ) -> Result<CreditRuntimeReplaceOutcome, CreditRuntimeStoreError>;

    async fn admit(
        &self,
        account_id: i64,
        lease_id: &str,
        now_ms: i64,
    ) -> Result<CreditRuntimeAdmissionOutcome, CreditRuntimeStoreError>;

    async fn release(
        &self,
        account_id: i64,
        lease_id: &str,
        now_ms: i64,
    ) -> Result<(), CreditRuntimeStoreError>;

    async fn begin_mutation(
        &self,
        account_id: i64,
        mutation_id: &str,
        now_ms: i64,
    ) -> Result<CreditRuntimeMutationOutcome, CreditRuntimeStoreError>;

    async fn end_mutation(
        &self,
        account_id: i64,
        mutation_id: &str,
    ) -> Result<(), CreditRuntimeStoreError>;

    async fn snapshot(
        &self,
        account_id: i64,
        now_ms: i64,
    ) -> Result<Option<CreditRuntimeSnapshot>, CreditRuntimeStoreError>;

    async fn list(
        &self,
        after_account_id: Option<i64>,
        limit: usize,
        now_ms: i64,
    ) -> Result<Vec<CreditRuntimeSnapshot>, CreditRuntimeStoreError>;
}

pub(crate) fn currency_name(currency: AccountCurrency) -> &'static str {
    currency.as_str()
}

pub(crate) fn status_name(status: CreditAccountStatus) -> &'static str {
    match status {
        CreditAccountStatus::Open => "OPEN",
        CreditAccountStatus::Closed => "CLOSED",
    }
}

pub(crate) fn parse_status(value: &str) -> Result<CreditAccountStatus, CreditRuntimeStoreError> {
    match value {
        "OPEN" => Ok(CreditAccountStatus::Open),
        "CLOSED" => Ok(CreditAccountStatus::Closed),
        _ => Err(CreditRuntimeStoreError::Integrity(format!(
            "unknown credit account status {value}"
        ))),
    }
}

pub(crate) fn parse_field<T>(
    fields: &std::collections::HashMap<String, String>,
    name: &'static str,
) -> Result<T, CreditRuntimeStoreError>
where
    T: std::str::FromStr,
    T::Err: fmt::Display,
{
    fields
        .get(name)
        .ok_or_else(|| CreditRuntimeStoreError::Integrity(format!("missing Redis field {name}")))?
        .parse::<T>()
        .map_err(|error| {
            CreditRuntimeStoreError::Integrity(format!("invalid Redis field {name}: {error}"))
        })
}
