use super::*;

const X_CONTENT_TYPE_OPTIONS: &str = "x-content-type-options";
#[derive(Serialize, Debug, PartialEq, Eq)]
pub(super) struct RequestArtifactRuntimeResponse {
    artifact_schema_version: u32,
    backend: ArtifactStorageBackendV4,
    lifecycle: &'static str,
    accepting: bool,
    backend_errors_by_class: BTreeMap<&'static str, u64>,
    last_backend_error_class: Option<&'static str>,
    last_error_at: Option<i64>,
    last_recovery_at: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(super) struct RequestEvidenceRuntimeResponse {
    evidence_schema_version: u32,
    lifecycle: &'static str,
    accepting: bool,
    degraded: bool,
    queue_capacity: usize,
    queue_depth: usize,
    queue_high_water: usize,
    max_buffered_bytes: usize,
    buffered_bytes: usize,
    buffered_bytes_high_water: usize,
    admission_waiters: usize,
    admission_waiters_high_water: usize,
    in_flight: usize,
    in_flight_high_water: usize,
    enqueued: u64,
    inserted: u64,
    already_persisted: u64,
    conflicts: u64,
    retry_attempts: u64,
    retry_exhausted: u64,
    permanent_failures: u64,
    gap_total: u64,
    gaps_by_reason: BTreeMap<&'static str, u64>,
    notification_pending: usize,
    notification_completed: u64,
    notification_deferred: u64,
    notification_failed: u64,
    finalizations_active: usize,
    finalizations_high_water: usize,
    worker_panics: u64,
    last_success_at: Option<i64>,
    last_error_at: Option<i64>,
    last_recovery_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RequestArtifactApiError {
    InvalidRequest,
    InvalidKind,
    RecordNotFound,
    StageNotFormed,
    CaptureFailed,
    Missing,
    Corrupt,
    EncodingNotAcceptable,
    RangeNotSupported,
    StorageUnavailable,
    AuditUnavailable,
    EvidenceInconsistent,
}

impl RequestArtifactApiError {
    const fn contract(self) -> (StatusCode, u16, &'static str) {
        match self {
            Self::InvalidRequest => (StatusCode::BAD_REQUEST, 1001, "request params invalid"),
            Self::InvalidKind => (StatusCode::BAD_REQUEST, 1301, "artifact kind is invalid"),
            Self::RecordNotFound => (StatusCode::NOT_FOUND, 1302, "request record was not found"),
            Self::StageNotFormed => (
                StatusCode::NOT_FOUND,
                1303,
                "request artifact stage was not formed",
            ),
            Self::CaptureFailed => (
                StatusCode::CONFLICT,
                1304,
                "request artifact capture failed",
            ),
            Self::Missing => (
                StatusCode::CONFLICT,
                1305,
                "request artifact object is missing",
            ),
            Self::Corrupt => (
                StatusCode::CONFLICT,
                1306,
                "request artifact object is corrupt",
            ),
            Self::EncodingNotAcceptable => (
                StatusCode::NOT_ACCEPTABLE,
                1307,
                "no acceptable request artifact content encoding is available",
            ),
            Self::RangeNotSupported => (
                StatusCode::RANGE_NOT_SATISFIABLE,
                1308,
                "request artifact range requests are not supported",
            ),
            Self::StorageUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                1309,
                "request artifact storage is unavailable",
            ),
            Self::AuditUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                1312,
                "request artifact access record is unavailable",
            ),
            Self::EvidenceInconsistent => (
                StatusCode::SERVICE_UNAVAILABLE,
                1311,
                "request artifact evidence is inconsistent",
            ),
        }
    }
}

impl From<ArtifactReadOpenError> for RequestArtifactApiError {
    fn from(error: ArtifactReadOpenError) -> Self {
        match error {
            ArtifactReadOpenError::RecordNotFound => Self::RecordNotFound,
            ArtifactReadOpenError::StageNotFormed { .. } => Self::StageNotFormed,
            ArtifactReadOpenError::CaptureFailed(_) => Self::CaptureFailed,
            ArtifactReadOpenError::Missing => Self::Missing,
            ArtifactReadOpenError::Corrupt => Self::Corrupt,
            ArtifactReadOpenError::StorageUnavailable => Self::StorageUnavailable,
        }
    }
}

impl IntoResponse for RequestArtifactApiError {
    fn into_response(self) -> Response {
        let (status, code, msg) = self.contract();
        let mut response = (
            status,
            Json(serde_json::json!({ "code": code, "msg": msg })),
        )
            .into_response();
        apply_artifact_common_headers(response.headers_mut());
        response
    }
}

fn apply_artifact_common_headers(headers: &mut HeaderMap) {
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
}

