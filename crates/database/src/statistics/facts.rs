//! Retained facts and pure per-request interpretation. No projection read or write.
mod admin;
mod native24;
pub use admin::*;
mod record;
pub use record::StatisticsOperationsRecordSelection;
pub(crate) use record::{OperationsRecordScope, numbered_parameters};
mod options;
pub use options::*;
mod legacy;
pub use legacy::*;
mod personal;
mod personal_history;
pub use personal::*;
mod operations;
mod personal_ranking;
pub(in crate::statistics) mod ranking;
pub use ranking::FactRankMetricV24;
pub(in crate::statistics) mod scan;
pub use operations::*;
mod totals;
pub use totals::*;
pub(in crate::statistics) mod selection;
pub(in crate::statistics) mod source;
pub(crate) mod statement;
use crate::error::PersistenceError;
use cyder_domain::{
    request_evidence::v22::UsageDimensionV22,
    statistics::{
        KnownQuantity, TokenTotals,
        operations::*,
        quality::{
            OperationsQualityTotals, QualityFailureClassification, QualityHistogramSnapshot,
        },
        self_statistics::SelfStatisticsLabel,
        v22::*,
    },
};
pub use scan::*;
use std::collections::BTreeMap;
/// Only this family owns parent participation and whole-request quality.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactRequestDelta {
    pub counts: OperationsRequestCounts,
    pub quality: OperationsQualityTotals,
    pub failure: Option<QualityFailureClassification>,
}

/// Usage and money types cannot contain ordinary request-count columns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FactUsageDelta {
    pub owner_count: u64,
    pub tokens: TokenTotals,
    pub usage: RequestUsageTotalsV22,
    pub quantities: BTreeMap<UsageDimensionV22, KnownQuantity>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FactMoneyDelta {
    pub paired: cyder_domain::statistics::v24::MoneyTotalsV24,
    pub valuation: OperationsMoneyTotals,
    pub cost: OperationsMoneyTotals,
    pub wallet: Option<OperationsWalletTotals>,
    pub wallet_usd: OperationsMoneyTotals,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactCell {
    pub request: FactRequestDelta,
    pub usage: FactUsageDelta,
    pub money: FactMoneyDelta,
    pub label: Option<SelfStatisticsLabel>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactContribution {
    pub total: FactCell,
    pub groups: BTreeMap<OperationsGroup, FactCell>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactOwnerIdentity {
    pub model: OperationsFrozenIdentity,
    pub provider: OperationsFrozenIdentity,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactRequest {
    pub dimensions: OperationsDimensions,
    pub provider: Option<OperationsFrozenIdentity>,
    pub api_id: Option<cyder_domain::channel::ChannelApiId>,
    pub primary: Option<FactOwnerIdentity>,
    pub totals: StatisticsTotalsV22,
}
impl FactRequest {
    pub fn dimensions(&self) -> &OperationsDimensions {
        &self.dimensions
    }
}

/// One immutable native request observed in the read transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactSnapshot {
    pub request: FactRequest,
    pub(super) selection: OperationsSelection,
    pub(super) projected: FactContribution,
    pub quality: OperationsQualityTotals,
    pub failure: Option<QualityFailureClassification>,
    pub invalid_timing: bool,
    pub personal_wallet: cyder_domain::statistics::self_statistics::SelfStatisticsWalletObservation,
    pub usage_completeness: Option<cyder_domain::usage::v2::UsageFactCompleteness>,
    pub usage_finality: Option<cyder_domain::usage::v2::UsageFactFinality>,
}

impl FactSnapshot {
    pub fn contribution(
        &self,
        selection: OperationsSelection,
    ) -> Result<FactContribution, PersistenceError> {
        if selection.view != self.selection.view
            || selection.grouping != self.selection.grouping
            || selection.filters != self.selection.filters
        {
            return Err(integrity(
                "fact projection differs from its bounded read plan",
            ));
        }
        Ok(self.projected.clone())
    }

    /// Versioned sparse integer histograms. Storage decoding must still call
    /// QualityHistogram::try_from_snapshot; percentile values are not stored.
    pub fn histogram_snapshots(&self) -> [QualityHistogramSnapshot; 3] {
        [
            self.quality.total_duration.histogram.snapshot().clone(),
            self.quality.first_response.histogram.snapshot().clone(),
            self.quality.ttft.histogram.snapshot().clone(),
        ]
    }
}

pub(in crate::statistics) fn integrity(error: impl std::fmt::Display) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!("statistics facts integrity: {error}")))
}

fn invalid(message: &str) -> PersistenceError {
    PersistenceError::ParamInvalid(Some(format!("invalid fact query: {message}")))
}
