use crate::{
    controller::ManagerApiError,
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        operation_audit::{OperationAuditServiceError, VerifiedOperationActor},
    },
    utils::HttpResult,
};
use axum::{
    extract::{Extension, Path, Query, State, rejection::QueryRejection},
    http::StatusCode,
    routing::get,
};
use cyder_database::operation_audit::{
    OperationAuditCursor, OperationAuditDetail, OperationAuditFilters, OperationAuditOptions,
    OperationAuditPage,
};
use cyder_domain::{
    operation_audit::{OperationId, OperationKind, OperationPhase, OperationResult, TargetKind},
    request_evidence::RequestRecordId,
};
use serde::Deserialize;
use std::sync::Arc;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadQuery {
    from_ms: Option<i64>,
    to_ms: Option<i64>,
    actor_user_id: Option<i64>,
    kind: Option<OperationKind>,
    target_kind: Option<TargetKind>,
    target: Option<String>,
    phase: Option<OperationPhase>,
    result: Option<OperationResult>,
    parent_operation_id: Option<i64>,
    request_id: Option<String>,
    limit: Option<i64>,
    cursor: Option<String>,
}
impl ReadQuery {
    fn filters(&self) -> Result<OperationAuditFilters, ManagerApiError> {
        Ok(OperationAuditFilters {
            from_ms: self.from_ms,
            to_ms: self.to_ms,
            actor_user_id: self.actor_user_id,
            kind: self.kind,
            target_kind: self.target_kind,
            target: self
                .target
                .as_deref()
                .map(OperationAuditFilters::decode_target)
                .transpose()
                .map_err(|_| ManagerApiError::ParamInvalid(None))?,
            phase: self.phase,
            result: self.result,
            parent_operation_id: self
                .parent_operation_id
                .map(OperationId::new)
                .transpose()
                .map_err(|_| ManagerApiError::ParamInvalid(None))?,
            request_id: self
                .request_id
                .as_deref()
                .map(RequestRecordId::parse)
                .transpose()
                .map_err(|_| ManagerApiError::ParamInvalid(None))?,
        })
    }
}
fn failure(error: OperationAuditServiceError) -> ManagerApiError {
    match error {
        OperationAuditServiceError::Domain(
            cyder_domain::operation_audit::OperationAuditError::Forbidden,
        ) => ManagerApiError::Forbidden(None),
        OperationAuditServiceError::Domain(_)
        | OperationAuditServiceError::Repository(
            cyder_database::operation_audit::OperationAuditRepositoryError::Domain(_),
        ) => ManagerApiError::ParamInvalid(None),
        _ => ManagerApiError::StoreError(None),
    }
}
async fn list(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    query: Result<Query<ReadQuery>, QueryRejection>,
) -> Result<HttpResult<OperationAuditPage>, ManagerApiError> {
    let Query(query) = query.map_err(|_| ManagerApiError::ParamInvalid(None))?;
    let cursor = query
        .cursor
        .as_deref()
        .map(OperationAuditCursor::decode)
        .transpose()
        .map_err(|_| ManagerApiError::ParamInvalid(None))?;
    state
        .operation_audit()
        .list(&actor, query.filters()?, cursor, query.limit.unwrap_or(50))
        .await
        .map(HttpResult::new)
        .map_err(failure)
}
async fn options(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    query: Result<Query<ReadQuery>, QueryRejection>,
) -> Result<HttpResult<OperationAuditOptions>, ManagerApiError> {
    let Query(query) = query.map_err(|_| ManagerApiError::ParamInvalid(None))?;
    if query.cursor.is_some() || query.limit.is_some() {
        return Err(ManagerApiError::ParamInvalid(None));
    }
    state
        .operation_audit()
        .options(&actor, query.filters()?)
        .await
        .map(HttpResult::new)
        .map_err(failure)
}
async fn detail(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(id): Path<String>,
) -> Result<HttpResult<OperationAuditDetail>, ManagerApiError> {
    let id = id
        .parse::<i64>()
        .ok()
        .and_then(|v| OperationId::new(v).ok())
        .ok_or(ManagerApiError::NotFound(None))?;
    state
        .operation_audit()
        .detail(&actor, id)
        .await
        .map_err(failure)?
        .map(HttpResult::new)
        .ok_or(ManagerApiError::NotFound(None))
}
pub(super) fn create_operation_audit_router() -> StateRouter {
    create_state_router()
        .route("/operation-records", get(list))
        .route("/operation-records/options", get(options))
        .route("/operation-records/{id}", get(detail))
        .method_not_allowed_fallback(|| async { StatusCode::NOT_FOUND })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn operation_records_openapi_has_only_closed_read_routes_and_native_categories() {
        let doc: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/manager-operation-audit.openapi.yaml"
        ))
        .unwrap();
        assert_eq!(doc["paths"].as_mapping().unwrap().len(), 3);
        for path in [
            "/api/admin/operation-records",
            "/api/admin/operation-records/options",
            "/api/admin/operation-records/{id}",
        ] {
            let methods = doc["paths"][path].as_mapping().unwrap();
            assert_eq!(methods.len(), 1);
            assert!(methods.contains_key(serde_yaml::Value::String("get".into())));
        }
        let schema = &doc["components"]["schemas"];
        let kinds = OperationKind::ALL
            .iter()
            .map(|v| {
                serde_json::to_value(v)
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            schema["OperationKind"]["enum"]
                .as_sequence()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect::<std::collections::BTreeSet<_>>(),
            kinds
        );
        assert_eq!(
            schema["Page"]["properties"]["items"]["maxItems"].as_i64(),
            Some(100)
        );
        assert_eq!(
            doc["components"]["parameters"]["limit"]["schema"]["default"].as_i64(),
            Some(50)
        );
        for (_, s) in schema.as_mapping().unwrap() {
            if s["type"].as_str() == Some("object")
                && s["required"]
                    .as_sequence()
                    .is_some_and(|fields| fields.iter().any(|v| v.as_str() == Some("kind")))
            {
                assert_eq!(s["additionalProperties"].as_bool(), Some(false));
            }
        }
        let wallet = schema["SummaryWallet"]["properties"]["operation"]["enum"]
            .as_sequence()
            .unwrap();
        assert!(wallet.iter().any(|v| v.as_str() == Some("SET_TO")));
        assert_eq!(
            schema["SummaryWallet"]["properties"]["amount_picos"]["type"].as_str(),
            Some("string")
        );
        assert_eq!(
            schema["SummaryFx"]["properties"]["rate_numerator"]["anyOf"][0]["type"].as_str(),
            Some("string")
        );
        let artifact = schema["TargetRequestArtifact"]["properties"]["artifact_kind"]["enum"]
            .as_sequence()
            .unwrap();
        assert_eq!(artifact.len(), 4);
        assert!(
            artifact
                .iter()
                .any(|v| v.as_str() == Some("DOWNSTREAM_RESPONSE"))
        );
        let scenes = schema["SummaryModel"]["properties"]["billing_scene"]["anyOf"][0]["enum"]
            .as_sequence()
            .unwrap();
        assert_eq!(scenes.len(), cyder_domain::model::BillingScene::ALL.len());
        assert!(
            schema["Actor"]["properties"]["identity"]["properties"]
                .as_mapping()
                .unwrap()
                .len()
                == 2
        );
    }
}