pub(super) fn parse_artifact_kind(value: &str) -> Result<ArtifactKindV4, RequestArtifactApiError> {
    match value {
        "downstream-request" => Ok(ArtifactKindV4::DownstreamRequest),
        "upstream-request" => Ok(ArtifactKindV4::UpstreamRequest),
        "upstream-response" => Ok(ArtifactKindV4::UpstreamResponse),
        "downstream-response" => Ok(ArtifactKindV4::DownstreamResponse),
        _ => Err(RequestArtifactApiError::InvalidKind),
    }
}

fn map_artifact_read_open_error(
    error: ArtifactReadOpenError,
    request_id: &RequestRecordId,
    artifact_kind: ArtifactKindV4,
) -> RequestArtifactApiError {
    let ArtifactReadOpenError::StageNotFormed {
        operation: _,
        actual_response_mode,
        downstream_http_status: _,
    } = error
    else {
        return error.into();
    };
    if artifact_kind.is_response() && actual_response_mode == ActualResponseMode::Streaming {
        return RequestArtifactApiError::EvidenceInconsistent;
    }
    if artifact_kind == ArtifactKindV4::DownstreamResponse
        && actual_response_mode == ActualResponseMode::NonStreaming
    {
        crate::warn_event!(
            "artifact.evidence_inconsistent",
            request_id = request_id.as_str(),
            artifact_kind = artifact_kind.as_str(),
            actual_response_mode = actual_response_mode.as_str(),
        );
        return RequestArtifactApiError::EvidenceInconsistent;
    }
    RequestArtifactApiError::StageNotFormed
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct AcceptedArtifactEncodings {
    gzip: Option<u16>,
    wildcard: Option<u16>,
}

impl AcceptedArtifactEncodings {
    fn observe(slot: &mut Option<u16>, quality: u16) {
        *slot = Some(slot.map_or(quality, |current| current.max(quality)));
    }

    fn parse(headers: &HeaderMap) -> Result<Self, RequestArtifactApiError> {
        let mut accepted = Self::default();
        for value in headers.get_all(ACCEPT_ENCODING) {
            let value = value
                .to_str()
                .map_err(|_| RequestArtifactApiError::EncodingNotAcceptable)?;
            for item in value.split(',') {
                let mut parts = item.split(';');
                let coding = parts.next().unwrap_or_default().trim();
                if coding.is_empty() {
                    continue;
                }
                let mut quality = 1_000;
                for parameter in parts {
                    let Some((name, raw_value)) = parameter.trim().split_once('=') else {
                        continue;
                    };
                    if name.trim().eq_ignore_ascii_case("q") {
                        quality = parse_encoding_quality(raw_value.trim()).unwrap_or(0);
                    }
                }
                if coding.eq_ignore_ascii_case("gzip") {
                    Self::observe(&mut accepted.gzip, quality);
                } else if coding == "*" {
                    Self::observe(&mut accepted.wildcard, quality);
                }
            }
        }
        Ok(accepted)
    }

    fn negotiate(self, header_present: bool) -> Option<ArtifactReadEncoding> {
        if !header_present {
            return Some(ArtifactReadEncoding::Gzip);
        }
        let gzip_accepted = self.gzip.map_or_else(
            || self.wildcard.is_some_and(|quality| quality > 0),
            |quality| quality > 0,
        );
        gzip_accepted.then_some(ArtifactReadEncoding::Gzip)
    }
}

fn parse_encoding_quality(value: &str) -> Option<u16> {
    let quality = value.parse::<f32>().ok()?;
    if !quality.is_finite() || !(0.0..=1.0).contains(&quality) {
        return None;
    }
    Some((quality * 1_000.0).round() as u16)
}

pub(super) fn negotiate_artifact_encoding(
    headers: &HeaderMap,
) -> Result<ArtifactReadEncoding, RequestArtifactApiError> {
    AcceptedArtifactEncodings::parse(headers)?
        .negotiate(headers.contains_key(ACCEPT_ENCODING))
        .ok_or(RequestArtifactApiError::EncodingNotAcceptable)
}

fn artifact_content_type(
    content_type: ArtifactContentTypeV4,
    source_encoding: ArtifactContentEncodingV4,
) -> &'static str {
    if source_encoding != ArtifactContentEncodingV4::Identity {
        return "application/octet-stream";
    }
    match content_type {
        ArtifactContentTypeV4::Json => "application/json",
        ArtifactContentTypeV4::Text => "text/plain",
        ArtifactContentTypeV4::Binary | ArtifactContentTypeV4::Unknown => {
            "application/octet-stream"
        }
    }
}

