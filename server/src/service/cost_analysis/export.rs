use std::{
    fs::File,
    io::{Seek, SeekFrom},
};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use tempfile::{NamedTempFile, TempPath};

use {
    cyder_database::{
        cost_analysis::{CostAnalysisRepository, CostAnalysisRepositoryError},
        request_record::RequestRecordRepository,
        runtime::DatabaseWorkload,
    },
    cyder_domain::logical_model::RequestedModelNamespace,
    cyder_domain::usage::{UsageDetail, UsageMeter},
};

use super::{
    CostAnalysisError, CostAnalysisExportPreview, CostAnalysisExportPreviewRequest,
    CostAnalysisExportRequest, CostRequestDetail, MAX_EXPORT_ROWS,
    retrieval::{cost_analysis_scope_fingerprint, decode_request_detail, normalize_scope},
    service::CostAnalysisService,
};

pub(crate) const COST_ANALYSIS_EXPORT_FINGERPRINT_BINDING: &str = "cost_analysis_export_v2";

pub(crate) const COST_ANALYSIS_CSV_HEADERS: [&str; 75] = [
    "request_id",
    "cost_event_at_ms",
    "cost_event_at_utc",
    "received_at_ms",
    "received_at_utc",
    "completed_at_ms",
    "completed_at_utc",
    "api_key_id",
    "api_key_name",
    "api_key_prefix",
    "api_key_last4",
    "provider_id",
    "provider_name",
    "source_id",
    "source_name",
    "model_id",
    "model_public_name",
    "requested_model_namespace",
    "requested_model_variant",
    "requested_model_full_name",
    "requested_model_base_name",
    "requested_model_suffix",
    "logical_model_bucket_kind",
    "logical_model_id",
    "logical_model_public_name",
    "logical_model_version_id",
    "logical_model_version_no",
    "logical_model_exists",
    "downstream_protocol",
    "upstream_protocol",
    "model_kind",
    "request_status",
    "usage_billability",
    "usage_completeness",
    "usage_finality",
    "token_uncached_input_quantity",
    "token_uncached_input_source",
    "token_cache_write_quantity",
    "token_cache_write_source",
    "token_cache_read_quantity",
    "token_cache_read_source",
    "token_output_quantity",
    "token_output_source",
    "request_count_quantity",
    "request_count_source",
    "image_input_count_quantity",
    "image_input_count_source",
    "image_output_count_quantity",
    "image_output_count_source",
    "reasoning_output_tokens_quantity",
    "reasoning_output_tokens_source",
    "image_input_tokens_quantity",
    "image_input_tokens_source",
    "image_output_tokens_quantity",
    "image_output_tokens_source",
    "rating_status",
    "context_state",
    "rate_card_id",
    "rate_card_version_id",
    "selected_price_profile",
    "pricing_adjustment_id",
    "local_currency_code",
    "calculated_amount_picos",
    "known_subtotal_amount_picos",
    "usd_coverage",
    "usd_amount_picos",
    "usd_capture_source",
    "issues_json",
    "reported_profile",
    "reported_state",
    "reported_currency_code",
    "reported_amount_picos",
    "comparison_state",
    "comparison_reason",
    "difference_amount_picos",
];

pub(crate) struct CostAnalysisExportFile {
    file: NamedTempFile,
    download_name: String,
    content_length: u64,
}

impl CostAnalysisExportFile {
    pub(crate) fn download_name(&self) -> &str {
        &self.download_name
    }

    pub(crate) const fn content_length(&self) -> u64 {
        self.content_length
    }

    pub(crate) fn into_parts(self) -> (File, TempPath) {
        self.file.into_parts()
    }

    #[cfg(test)]
    pub(crate) fn path(&self) -> &std::path::Path {
        self.file.path()
    }
}

