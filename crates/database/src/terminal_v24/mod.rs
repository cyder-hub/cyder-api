//! One native request transaction. Historical terminal DTOs are not inputs.
mod references;
mod rows;
mod store;
mod write;

pub use store::TerminalWriteControlV24;
#[cfg(any(test, feature = "test-support"))]
pub use store::{TerminalWriteBarrierV24, TerminalWriteFaultV24};

use crate::{error::PersistenceError, sensitive_content::PreparedSensitiveContentSummaryV1};
use cyder_domain::{
    cost::rating::v24::{FrozenRequestPricingV24, PricingV24Error, RatedRequestV24},
    credit::v2::CreditWalletV2,
    request_evidence::v24::TerminalRecordV24,
};

#[derive(Debug, thiserror::Error)]
pub enum TerminalStoreV24Error {
    #[error(transparent)]
    Evidence(#[from] cyder_domain::request_evidence::v24::EvidenceV24Error),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    Database(#[from] diesel::result::Error),
    #[error(transparent)]
    Pricing(#[from] PricingV24Error),
    #[error(transparent)]
    Wallet(#[from] cyder_domain::credit::v2::CreditErrorV2),
    #[error("native terminal identity or adjunct input is invalid")]
    InvalidInput,
    #[error("request primary key and UUID refer to different terminal identities")]
    IdempotencyConflict,
    #[error("native request ownership does not match its immutable references")]
    OwnerMismatch,
    #[error("native request has a missing or inconsistent historical reference: {0}")]
    HistoricalReference(&'static str),
    #[error("stored native request is incomplete or inconsistent")]
    InconsistentRecord,
    #[cfg(any(test, feature = "test-support"))]
    #[error("injected native terminal transaction failure")]
    InjectedFailure,
}

impl From<cyder_domain::request_evidence::v22::EvidenceV22Error> for TerminalStoreV24Error {
    fn from(error: cyder_domain::request_evidence::v22::EvidenceV22Error) -> Self {
        Self::Evidence(error.into())
    }
}

/// The canonical rows and transient calculator inputs remain immutable between
/// ingress and the first transaction. No terminal digest is stored or compared.
#[derive(Clone, Debug)]
pub struct TerminalRequestInputV24 {
    pub(super) terminal: TerminalRecordV24,
    pub(super) rated: RatedRequestV24,
    pub(super) pricing: Option<Box<FrozenRequestPricingV24>>,
    pub(super) sensitive: Option<PreparedSensitiveContentSummaryV1>,
}
impl TerminalRequestInputV24 {
    pub fn new(
        terminal: TerminalRecordV24,
        rated: RatedRequestV24,
        pricing: Option<Box<FrozenRequestPricingV24>>,
        sensitive: Option<PreparedSensitiveContentSummaryV1>,
    ) -> Self {
        // Financial/reference verification belongs after retry identity lookup.
        // A retry returns the committed request rather than comparing its body.
        Self {
            terminal,
            rated,
            pricing,
            sensitive,
        }
    }
    pub fn terminal(&self) -> &TerminalRecordV24 {
        &self.terminal
    }
    pub fn pricing(&self) -> Option<&FrozenRequestPricingV24> {
        self.pricing.as_deref()
    }
    pub fn rated(&self) -> &RatedRequestV24 {
        &self.rated
    }
    pub fn wallet_status(&self) -> cyder_domain::request_evidence::v22::WalletSettlementStatusV22 {
        self.rated.wallet_status()
    }
    /// Negative ledger delta; absent for zero or no debit.
    pub fn cost_debit_picos(&self) -> Option<i64> {
        self.terminal.cost_debit_picos()
    }
    pub fn unknown_exposure(&self) -> bool {
        use cyder_domain::request_evidence::v22::WalletSettlementStatusV22::*;
        matches!(self.wallet_status(), PartiallySettled | Unsettled)
    }
    pub fn canonical_size_bytes(&self) -> usize {
        self.terminal.canonical_size_bytes()
    }
    /// Counts retained payload allocations, including calculator state absent
    /// from the two persisted JSON bodies. No serialization is needed to reserve.
    pub fn buffered_size_bytes(&self) -> Result<usize, TerminalStoreV24Error> {
        let mut size = std::mem::size_of::<Self>();
        let mut add = |bytes: usize| -> Result<(), TerminalStoreV24Error> {
            size = size
                .checked_add(bytes)
                .ok_or(TerminalStoreV24Error::InvalidInput)?;
            Ok(())
        };
        add(self.terminal.owned_size_bytes()?)?;
        add(self.rated.owned_size_bytes()?)?;
        if let Some(context) = &self.pricing {
            add(context.owned_size_bytes()?)?;
        }
        if let Some(summary) = &self.sensitive {
            add(summary.payload.capacity())?;
            add(summary.digest.capacity())?;
        }
        Ok(size.max(self.canonical_size_bytes()))
    }
    pub fn verify_first_write(&self) -> Result<(), TerminalStoreV24Error> {
        self.rated.verify_terminal(&self.terminal)?;
        let terminal = self.terminal.input();
        if terminal.record.upstream_request_sent_after_ms.is_some() != self.pricing.is_some() {
            return Err(TerminalStoreV24Error::InvalidInput);
        }
        if let Some(context) = self.pricing() {
            use cyder_domain::{
                cost::rating::v24::FrozenOwnerPricingV22, request_evidence::v24::*,
            };
            let matches = |owner: &FrozenOwnerPricingV22,
                           model,
                           billing: &ToolBillingV24,
                           flags: AccountingFlagsV24| {
                let o = owner.draft();
                model == Some(o.model_version_id)
                    && billing.billing_profile_version_id == Some(o.billing_profile_version_id)
                    && billing.rate_card_version_id == o.card.as_ref().map(|c| c.version_id())
                    && billing.schedule.as_ref() == o.card.as_ref().and_then(|c| c.schedule())
                    && billing.pricing_adjustment_id == o.adjustment.as_ref().map(|a| a.id())
                    && billing.adjustment_factor_ppm
                        == o.adjustment.as_ref().map(|a| a.factor_ppm())
                    && flags.contains(AccountingFlagsV24::COST_INCLUDED) == o.mode.includes_cost()
                    && flags.contains(AccountingFlagsV24::WALLET_REQUIRED)
                        == o.mode.requires_wallet()
            };
            let refs = &self.rated.primary.billing;
            if self.rated.pricing_at != Some(context.pricing_at())
                || terminal.data.wallet_currency_code != context.wallet_currency()
                || !matches(
                    context.primary(),
                    terminal.record.model_version_id,
                    refs,
                    terminal.data.accounting_flags,
                )
                || terminal.tools.iter().any(|t| {
                    !context.tools().any(|o| {
                        matches(o, t.model_version_id, &t.billing_json, t.accounting_flags)
                    })
                })
            {
                return Err(TerminalStoreV24Error::InvalidInput);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalCommitV24 {
    pub record_id: i64,
    pub request_id: String,
    /// The original terminal preparation time, not a database commit timestamp.
    pub persisted_at: i64,
    /// From the committed transaction, never a follow-up retiring User join.
    pub wallet: Option<CreditWalletV2>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalPersistOutcomeV24 {
    Inserted(TerminalCommitV24),
    Existing(TerminalCommitV24),
}

pub struct TerminalStoreV24;