fn artifact_filename(
    request_id: &RequestRecordId,
    artifact_kind: ArtifactKindV4,
    content_type: ArtifactContentTypeV4,
    source_encoding: ArtifactContentEncodingV4,
) -> String {
    let extension = if source_encoding != ArtifactContentEncodingV4::Identity {
        "bin"
    } else {
        match content_type {
            ArtifactContentTypeV4::Json => "json",
            ArtifactContentTypeV4::Text => "txt",
            ArtifactContentTypeV4::Binary | ArtifactContentTypeV4::Unknown => "bin",
        }
    };
    format!(
        "attachment; filename=\"cyder-{}-{}.{}\"",
        request_id.as_str(),
        artifact_kind.file_token(),
        extension
    )
}

fn artifact_stream_body(mut stream: crate::service::artifact::ArtifactReadStream) -> Body {
    Body::from_stream(async_stream::stream! {
        let mut terminal_error = None;
        while let Some(chunk) = stream.next_chunk().await {
            match chunk {
                Ok(chunk) => yield Ok::<_, std::io::Error>(chunk),
                Err(error) => {
                    terminal_error = Some(error);
                    break;
                }
            }
        }
        stream.wait_finished().await;
        if let Some(error) = terminal_error {
            let message = match error {
                ArtifactReadStreamError::Corrupt => "request artifact integrity verification failed",
                ArtifactReadStreamError::StorageUnavailable => "request artifact storage read failed",
            };
            yield Err(std::io::Error::other(message));
        }
    })
}

pub(super) async fn get_request_record_artifacts(
    State(app_state): State<std::sync::Arc<AppState>>,
    Path(request_id): Path<String>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<RequestArtifactListView>, RequestArtifactApiError> {
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return Err(RequestArtifactApiError::InvalidRequest);
    }
    let request_id =
        RequestRecordId::parse(&request_id).map_err(|_| RequestArtifactApiError::InvalidRequest)?;
    let view = app_state
        .admin()
        .request_record
        .artifacts(request_id.as_str())
        .await
        .map_err(|error| match error {
            RequestArtifactListReadError::RecordNotFound => RequestArtifactApiError::RecordNotFound,
            RequestArtifactListReadError::StorageUnavailable => {
                RequestArtifactApiError::StorageUnavailable
            }
        })?;
    Ok(HttpResult::new(view))
}

pub(super) async fn get_request_record_artifact_content(
    State(app_state): State<std::sync::Arc<AppState>>,
    axum::Extension(actor): axum::Extension<
        crate::service::operation_audit::VerifiedOperationActor,
    >,
    Path((request_id, artifact_kind)): Path<(String, String)>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Result<Response, RequestArtifactApiError> {
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return Err(RequestArtifactApiError::InvalidRequest);
    }
    let request_id =
        RequestRecordId::parse(&request_id).map_err(|_| RequestArtifactApiError::InvalidRequest)?;
    let artifact_kind = parse_artifact_kind(&artifact_kind)?;
    let artifact = app_state
        .admin()
        .request_record
        .artifact(request_id.as_str(), artifact_kind)
        .await
        .map_err(|error| match error {
            RequestArtifactContentReadError::RecordNotFound => {
                RequestArtifactApiError::RecordNotFound
            }
            RequestArtifactContentReadError::StageNotFormed {
                operation,
                actual_response_mode,
                downstream_http_status,
            } => map_artifact_read_open_error(
                ArtifactReadOpenError::StageNotFormed {
                    operation,
                    actual_response_mode,
                    downstream_http_status,
                },
                &request_id,
                artifact_kind,
            ),
            RequestArtifactContentReadError::CaptureFailed => {
                RequestArtifactApiError::CaptureFailed
            }
            RequestArtifactContentReadError::StorageUnavailable => {
                RequestArtifactApiError::StorageUnavailable
            }
        })?;
    if headers.contains_key(RANGE) {
        return Err(RequestArtifactApiError::RangeNotSupported);
    }
    let encoding = negotiate_artifact_encoding(&headers)?;
    debug_assert_eq!(encoding, ArtifactReadEncoding::Gzip);
    let access = app_state
        .admin()
        .request_record
        .open_artifact_for_access(
            &actor,
            request_id.clone(),
            artifact,
            encoding,
            app_state.artifact_reader(),
        )
        .await
        .map_err(|error| match error {
            crate::service::admin::request_record::RequestArtifactAccessOpenError::Audit(_) => {
                RequestArtifactApiError::AuditUnavailable
            }
            crate::service::admin::request_record::RequestArtifactAccessOpenError::Open(error) => {
                map_artifact_read_open_error(error, &request_id, artifact_kind)
            }
        })?;
    let stream = access.value;
    let verification = stream.verification();
    let filename = artifact_filename(
        &request_id,
        artifact_kind,
        stream.content_type,
        stream.source_content_encoding,
    );
    let content_type = artifact_content_type(stream.content_type, stream.source_content_encoding);
    let content_length = stream.content_length;
    let response_encoding = stream.encoding;
    let mut response = Response::new(artifact_stream_body(stream));
    *response.status_mut() = StatusCode::OK;
    let response_headers = response.headers_mut();
    apply_artifact_common_headers(response_headers);
    response_headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    response_headers.insert(
        CONTENT_LENGTH,
        HeaderValue::from_str(&content_length.to_string())
            .expect("u64 content length must be a valid header value"),
    );
    response_headers.insert(
        CONTENT_DISPOSITION,
        HeaderValue::from_str(&filename)
            .expect("typed request ID and Artifact kind must form a safe ASCII filename"),
    );
    debug_assert_eq!(response_encoding, ArtifactReadEncoding::Gzip);
    response_headers.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    Ok(access.guard.protect_verified(response, verification))
}

