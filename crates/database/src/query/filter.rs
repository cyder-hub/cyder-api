use super::*;
use cyder_domain::{
    channel::{ChannelApiId, ChannelType},
    enums::{
        DownstreamProtocol, ProxyErrorCode, RequestOperation, RequestRecordStatus,
        ResponseVisibility,
    },
    statistics::{operations::*, quality::*},
};
use serde::{Serialize, de::DeserializeOwned};

/// All restrictions are applied to the root set before pagination and counting.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestFilters {
    pub operations: Option<OperationsSelection>,
    pub group: Option<OperationsGroup>,
    pub request_source: Option<String>,
    pub request_transform_status: Option<String>,
    pub response_transform_status: Option<String>,
    pub request_id: Option<String>,
    pub client_request_id: Option<String>,
    pub personal_owner: Option<i64>,
    pub user_id: Option<i64>,
    pub api_key_id: Option<i64>,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub channel_type: Option<String>,
    pub api_id: Option<String>,
    pub provider_credential_id: Option<i64>,
    pub logical_model_id: Option<i64>,
    pub requested_model_namespace: Option<String>,
    pub requested_model_variant: Option<String>,
    pub operation: Option<String>,
    pub status: Option<String>,
    pub downstream_protocol: Option<String>,
    pub visibility: Option<String>,
    pub error_code: Option<String>,
    pub received_at_from: Option<i64>,
    pub received_at_to: Option<i64>,
    pub total_duration_ms_min: Option<i64>,
    pub total_duration_ms_max: Option<i64>,
    pub money_metric: OperationsMoneyMetric,
    pub has_tool: Option<bool>,
    pub tool_model_id: Option<i64>,
    pub has_pricing_adjustment: Option<bool>,
}

#[derive(Clone)]
pub(crate) enum Bind {
    Number(i64),
    OptionalNumber(Option<i64>),
    Text(String),
}
#[derive(Clone, Default)]
pub(crate) struct Predicate {
    pub clauses: Vec<String>,
    pub values: Vec<Bind>,
}
impl Predicate {
    pub fn restrict_personal(&mut self, user_id: i64) -> Result<(), PersistenceError> {
        if user_id <= 0 {
            return Err(parameter("invalid User owner"));
        }
        let owner = self.number(user_id);
        self.clauses
            .push(format!("r.user_id={owner} AND r.request_source='STANDARD'"));
        Ok(())
    }

