//! One native request transaction. Historical terminal DTOs are not inputs.
mod references;
mod rows;
mod store;
mod write;

pub use store::TerminalWriteControlV23;
#[cfg(any(test, feature = "test-support"))]
pub use store::{TerminalWriteBarrierV23, TerminalWriteFaultV23};

use crate::{error::PersistenceError, sensitive_content::PreparedSensitiveContentSummaryV1};
use cyder_domain::{
    cost::rating::v22::{
        FrozenRequestPricingV22, PricingV22Error, RatedRequestV22, verify_terminal_pricing_v23,
    },
    credit::v2::CreditWalletV2,
    request_evidence::v23::TerminalRecordV23,
    usage::v22::NormalizedRequestUsageV22,
};

#[derive(Debug, thiserror::Error)]
pub enum TerminalStoreV23Error {
    #[error(transparent)]
    Evidence(#[from] cyder_domain::request_evidence::v23::EvidenceV23Error),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    Database(#[from] diesel::result::Error),
    #[error(transparent)]
    Pricing(#[from] PricingV22Error),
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

impl From<cyder_domain::request_evidence::v22::EvidenceV22Error> for TerminalStoreV23Error {
    fn from(error: cyder_domain::request_evidence::v22::EvidenceV22Error) -> Self {
        Self::Evidence(error.into())
    }
}

/// The canonical rows and transient calculator inputs remain immutable between
/// ingress and the first transaction. No terminal digest is stored or compared.
#[derive(Clone, Debug)]
pub struct TerminalRequestInputV23 {
    pub(super) terminal: TerminalRecordV23,
    pub(super) usage: NormalizedRequestUsageV22,
    pub(super) pricing: Option<Box<FrozenRequestPricingV22>>,
    pub(super) sensitive: Option<PreparedSensitiveContentSummaryV1>,
}
impl TerminalRequestInputV23 {
    pub fn new(
        terminal: TerminalRecordV23,
        usage: NormalizedRequestUsageV22,
        pricing: Option<Box<FrozenRequestPricingV22>>,
        sensitive: Option<PreparedSensitiveContentSummaryV1>,
    ) -> Self {
        // Financial/reference verification belongs after retry identity lookup.
        // A retry returns the committed request rather than comparing its body.
        Self {
            terminal,
            usage,
            pricing,
            sensitive,
        }
    }
    pub fn terminal(&self) -> &TerminalRecordV23 {
        &self.terminal
    }
    pub fn pricing(&self) -> Option<&FrozenRequestPricingV22> {
        self.pricing.as_deref()
    }
    pub fn usage(&self) -> &NormalizedRequestUsageV22 {
        &self.usage
    }
    /// Negative ledger delta; absent for zero or no debit.
    pub fn cost_debit_picos(&self) -> Option<i64> {
        let amount = self.terminal.input().data.wallet_amount_picos.get();
        (amount > 0).then(|| -amount)
    }
    pub fn unknown_exposure(&self) -> bool {
        use cyder_domain::request_evidence::v22::WalletSettlementStatusV22::*;
        matches!(
            self.terminal.input().data.wallet_settlement_status,
            PartiallySettled | Unsettled
        )
    }
    pub fn canonical_size_bytes(&self) -> usize {
        self.terminal.canonical_size_bytes()
    }
    /// Counts retained payload allocations, including calculator state absent
    /// from the two persisted JSON bodies. No serialization is needed to reserve.
    pub fn buffered_size_bytes(&self) -> Result<usize, TerminalStoreV23Error> {
        let mut size = std::mem::size_of::<Self>();
        let mut add = |bytes: usize| -> Result<(), TerminalStoreV23Error> {
            size = size
                .checked_add(bytes)
                .ok_or(TerminalStoreV23Error::InvalidInput)?;
            Ok(())
        };
        add(self.terminal.owned_size_bytes()?)?;
        add(self.usage.owned_size_bytes()?)?;
        if let Some(context) = &self.pricing {
            add(context.owned_size_bytes()?)?;
        }
        if let Some(summary) = &self.sensitive {
            add(summary.payload.capacity())?;
            add(summary.digest.capacity())?;
        }
        Ok(size.max(self.canonical_size_bytes()))
    }
    pub fn verify_first_write(&self) -> Result<RatedRequestV22, TerminalStoreV23Error> {
        Ok(verify_terminal_pricing_v23(
            &self.terminal,
            self.usage.clone(),
            self.pricing.as_deref(),
        )?)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalCommitV23 {
    pub record_id: i64,
    pub request_id: String,
    /// The original terminal preparation time, not a database commit timestamp.
    pub persisted_at: i64,
    /// From the committed transaction, never a follow-up retiring User join.
    pub wallet: Option<CreditWalletV2>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalPersistOutcomeV23 {
    Inserted(TerminalCommitV23),
    Existing(TerminalCommitV23),
}

pub struct TerminalStoreV23;
