//! Frozen operations graph and transaction-local family writers.

#[cfg(any(test, feature = "test-support"))]
mod key_label_probe;
#[cfg(any(test, feature = "test-support"))]
pub use key_label_probe::OperationsKeyLabelInput;
mod money;
mod numeric;
mod source;
pub(in crate::statistics) mod statement;
pub(in crate::statistics) mod storage;
mod usage;
mod wallet_usd;
mod writer;

pub(in crate::statistics) use source::load_batch;
pub(super) use source::{load, refresh_money};
pub(super) use writer::{write_request, write_usage};

use std::collections::BTreeMap;

use cyder_domain::statistics::{
    TokenTotals,
    operations::*,
    quality::{OperationsQualityTotals, QualityFailureClassification, QualityHistogramSnapshot},
    self_statistics::SelfStatisticsLabel,
};
use cyder_domain::{
    channel::ChannelApiId,
    enums::{ActualResponseMode, DownstreamProtocol, RequestOperation, RequestRecordStatus},
};

use super::PersistenceError;
#[cfg(any(test, feature = "test-support"))]
use super::{DatabaseRuntime, DatabaseWorkload, StatisticsRepository, async_db_execute};

/// Only this family owns parent participation and whole-request quality.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsRequestDelta {
    pub counts: OperationsRequestCounts,
    pub quality: OperationsQualityTotals,
    pub failure: Option<QualityFailureClassification>,
}