    pub fn number(&mut self, value: i64) -> String {
        self.values.push(Bind::Number(value));
        format!("${}", self.values.len())
    }
    pub fn text(&mut self, value: impl Into<String>) -> String {
        self.values.push(Bind::Text(value.into()));
        format!("${}", self.values.len())
    }
    fn wire<T: Serialize>(&mut self, value: T) -> Result<String, PersistenceError> {
        let value = serde_json::to_value(value).map_err(|_| invalid("invalid query enum"))?;
        Ok(self.text(
            value
                .as_str()
                .ok_or_else(|| invalid("invalid query enum"))?,
        ))
    }
    pub fn sql(&self) -> String {
        if self.clauses.is_empty() {
            "1=1".into()
        } else {
            self.clauses.join(" AND ")
        }
    }
}
fn closed<T: DeserializeOwned>(value: &Option<String>) -> Result<(), PersistenceError> {
    if let Some(value) = value {
        serde_json::from_value::<T>(serde_json::Value::String(value.clone()))
            .map_err(|_| parameter("invalid closed request filter"))?;
    }
    Ok(())
}
impl RequestFilters {
    pub(crate) fn predicate(&self, snapshot_at: i64) -> Result<Predicate, PersistenceError> {
        if snapshot_at < 0 {
            return Err(parameter("invalid request snapshot"));
        }
        for value in [
            self.user_id,
            self.api_key_id,
            self.provider_id,
            self.model_id,
            self.provider_credential_id,
            self.logical_model_id,
            self.tool_model_id,
        ]
        .into_iter()
        .flatten()
        {
            if value <= 0 {
                return Err(parameter("request identity must be positive"));
            }
        }
        for (min, max) in [
            (self.received_at_from, self.received_at_to),
            (self.total_duration_ms_min, self.total_duration_ms_max),
        ] {
            if min.is_some_and(|v| v < 0)
                || max.is_some_and(|v| v < 0)
                || min.zip(max).is_some_and(|(a, b)| a > b)
            {
                return Err(parameter("invalid request filter range"));
            }
        }
        closed::<cyder_domain::request_evidence::facts::TransformStatus>(
            &self.request_transform_status,
        )?;
        closed::<cyder_domain::request_evidence::facts::TransformStatus>(
            &self.response_transform_status,
        )?;
        closed::<ChannelType>(&self.channel_type)?;
        closed::<ChannelApiId>(&self.api_id)?;
        closed::<RequestOperation>(&self.operation)?;
        closed::<RequestRecordStatus>(&self.status)?;
        closed::<DownstreamProtocol>(&self.downstream_protocol)?;
        closed::<ResponseVisibility>(&self.visibility)?;
        closed::<ProxyErrorCode>(&self.error_code)?;
        if self
            .request_source
            .as_deref()
            .is_some_and(|v| !matches!(v, "STANDARD" | "ADMIN_DIAGNOSTIC"))
        {
            return Err(parameter("invalid request source"));
        }
        if let Some(id) = &self.request_id {
            cyder_domain::request_evidence::RequestRecordId::parse(id)
                .map_err(|_| parameter("invalid request UUID"))?;
        }
        let mut p = Predicate::default();
        let at = p.number(snapshot_at);
        p.clauses
            .push(format!("r.received_at<={at} AND r.persisted_at<={at}"));
        if let Some(user_id) = self.personal_owner {
            p.restrict_personal(user_id)?;
        }
        if self.user_id.is_some()
            || self
                .operations
                .is_some_and(|selection| selection.filters.user_id.is_some())
        {
            p.clauses.push("r.api_key_id IS NOT NULL".into());
        }
        for (column, value) in [
            ("r.user_id", self.user_id),
            ("r.api_key_id", self.api_key_id),
            ("r.provider_id", self.provider_id),
            ("r.model_id", self.model_id),
            ("r.provider_credential_id", self.provider_credential_id),
            ("r.logical_model_id", self.logical_model_id),
        ] {
            if let Some(value) = value {
                let bound = p.number(value);
                p.clauses.push(format!("{column}={bound}"));
            }
        }
        for (column, value) in [
            ("r.request_id", &self.request_id),
            ("r.client_request_id", &self.client_request_id),
            ("pv.channel_type", &self.channel_type),
            ("r.api_id", &self.api_id),
            ("r.operation", &self.operation),
            ("r.status", &self.status),
            ("r.downstream_protocol", &self.downstream_protocol),
            ("r.visibility", &self.visibility),
            ("r.error_code", &self.error_code),
            ("r.request_source", &self.request_source),
            ("d.request_transform_status", &self.request_transform_status),
            (
                "d.response_transform_status",
                &self.response_transform_status,
            ),
        ] {
            if let Some(value) = value {
                let bound = p.text(value.clone());
                p.clauses.push(format!("{column}={bound}"));
            }
        }
        for (column, operator, value) in [
            ("r.received_at", ">=", self.received_at_from),
            ("r.received_at", "<", self.received_at_to),
            ("r.total_duration_ms", ">=", self.total_duration_ms_min),
            ("r.total_duration_ms", "<=", self.total_duration_ms_max),
        ] {
            if let Some(value) = value {
                let bound = p.number(value);
                p.clauses.push(format!("{column}{operator}{bound}"));
            }
        }
        if let Some(id) = self.tool_model_id {
            let bound = p.number(id);
            p.clauses.push(format!("EXISTS(SELECT 1 FROM request_record_tool t JOIN model_version tmv ON tmv.id=t.model_version_id WHERE t.request_record_id=r.record_id AND tmv.model_id={bound})"));
        }
        if let Some(value) = self.has_tool {
            p.clauses.push(format!("{}EXISTS(SELECT 1 FROM request_record_tool t WHERE t.request_record_id=r.record_id)", if value { "" } else { "NOT " }));
        }
        if let Some(value) = self.has_pricing_adjustment {
            p.clauses.push(format!(
                "(d.pricing_flags&4){}0",
                if value { "<>" } else { "=" }
            ));
        }
        if let Some(value) = self.requested_model_namespace.as_deref() {
            p.clauses.push(
                match value {
                    "DIRECT" => "r.requested_model_name LIKE '%/%'",
                    "LOGICAL" => {
                        "r.requested_model_name<>'' AND r.requested_model_name NOT LIKE '%/%'"
                    }
                    "UNKNOWN" => "(r.requested_model_name IS NULL OR r.requested_model_name='')",
                    _ => return Err(parameter("invalid requested namespace")),
                }
                .into(),
            );
        }
        if let Some(value) = self.requested_model_variant.as_deref() {
            // The record keeps raw name and the actually resolved suffix. Base identity
            // follows from the runtime hyphen separator; no resolution guess.
            let known = "r.requested_model_name IS NOT NULL AND r.requested_model_name<>''";
            let suffix = "r.resolved_patch_suffix IS NOT NULL AND r.resolved_patch_suffix<>'' AND length(r.requested_model_name)>length(r.resolved_patch_suffix)+1 AND substr(r.requested_model_name,length(r.requested_model_name)-length(r.resolved_patch_suffix))='-' || r.resolved_patch_suffix";
            p.clauses.push(match value {"BASE"=>format!("({known} AND r.resolved_patch_suffix IS NULL)"),"SUFFIX"=>format!("({known} AND {suffix})"),"UNKNOWN"=>format!("(NOT ({known}) OR ({known} AND r.resolved_patch_suffix IS NOT NULL AND NOT ({suffix})))"),_=>return Err(parameter("invalid requested variant"))});
        }
        if let Some(selection) = self.operations {
            selection
                .validate()
                .map_err(|_| parameter("invalid operations selection"))?;
            let f = selection.filters;
            for (column, value) in [
                ("r.user_id", f.user_id),
                ("r.api_key_id", f.api_key_id),
                ("r.logical_model_id", f.logical_model_id),
                ("r.model_id", f.primary_model_id),
            ] {
                if let Some(value) = value {
                    let bound = p.number(value);
                    p.clauses.push(format!("{column}={bound}"));
                }
            }
            for (column, value) in [
                (
                    "r.downstream_protocol",
                    f.protocol.map(serde_json::to_value),
                ),
                ("r.operation", f.operation.map(serde_json::to_value)),
                ("r.status", f.status.map(serde_json::to_value)),
                (
                    "r.actual_response_mode",
                    f.response_mode.map(serde_json::to_value),
                ),
                ("r.api_id", f.channel_api.map(serde_json::to_value)),
            ] {
                if let Some(value) = value {
                    let value = value.map_err(|_| invalid("query enum"))?;
                    let bound = p.text(value.as_str().ok_or_else(|| invalid("query enum"))?);
                    p.clauses.push(format!("{column}={bound}"));
                }
            }
            if let Some(source) = f.source {
                p.clauses.push(
                    match source {
                        OperationsTrafficSource::Traffic => "r.request_source='STANDARD'",
                        OperationsTrafficSource::FormalDiagnostic => {
                            "r.request_source='ADMIN_DIAGNOSTIC'"
                        }
                        OperationsTrafficSource::Unknown => {
                            "r.request_source NOT IN ('STANDARD','ADMIN_DIAGNOSTIC')"
                        }
                    }
                    .into(),
                );
            }
            if let Some(category) = f.failure_category {
                let bound = p.wire(category)?;
                p.clauses
                    .push(format!("({})={bound}", failure_expression()));
            }
            let mut primary = vec!["1=1".to_owned()];
            let mut tool = vec!["1=1".to_owned()];
            for (pc, tc, value) in [
                ("r.model_id", "tmv.model_id", f.physical_model_id),
                (
                    "r.provider_id",
                    "COALESCE(tmv.provider_id,r.provider_id)",
                    f.provider_id,
                ),
            ] {
                if let Some(value) = value {
                    let bound = p.number(value);
                    primary.push(format!("{pc}={bound}"));
                    tool.push(format!("{tc}={bound}"));
                }
            }
            if let Some(group) = self.group {
                match (selection.grouping, group) {
                    (OperationsGrouping::Physical, OperationsGroup::Physical(id)) if id > 0 => {
                        let bound = p.number(id);
                        primary.push(format!("r.model_id={bound}"));
                        tool.push(format!("tmv.model_id={bound}"));
                    }
                    (OperationsGrouping::Physical, OperationsGroup::Unknown) => {
                        primary.push("r.model_id IS NULL".into());
                        tool.push("tmv.model_id IS NULL".into());
                    }
                    (OperationsGrouping::Logical, OperationsGroup::Logical(id)) if id > 0 => {
                        let bound = p.number(id);
                        p.clauses.push(format!("r.logical_model_id={bound}"));
                    }
                    (OperationsGrouping::Logical, OperationsGroup::PhysicalDirect) => {
                        p.clauses.push("r.logical_model_id IS NULL".into());
                        primary.push("r.model_id IS NOT NULL".into());
                        tool.push("tmv.model_id IS NOT NULL".into());
                    }
                    (OperationsGrouping::Logical, OperationsGroup::Unknown) => {
                        p.clauses.push("r.logical_model_id IS NULL".into());
                        primary.push("r.model_id IS NULL".into());
                        tool.push("tmv.model_id IS NULL".into());
                    }
                    _ => return Err(parameter("record group does not match grouping")),
                }
            }
            p.clauses.push(if selection.view == OperationsView::Request {
                format!("({})",primary.join(" AND "))
            } else {
                format!("(({}) OR EXISTS(SELECT 1 FROM request_record_tool t LEFT JOIN model_version tmv ON tmv.id=t.model_version_id WHERE t.request_record_id=r.record_id AND ({})))",primary.join(" AND "),tool.join(" AND "))
            });
        } else if self.group.is_some() {
            return Err(parameter("group requires operations selection"));
        }
        Ok(p)
    }
}

