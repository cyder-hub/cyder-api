use super::*;

impl TryFrom<&DomainRequestRecord> for NewRequestRecordAggregate {
    type Error = PersistenceError;

    fn try_from(record: &DomainRequestRecord) -> Result<Self, Self::Error> {
        let target = record.target.as_ref();
        let source = target.and_then(|target| target.source.as_ref());
        let provider_key = source.and_then(|source| source.provider_key.as_ref());
        let error = record.outcome.error.as_ref();

        let (
            downstream_request_url,
            downstream_request_url_truncated,
            downstream_request_url_original_bytes,
        ) = url_columns(record.downstream_request_url.as_ref())?;
        let (source_base_url, source_base_url_truncated, source_base_url_original_bytes) =
            url_columns(source.and_then(|source| source.base_url.as_ref()))?;
        let (
            upstream_request_url,
            upstream_request_url_truncated,
            upstream_request_url_original_bytes,
        ) = url_columns(
            record
                .upstream
                .as_ref()
                .and_then(|upstream| upstream.request_url.as_ref()),
        )?;

        Ok(Self {
            parent: NewRequestRecordRow {
                request_id: record.request_id.as_str().to_string(),
                client_request_id: record.client_request_id.clone(),
                api_key_id: record.api_key.id,
                api_key_name: record.api_key.name.clone(),
                api_key_prefix: record.api_key.key_prefix.clone(),
                api_key_last4: record.api_key.key_last4.clone(),
                client_ip: record.client_ip.clone(),
                operation: record.operation,
                downstream_protocol: record.downstream_protocol,
                stream_mode: record.stream_mode,
                downstream_method: record.downstream_method.clone(),
                requested_model_name: record.requested_model_name.clone(),
                base_requested_model_name: record.base_requested_model_name.clone(),
                resolved_patch_suffix: record.resolved_patch_suffix.clone(),
                logical_model_id: record.logical_model.as_ref().map(|logical| logical.id),
                logical_model_name_snapshot: record
                    .logical_model
                    .as_ref()
                    .map(|logical| logical.name.clone()),
                logical_model_revision: record
                    .logical_model
                    .as_ref()
                    .map(|logical| logical.revision),
                provider_id: target.map(|target| target.provider.id),
                provider_key: target.map(|target| target.provider.provider_key.clone()),
                provider_name: target.map(|target| target.provider.name.clone()),
                model_id: target.map(|target| target.model.id),
                model_name: target.map(|target| target.model.name.clone()),
                real_model_name: target.map(|target| target.model.real_model_name.clone()),
                model_kind: target.map(|target| target.model.model_kind),
                source_id: source.map(|source| source.id),
                source_profile_type: source.map(|source| source.profile_type),
                upstream_protocol: source.map(|source| source.upstream_protocol),
                source_selection_reason: source
                    .map(|source| source.selection_reason.as_key().to_string()),
                provider_key_id: provider_key.map(|provider_key| provider_key.id),
                provider_key_prefix: provider_key
                    .map(|provider_key| provider_key.key_prefix.clone()),
                provider_key_last4: provider_key.map(|provider_key| provider_key.key_last4.clone()),
                upstream_method: record
                    .upstream
                    .as_ref()
                    .and_then(|upstream| upstream.method.clone()),
                upstream_http_status: record
                    .upstream
                    .as_ref()
                    .and_then(|upstream| upstream.http_status)
                    .map(i32::from),
                upstream_outcome: record.upstream_outcome,
                actual_response_mode: record.actual_response_mode,
                downstream_http_status: record.downstream_http_status.map(i32::from),
                status: record.outcome.status,
                terminal_stage: record.outcome.stage,
                visibility: record.outcome.visibility,
                error_code: error.map(|error| error.code.as_str().to_string()),
                error_http_status: error.map(|error| i32::from(error.http_status)),
                timeout_phase: error.and_then(|error| error.timeout_phase),
                retry_after_seconds: error
                    .and_then(|error| error.retry_after_seconds)
                    .map(|value| checked_i64(value, "retry_after_seconds"))
                    .transpose()?,
                error_summary: error.map(|error| error.summary().to_string()),
                error_summary_truncated: error.map(|error| error.summary_truncated()),
                error_summary_original_bytes: error
                    .map(|error| checked_i64(error.summary_original_bytes(), "error_summary"))
                    .transpose()?,
                received_at: record.timing.received_at,
                completed_at: record.timing.completed_at,
                total_duration_ms: record.timing.total_duration_ms,
                upstream_request_sent_after_ms: record.timing.upstream_request_sent_after_ms,
                upstream_response_headers_after_ms: record
                    .timing
                    .upstream_response_headers_after_ms,
                upstream_first_body_chunk_after_ms: record
                    .timing
                    .upstream_first_body_chunk_after_ms,
                first_response_body_after_ms: record.timing.first_response_body_after_ms,
                first_token_after_ms: record.timing.first_token_after_ms,
                max_upstream_response_idle_ms: record.timing.max_upstream_response_idle_ms,
            },
            urls: NewRequestRecordUrlSnapshotRow {
                request_record_id: 0,
                downstream_request_url,
                downstream_request_url_truncated,
                downstream_request_url_original_bytes,
                source_base_url,
                source_base_url_truncated,
                source_base_url_original_bytes,
                upstream_request_url,
                upstream_request_url_truncated,
                upstream_request_url_original_bytes,
            },
        })
    }
}

fn url_columns(
    url: Option<&UrlSnapshot>,
) -> Result<(Option<String>, Option<bool>, Option<i64>), PersistenceError> {
    url.map(|url| {
        Ok((
            Some(url.value().to_string()),
            Some(url.truncated()),
            Some(checked_i64(url.original_bytes(), "url")?),
        ))
    })
    .unwrap_or(Ok((None, None, None)))
}

fn checked_i64<T>(value: T, field: &'static str) -> Result<i64, PersistenceError>
where
    T: TryInto<i64>,
{
    value.try_into().map_err(|_| {
        PersistenceError::InternalServerError(Some(format!(
            "RequestRecord {field} does not fit BIGINT"
        )))
    })
}
