//! One native request transaction. Historical terminal DTOs are not inputs.
mod references;
mod rows;
mod store;
mod write;

pub use store::TerminalWriteControl;
#[cfg(any(test, feature = "test-support"))]
pub use store::{TerminalWriteBarrier, TerminalWriteFault};

use crate::{error::PersistenceError, sensitive_content::PreparedSensitiveContentSummary};
use cyder_domain::{
    cost::rating::request::{FrozenRequestPricing, RatedRequest, RequestPricingError},
    credit::wallet::CreditWallet,
    request_evidence::facts::{EvidenceError, TerminalRecord},
};

#[derive(Debug, thiserror::Error)]
pub enum TerminalStoreError {
    #[error(transparent)]
    Evidence(#[from] EvidenceError),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    Database(#[from] diesel::result::Error),
    #[error(transparent)]
    Pricing(#[from] RequestPricingError),
    #[error(transparent)]
    Wallet(#[from] cyder_domain::credit::wallet::CreditError),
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

/// The canonical rows and transient calculator inputs remain immutable between
/// ingress and the first transaction. No terminal digest is stored or compared.
#[derive(Clone, Debug)]
pub struct TerminalRequestInput {
    pub(super) terminal: TerminalRecord,
    pub(super) rated: RatedRequest,
    pub(super) pricing: Option<Box<FrozenRequestPricing>>,
    pub(super) sensitive: Option<PreparedSensitiveContentSummary>,
}
impl TerminalRequestInput {
    pub fn new(
        terminal: TerminalRecord,
        rated: RatedRequest,
        pricing: Option<Box<FrozenRequestPricing>>,
        sensitive: Option<PreparedSensitiveContentSummary>,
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
    pub fn terminal(&self) -> &TerminalRecord {
        &self.terminal
    }
    pub fn pricing(&self) -> Option<&FrozenRequestPricing> {
        self.pricing.as_deref()
    }
    pub fn rated(&self) -> &RatedRequest {
        &self.rated
    }
    pub fn wallet_status(&self) -> cyder_domain::request_evidence::facts::WalletSettlementStatus {
        self.rated.wallet_status()
    }
    /// Negative ledger delta; absent for zero or no debit.
    pub fn cost_debit_picos(&self) -> Option<i64> {
        self.terminal.cost_debit_picos()
    }
    pub fn unknown_exposure(&self) -> bool {
        use cyder_domain::request_evidence::facts::WalletSettlementStatus::*;
        matches!(self.wallet_status(), PartiallySettled | Unsettled)
    }
    pub fn canonical_size_bytes(&self) -> usize {
        self.terminal.canonical_size_bytes()
    }
    /// Counts retained payload allocations, including calculator state absent
    /// from the two persisted JSON bodies. No serialization is needed to reserve.
    pub fn buffered_size_bytes(&self) -> Result<usize, TerminalStoreError> {
        let mut size = std::mem::size_of::<Self>();
        let mut add = |bytes: usize| -> Result<(), TerminalStoreError> {
            size = size
                .checked_add(bytes)
                .ok_or(TerminalStoreError::InvalidInput)?;
            Ok(())
        };
        add(self.terminal.owned_size_bytes()?)?;
        add(self.rated.owned_size_bytes()?)?;
        if let Some(context) = &self.pricing {
            add(context.owned_size_bytes()?)?;
        }
        if let Some(summary) = &self.sensitive {
            add(summary.payload.capacity())?;
        }
        Ok(size.max(self.canonical_size_bytes()))
    }
    pub fn verify_first_write(&self) -> Result<(), TerminalStoreError> {
        self.rated.verify_terminal(&self.terminal)?;
        let terminal = self.terminal.input();
        if terminal.record.upstream_request_sent_after_ms.is_some() != self.pricing.is_some() {
            return Err(TerminalStoreError::InvalidInput);
        }
        if let Some(context) = self.pricing() {
            use cyder_domain::{
                cost::rating::{DiagnosticCostParticipation, FrozenOwnerPricing},
                request_evidence::facts::*,
            };
            let matches = |owner: &FrozenOwnerPricing,
                           model,
                           billing: &ToolBilling,
                           money: OwnerMoney,
                           pricing_status: PricingStatus,
                           cost_status: PricingStatus| {
                let o = owner.draft();
                let statuses_match = match owner.diagnostic_participation() {
                    None => true,
                    Some(
                        DiagnosticCostParticipation::CostDisabled
                        | DiagnosticCostParticipation::MissingBinding
                        | DiagnosticCostParticipation::NoEffectiveRateCard,
                    ) => {
                        pricing_status == PricingStatus::NotBillable
                            && cost_status == PricingStatus::NotBillable
                    }
                    Some(DiagnosticCostParticipation::Calculate) => {
                        pricing_status != PricingStatus::NotBillable
                            && cost_status == pricing_status
                    }
                    Some(DiagnosticCostParticipation::PriceUnavailable(_)) => {
                        pricing_status == PricingStatus::RatingFailed
                            && cost_status == PricingStatus::RatingFailed
                    }
                };
                model == Some(o.model_version_id)
                    && billing.billing_profile_version_id == Some(o.billing_profile_version_id)
                    && billing.rate_card_version_id == o.card.as_ref().map(|c| c.version_id())
                    && billing.schedule.as_ref() == o.card.as_ref().and_then(|c| c.schedule())
                    && billing.pricing_adjustment_id == o.adjustment.as_ref().map(|a| a.id())
                    && billing.adjustment_factor_permille
                        == o.adjustment.as_ref().map(|a| a.factor_permille())
                    && money
                        .accounting_flags
                        .contains(AccountingFlags::COST_INCLUDED)
                        == owner.includes_cost()
                    && money
                        .accounting_flags
                        .contains(AccountingFlags::WALLET_REQUIRED)
                        == owner.requires_wallet()
                    && (owner.diagnostic_participation().is_none()
                        || money.pricing_currency == o.card.as_ref().map(|c| c.currency()))
                    && statuses_match
            };
            let refs = &self.rated.primary.billing;
            let diagnostic = matches!(
                terminal.record.owner()?,
                RequestFactOwner::DiagnosticActor { .. }
            );
            if context.is_diagnostic() != diagnostic
                || self.rated.pricing_at != Some(context.pricing_at())
                || terminal.data.wallet_currency_code != context.wallet_currency()
                || !matches(
                    context.primary(),
                    terminal.record.model_version_id,
                    refs,
                    terminal.data.money(),
                    terminal.data.primary_pricing_status,
                    terminal.data.primary_cost_status,
                )
                || terminal.tools.iter().any(|t| {
                    !context.tools().any(|o| {
                        matches(
                            o,
                            t.model_version_id,
                            &t.billing_json,
                            t.money(context.wallet_currency()),
                            t.pricing_status,
                            t.cost_status,
                        )
                    })
                })
            {
                return Err(TerminalStoreError::InvalidInput);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalCommit {
    pub record_id: i64,
    pub request_id: String,
    /// The original terminal preparation time, not a database commit timestamp.
    pub persisted_at: i64,
    /// From the committed transaction, never a follow-up retiring User join.
    pub wallet: Option<CreditWallet>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalPersistOutcome {
    Inserted(TerminalCommit),
    Existing(TerminalCommit),
}

pub struct TerminalStore;
