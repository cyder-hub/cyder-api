//! Shared native parent and owner predicates, with bound values before paging.
use super::{PersistenceError, invalid};
use crate::query_v2::v22::{RequestFiltersV22, filter::Bind as NativeBind};
use cyder_domain::statistics::operations::*;
use serde::Serialize;
#[derive(Clone, Debug)]
pub(crate) enum Bind {
    Number(i64),
    Text(String),
}
#[derive(Clone, Debug)]
pub(in crate::statistics) struct Scope {
    pub predicate: String,
    pub values: Vec<Bind>,
}
pub(in crate::statistics) struct Builder {
    pub values: Vec<Bind>,
}
impl Builder {
    pub(in crate::statistics) fn number(&mut self, value: i64) -> String {
        self.values.push(Bind::Number(value));
        format!("${}", self.values.len())
    }
    pub(in crate::statistics) fn text(&mut self, value: impl Into<String>) -> String {
        self.values.push(Bind::Text(value.into()));
        format!("${}", self.values.len())
    }
    pub(in crate::statistics) fn wire<T: Serialize>(
        &mut self,
        value: T,
    ) -> Result<String, PersistenceError> {
        let value =
            serde_json::to_value(value).map_err(|_| invalid("closed dimension encoding"))?;
        Ok(self.text(value.as_str().ok_or_else(|| invalid("closed dimension"))?))
    }
}
pub(in crate::statistics) const JOINS: &str = "JOIN request_record_data d ON d.request_record_id=r.record_id LEFT JOIN request_record_tool t ON t.request_record_id=r.record_id LEFT JOIN model_version tmv ON tmv.id=t.tool_model_version_id LEFT JOIN request_diagnostic_context dc ON dc.request_record_id=r.record_id";
pub(in crate::statistics) struct SourceSelection {
    pub scope: Scope,
    pub primary: String,
    pub tool: String,
}
impl SourceSelection {
    pub(in crate::statistics) fn new(
        selection: OperationsSelection,
    ) -> Result<Self, PersistenceError> {
        Self::with_group(selection, None)
    }
    pub(in crate::statistics) fn with_group(
        selection: OperationsSelection,
        group: Option<OperationsGroup>,
    ) -> Result<Self, PersistenceError> {
        let predicate = RequestFiltersV22 {
            operations: Some(selection),
            group,
            ..Default::default()
        }
        .predicate(i64::MAX)?;
        let sql = predicate.sql();
        let values = predicate
            .values
            .into_iter()
            .map(|b| match b {
                NativeBind::Number(n) => Ok(Bind::Number(n)),
                NativeBind::Text(t) => Ok(Bind::Text(t)),
                NativeBind::OptionalNumber(_) => Err(invalid("unexpected optional parent filter")),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut builder = Builder { values };
        let mut primary = vec!["r.model_id IS NOT NULL".to_owned()];
        let mut tool = vec!["t.request_record_id IS NOT NULL".to_owned()];
        for (pc, tc, value) in [
            (
                "r.model_id",
                "tmv.model_id",
                selection.filters.physical_model_id,
            ),
            (
                "r.provider_id",
                "tmv.provider_id",
                selection.filters.provider_id,
            ),
        ] {
            if let Some(value) = value {
                let bound = builder.number(value);
                primary.push(format!("{pc}={bound}"));
                tool.push(format!("{tc}={bound}"));
            }
        }
        if let Some(OperationsGroup::Physical(id)) = group {
            if selection.grouping != OperationsGrouping::Physical || id <= 0 {
                return Err(invalid("physical owner group"));
            }
            let bound = builder.number(id);
            primary.push(format!("r.model_id={bound}"));
            tool.push(format!("tmv.model_id={bound}"));
        }
        Ok(Self {
            scope: Scope {
                predicate: sql,
                values: builder.values,
            },
            primary: primary.join(" AND "),
            tool: tool.join(" AND "),
        })
    }
}
