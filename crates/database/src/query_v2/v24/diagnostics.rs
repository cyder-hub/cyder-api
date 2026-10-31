use super::*;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use cyder_domain::{
    canonical::{CanonicalJsonCodec, MAX_CANONICAL_JSON_DEPTH},
    request_evidence::v24::{DetailV22, DiagnosticUnavailableReasonV24, MAX_TERMINAL_V24_BYTES},
};
use cyder_domain::{
    enums::{ProxyErrorCode, RequestRecordStatus},
    request_evidence::{TransformPhase, v23::*},
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use serde::Serialize;
use serde::de::DeserializeOwned;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticAvailability {
    HistoricalNotCollected,
    Complete,
    Partial,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticReadReason {
    CollectionFailed,
    ObservationFailed,
    EncodingFailed,
    MissingSavedDiagnostic,
    InvalidSavedDiagnostic,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiagnosticSideView {
    pub availability: DiagnosticAvailability,
    pub unavailable_reason: Option<DiagnosticReadReason>,
    pub events: Vec<DiagnosticEventView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiagnosticEventView {
    pub phase: TransformPhase,
    pub semantic_object: cyder_domain::request_evidence::TransformSemanticUnit,
    pub action: TransformEventActionV23,
    pub reason_code: cyder_domain::request_evidence::TransformReasonCode,
    pub impact: TransformEventImpactV23,
    pub occurrence_count: String,
    pub parameters: DiagnosticParametersView,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiagnosticParametersView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_protocol: Option<cyder_domain::enums::DownstreamProtocol>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_protocol: Option<cyder_domain::enums::DownstreamProtocol>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_count: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_count: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_bytes: Option<String>,
}

impl From<TransformEventV23> for DiagnosticEventView {
    fn from(event: TransformEventV23) -> Self {
        let p = event.parameters;
        Self {
            phase: event.phase,
            semantic_object: event.semantic_object,
            action: event.action,
            reason_code: event.reason_code,
            impact: event.impact,
            occurrence_count: event.occurrence_count.to_string(),
            parameters: DiagnosticParametersView {
                source_protocol: p.source_protocol,
                target_protocol: p.target_protocol,
                default_max_tokens: p.default_max_tokens,
                input_count: p.input_count.map(|v| v.to_string()),
                output_count: p.output_count.map(|v| v.to_string()),
                observed_bytes: p.observed_bytes.map(|v| v.to_string()),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestTransformDiagnostics {
    pub request: DiagnosticSideView,
    pub response: DiagnosticSideView,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct RequestDiagnosticFacts {
    pub record_format_version: u32,
    pub request_id: String,
    pub request_source: RequestSourceV23,
    pub status: RequestRecordStatus,
    pub error_code: Option<ProxyErrorCode>,
    pub request_transform_status: TransformStatusV23,
    pub response_transform_status: TransformStatusV23,
    pub detail: DetailV22,
    pub transform: RequestTransformDiagnostics,
}

#[derive(QueryableByName)]
struct DiagnosticRow {
    #[diesel(sql_type = BigInt)]
    record_format_version: i64,
    #[diesel(sql_type = Text)]
    request_id: String,
    #[diesel(sql_type = Text)]
    request_source: String,
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = Nullable<Text>)]
    error_code: Option<String>,
    #[diesel(sql_type = Text)]
    request_transform_status: String,
    #[diesel(sql_type = Text)]
    response_transform_status: String,
    #[diesel(sql_type = Text)]
    detail_json: String,
    #[diesel(sql_type = Nullable<Text>)]
    diagnostic_json: Option<String>,
}

fn closed<T: DeserializeOwned>(value: String) -> Result<T, PersistenceError> {
    serde_json::from_value(serde_json::Value::String(value))
        .map_err(|_| invalid("invalid closed diagnostic column"))
}

impl DiagnosticRow {
    fn decode(self) -> Result<RequestDiagnosticFacts, PersistenceError> {
        if self.record_format_version != 24 {
            return Err(invalid("unsupported record format"));
        }
        let codec =
            CanonicalJsonCodec::try_new(MAX_TERMINAL_V24_BYTES, MAX_CANONICAL_JSON_DEPTH).unwrap();
        let detail = codec
            .decode::<serde_json::Value>(self.detail_json.as_bytes())
            .map_err(|_| invalid("invalid closed detail JSON"))?;
        if !detail.is_object() {
            return Err(invalid("invalid closed detail JSON"));
        }
        let request_status = closed(self.request_transform_status)?;
        let response_status = closed(self.response_transform_status)?;
        Ok(RequestDiagnosticFacts {
            record_format_version: self.record_format_version as u32,
            request_id: self.request_id,
            request_source: closed(self.request_source)?,
            status: closed(self.status)?,
            error_code: self.error_code.map(closed).transpose()?,
            request_transform_status: request_status,
            response_transform_status: response_status,
            detail: serde_json::from_value(detail)
                .map_err(|_| invalid("invalid closed detail JSON"))?,
            transform: project_diagnostics(self.diagnostic_json.as_deref()),
        })
    }
}

fn unavailable(reason: DiagnosticReadReason) -> DiagnosticSideView {
    DiagnosticSideView {
        availability: DiagnosticAvailability::Unavailable,
        unavailable_reason: Some(reason),
        events: vec![],
    }
}

fn project_side(value: &serde_json::Value, request: bool) -> DiagnosticSideView {
    let invalid = DiagnosticReadReason::InvalidSavedDiagnostic;
    let Some(object) = value.as_object() else {
        return unavailable(invalid);
    };
    if object
        .keys()
        .any(|k| !matches!(k.as_str(), "events" | "unavailable_reason"))
    {
        return unavailable(invalid);
    }
    let Some(events) = value["events"].as_array() else {
        return unavailable(invalid);
    };
    if object
        .get("unavailable_reason")
        .and_then(serde_json::Value::as_str)
        == Some("HISTORICAL_NOT_COLLECTED")
    {
        return if events.is_empty() {
            DiagnosticSideView {
                availability: DiagnosticAvailability::HistoricalNotCollected,
                unavailable_reason: None,
                events: vec![],
            }
        } else {
            unavailable(invalid)
        };
    }
    let mut reason = match object.get("unavailable_reason") {
        None | Some(serde_json::Value::Null) => None,
        Some(value) => Some(
            match serde_json::from_value::<DiagnosticUnavailableReasonV24>(value.clone()) {
                Ok(DiagnosticUnavailableReasonV24::CollectionFailed) => {
                    DiagnosticReadReason::CollectionFailed
                }
                Ok(DiagnosticUnavailableReasonV24::ObservationFailed) => {
                    DiagnosticReadReason::ObservationFailed
                }
                Ok(DiagnosticUnavailableReasonV24::EncodingFailed) => {
                    DiagnosticReadReason::EncodingFailed
                }
                Ok(DiagnosticUnavailableReasonV24::HistoricalNotCollected) | Err(_) => invalid,
            },
        ),
    };
    let mut collector = TransformEventCollectorV23::default();
    for value in events {
        // Serde also accepts struct sequences; saved safe events require objects.
        let event = if value.is_object() && value["parameters"].is_object() {
            serde_json::from_value::<TransformEventV23>(value.clone()).ok()
        } else {
            None
        };
        let valid = event.is_some_and(|event| {
            matches!(
                event.phase,
                TransformPhase::RequestDecode | TransformPhase::RequestEncode
            ) == request
                && collector.record(event).is_ok()
        });
        if !valid {
            reason = Some(invalid);
        }
    }
    let events = collector.into_events();
    DiagnosticSideView {
        availability: match (reason.is_some(), events.is_empty()) {
            (false, _) => DiagnosticAvailability::Complete,
            (true, false) => DiagnosticAvailability::Partial,
            (true, true) => DiagnosticAvailability::Unavailable,
        },
        unavailable_reason: reason,
        events: events.into_iter().map(Into::into).collect(),
    }
}

pub(super) fn project_diagnostics(raw: Option<&str>) -> RequestTransformDiagnostics {
    let both = |side: DiagnosticSideView| RequestTransformDiagnostics {
        request: side.clone(),
        response: side,
    };
    let Some(raw) = raw else {
        return both(unavailable(DiagnosticReadReason::MissingSavedDiagnostic));
    };
    let codec =
        CanonicalJsonCodec::try_new(MAX_TERMINAL_V24_BYTES, MAX_CANONICAL_JSON_DEPTH).unwrap();
    let Ok(value) = codec.decode::<serde_json::Value>(raw.as_bytes()) else {
        return both(unavailable(DiagnosticReadReason::InvalidSavedDiagnostic));
    };
    let Some(object) = value.as_object() else {
        return both(unavailable(DiagnosticReadReason::InvalidSavedDiagnostic));
    };
    if object
        .keys()
        .any(|k| !matches!(k.as_str(), "request" | "response"))
    {
        return both(unavailable(DiagnosticReadReason::InvalidSavedDiagnostic));
    }
    RequestTransformDiagnostics {
        request: project_side(&value["request"], true),
        response: project_side(&value["response"], false),
    }
}

impl RequestQueryRepositoryV24 {
    pub async fn get_diagnostics(
        database: &DatabaseRuntime,
        request_id: String,
    ) -> Result<RequestDiagnosticFacts, PersistenceError> {
        cyder_domain::request_evidence::RequestRecordId::parse(&request_id)
            .map_err(|_| parameter("invalid request UUID"))?;
        let budget = database.clone();
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            let len=|column:&str|if postgres{format!("octet_length({column})")}else{format!("length(CAST({column} AS BLOB))")};
            let detail_len=len("d.detail_json");let diagnostic_len=len("d.diagnostic_json");
            let sql=format!("SELECT r.request_id,r.request_source,r.status,r.error_code,d.record_format_version,d.request_transform_status,d.response_transform_status,CASE WHEN {detail_len}<={} THEN d.detail_json ELSE NULL END AS detail_json,CASE WHEN {diagnostic_len}<={} THEN d.diagnostic_json WHEN d.diagnostic_json IS NULL THEN NULL ELSE '{{}}' END AS diagnostic_json FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.request_id=$1",MAX_TERMINAL_V24_BYTES,MAX_TERMINAL_V24_BYTES);
            async_db_execute!(connection as conn, no_models, {
                crate::runtime::query_read::QueryReadScope::check_current(&budget)?;
                crate::runtime::query_read::before_statement(&mut **conn).await?;
                let row = diesel_async::RunQueryDsl::get_result::<DiagnosticRow>(
                    diesel::sql_query(sql)
                        .bind::<Text,_>(request_id),
                    &mut **conn,
                ).await.optional()?.ok_or(PersistenceError::NotFound(None))?;
                row.decode()
            })
        })).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::request_evidence::{TransformReasonCode, TransformSemanticUnit};
    use serde_json::{Value, json};
    use std::num::NonZeroU64;

    fn event() -> Value {
        serde_json::to_value(TransformEventV23 {
            phase: TransformPhase::RequestEncode,
            semantic_object: TransformSemanticUnit::RequestEnvelope,
            action: TransformEventActionV23::Supplement,
            reason_code: TransformReasonCode::SyntheticAnthropicMaxTokens,
            impact: TransformEventImpactV23::Equivalent,
            occurrence_count: NonZeroU64::new(3).unwrap(),
            parameters: TransformSafeParametersV23 {
                default_max_tokens: Some(1024),
                ..Default::default()
            },
        })
        .unwrap()
    }
    fn read(request: Value) -> RequestTransformDiagnostics {
        project_diagnostics(Some(
            &json!({"request":request,"response":{"events":[]}}).to_string(),
        ))
    }

    #[test]
    fn historical_empty_missing_and_failed_collection_are_distinct() {
        let old = project_diagnostics(Some(
            r#"{"request":{"events":[],"unavailable_reason":"HISTORICAL_NOT_COLLECTED"},"response":{"events":[],"unavailable_reason":"HISTORICAL_NOT_COLLECTED"}}"#,
        ));
        assert_eq!(
            old.request.availability,
            DiagnosticAvailability::HistoricalNotCollected
        );
        assert_eq!(
            old.response.availability,
            DiagnosticAvailability::HistoricalNotCollected
        );
        let missing = project_diagnostics(None);
        assert_eq!(
            missing.request.unavailable_reason,
            Some(DiagnosticReadReason::MissingSavedDiagnostic)
        );
        assert_eq!(
            missing.request.availability,
            DiagnosticAvailability::Unavailable
        );
        let empty = read(json!({"events":[]}));
        assert_eq!(empty.request.availability, DiagnosticAvailability::Complete);
        assert!(empty.request.events.is_empty());
        assert_eq!(read(json!({"events":[],"unavailable_reason":null})), empty);
        let partial = read(json!({"events":[event()],"unavailable_reason":"COLLECTION_FAILED"}));
        assert_eq!(
            partial.request.availability,
            DiagnosticAvailability::Partial
        );
        assert_eq!(partial.request.events.len(), 1);
        assert_eq!(
            partial.request.unavailable_reason,
            Some(DiagnosticReadReason::CollectionFailed)
        );
        let failed = read(json!({"events":[],"unavailable_reason":"ENCODING_FAILED"}));
        assert_eq!(
            failed.request.availability,
            DiagnosticAvailability::Unavailable
        );
        assert_eq!(
            failed.response.availability,
            DiagnosticAvailability::Complete
        );
    }

    #[test]
    fn invalid_events_never_release_arbitrary_content_and_keep_other_safe_events() {
        let original = event();
        let mut invalid = vec![json!(["SECRET"]), json!(null)];
        for (field, value) in [
            ("phase", json!("RESPONSE_ENCODE")),
            ("action", json!("SECRET_ARBITRARY_ACTION")),
            ("impact", json!("SEMANTIC_LOSS")),
            ("occurrence_count", json!(0)),
            ("reason_code", json!("SECRET_ARBITRARY_REASON")),
            ("parameters", json!({"prompt":"SECRET_PROMPT"})),
            ("parameters", json!({"input_count":-1})),
            ("parameters", json!({"source_protocol":"SECRET_PROTOCOL"})),
            ("parameters", json!([])),
            ("body", json!("SECRET_BODY")),
        ] {
            let mut bad = original.clone();
            bad[field] = value;
            invalid.push(bad);
        }
        for bad in invalid {
            let result = read(json!({"events":[original.clone(),bad]}));
            assert_eq!(result.request.availability, DiagnosticAvailability::Partial);
            assert_eq!(result.request.events.len(), 1);
            assert_eq!(result.request.events[0].occurrence_count, "3");
            assert_eq!(
                result.request.unavailable_reason,
                Some(DiagnosticReadReason::InvalidSavedDiagnostic)
            );
            assert_eq!(
                result.response.availability,
                DiagnosticAvailability::Complete
            );
            assert!(!serde_json::to_string(&result).unwrap().contains("SECRET"));
        }
    }

    #[test]
    fn malformed_group_keeps_other_side_and_unsafe_document_is_unavailable() {
        for group in [
            json!({"events":[],"prompt":"SECRET"}),
            json!({"events":null}),
            json!([[]]),
        ] {
            let result = read(group);
            assert_eq!(
                result.request.availability,
                DiagnosticAvailability::Unavailable
            );
            assert_eq!(
                result.response.availability,
                DiagnosticAvailability::Complete
            );
        }
        for raw in [
            "not-json",
            "[]",
            r#"{"request":{},"request":{}}"#,
            r#"{"request":{"events":[]},"response":{"events":[]},"body":"SECRET"}"#,
        ] {
            let result = project_diagnostics(Some(raw));
            assert_eq!(
                result.request.availability,
                DiagnosticAvailability::Unavailable
            );
            assert_eq!(
                result.response.availability,
                DiagnosticAvailability::Unavailable
            );
            assert!(!serde_json::to_string(&result).unwrap().contains("SECRET"));
        }
    }

    #[test]
    fn exact_counts_merge_without_truncation_and_overflow_keeps_prior_evidence() {
        let mut large = event();
        large["occurrence_count"] = json!(u64::MAX);
        large["parameters"]["input_count"] = json!(u64::MAX);
        let result = read(json!({"events":[large.clone(),large]}));
        assert_eq!(result.request.availability, DiagnosticAvailability::Partial);
        assert_eq!(
            result.request.events[0].occurrence_count,
            u64::MAX.to_string()
        );
        assert_eq!(
            result.request.events[0].parameters.input_count.as_deref(),
            Some("18446744073709551615")
        );
        let events = (0..300)
            .map(|i| {
                let mut e = event();
                e["parameters"]["input_count"] = json!(i);
                e
            })
            .collect::<Vec<_>>();
        let result = read(json!({"events":events}));
        assert_eq!(
            result.request.availability,
            DiagnosticAvailability::Complete
        );
        assert_eq!(result.request.events.len(), 300);
        let result = read(json!({"events":[event(),event()]}));
        assert_eq!(result.request.events[0].occurrence_count, "6");
    }
}