pub(super) async fn get_request_artifact_runtime(
    State(app_state): State<std::sync::Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<RequestArtifactRuntimeResponse>, RequestArtifactApiError> {
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return Err(RequestArtifactApiError::InvalidRequest);
    }
    let snapshot = app_state.artifact_writer().runtime_snapshot();
    Ok(HttpResult::new(RequestArtifactRuntimeResponse {
        artifact_schema_version: ARTIFACT_SCHEMA_VERSION_V4,
        backend: app_state.artifact_writer().storage_backend(),
        lifecycle: snapshot.lifecycle.as_str(),
        accepting: snapshot.accepting,
        backend_errors_by_class: crate::service::artifact::ArtifactRuntimeErrorClass::ALL
            .into_iter()
            .map(|class| {
                (
                    class.as_str(),
                    snapshot
                        .backend_errors_by_class
                        .get(&class)
                        .copied()
                        .unwrap_or(0),
                )
            })
            .collect(),
        last_backend_error_class: snapshot
            .last_backend_error_class
            .map(|class| class.as_str()),
        last_error_at: snapshot.last_error_at,
        last_recovery_at: snapshot.last_recovery_at,
    }))
}

pub(super) async fn get_request_evidence_runtime(
    State(app_state): State<std::sync::Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<RequestEvidenceRuntimeResponse>, ManagerApiError> {
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return Err(ManagerApiError::ParamInvalid(Some(
            "request evidence runtime does not accept query parameters".to_string(),
        )));
    }
    let snapshot = app_state.evidence_writer().snapshot();
    let degraded = snapshot.gap_total > 0
        || snapshot.retry_exhausted > 0
        || snapshot.permanent_failures > 0
        || snapshot.worker_panics > 0
        || matches!(
            snapshot.lifecycle,
            cyder_domain::request_evidence::EvidenceWriterLifecycle::Failed
        );
    Ok(HttpResult::new(RequestEvidenceRuntimeResponse {
        evidence_schema_version: EVIDENCE_ENVELOPE_SCHEMA_VERSION_V21,
        lifecycle: snapshot.lifecycle.as_str(),
        accepting: snapshot.lifecycle.accepting(),
        degraded,
        queue_capacity: snapshot.queue_capacity,
        queue_depth: snapshot.queue_depth,
        queue_high_water: snapshot.queue_high_water,
        max_buffered_bytes: snapshot.max_buffered_bytes,
        buffered_bytes: snapshot.buffered_bytes,
        buffered_bytes_high_water: snapshot.buffered_bytes_high_water,
        admission_waiters: snapshot.admission_waiters,
        admission_waiters_high_water: snapshot.admission_waiters_high_water,
        in_flight: snapshot.in_flight,
        in_flight_high_water: snapshot.in_flight_high_water,
        enqueued: snapshot.enqueued,
        inserted: snapshot.inserted,
        already_persisted: snapshot.already_persisted,
        conflicts: snapshot.conflicts,
        retry_attempts: snapshot.retry_attempts,
        retry_exhausted: snapshot.retry_exhausted,
        permanent_failures: snapshot.permanent_failures,
        gap_total: snapshot.gap_total,
        gaps_by_reason: EvidenceGapReason::ALL
            .into_iter()
            .map(|reason| {
                (
                    reason.as_str(),
                    snapshot.gaps_by_reason.get(&reason).copied().unwrap_or(0),
                )
            })
            .collect(),
        notification_pending: snapshot.notification_pending,
        notification_completed: snapshot.notification_completed,
        notification_deferred: snapshot.notification_deferred,
        notification_failed: snapshot.notification_failed,
        finalizations_active: snapshot.finalizations_active,
        finalizations_high_water: snapshot.finalizations_high_water,
        worker_panics: snapshot.worker_panics,
        last_success_at: snapshot.last_success_at,
        last_error_at: snapshot.last_error_at,
        last_recovery_at: snapshot.last_recovery_at,
    }))
}
