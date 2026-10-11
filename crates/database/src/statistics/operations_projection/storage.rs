//! Compact physical storage for the closed query contract. REQUEST groups and
//! one-component groups are derived from the frozen key, not copied numeric rows.

use cyder_domain::statistics::operations::*;
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{OperationsProjectionCell, OperationsProjectionSource, PersistenceError, integrity};

pub(in crate::statistics) const KEY_NUMERIC: [&str; 12] = [
    "bucket_width_ms",
    "bucket_start_ms",
    "group_id",
    "user_id",
    "api_key_id",
    "primary_model_id",
    "primary_provider_id",
    "logical_model_id",
    "single_model_id",
    "single_provider_id",
    "model_filter",
    "provider_filter",
];
pub(in crate::statistics) const KEY_TEXT: [&str; 12] = [
    "view",
    "storage_mode",
    "group_kind",
    "primary_api",
    "single_api",
    "api_filter",
    "protocol",
    "operation",
    "status",
    "response_mode",
    "traffic_source",
    "failure_category",
];
pub(in crate::statistics) const LABELS: [&str; 6] = [
    "user_name",
    "key_name",
    "primary_name",
    "provider_name",
    "logical_name",
    "single_name",
];

#[derive(Clone, Debug, Serialize)]
pub(super) struct Key {
    pub numbers: [i64; 12],
    pub text: [String; 12],
}
impl Key {
    pub fn hash(&self) -> Result<String, PersistenceError> {
        let bytes = serde_json::to_vec(self).map_err(|_| integrity("dimension key encoding"))?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }
}

#[derive(Clone, Debug)]
pub(super) struct Row {
    pub key: Key,
    pub labels: [Option<String>; 6],
    pub label_received_at: i64,
    pub label_record_id: i64,
    pub cell: OperationsProjectionCell,
    pub selection: OperationsSelection,
    pub group: Option<OperationsGroup>,
}

impl Row {
    /// Fold labels in input order for the later batch key accumulator. SQL and
    /// this reducer share strict (received_at, record_id) ordering and COALESCE.
    pub(super) fn merge_key_labels(&mut self, incoming: &Self) -> Result<(), PersistenceError> {
        if self.key.numbers != incoming.key.numbers || self.key.text != incoming.key.text {
            return Err(integrity("cannot merge different operation keys"));
        }
        if (incoming.label_received_at, incoming.label_record_id)
            > (self.label_received_at, self.label_record_id)
        {
            for (current, next) in self.labels.iter_mut().zip(&incoming.labels) {
                if let Some(next) = next {
                    *current = Some(next.clone());
                }
            }
            self.label_received_at = incoming.label_received_at;
            self.label_record_id = incoming.label_record_id;
        }
        Ok(())
    }
}

fn wire<T: Serialize>(value: T) -> Result<String, PersistenceError> {
    let value = serde_json::to_value(value).map_err(|_| integrity("closed dimension encoding"))?;
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| integrity("closed dimension is not a string"))
}
fn optional<T: Serialize>(value: Option<T>) -> Result<String, PersistenceError> {
    value.map(wire).transpose().map(|v| v.unwrap_or_default())
}