// Project the same closed domain classifier onto native ordinary facts. This
// expression can also be shared by the statistics reader during its own task.
pub(crate) fn failure_expression() -> String {
    fn category(code: Option<ProxyErrorCode>, failed: bool, http: Option<u16>) -> String {
        let value = classify_quality_failure(QualityFailureEvidence {
            status: RequestRecordStatus::Error,
            code,
            dispatched: Some(failed),
            upstream_outcome: Some(if failed {
                cyder_domain::enums::UpstreamOutcome::Failed
            } else {
                cyder_domain::enums::UpstreamOutcome::NotDispatched
            }),
            upstream_http_status: http,
            user_known: true,
            primary_model_known: false,
        })
        .unwrap()
        .category;
        serde_json::to_value(value)
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    }
    let branch = |code| {
        let base = category(code, false, None);
        let fallback = category(code, true, None);
        let ranges = [
            ("r.upstream_http_status IN (401,403)", 401),
            ("r.upstream_http_status=429", 429),
            ("r.upstream_http_status=408", 408),
            ("r.upstream_http_status=504", 504),
            ("r.upstream_http_status BETWEEN 500 AND 599", 500),
            ("r.upstream_http_status BETWEEN 400 AND 499", 400),
            ("r.upstream_http_status BETWEEN 100 AND 399", 100),
        ];
        let cases = ranges
            .into_iter()
            .map(|(predicate, http)| {
                format!(
                    "WHEN {predicate} THEN '{}'",
                    category(code, true, Some(http))
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        format!(
            "CASE WHEN r.upstream_request_sent_after_ms IS NOT NULL AND r.upstream_outcome IN ('FAILED','INDETERMINATE') THEN CASE {cases} ELSE '{fallback}' END ELSE '{base}' END"
        )
    };
    let codes = ProxyErrorCode::ALL
        .into_iter()
        .map(|code| {
            format!(
                "WHEN r.error_code='{}' THEN {}",
                code.as_str(),
                branch(Some(code))
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "CASE WHEN r.status='SUCCESS' THEN NULL WHEN r.status='CANCELLED' THEN 'CANCELLED' ELSE CASE {codes} ELSE {} END END",
        branch(None)
    )
}
