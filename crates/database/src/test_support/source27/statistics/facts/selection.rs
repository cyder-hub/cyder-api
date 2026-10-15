//! Bound fact predicates shared by interactive and background readers.
use super::{PersistenceError, invalid};
use cyder_domain::statistics::operations::*;
use serde::Serialize;
#[derive(Clone, Debug)]
pub(crate) enum Bind {
    Number(i64),
    Text(String),
}

#[derive(Clone, Debug)]
pub(in crate::source27_statistics) struct Scope {
    pub predicate: String,
    pub values: Vec<Bind>,
}

pub(in crate::source27_statistics) struct Builder {
    pub values: Vec<Bind>,
}
impl Builder {
    pub(in crate::source27_statistics) fn number(&mut self, value: i64) -> String {
        self.values.push(Bind::Number(value));
        format!("${}", self.values.len())
    }
    pub(in crate::source27_statistics) fn text(&mut self, value: impl Into<String>) -> String {
        self.values.push(Bind::Text(value.into()));
        format!("${}", self.values.len())
    }
    pub(in crate::source27_statistics) fn wire<T: Serialize>(
        &mut self,
        value: T,
    ) -> Result<String, PersistenceError> {
        let value =
            serde_json::to_value(value).map_err(|_| invalid("closed dimension encoding"))?;
        Ok(self.text(value.as_str().ok_or_else(|| invalid("closed dimension"))?))
    }
}

pub(in crate::source27_statistics) struct SourceSelection {
    pub scope: Scope,
    pub component: String,
}
pub(in crate::source27_statistics) const JOINS: &str = "LEFT JOIN request_record_detail rd ON rd.request_record_id=r.record_id LEFT JOIN request_channel_api_snapshot cs ON cs.request_record_id=r.record_id LEFT JOIN request_diagnostic_context dc ON dc.request_record_id=r.record_id";
impl SourceSelection {
    pub(in crate::source27_statistics) fn new(
        selection: OperationsSelection,
    ) -> Result<Self, PersistenceError> {
        Self::with_group(selection, None)
    }

    pub(in crate::source27_statistics) fn with_group(
        selection: OperationsSelection,
        group: Option<OperationsGroup>,
    ) -> Result<Self, PersistenceError> {
        selection
            .validate()
            .map_err(|e| super::invalid(&e.to_string()))?;
        let mut b = Builder { values: vec![] };
        let mut clauses = Vec::new();
        let f = selection.filters;
        for (column, value) in [
            ("user_id", f.user_id),
            ("api_key_id", f.api_key_id),
            ("logical_model_id", f.logical_model_id),
        ] {
            if let Some(value) = value {
                clauses.push(format!("r.{column}={}", b.number(value)));
            }
        }
        if f.user_id.is_some() {
            clauses.push("EXISTS (SELECT 1 FROM api_key a WHERE a.id=r.api_key_id AND a.user_id=r.user_id) AND EXISTS (SELECT 1 FROM users u WHERE u.id=r.user_id)".into());
        }
        if let Some(value) = f.protocol {
            clauses.push(format!("r.downstream_protocol={}", b.wire(value)?));
        }
        if let Some(value) = f.operation {
            clauses.push(format!("r.operation={}", b.wire(value)?));
        }
        if let Some(value) = f.status {
            clauses.push(format!("r.status={}", b.wire(value)?));
        }
        if let Some(value) = f.response_mode {
            clauses.push(format!("rd.actual_response_mode={}", b.wire(value)?));
        }
        if let Some(value) = f.source {
            clauses.push(match value {
            OperationsTrafficSource::FormalDiagnostic=>"dc.source='ADMIN_DIAGNOSTIC'".into(),
            OperationsTrafficSource::Traffic=>"dc.source IS NULL AND r.evidence_schema_version>=14".into(),
            OperationsTrafficSource::Unknown=>"((dc.source IS NOT NULL AND dc.source<>'ADMIN_DIAGNOSTIC') OR (dc.source IS NULL AND r.evidence_schema_version<14))".into(),
        });
        }
        if let Some(value) = f.primary_model_id {
            clauses.push(format!("EXISTS (SELECT 1 FROM request_execution_component p WHERE p.request_record_id=r.record_id AND p.component_role='PRIMARY' AND p.model_id={})",b.number(value)));
        }
        if let Some(value) = f.channel_api {
            clauses.push(format!("cs.api_id={}", b.wire(value)?));
        }
        if let Some(value) = f.failure_category {
            clauses.push(format!(
                "({})={}",
                super::failure_sql::expression(),
                b.wire(value)?
            ));
        }
        let mut component = vec!["e.request_record_id=r.record_id".to_owned()];
        if selection.view == OperationsView::Request {
            component.push("e.component_role='PRIMARY'".into());
        }
        for (column, value) in [
            ("model_id", f.physical_model_id),
            ("provider_id", f.provider_id),
        ] {
            if let Some(value) = value {
                component.push(format!("e.{column}={}", b.number(value)));
            }
        }
        let mut needs_component = false;
        if let Some(group) = group {
            match (selection.grouping, group) {
                (OperationsGrouping::Physical, OperationsGroup::Physical(id)) if id > 0 => {
                    component.push(format!("e.model_id={}", b.number(id)));
                    needs_component = true;
                }
                (OperationsGrouping::Logical, OperationsGroup::Logical(id)) if id > 0 => {
                    clauses.push(format!("r.logical_model_id={}", b.number(id)));
                }
                (OperationsGrouping::Logical, OperationsGroup::PhysicalDirect) => {
                    clauses.push("r.logical_model_id IS NULL".into());
                    component.push("e.model_id IS NOT NULL".into());
                    needs_component = true;
                }
                (_, OperationsGroup::Unknown) => {
                    if selection.grouping == OperationsGrouping::Logical {
                        clauses.push("r.logical_model_id IS NULL".into());
                    }
                    if selection.view == OperationsView::Request {
                        clauses.push("NOT EXISTS (SELECT 1 FROM request_execution_component p WHERE p.request_record_id=r.record_id AND p.component_role='PRIMARY' AND p.model_id IS NOT NULL)".into());
                    } else {
                        component.push("e.model_id IS NULL".into());
                        needs_component = true;
                    }
                }
                _ => return Err(super::invalid("record group does not match grouping")),
            }
        }
        let component = component.join(" AND ");
        if selection.view == OperationsView::Component
            || f.physical_model_id.is_some()
            || f.provider_id.is_some()
            || needs_component
        {
            clauses.push(format!(
                "EXISTS (SELECT 1 FROM request_execution_component e WHERE {component})"
            ));
        }
        Ok(Self {
            scope: Scope {
                predicate: if clauses.is_empty() {
                    "1=1".into()
                } else {
                    clauses.join(" AND ")
                },
                values: b.values,
            },
            component,
        })
    }
}