impl CostAnalysisService {
    pub(crate) async fn export_preview(
        &self,
        request: CostAnalysisExportPreviewRequest,
        server_timezone: super::CostAnalysisTimezone,
    ) -> Result<CostAnalysisExportPreview, CostAnalysisError> {
        let (scope, _) = normalize_scope(request.scope, server_timezone)?;
        let (active_epoch, _) = self.ready_query_context().await?;
        let exact_row_count = self.precount(active_epoch, &scope, None).await?;
        let filter_fingerprint =
            cost_analysis_scope_fingerprint(&scope, COST_ANALYSIS_EXPORT_FINGERPRINT_BINDING)?;
        Ok(CostAnalysisExportPreview {
            exact_row_count,
            range: scope.range,
            effective_timezone: scope.effective_timezone,
            contains_sensitive_metadata: true,
            filter_fingerprint,
        })
    }

    pub(crate) async fn export(
        &self,
        request: CostAnalysisExportRequest,
        server_timezone: super::CostAnalysisTimezone,
    ) -> Result<CostAnalysisExportFile, CostAnalysisError> {
        let (scope, _) = normalize_scope(request.scope, server_timezone)?;
        let expected_fingerprint =
            cost_analysis_scope_fingerprint(&scope, COST_ANALYSIS_EXPORT_FINGERPRINT_BINDING)?;
        if request.filter_fingerprint != expected_fingerprint {
            return Err(CostAnalysisError::InvalidRequest(
                "cost analysis export fingerprint does not match the normalized scope".into(),
            ));
        }
        let (active_epoch, _) = self.ready_query_context().await?;
        let snapshot = CostAnalysisRepository::load_export_snapshot(
            self.database.as_ref(),
            active_epoch,
            scope.range,
            &scope.filters,
            MAX_EXPORT_ROWS,
            DatabaseWorkload::Foreground,
        )
        .await
        .map_err(map_export_repository_error)?;
        super::reconciliation::status_from_state(
            &snapshot.state,
            chrono::Utc::now().timestamp_millis().max(0),
        )?;
        let record_ids = snapshot
            .rows
            .iter()
            .map(|row| row.parent.request_record_id)
            .collect::<Vec<_>>();
        let records =
            RequestRecordRepository::load_by_record_ids(self.database.as_ref(), &record_ids)
                .await
                .map_err(|_| CostAnalysisError::Storage)?;
        let live_entities = CostAnalysisRepository::load_live_entities(
            self.database.as_ref(),
            &snapshot.rows,
            DatabaseWorkload::Foreground,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;
        let details = snapshot
            .rows
            .iter()
            .map(|row| {
                let record = records
                    .get(&row.parent.request_record_id)
                    .ok_or(CostAnalysisError::ProjectionIntegrity)?;
                decode_request_detail(row, record, Some(&live_entities))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let generated_at = Utc::now();
        tokio::task::spawn_blocking(move || write_export_file(details, generated_at))
            .await
            .map_err(|_| CostAnalysisError::Storage)?
    }
}

fn map_export_repository_error(error: CostAnalysisRepositoryError) -> CostAnalysisError {
    match error {
        CostAnalysisRepositoryError::ExportScopeTooLarge { .. } => {
            CostAnalysisError::ExportTooLarge
        }
        CostAnalysisRepositoryError::ProjectionUnavailable => {
            CostAnalysisError::ProjectionUnavailable
        }
        CostAnalysisRepositoryError::Integrity(_) => CostAnalysisError::ProjectionIntegrity,
        _ => CostAnalysisError::Storage,
    }
}

fn validate_export_row_count(count: usize) -> Result<u64, CostAnalysisError> {
    let count = u64::try_from(count).map_err(|_| CostAnalysisError::ExportTooLarge)?;
    if count > MAX_EXPORT_ROWS {
        Err(CostAnalysisError::ExportTooLarge)
    } else {
        Ok(count)
    }
}

fn write_export_file(
    details: Vec<CostRequestDetail>,
    generated_at: DateTime<Utc>,
) -> Result<CostAnalysisExportFile, CostAnalysisError> {
    validate_export_row_count(details.len())?;
    let mut file = tempfile::Builder::new()
        .prefix("cyder-cost-analysis-")
        .suffix(".csv")
        .tempfile()
        .map_err(|_| CostAnalysisError::Storage)?;
    {
        let mut writer = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(file.as_file_mut());
        writer
            .write_record(COST_ANALYSIS_CSV_HEADERS)
            .map_err(|_| CostAnalysisError::Storage)?;
        for detail in details {
            writer
                .write_record(csv_record(&detail)?)
                .map_err(|_| CostAnalysisError::Storage)?;
        }
        writer.flush().map_err(|_| CostAnalysisError::Storage)?;
    }
    let content_length = file
        .as_file()
        .metadata()
        .map_err(|_| CostAnalysisError::Storage)?
        .len();
    file.as_file_mut()
        .seek(SeekFrom::Start(0))
        .map_err(|_| CostAnalysisError::Storage)?;
    let download_name = format!(
        "cyder-cost-analysis-{}.csv",
        generated_at.format("%Y%m%dT%H%M%SZ")
    );
    Ok(CostAnalysisExportFile {
        file,
        download_name,
        content_length,
    })
}

fn csv_record(detail: &CostRequestDetail) -> Result<Vec<String>, CostAnalysisError> {
    let mut record = Vec::with_capacity(COST_ANALYSIS_CSV_HEADERS.len());
    record.push(safe_text(&detail.request_id));
    push_time(&mut record, detail.cost_event_at)?;
    push_time(&mut record, detail.received_at)?;
    push_time(&mut record, detail.completed_at)?;
    record.push(detail.api_key_id.to_string());
    record.push(safe_text(&detail.api_key_name));
    record.push(safe_text(&detail.api_key_prefix));
    record.push(safe_text(&detail.api_key_last4));
    record.push(optional_number(detail.provider_id));
    record.push(optional_text(detail.provider_name.as_deref()));
    record.push(optional_number(detail.source_id));
    record.push(optional_text(detail.source_name.as_deref()));
    record.push(optional_number(detail.model_id));
    record.push(optional_text(detail.model_public_name.as_deref()));
    record.push(wire(&detail.requested_model.namespace)?);
    record.push(wire(&detail.requested_model.variant)?);
    record.push(optional_text(detail.requested_model.full_name.as_deref()));
    record.push(optional_text(detail.requested_model.base_name.as_deref()));
    record.push(optional_text(detail.requested_model.suffix.as_deref()));
    record.push(logical_bucket_kind(detail)?.to_string());
    record.push(optional_number(
        detail.logical_model.as_ref().map(|value| value.id),
    ));
    record.push(optional_text(
        detail
            .logical_model
            .as_ref()
            .map(|value| value.public_name.as_str()),
    ));
    record.push(optional_number(
        detail.logical_model.as_ref().map(|value| value.version_id),
    ));
    record.push(optional_number(
        detail.logical_model.as_ref().map(|value| value.version_no),
    ));
    record.push(
        detail
            .logical_model
            .as_ref()
            .map(|value| value.exists.to_string())
            .unwrap_or_default(),
    );
    record.push(wire(&detail.downstream_protocol)?);
    record.push(optional_wire(detail.upstream_protocol.as_ref())?);
    record.push(optional_wire(detail.model_kind.as_ref())?);
    record.push(wire(&detail.request_status)?);
    record.push(optional_wire(detail.usage_billability.as_ref())?);
    record.push(optional_wire(detail.usage_completeness.as_ref())?);
    record.push(optional_wire(detail.usage_finality.as_ref())?);
    for meter in UsageMeter::ALL {
        let value = detail
            .usage_meters
            .iter()
            .find(|value| value.meter == meter);
        record.push(
            value
                .and_then(|value| value.quantity)
                .map_or_else(String::new, |value| value.to_string()),
        );
        record.push(match value.and_then(|value| value.source.as_ref()) {
            Some(source) => wire(source)?,
            None => String::new(),
        });
    }
    for usage_detail in UsageDetail::ALL {
        let value = detail
            .usage_details
            .iter()
            .find(|value| value.detail == usage_detail);
        record.push(
            value
                .and_then(|value| value.quantity)
                .map_or_else(String::new, |value| value.to_string()),
        );
        record.push(match value.and_then(|value| value.source.as_ref()) {
            Some(source) => wire(source)?,
            None => String::new(),
        });
    }
    record.push(optional_wire(detail.local_cost.rating_status.as_ref())?);
    record.push(optional_wire(detail.local_cost.context_state.as_ref())?);
    record.push(optional_number(detail.local_cost.rate_card_id));
    record.push(optional_number(detail.local_cost.rate_card_version_id));
    record.push(optional_wire(
        detail.local_cost.selected_price_profile.as_ref(),
    )?);
    record.push(optional_number(detail.local_cost.pricing_adjustment_id));
    record.push(
        detail
            .local_cost
            .currency_code
            .as_ref()
            .map_or_else(String::new, |value| value.as_str().to_string()),
    );
    record.push(optional_number(detail.local_cost.calculated_amount_picos));
    record.push(optional_number(
        detail.local_cost.known_subtotal_amount_picos,
    ));
    record.push(optional_wire(detail.usd_cost.coverage.as_ref())?);
    record.push(detail.usd_cost.amount_picos.clone().unwrap_or_default());
    record.push(optional_wire(detail.usd_cost.capture_source.as_ref())?);
    record.push(safe_text(
        &serde_json::to_string(&detail.gaps).map_err(|_| CostAnalysisError::ProjectionIntegrity)?,
    ));
    record.push(wire(&detail.reported_cost.profile)?);
    record.push(wire(&detail.reported_cost.state)?);
    record.push(
        detail
            .reported_cost
            .currency_code
            .as_ref()
            .map_or_else(String::new, |value| value.as_str().to_string()),
    );
    record.push(optional_number(detail.reported_cost.reported_amount_picos));
    record.push(wire(&detail.reported_comparison.state)?);
    record.push(wire(&detail.reported_comparison.reason)?);
    record.push(optional_number(
        detail.reported_comparison.difference_amount_picos,
    ));
    if record.len() != COST_ANALYSIS_CSV_HEADERS.len() {
        return Err(CostAnalysisError::ProjectionIntegrity);
    }
    Ok(record)
}

fn logical_bucket_kind(detail: &CostRequestDetail) -> Result<&'static str, CostAnalysisError> {
    match (
        detail.requested_model.namespace,
        detail.logical_model.as_ref(),
    ) {
        (RequestedModelNamespace::Direct, None) => Ok("DIRECT"),
        (RequestedModelNamespace::Unknown, None) => Ok("UNKNOWN"),
        (RequestedModelNamespace::Logical, None) => Ok("UNRESOLVED_LOGICAL"),
        (RequestedModelNamespace::Logical, Some(_)) => Ok("LOGICAL_MODEL"),
        (RequestedModelNamespace::Direct | RequestedModelNamespace::Unknown, Some(_)) => {
            Err(CostAnalysisError::ProjectionIntegrity)
        }
    }
}

fn push_time(record: &mut Vec<String>, timestamp_ms: i64) -> Result<(), CostAnalysisError> {
    let timestamp = DateTime::from_timestamp_millis(timestamp_ms)
        .ok_or(CostAnalysisError::ProjectionIntegrity)?;
    record.push(timestamp_ms.to_string());
    record.push(timestamp.to_rfc3339_opts(SecondsFormat::Millis, true));
    Ok(())
}

fn optional_number(value: Option<i64>) -> String {
    value.map_or_else(String::new, |value| value.to_string())
}

fn optional_text(value: Option<&str>) -> String {
    value.map_or_else(String::new, safe_text)
}

fn optional_wire<T: Serialize>(value: Option<&T>) -> Result<String, CostAnalysisError> {
    value
        .map(wire)
        .transpose()
        .map(|value| value.unwrap_or_default())
}

fn wire<T: Serialize>(value: &T) -> Result<String, CostAnalysisError> {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .ok_or(CostAnalysisError::ProjectionIntegrity)
}

fn safe_text(value: &str) -> String {
    let dangerous = |character| matches!(character, '=' | '+' | '-' | '@' | '\t' | '\r');
    let raw_first = value.chars().next();
    let trimmed_first = value.trim_start().chars().next();
    if raw_first.is_some_and(dangerous) || trimmed_first.is_some_and(dangerous) {
        format!("'{value}")
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn export_detail() -> CostRequestDetail {
        serde_json::from_value(json!({
            "request_record_id": 7,
            "request_id": "018f1c2a-1111-7777-8888-123456789abc",
            "cost_event_at": 1_700_000_000_123_i64,
            "received_at": 1_700_000_000_000_i64,
            "completed_at": 1_700_000_000_123_i64,
            "api_key_id": 11,
            "api_key_name": "  =SUM(A1:A2)",
            "api_key_prefix": "ck-test",
            "api_key_last4": "last",
            "requested_model": {
                "namespace": "LOGICAL",
                "variant": "SUFFIX",
                "full_name": "historical-logical-fast",
                "base_name": "historical-logical",
                "suffix": "fast"
            },
            "logical_model": {
                "id": 17,
                "public_name": "historical-logical",
                "version_id": 18,
                "version_no": 4,
                "exists": false
            },
            "provider_id": 12,
            "provider_name": "供应商, \"quoted\"\nnext",
            "provider_exists": true,
            "model_id": 13,
            "model_public_name": "模型",
            "model_exists": true,
            "source_id": 14,
            "source_name": "source",
            "source_exists": true,
            "downstream_protocol": "OPENAI",
            "upstream_protocol": "RESPONSES",
            "model_kind": "CHAT",
            "request_status": "SUCCESS",
            "usage_billability": "BILLABLE",
            "usage_completeness": "COMPLETE",
            "usage_finality": "FINAL",
            "usage_meters": [],
            "usage_details": [],
            "local_cost": {
                "rating_status": "RATED",
                "context_state": "RESOLVED",
                "currency_code": "USD",
                "calculated_amount_picos": 123456789,
                "known_subtotal_amount_picos": 123456789,
                "rate_card_id": 15,
                "rate_card_exists": true,
                "rate_card_version_id": 16,
                "selected_price_profile": "STANDARD",
                "pricing_adjustment_id": null
            },
            "usd_cost": {
                "coverage": "COMPLETE",
                "amount_picos": "1234567890123",
                "capture_source": "HISTORICAL_BACKFILL"
            },
            "reported_cost": {
                "profile": "OPENROUTER_USAGE_COST_USD",
                "state": "REPORTED",
                "currency_code": "USD",
                "reported_amount_picos": 123456700
            },
            "reported_comparison": {
                "state": "COMPARABLE",
                "reason": "COMPARABLE",
                "difference_amount_picos": -89
            },
            "gaps": []
        }))
        .unwrap()
    }

    #[test]
    fn export_limit_has_exact_zero_through_fifty_thousand_boundary() {
        for count in [0, 1, 49_999, 50_000] {
            assert_eq!(validate_export_row_count(count), Ok(count as u64));
        }
        assert_eq!(
            validate_export_row_count(50_001),
            Err(CostAnalysisError::ExportTooLarge)
        );
    }

    #[test]
    fn spreadsheet_formula_guard_checks_raw_and_trimmed_leading_characters() {
        for value in [
            "=SUM(A1:A2)",
            "+1",
            "-1",
            "@cmd",
            "\tcmd",
            "\rcmd",
            "  =cmd",
        ] {
            assert_eq!(safe_text(value), format!("'{value}"));
        }
        for value in ["normal", "0", "中文", " line"] {
            assert_eq!(safe_text(value), value);
        }
    }

    #[test]
    fn csv_writer_preserves_utf8_quotes_newlines_and_exact_picos() {
        let export = write_export_file(vec![export_detail()], Utc::now()).unwrap();
        let mut reader = csv::ReaderBuilder::new().from_path(export.path()).unwrap();
        let headers = reader.headers().unwrap().clone();
        assert_eq!(headers.len(), COST_ANALYSIS_CSV_HEADERS.len());
        assert_eq!(
            headers.iter().collect::<Vec<_>>(),
            COST_ANALYSIS_CSV_HEADERS
        );
        let record = reader.records().next().unwrap().unwrap();
        let column = |name: &str| headers.iter().position(|header| header == name).unwrap();
        assert_eq!(record.get(column("api_key_name")), Some("'  =SUM(A1:A2)"));
        assert_eq!(
            record.get(column("provider_name")),
            Some("供应商, \"quoted\"\nnext")
        );
        assert_eq!(
            record.get(column("calculated_amount_picos")),
            Some("123456789")
        );
        assert_eq!(record.get(column("usd_coverage")), Some("COMPLETE"));
        assert_eq!(
            record.get(column("usd_amount_picos")),
            Some("1234567890123")
        );
        assert_eq!(
            record.get(column("usd_capture_source")),
            Some("HISTORICAL_BACKFILL")
        );
        assert_eq!(
            record.get(column("logical_model_bucket_kind")),
            Some("LOGICAL_MODEL")
        );
        assert_eq!(record.get(column("logical_model_id")), Some("17"));
        assert_eq!(
            record.get(column("logical_model_public_name")),
            Some("historical-logical")
        );
        assert_eq!(record.get(column("logical_model_exists")), Some("false"));
        assert_eq!(record.get(column("difference_amount_picos")), Some("-89"));
        assert!(reader.records().next().is_none());
    }

    #[test]
    fn r54_cost_analysis_csv_uses_tagged_text_without_sentinels() {
        let mut direct = export_detail();
        direct.requested_model =
            cyder_domain::logical_model::RequestedModelIdentity::from_persisted(
                Some("provider/model".into()),
                Some("provider/model".into()),
                None,
            );
        direct.logical_model = None;
        assert_eq!(logical_bucket_kind(&direct).unwrap(), "DIRECT");

        let mut unknown = export_detail();
        unknown.requested_model =
            cyder_domain::logical_model::RequestedModelIdentity::from_persisted(None, None, None);
        unknown.logical_model = None;
        assert_eq!(logical_bucket_kind(&unknown).unwrap(), "UNKNOWN");

        let mut unresolved = export_detail();
        unresolved.requested_model =
            cyder_domain::logical_model::RequestedModelIdentity::from_persisted(
                Some("unresolved-logical".into()),
                Some("unresolved-logical".into()),
                None,
            );
        unresolved.logical_model = None;
        let record = csv_record(&unresolved).unwrap();
        let column = COST_ANALYSIS_CSV_HEADERS
            .iter()
            .position(|header| *header == "logical_model_bucket_kind")
            .unwrap();
        assert_eq!(record[column], "UNRESOLVED_LOGICAL");
        for header in [
            "logical_model_id",
            "logical_model_version_id",
            "logical_model_version_no",
        ] {
            let column = COST_ANALYSIS_CSV_HEADERS
                .iter()
                .position(|candidate| *candidate == header)
                .unwrap();
            assert_eq!(record[column], "");
        }
    }

    #[test]
    fn temporary_export_file_is_removed_when_owner_is_dropped() {
        let export = write_export_file(Vec::new(), Utc::now()).unwrap();
        let path = export.path().to_path_buf();
        assert!(path.exists());
        drop(export);
        assert!(!path.exists());
    }
}