/// Usage and money types cannot contain ordinary request-count columns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OperationsUsageDelta {
    pub component_count: u64,
    pub tokens: TokenTotals,
    pub usage: OperationsUsageTotals,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OperationsMoneyDelta {
    pub valuation: OperationsMoneyTotals,
    pub cost: OperationsMoneyTotals,
    pub wallet: Option<OperationsWalletTotals>,
    pub wallet_usd: Option<OperationsMoneyTotals>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsProjectionCell {
    pub request: OperationsRequestDelta,
    pub usage: OperationsUsageDelta,
    pub money: OperationsMoneyDelta,
    pub label: Option<SelfStatisticsLabel>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsProjectionContribution {
    pub total: OperationsProjectionCell,
    pub groups: BTreeMap<OperationsGroup, OperationsProjectionCell>,
}

/// Names are row labels, never identity keys. Zero/None identities remain
/// explicit so direct and unrecognized requests survive historical rebuilds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsProjectionKey {
    pub bucket_start_ms: i64,
    pub bucket_width_ms: i64,
    pub view: OperationsView,
    pub group: Option<OperationsGroup>,
    pub grouping: Option<OperationsGrouping>,
    pub user_id: Option<i64>,
    pub api_key_id: Option<i64>,
    pub primary_model_id: Option<i64>,
    pub primary_provider_id: Option<i64>,
    pub primary_channel_api: Option<ChannelApiId>,
    pub logical_model_id: Option<i64>,
    pub protocol: DownstreamProtocol,
    pub operation: RequestOperation,
    pub status: RequestRecordStatus,
    pub response_mode: Option<ActualResponseMode>,
    pub source: OperationsTrafficSource,
    pub failure_category: Option<cyder_domain::statistics::quality::QualityFailureCategory>,
    /// An explicit component selector, not a second parent identity. A query
    /// chooses one mask; summing masks would duplicate its parent requests.
    pub component_model_filter: Option<i64>,
    pub component_provider_filter: Option<i64>,
    pub component_api_filter: Option<ChannelApiId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsPreparedRow {
    pub key: OperationsProjectionKey,
    pub cell: OperationsProjectionCell,
}

/// Frozen graph read on one connection. Monetary snapshots include immutable
/// late USD appends; their fingerprint differs without changing source evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsProjectionSource {
    pub request: OperationsRequest,
    pub quality: OperationsQualityTotals,
    pub failure: Option<QualityFailureClassification>,
    pub source_fingerprint: Vec<u8>,
    pub money_fingerprint: Vec<u8>,
    pub invalid_timing: bool,
    pub wallet_usd: OperationsMoneyTotals,
    pub usd_mask: u8,
    pub wallet_applicable: bool,
    money_inputs: std::sync::Arc<source::MoneySnapshotInputs>,
}

/// Prepared once by a transaction-local request owner. Prior monetary views
/// reuse the same storage identities, selector membership and labels.
pub(super) struct PreparedOperationsSource {
    source: OperationsProjectionSource,
    rows: Option<Vec<storage::Row>>,
}
impl PreparedOperationsSource {
    pub(super) fn source(&self) -> &OperationsProjectionSource {
        &self.source
    }
    pub(super) fn new(source: OperationsProjectionSource) -> Self {
        Self { source, rows: None }
    }
    fn rows(&mut self) -> Result<&[storage::Row], PersistenceError> {
        if self.rows.is_none() {
            super::ingest_batch::accumulator::reserve(&self.source)?;
            self.rows = Some(storage::rows(&self.source)?);
        }
        Ok(self.rows.as_deref().expect("prepared above"))
    }
    fn at_usd_mask(&mut self, mask: u8) -> Result<Self, PersistenceError> {
        let source = self.source.at_usd_mask(mask)?;
        let mut rows = self.rows()?.to_vec();
        let mut selections = Vec::<(OperationsSelection, OperationsProjectionContribution)>::new();
        for row in &mut rows {
            let selected = if let Some(index) = selections
                .iter()
                .position(|(selection, _)| *selection == row.selection)
            {
                &selections[index].1
            } else {
                selections.push((row.selection, source.contribution(row.selection)?));
                &selections.last().expect("just inserted").1
            };
            row.cell.money = match row.group {
                Some(group) => selected
                    .groups
                    .get(&group)
                    .ok_or_else(|| integrity("frozen money membership changed"))?
                    .money
                    .clone(),
                None => selected.total.money.clone(),
            };
        }
        Ok(Self {
            source,
            rows: Some(rows),
        })
    }
}

impl OperationsProjectionSource {
    /// Test-only observation of the exact compact writer shape, not a second
    /// projection algorithm or a count of executed database statements.
    #[cfg(any(test, feature = "test-support"))]
    pub fn storage_row_count(&self) -> Result<usize, PersistenceError> {
        storage::rows(self).map(|rows| rows.len())
    }

    /// Materialize only the closed physical/Provider/API conjunctions supported
    /// by actual components. Each component participates in at most eight
    /// selectors; domain grouping deduplicates parent participation per cell.
    /// This avoids a cross-product cube and permits indexed exact-mask reads.
    pub fn prepared_rows(&self) -> Result<Vec<OperationsPreparedRow>, PersistenceError> {
        self.prepared_rows_inner(false)
    }

    pub(super) fn prepared_storage_rows(
        &self,
    ) -> Result<Vec<OperationsPreparedRow>, PersistenceError> {
        self.prepared_rows_inner(true)
    }

    fn prepared_rows_inner(
        &self,
        compact: bool,
    ) -> Result<Vec<OperationsPreparedRow>, PersistenceError> {
        #[cfg(any(test, feature = "test-support"))]
        let _measurement = crate::runtime::measurement::measure_prepared_expansion();
        let single = self.request.components().len() == 1;
        let mut selectors = std::collections::BTreeSet::from([(None, None, None::<String>)]);
        for component in self
            .request
            .components()
            .iter()
            .filter(|_| !compact || !single)
        {
            let input = component.identity();
            let model = input.model.as_ref().map(|m| m.id);
            let provider = input.provider.as_ref().map(|p| p.id);
            let api = input
                .channel_api
                .map(|a| serde_json::to_string(&a))
                .transpose()
                .map_err(|_| integrity("API key encoding"))?;
            for mask in 0..8 {
                selectors.insert((
                    if mask & 1 != 0 { model } else { None },
                    if mask & 2 != 0 { provider } else { None },
                    if mask & 4 != 0 { api.clone() } else { None },
                ));
            }
        }
        let mut rows = Vec::new();
        for view in [OperationsView::Request, OperationsView::Component] {
            for (model, provider, api) in &selectors {
                if view == OperationsView::Request
                    && (model.is_some() || provider.is_some() || api.is_some())
                {
                    continue;
                }
                let channel_api = api
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(|_| integrity("API key decoding"))?;
                let filters = OperationsFilters {
                    physical_model_id: *model,
                    provider_id: *provider,
                    channel_api,
                    ..OperationsFilters::default()
                };
                for grouping in [OperationsGrouping::Physical, OperationsGrouping::Logical] {
                    if compact && grouping == OperationsGrouping::Logical {
                        continue;
                    }
                    if compact
                        && view == OperationsView::Component
                        && single
                        && (model.is_some() || provider.is_some() || api.is_some())
                    {
                        continue;
                    }
                    let contribution = self.contribution(OperationsSelection {
                        view,
                        grouping,
                        filters,
                        money_metric: OperationsMoneyMetric::Valuation,
                    })?;
                    if contribution.total.request.counts == OperationsRequestCounts::default() {
                        continue;
                    }
                    let cells = (grouping == OperationsGrouping::Physical)
                        .then_some((None, contribution.total))
                        .into_iter()
                        .chain(
                            contribution
                                .groups
                                .into_iter()
                                .filter(|_| {
                                    !compact || (view == OperationsView::Component && !single)
                                })
                                .map(|(group, cell)| (Some(group), cell)),
                        );
                    for (group, cell) in cells {
                        for width in [60_000, 86_400_000] {
                            let dimensions = self.request.dimensions();
                            let primary = self.request.primary().map(|p| p.identity());
                            rows.push(OperationsPreparedRow {
                                key: OperationsProjectionKey {
                                    bucket_start_ms: dimensions.received_at.div_euclid(width)
                                        * width,
                                    bucket_width_ms: width,
                                    view,
                                    group,
                                    grouping: group.map(|_| grouping),
                                    user_id: dimensions.user.as_ref().map(|u| u.id),
                                    api_key_id: dimensions.api_key.as_ref().map(|k| k.id),
                                    primary_model_id: primary
                                        .and_then(|p| p.model.as_ref())
                                        .map(|m| m.id),
                                    primary_provider_id: primary
                                        .and_then(|p| p.provider.as_ref())
                                        .map(|p| p.id),
                                    primary_channel_api: primary.and_then(|p| p.channel_api),
                                    logical_model_id: dimensions
                                        .logical_model
                                        .as_ref()
                                        .map(|m| m.id),
                                    protocol: dimensions.protocol,
                                    operation: dimensions.operation,
                                    status: dimensions.status,
                                    response_mode: dimensions.response_mode,
                                    source: dimensions.source,
                                    failure_category: dimensions.failure_category,
                                    component_model_filter: *model,
                                    component_provider_filter: *provider,
                                    component_api_filter: channel_api,
                                },
                                cell: cell.clone(),
                            });
                        }
                    }
                }
            }
        }
        if rows.len() > super::ingest_budget::MAX_OPERATIONS_PREPARED_ROWS {
            return Err(integrity(
                "prepared projection exceeds bounded row contract",
            ));
        }
        Ok(rows)
    }

    pub fn contribution(
        &self,
        selection: OperationsSelection,
    ) -> Result<OperationsProjectionContribution, PersistenceError> {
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
            OperationsProjectionCell {
                request: OperationsRequestDelta {
                    counts: totals.requests,
                    quality: quality(totals.requests),
                    failure: (selection.view == OperationsView::Request
                        && totals.requests != OperationsRequestCounts::default())
                    .then_some(self.failure)
                    .flatten(),
                },
                usage: OperationsUsageDelta {
                    component_count: totals.component_count,
                    tokens: totals.tokens,
                    usage: totals.usage,
                },
                money: OperationsMoneyDelta {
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
        Ok(OperationsProjectionContribution {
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

pub(super) fn integrity(error: impl std::fmt::Display) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!("operations statistics integrity: {error}")))
}

#[cfg(any(test, feature = "test-support"))]
impl StatisticsRepository {
    /// Exercises the production integer updater on a derived row only.
    pub async fn operations_numeric_probe(
        database: &DatabaseRuntime,
        row_key: String,
        count: i64,
        value: u128,
        subtract: bool,
    ) -> Result<(), PersistenceError> {
        database
            .run_projection_db(move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        no_models,
                        write_transaction(PersistenceError),
                        async move |conn| {
                            let mut values = vec![0; storage::REQUEST_COUNTS.len()];
                            values[0] = count;
                            values.extend(super::wide::limbs(value));
                            values.extend(super::wide::limbs(0));
                            numeric::apply(
                                conn,
                                "statistics_operations_request",
                                &[("row_key", row_key)],
                                &storage::REQUEST_COUNTS,
                                &["output_rate_tokens", "output_rate_interval_ms"],
                                &values,
                                subtract,
                            )
                            .await
                        }
                    )
                })
            })
            .await
    }

    /// Internal test adapter; no production endpoint or ingest writer calls it.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn prepare_operations_projection(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<OperationsProjectionSource, PersistenceError> {
        Self::prepare_operations_projection_mask(database, request_record_id, None).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn prepare_operations_projection_batch(
        database: &DatabaseRuntime,
        ids: Vec<i64>,
    ) -> Result<Vec<OperationsProjectionSource>, PersistenceError> {
        use diesel_async::AsyncConnection;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let postgres =
                        matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
                    async_db_execute!(connection as conn, no_models, {
                        conn.transaction::<_, PersistenceError, _>(async move |conn| {
                            if postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query(
                                        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                    ),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                            }
                            source::load_batch(&mut *conn, &ids).await
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn prepare_operations_projection_at_usd_mask(
        database: &DatabaseRuntime,
        request_record_id: i64,
        usd_mask: u8,
    ) -> Result<OperationsProjectionSource, PersistenceError> {
        Self::prepare_operations_projection_mask(database, request_record_id, Some(usd_mask)).await
    }

    async fn prepare_operations_projection_mask(
        database: &DatabaseRuntime,
        request_record_id: i64,
        usd_mask: Option<u8>,
    ) -> Result<OperationsProjectionSource, PersistenceError> {
        use diesel_async::AsyncConnection;
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let postgres = matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, no_models, {
                conn.transaction::<OperationsProjectionSource, PersistenceError, _>(async move |conn| {
                    if postgres {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"), &mut *conn).await.map_err(PersistenceError::from)?;
                    }
                    source::load_masked(&mut *conn, request_record_id, usd_mask).await
                }).await
            })
        })).await
    }
}
