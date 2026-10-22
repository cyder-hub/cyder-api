use async_trait::async_trait;
use cyder_domain::credit::{
    AccountCurrency,
    v2::{CreditWalletV2, WalletAmountsV2},
};
use serde::Serialize;
use std::fmt;
use thiserror::Error;
pub const CREDIT_RUNTIME_NAMESPACE: &str = "credit_balance:v3";
pub const CREDIT_RUNTIME_TRUST_WINDOW_MS: i64 = 5 * 60 * 1000;
pub const CREDIT_RUNTIME_KEY_TTL_SECONDS: u64 = 10 * 60;
pub const CREDIT_RUNTIME_KEY_TTL_MS: i64 = 10 * 60 * 1000;
pub const CREDIT_RUNTIME_LEASE_TTL_MS: i64 = CREDIT_RUNTIME_KEY_TTL_MS;
pub const CREDIT_RUNTIME_MUTATION_TTL_MS: i64 = CREDIT_RUNTIME_KEY_TTL_MS;
pub const CREDIT_RUNTIME_PAGE_LIMIT: usize = 500;
pub type CreditRuntimeRevision = i64;
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditRuntimeFacts {
    pub user_id: i64,
    pub currency: AccountCurrency,
    pub revision: CreditRuntimeRevision,
    pub available_amount_picos: i64,
    pub consumed_amount_picos: i64,
    pub unknown_exposure_count: i64,
    pub updated_at: i64,
}
impl CreditRuntimeFacts {
    pub fn from_wallet(wallet: &CreditWalletV2) -> Self {
        Self {
            user_id: wallet.user_id(),
            currency: wallet.currency(),
            revision: wallet.revision(),
            available_amount_picos: wallet.amounts().available(),
            consumed_amount_picos: wallet.amounts().consumed(),
            unknown_exposure_count: wallet.amounts().unknown_exposure_count(),
            updated_at: wallet.updated_at(),
        }
    }
    /// Historical test snapshots retain User ownership and wallet revision.
    #[cfg(test)]
    pub fn from_user_account(
        account: &cyder_database::user::UserAccountSnapshot,
    ) -> Result<Self, CreditRuntimeStoreError> {
        let facts = Self {
            user_id: account.user.id(),
            currency: account.currency,
            revision: account.balance_revision,
            available_amount_picos: account.available_amount_picos,
            consumed_amount_picos: account.consumed_amount_picos,
            unknown_exposure_count: account.unknown_exposure_count,
            updated_at: account.balance_updated_at,
        };
        facts.validate()?;
        Ok(facts)
    }
    pub fn validate(&self) -> Result<(), CreditRuntimeStoreError> {
        let amounts = WalletAmountsV2::try_new(
            self.available_amount_picos,
            self.consumed_amount_picos,
            self.unknown_exposure_count,
        )
        .map_err(|e| CreditRuntimeStoreError::Integrity(e.to_string()))?;
        CreditWalletV2::try_new(
            self.user_id,
            self.currency,
            amounts,
            self.revision,
            self.updated_at,
        )
        .map_err(|e| CreditRuntimeStoreError::Integrity(e.to_string()))?;
        Ok(())
    }
}
pub(crate) fn runtime_time(now: i64) -> Result<(), CreditRuntimeStoreError> {
    // Lua lease scores and wall-clock arithmetic must stay exactly representable.
    if !(0..=9_007_199_254_740_991 - CREDIT_RUNTIME_KEY_TTL_MS).contains(&now) {
        return Err(CreditRuntimeStoreError::Integrity(
            "invalid runtime clock".into(),
        ));
    }
    Ok(())
}
pub(crate) fn query_bounds(
    after: Option<i64>,
    limit: usize,
) -> Result<(), CreditRuntimeStoreError> {
    if after.is_some_and(|id| id < 0) || !(1..=CREDIT_RUNTIME_PAGE_LIMIT).contains(&limit) {
        return Err(CreditRuntimeStoreError::Integrity(
            "invalid runtime page".into(),
        ));
    }
    Ok(())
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
        user_id: i64,
        lease_id: &str,
        now_ms: i64,
    ) -> Result<CreditRuntimeAdmissionOutcome, CreditRuntimeStoreError>;

    async fn release(
        &self,
        user_id: i64,
        lease_id: &str,
        now_ms: i64,
    ) -> Result<(), CreditRuntimeStoreError>;

    async fn begin_mutation(
        &self,
        user_id: i64,
        mutation_id: &str,
        now_ms: i64,
    ) -> Result<CreditRuntimeMutationOutcome, CreditRuntimeStoreError>;

    async fn end_mutation(
        &self,
        user_id: i64,
        mutation_id: &str,
    ) -> Result<(), CreditRuntimeStoreError>;

    async fn snapshot(
        &self,
        user_id: i64,
        now_ms: i64,
    ) -> Result<Option<CreditRuntimeSnapshot>, CreditRuntimeStoreError>;

    async fn list(
        &self,
        after_user_id: Option<i64>,
        limit: usize,
        now_ms: i64,
    ) -> Result<Vec<CreditRuntimeSnapshot>, CreditRuntimeStoreError>;
}

pub(crate) fn currency_name(currency: AccountCurrency) -> &'static str {
    currency.as_str()
}

pub(crate) fn parse_field<T>(
    fields: &std::collections::HashMap<String, String>,
    name: &'static str,
) -> Result<T, CreditRuntimeStoreError>
where
    T: std::str::FromStr + fmt::Display,
    T::Err: fmt::Display,
{
    let raw = fields
        .get(name)
        .ok_or_else(|| CreditRuntimeStoreError::Integrity(format!("missing Redis field {name}")))?;
    let value = raw.parse::<T>().map_err(|error| {
        CreditRuntimeStoreError::Integrity(format!("invalid Redis field {name}: {error}"))
    })?;
    if value.to_string() != *raw {
        return Err(CreditRuntimeStoreError::Integrity(format!(
            "noncanonical Redis field {name}"
        )));
    }
    Ok(value)
}
