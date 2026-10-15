//! Retained facts and pure per-request interpretation. No projection read or write.
mod failure_sql;
pub(in crate::source27_statistics) mod money;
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
pub(in crate::source27_statistics) mod ranking;
pub(in crate::source27_statistics) mod scan;
pub use operations::*;
mod totals;
pub use totals::*;
pub(in crate::source27_statistics) mod selection;
pub(in crate::source27_statistics) mod source;
pub(crate) mod statement;
pub(in crate::source27_statistics) mod usage;
pub(in crate::source27_statistics) mod wallet_usd;
use crate::error::PersistenceError;
use cyder_domain::statistics::{
    TokenTotals,
    operations::*,
    quality::{OperationsQualityTotals, QualityFailureClassification, QualityHistogramSnapshot},
    self_statistics::SelfStatisticsLabel,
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
    pub component_count: u64,
    pub tokens: TokenTotals,
    pub usage: OperationsUsageTotals,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FactMoneyDelta {
    pub valuation: OperationsMoneyTotals,
    pub cost: OperationsMoneyTotals,
    pub wallet: Option<OperationsWalletTotals>,
    pub wallet_usd: Option<OperationsMoneyTotals>,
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

/// Frozen graph read on one connection. Monetary snapshots include immutable
/// late USD appends; their fingerprint differs without changing source evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactSnapshot {
    pub request: OperationsRequest,
    pub quality: OperationsQualityTotals,
    pub failure: Option<QualityFailureClassification>,
    pub source_fingerprint: Vec<u8>,
    pub money_fingerprint: Vec<u8>,
    pub invalid_timing: bool,
    pub wallet_usd: OperationsMoneyTotals,
    pub usd_mask: u8,
    pub wallet_applicable: bool,
    pub personal_wallet: cyder_domain::statistics::self_statistics::SelfStatisticsWalletObservation,
    pub usage_completeness: Option<cyder_domain::usage::v2::UsageFactCompleteness>,
    pub usage_finality: Option<cyder_domain::usage::v2::UsageFactFinality>,
    pub(in crate::source27_statistics) money_inputs: std::sync::Arc<source::MoneySnapshotInputs>,
}

impl FactSnapshot {
    pub fn contribution(
        &self,
        selection: OperationsSelection,
    ) -> Result<FactContribution, PersistenceError> {
        let contribution =
            project_operations_request(&self.request, selection).map_err(integrity)?;
        let quality = |counts: OperationsRequestCounts| {
            // COMPONENT participation is not independent tool timing. Whole-
            // request quality is offered only by the REQUEST projection.
            if selection.view == OperationsView::Request
                && counts != OperationsRequestCounts::default()
            {
                self.quality.clone()
            } else {
                OperationsQualityTotals::default()
            }
        };
        let cell = |mut totals: OperationsTotals, label| {
            if !self.wallet_applicable && totals.requests != OperationsRequestCounts::default() {
                if let Some(wallet) = &mut totals.wallet {
                    *wallet = OperationsWalletTotals {
                        excluded_requests: 1,
                        ..OperationsWalletTotals::default()
                    };
                }
            }
            FactCell {
                request: FactRequestDelta {
                    counts: totals.requests,
                    quality: quality(totals.requests),
                    failure: (selection.view == OperationsView::Request
                        && totals.requests != OperationsRequestCounts::default())
                    .then_some(self.failure)
                    .flatten(),
                },
                usage: FactUsageDelta {
                    component_count: totals.component_count,
                    tokens: totals.tokens,
                    usage: totals.usage,
                },
                money: FactMoneyDelta {
                    valuation: totals.valuation,
                    cost: totals.cost,
                    wallet: totals.wallet,
                    wallet_usd: (selection.view == OperationsView::Request).then(|| {
                        if totals.requests == OperationsRequestCounts::default() {
                            OperationsMoneyTotals::default()
                        } else {
                            self.wallet_usd.clone()
                        }
                    }),
                },
                label,
            }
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

pub(in crate::source27_statistics) fn integrity(error: impl std::fmt::Display) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!("statistics facts integrity: {error}")))
}

fn invalid(message: &str) -> PersistenceError {
    PersistenceError::ParamInvalid(Some(format!("invalid fact query: {message}")))
}
