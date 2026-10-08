//! Explicit predicates over indexed keys. No materialized global parameters
//! CTE or unconstrained whole-history join is needed for a multi-User range.

use super::{PersistenceError, invalid};
use cyder_domain::statistics::{StatisticsRange, operations::*};
use serde::Serialize;

#[derive(Clone, Debug)]
pub(crate) enum Bind {
    Number(i64),
    Text(String),
}

#[derive(Clone, Debug)]
pub(super) struct Scope {
    pub predicate: String,
    pub values: Vec<Bind>,
}

pub(super) struct Builder {
    pub values: Vec<Bind>,
}
impl Builder {
    pub(super) fn number(&mut self, value: i64) -> String {
        self.values.push(Bind::Number(value));
        format!("${}", self.values.len())
    }
    pub(super) fn text(&mut self, value: impl Into<String>) -> String {
        self.values.push(Bind::Text(value.into()));
        format!("${}", self.values.len())
    }
    pub(super) fn wire<T: Serialize>(&mut self, value: T) -> Result<String, PersistenceError> {
        let value =
            serde_json::to_value(value).map_err(|_| invalid("closed dimension encoding"))?;
        Ok(self.text(value.as_str().ok_or_else(|| invalid("closed dimension"))?))
    }
}

impl Scope {
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn keys(
        selection: OperationsSelection,
        range: StatisticsRange,
        width: i64,
        groups: bool,
    ) -> Result<Self, PersistenceError> {
        selection.validate().map_err(|e| invalid(&e.to_string()))?;
        if ![60_000, 86_400_000].contains(&width)
            || range.start_ms < 0
            || range.end_ms < range.start_ms
        {
            return Err(invalid("rollup interval"));
        }
        Self::build(selection, groups, Some((range, width)))
    }

    pub(super) fn dimensions(
        selection: OperationsSelection,
        groups: bool,
    ) -> Result<Self, PersistenceError> {
        selection.validate().map_err(|e| invalid(&e.to_string()))?;
        Self::build(selection, groups, None)
    }

    fn build(
        selection: OperationsSelection,
        groups: bool,
        interval: Option<(StatisticsRange, i64)>,
    ) -> Result<Self, PersistenceError> {
        let mut b = Builder { values: Vec::new() };
        let mut clauses = Vec::new();
        if let Some((range, width)) = interval {
            clauses.push(format!("k.bucket_width_ms={}", b.number(width)));
            clauses.push(format!("k.bucket_start_ms>={}", b.number(range.start_ms)));
            clauses.push(format!("k.bucket_start_ms<{}", b.number(range.end_ms)));
        }
        clauses.push(format!("k.view={}", b.wire(selection.view)?));
        let f = selection.filters;
        for (column, value) in [
            ("user_id", f.user_id),
            ("api_key_id", f.api_key_id),
            ("primary_model_id", f.primary_model_id),
            ("logical_model_id", f.logical_model_id),
        ] {
            if let Some(value) = value {
                clauses.push(format!("k.{column}={}", b.number(value)));
            }
        }
        for (column, value) in [
            ("protocol", f.protocol.map(|v| serde_json::to_value(v))),
            ("operation", f.operation.map(|v| serde_json::to_value(v))),
            ("status", f.status.map(|v| serde_json::to_value(v))),
            (
                "response_mode",
                f.response_mode.map(|v| serde_json::to_value(v)),
            ),
            ("traffic_source", f.source.map(|v| serde_json::to_value(v))),
            (
                "failure_category",
                f.failure_category.map(|v| serde_json::to_value(v)),
            ),
        ] {
            if let Some(value) = value {
                let value = value.map_err(|_| invalid("dimension encoding"))?;
                clauses.push(format!(
                    "k.{column}={}",
                    b.text(value.as_str().ok_or_else(|| invalid("dimension"))?)
                ));
            }
        }
        if selection.view == OperationsView::Request {
            clauses.push("k.group_kind='TOTAL' AND k.storage_mode='SIMPLE'".into());
            for (column, value) in [
                ("primary_model_id", f.physical_model_id),
                ("primary_provider_id", f.provider_id),
            ] {
                if let Some(value) = value {
                    clauses.push(format!("k.{column}={}", b.number(value)));
                }
            }
            if let Some(api) = f.channel_api {
                clauses.push(format!("k.primary_api={}", b.wire(api)?));
            }
        } else {
            let mut simple = vec!["k.storage_mode='SIMPLE' AND k.group_kind='TOTAL'".to_owned()];
            for (column, value) in [
                ("single_model_id", f.physical_model_id),
                ("single_provider_id", f.provider_id),
            ] {
                if let Some(value) = value {
                    simple.push(format!("k.{column}={}", b.number(value)));
                }
            }
            if let Some(api) = f.channel_api {
                simple.push(format!("k.single_api={}", b.wire(api)?));
            }
            let group = if groups && selection.grouping == OperationsGrouping::Physical {
                "k.group_kind IN ('PHYSICAL','UNKNOWN')"
            } else {
                "k.group_kind='TOTAL'"
            };
            let mut filtered = vec![
                format!("k.storage_mode='FILTERED' AND {group}"),
                format!(
                    "k.model_filter={}",
                    b.number(f.physical_model_id.unwrap_or(0))
                ),
                format!("k.provider_filter={}", b.number(f.provider_id.unwrap_or(0))),
            ];
            let api = f.channel_api.map(|a| a.as_str()).unwrap_or("");
            filtered.push(format!("k.api_filter={}", b.text(api)));
            clauses.push(format!(
                "(({}) OR ({}))",
                simple.join(" AND "),
                filtered.join(" AND ")
            ));
        }
        Ok(Self {
            predicate: clauses.join(" AND "),
            values: b.values,
        })
    }
}