pub(super) fn rows(source: &OperationsProjectionSource) -> Result<Vec<Row>, PersistenceError> {
    let dimensions = source.request.dimensions();
    let primary = source.request.primary().map(|p| p.identity());
    let component_single =
        (source.request.components().len() == 1).then(|| source.request.components()[0].identity());
    let mut result = Vec::new();
    for row in source.prepared_storage_rows()? {
        let key = row.key;
        let single = (key.view == OperationsView::Component)
            .then_some(component_single)
            .flatten();
        // Whole REQUEST quantities are identical under physical/Logical grouping.
        if key.view == OperationsView::Request && key.group.is_some() {
            continue;
        }
        if key.view == OperationsView::Component {
            if single.is_some() {
                // A single actual component can use indexed direct predicates.
                if key.group.is_some()
                    || key.component_model_filter.is_some()
                    || key.component_provider_filter.is_some()
                    || key.component_api_filter.is_some()
                {
                    continue;
                }
            } else if key.grouping == Some(OperationsGrouping::Logical) {
                // Logical identity is the parent identity for every matched leaf.
                continue;
            }
        }
        let group_id = match key.group {
            None => 0,
            Some(OperationsGroup::Physical(id)) => id,
            Some(OperationsGroup::Unknown) => 0,
            _ => return Err(integrity("unsupported physical storage group")),
        };
        let filtered = key.view == OperationsView::Component && single.is_none();
        let storage_key = Key {
            numbers: [
                key.bucket_width_ms,
                key.bucket_start_ms,
                group_id,
                key.user_id.unwrap_or(0),
                key.api_key_id.unwrap_or(0),
                key.primary_model_id.unwrap_or(0),
                key.primary_provider_id.unwrap_or(0),
                key.logical_model_id.unwrap_or(0),
                single.and_then(|c| c.model.as_ref()).map_or(0, |m| m.id),
                single.and_then(|c| c.provider.as_ref()).map_or(0, |p| p.id),
                key.component_model_filter.unwrap_or(0),
                key.component_provider_filter.unwrap_or(0),
            ],
            text: [
                wire(key.view)?,
                if filtered { "FILTERED" } else { "SIMPLE" }.into(),
                match key.group {
                    None => "TOTAL",
                    Some(OperationsGroup::Unknown) => "UNKNOWN",
                    _ => "PHYSICAL",
                }
                .into(),
                optional(key.primary_channel_api)?,
                optional(single.and_then(|c| c.channel_api))?,
                optional(key.component_api_filter)?,
                wire(key.protocol)?,
                wire(key.operation)?,
                wire(key.status)?,
                optional(key.response_mode)?,
                wire(key.source)?,
                optional(key.failure_category)?,
            ],
        };
        let single_name = if group_id > 0 {
            row.cell.label.as_ref().map(|l| l.name.clone())
        } else {
            single
                .and_then(|c| c.model.as_ref())
                .and_then(|m| m.name.clone())
        };
        result.push(Row {
            selection: OperationsSelection {
                view: key.view,
                grouping: key.grouping.unwrap_or(OperationsGrouping::Physical),
                money_metric: OperationsMoneyMetric::Valuation,
                filters: OperationsFilters {
                    physical_model_id: key.component_model_filter,
                    provider_id: key.component_provider_filter,
                    channel_api: key.component_api_filter,
                    ..Default::default()
                },
            },
            group: key.group,
            key: storage_key,
            labels: [
                dimensions.user.as_ref().and_then(|u| u.name.clone()),
                dimensions.api_key.as_ref().and_then(|k| k.name.clone()),
                primary
                    .and_then(|c| c.model.as_ref())
                    .and_then(|m| m.name.clone()),
                primary
                    .and_then(|c| c.provider.as_ref())
                    .and_then(|p| p.name.clone()),
                dimensions
                    .logical_model
                    .as_ref()
                    .and_then(|m| m.name.clone()),
                single_name,
            ],
            label_received_at: dimensions.received_at,
            label_record_id: dimensions.request_record_id,
            cell: row.cell,
        });
    }
    Ok(result)
}

pub(super) const REQUEST_COUNTS: [&str; 9] = [
    "success_count",
    "error_count",
    "cancelled_count",
    "output_rate_valid_count",
    "output_rate_missing_count",
    "output_rate_na_count",
    "invalid_timing_count",
    "upstream_429_count",
    "upstream_availability_failure_count",
];
pub(super) const USAGE_COUNTS: [&str; 10] = [
    "component_count",
    "uncached_known_count",
    "uncached_unknown_count",
    "cache_write_known_count",
    "cache_write_unknown_count",
    "cache_read_known_count",
    "cache_read_unknown_count",
    "output_known_count",
    "output_unknown_count",
    "cache_ratio_valid_count",
];
pub(super) const USAGE_WIDE: [&str; 6] = [
    "uncached_sum",
    "cache_write_sum",
    "cache_read_sum",
    "output_sum",
    "cache_ratio_read_sum",
    "cache_ratio_input_sum",
];

pub(super) fn request_values(
    row: &Row,
    invalid_timing: bool,
) -> Result<Vec<i64>, PersistenceError> {
    let r = &row.cell.request;
    let rate = r.quality.output_rate;
    let mut values = counts([
        r.counts.success,
        r.counts.error,
        r.counts.cancelled,
        rate.valid_samples,
        rate.missing_samples,
        rate.not_applicable_samples,
        u64::from(invalid_timing && row.key.text[0] == "REQUEST"),
        u64::from(r.failure.is_some_and(|f| f.upstream_429_proven)),
        u64::from(r.failure.is_some_and(|f| f.upstream_availability_failure)),
    ])?;
    for value in [rate.output_tokens, rate.interval_ms] {
        values.extend(super::super::wide::limbs(value));
    }
    Ok(values)
}

pub(super) fn usage_values(row: &Row) -> Result<Vec<i64>, PersistenceError> {
    let u = &row.cell.usage;
    let t = u.tokens;
    let mut values = counts([
        u.component_count,
        t.uncached_input.known_samples,
        t.uncached_input.unknown_samples,
        t.cache_write_input.known_samples,
        t.cache_write_input.unknown_samples,
        t.cache_read_input.known_samples,
        t.cache_read_input.unknown_samples,
        t.output.known_samples,
        t.output.unknown_samples,
        t.cache_ratio.valid_components,
    ])?;
    for value in [
        t.uncached_input.known_sum,
        t.cache_write_input.known_sum,
        t.cache_read_input.known_sum,
        t.output.known_sum,
        t.cache_ratio.read_tokens,
        t.cache_ratio.total_input_tokens,
    ] {
        values.extend(super::super::wide::limbs(value));
    }
    Ok(values)
}

pub(super) fn counts<const N: usize>(values: [u64; N]) -> Result<Vec<i64>, PersistenceError> {
    values
        .into_iter()
        .map(|v| i64::try_from(v).map_err(|_| integrity("stored count overflow")))
        .collect()
}
