use axum::{
    Json,
    body::Body,
    extract::{Path, Query, RawQuery, State, rejection::QueryRejection},
    http::{
        HeaderMap, HeaderValue, StatusCode,
        header::{
            ACCEPT_ENCODING, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_ENCODING, CONTENT_LENGTH,
            CONTENT_TYPE, RANGE,
        },
    },
    response::{IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use {
    crate::service::{
        admin::{
            cost_fact::{CostFactAdminError, CostFactView},
            request_record::{
                RequestArtifactContentReadError, RequestArtifactListReadError,
                RequestArtifactListView, RequestDiagnosticTimelineView, RequestRecordDetailView,
                RequestRecordListFiltersInput, RequestRecordListInput, RequestRecordListView,
                RequestRecordSourceFilter,
            },
        },
        app_state::{AppState, StateRouter},
        artifact::{ArtifactReadEncoding, ArtifactReadOpenError, ArtifactReadStreamError},
    },
    crate::utils::HttpResult,
    cyder_domain::enums::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation,
        RequestRecordStatus, RequestStreamMode, ResponseVisibility, UpstreamProtocol,
    },
    cyder_domain::logical_model::{RequestedModelNamespace, RequestedModelVariant},
    cyder_domain::request_evidence::v18::EVIDENCE_ENVELOPE_SCHEMA_VERSION_V18,
    cyder_domain::request_evidence::{
        ARTIFACT_SCHEMA_VERSION_V4, ArtifactContentEncodingV4, ArtifactContentTypeV4,
        ArtifactKindV4, ArtifactStorageBackendV4, EvidenceGapReason, RequestRecordId,
        TransformAction, TransformFailureOrigin, TransformProjectionOutcome, TransformReasonCode,
        TransformSegmentV3,
    },
};

use super::error::ManagerApiError;

mod artifact;
mod cost;
mod diagnostic;
mod record;

use artifact::{
    get_request_artifact_runtime, get_request_evidence_runtime,
    get_request_record_artifact_content, get_request_record_artifacts,
};
use cost::get_request_record_cost_facts;
use diagnostic::get_request_record_diagnostics;
use record::{get_request_record, list_request_records};

pub(super) fn create_request_record_router() -> StateRouter {
    StateRouter::new()
        .route(
            "/request-evidence/runtime",
            get(get_request_evidence_runtime),
        )
        .route(
            "/request-artifacts/runtime",
            get(get_request_artifact_runtime),
        )
        .route("/request-records", get(list_request_records))
        .route("/request-records/{request_id}", get(get_request_record))
        .route(
            "/request-records/{request_id}/cost-facts",
            get(get_request_record_cost_facts),
        )
        .route(
            "/request-records/{request_id}/artifacts",
            get(get_request_record_artifacts),
        )
        .route(
            "/request-records/{request_id}/artifacts/{artifact_kind}/content",
            get(get_request_record_artifact_content),
        )
        .route(
            "/request-records/{request_id}/diagnostics",
            get(get_request_record_diagnostics),
        )
}

#[cfg(test)]
mod tests;
