//! Retained facts and pure per-request interpretation. No projection read or write.
mod native;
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
pub(in crate::statistics) mod scan;
pub use operations::*;
mod totals;
pub use totals::*;
pub(in crate::statistics) mod selection;
pub(in crate::statistics) mod source;
pub(crate) mod statement;
use crate::error::PersistenceError;
use cyder_domain::{
    request_evidence::v22::{UsageDimensionV22, UsageV22},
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

/// One immutable native request observed in the read transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactSnapshot {
    pub request: RequestStatisticsV22,
    pub quality: OperationsQualityTotals,
    pub failure: Option<QualityFailureClassification>,
    pub invalid_timing: bool,
    pub personal_wallet: cyder_domain::statistics::self_statistics::SelfStatisticsWalletObservation,
    pub usage_completeness: Option<cyder_domain::usage::v2::UsageFactCompleteness>,
    pub usage_finality: Option<cyder_domain::usage::v2::UsageFactFinality>,
    pub usage_quantities: Vec<UsageV22>,
}

impl FactSnapshot {
    pub fn contribution(
        &self,
        selection: OperationsSelection,
    ) -> Result<FactContribution, PersistenceError> {
        let contribution = self.request.project(selection).map_err(integrity)?;
        let quality = |counts: OperationsRequestCounts| {
            if selection.view == OperationsView::Request
                && counts != OperationsRequestCounts::default()
            {
                self.quality.clone()
            } else {
                OperationsQualityTotals::default()
            }
        };
        let cell = |totals: StatisticsTotalsV22, label| FactCell {
            request: FactRequestDelta {
                counts: totals.requests,
                quality: quality(totals.requests),
                failure: (selection.view == OperationsView::Request
                    && totals.requests != OperationsRequestCounts::default())
                .then_some(self.failure)
                .flatten(),
            },
            usage: FactUsageDelta {
                owner_count: totals.owner_count,
                tokens: totals.tokens,
                usage: totals.usage,
                quantities: totals.quantities,
            },
            money: FactMoneyDelta {
                valuation: totals.valuation,
                cost: totals.cost,
                wallet: totals.wallet,
                wallet_usd: totals.wallet_usd,
            },
            label,
        };
        Ok(FactContribution {
            total: cell(contribution.total, None),
            groups: contribution
                .groups
                .into_iter()
                .map(|(group, row)| (group, cell(row.totals, row.label)))
                .collect(),
        })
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
