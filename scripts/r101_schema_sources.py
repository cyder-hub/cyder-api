"""Current source-coupling gates retained from the schema checker.

Native SQL gates do not replace Rust runtime tests. Existing service checks are
retained; their cross-layer migration/compilation remains an independent gate.
"""
from __future__ import annotations

import re

from r101_schema_contract import ROOT, layout

EXPECTED_MAX_COLUMNS = 31


def assert_current_channel_database_contracts() -> None:
    paths = [
        "request_record/query.rs", "request_record/read.rs",
        "provider_runtime.rs", "transform_diagnostics/repository.rs",
        "cost_analysis/mod.rs", "cost_analysis/source.rs", "cost_analysis/query.rs",
        "cost_analysis/projection_write.rs", "cost_analysis/rebuild.rs",
    ]
    sources = {}
    for path in paths:
        sources[path] = (ROOT / "crates/database/src" / path).read_text().split("\n#[cfg(test)]\nmod tests", 1)[0]
        assert not re.search(r"\b(?:source_id|source_version_id|default_source_id|source_selection_reason|SourceSnapshot|SourceSelectionReason|reported_cost_evidence|model_version_source_binding)\b", sources[path]), f"{path}: retired upstream Source contract"
    request = sources["request_record/read.rs"]
    fields = re.search(r"pub struct RequestRecordListProjectionRow \{(.*?)\n    \}", request, re.DOTALL)
    assert fields is not None
    assert set(re.findall(r"pub\(crate\)\s+(\w+):", fields[1])) == set(layout()["request_record"]["columns"]), "list projection differs from the current 31 hot-row fields"
    history = sources["request_record/query.rs"].split("    async fn load_histories(", 1)[1]
    # Old Source root/version and credential batches are replaced by a single
    # immutable API snapshot batch, not a weakened arbitrary lower bound.
    assert re.findall(r"(\w+)::table", history) == [
        "api_key_version", "api_key_credential", "logical_model", "logical_model_version",
        "provider", "provider_version", "model", "model_version", "request_channel_api_snapshot",
    ], "history is not the fixed nine-table immutable/label batch"
    loader = sources["cost_analysis/source.rs"]
    assert len(re.findall(r"diesel_async::RunQueryDsl::load\s*::\s*<", loader)) == 7, "Cost source must execute seven actual batch queries"
    assert "COST_ANALYSIS_SOURCE_BATCH_QUERY_COUNT: usize = 7" in sources["cost_analysis/mod.rs"]
    assert "request_channel_api_snapshot::table" in loader and "decode_channel_snapshot" in sources["cost_analysis/mod.rs"]
    for name, count in [("CostAnalysisRequestProjectionRow", 25), ("CostAnalysisMeasureProjectionRow", 27)]:
        body = re.search(rf"pub struct {name} \{{(.*?)\n    \}}", sources["cost_analysis/mod.rs"], re.DOTALL)
        assert body is not None and len(re.findall(r"\bpub\s+\w+:", body[1])) == count
        assert "reported_" not in body[1], f"{name}: permanently empty reported-cost columns"
    for path in ["provider_runtime.rs", "transform_diagnostics/repository.rs"]:
        assert "request_channel_api_snapshot" in sources[path], f"{path}: immutable API identity missing"
        assert "provider_version::table" not in sources[path] and "provider_credential::table" not in sources[path], f"{path}: current config/Secret query"
    ingestion = (ROOT / "crates/database/src/metrics/ingestion.rs").read_text()
    assert '"PROVIDER_API"' in ingestion and '"SOURCE"' not in ingestion.split("\n#[cfg(test)]", 1)[0], "current Metrics scope is not Provider/API"


def check() -> None:
    assert_request_list_source_contract()
    assert_quota_rollup_source_contract()
    assert_cost_analysis_projection_source_contract()
    assert_metrics_ingestion_source_contract()
    assert_current_channel_database_contracts()


def assert_request_list_source_contract() -> None:
    request_module_source = (
        ROOT / "crates/database/src/request_record/mod.rs"
    ).read_text(encoding="utf-8")
    read_source = (ROOT / "crates/database/src/request_record/read.rs").read_text(
        encoding="utf-8"
    )
    service_source = (
        ROOT / "server/src/service/admin/request_record/record.rs"
    ).read_text(encoding="utf-8")
    legacy_contracts = (
        "RequestRecordUrlSnapshotRow",
        "NewRequestRecordAggregate",
        "logical_model_name_snapshot",
        "downstream_request_url",
        "RequestApiKeySnapshot",
        "RequestLogicalModelSnapshot",
    )
    active_request_sources = request_module_source + read_source + service_source
    stale = [name for name in legacy_contracts if name in active_request_sources]
    if stale:
        raise AssertionError(f"legacy RequestRecord contracts remain active: {stale}")

    projection = re.search(
        r"pub struct RequestRecordListProjectionRow \{(?P<body>.*?)\n    \}\n\}",
        read_source,
        re.DOTALL,
    )
    if projection is None:
        raise AssertionError("RequestRecord list projection source is missing")
    field_count = len(re.findall(r"\bpub\(crate\)\s+[a-z_]+:", projection.group("body")))
    if field_count != 31 or field_count > EXPECTED_MAX_COLUMNS:
        raise AssertionError(
            f"RequestRecord list projection must contain 31 fields, got {field_count}"
        )

    query_source = (ROOT / "crates/database/src/request_record/query.rs").read_text(
        encoding="utf-8"
    )
    list_start = query_source.index("    pub async fn list(")
    list_end = query_source.index("    pub async fn get_by_request_id(", list_start)
    list_source = query_source[list_start:list_end]
    for payload_column in ("timeline_payload", "manifest_payload", "detail_payload"):
        if payload_column in list_source:
            raise AssertionError(
                f"ordinary RequestRecord list reads {payload_column}"
            )
    if ".left_join(usage_fact::table)" in list_source:
        raise AssertionError("ordinary RequestRecord list always joins UsageFact")
    required_batch_markers = (
        "RequestRecordListProjectionRowDb::as_select()",
        "load_list_http_facts",
        "load_histories",
        "load_for_request_records",
    )
    if any(marker not in list_source for marker in required_batch_markers):
        raise AssertionError("RequestRecord list is missing a bounded batch read")

    history_start = query_source.index("    async fn load_histories(")
    history_source = query_source[history_start:]
    if history_source.count(".eq_any(") != 9:
        raise AssertionError("historical RequestRecord labels are not loaded in fixed batches")


def assert_quota_rollup_source_contract() -> None:
    repository_source = (ROOT / "crates/database/src/api_key_rollup.rs").read_text(
        encoding="utf-8"
    )
    governance_source = (
        ROOT / "server/src/service/runtime/api_key_governance/service.rs"
    ).read_text(encoding="utf-8")
    evidence_source = (ROOT / "crates/database/src/request_record/persist.rs").read_text(
        encoding="utf-8"
    )
    active_source = repository_source + governance_source + evidence_source
    for retired in (
        "api_key_rollup_daily",
        "api_key_rollup_monthly",
        "NewApiKeyRollupDaily",
        "NewApiKeyRollupMonthly",
    ):
        if retired in active_source:
            raise AssertionError(f"active quota source retained {retired}")
    for required in (
        "api_key_quota_rollup::table",
        "ApiKeyQuotaWindowKind::Day",
        "ApiKeyQuotaWindowKind::Month",
        "QUOTA_REBUILD_BATCH_SIZE",
        "rebuild_current_baseline",
        "quota_advisory_key",
        ".left_join(usage_fact::table)",
    ):
        if required not in active_source:
            raise AssertionError(f"quota rollup source is missing {required}")
    row_start = repository_source.index("    pub struct ApiKeyQuotaRollupRow {")
    row_end = repository_source.index("    }\n}", row_start)
    row_source = repository_source[row_start:row_end]
    if row_source.count("pub ") != 7:
        raise AssertionError("quota rollup row must contain exactly six public fields")
    if "rate_limit_rpm" in row_source or "current_concurrency" in row_source:
        raise AssertionError("quota rollup row contains runtime-only governance state")


def assert_cost_analysis_projection_source_contract() -> None:
    module_source = (ROOT / "crates/database/src/cost_analysis/mod.rs").read_text(
        encoding="utf-8"
    )
    writer_source = (
        ROOT / "crates/database/src/cost_analysis/projection_write.rs"
    ).read_text(encoding="utf-8")
    rebuild_source = (
        ROOT / "crates/database/src/cost_analysis/rebuild.rs"
    ).read_text(encoding="utf-8")
    source_loader = (ROOT / "crates/database/src/cost_analysis/source.rs").read_text(
        encoding="utf-8"
    )
    projection_source = (
        ROOT / "server/src/service/cost_analysis/projection.rs"
    ).read_text(encoding="utf-8")
    reconciliation_source = (
        ROOT / "server/src/service/cost_analysis/reconciliation.rs"
    ).read_text(encoding="utf-8")
    query_source = (ROOT / "crates/database/src/cost_analysis/query.rs").read_text(
        encoding="utf-8"
    )
    retrieval_source = (
        ROOT / "server/src/service/cost_analysis/retrieval.rs"
    ).read_text(encoding="utf-8")
    aggregation_source = (
        ROOT / "server/src/service/cost_analysis/query.rs"
    ).read_text(encoding="utf-8")
    active_source = (
        module_source
        + writer_source
        + rebuild_source
        + source_loader
        + projection_source
        + reconciliation_source
    )
    for retired in (
        "CostAnalysisUsageProjectionRow",
        "CostAnalysisGapProjectionRow",
        "cost_analysis_usage_projection",
        "cost_analysis_gap_projection",
        "source_changed_at >",
    ):
        if retired in active_source:
            raise AssertionError(f"active Cost Analysis source retained {retired}")

    def field_count(struct_name: str) -> int:
        match = re.search(
            rf"pub struct {struct_name} \{{(?P<body>.*?)\n    \}}",
            module_source,
            re.DOTALL,
        )
        if match is None:
            raise AssertionError(f"{struct_name} source is missing")
        return len(re.findall(r"\bpub\s+[a-z0-9_]+:", match.group("body")))

    if field_count("CostAnalysisRequestProjectionRow") != 25:
        raise AssertionError("Cost Analysis request projection must contain 25 fields")
    measure_source = re.search(
        r"pub struct CostAnalysisMeasureProjectionRow \{(?P<body>.*?)\n    \}",
        module_source,
        re.DOTALL,
    )
    if measure_source is None or field_count("CostAnalysisMeasureProjectionRow") != 27:
        raise AssertionError("Cost Analysis measure projection must contain 27 fields")
    if "projection_epoch" in measure_source.group("body"):
        raise AssertionError("Cost Analysis measure projection must not contain an epoch")

    for required in (
        "pg_advisory_xact_lock_shared",
        "COST_ANALYSIS_REBUILD_GATE",
        "write_rebuild_projection",
        "CostAnalysisRebuildOwner",
        "last_rebuild_started_at",
        "cost_analysis_measure_projection::table",
        "ProjectionWriteOutcome::NoOp",
    ):
        if required not in active_source:
            raise AssertionError(f"Cost Analysis generation contract is missing {required}")
    if "pg_advisory_xact_lock_shared" not in writer_source:
        raise AssertionError("ordinary Cost Analysis writer does not hold the shared gate")
    if "pg_advisory_xact_lock" not in rebuild_source:
        raise AssertionError("Cost Analysis rebuild does not hold the exclusive gate")
    if "snapshot.request.persisted_at" not in projection_source or "created_at()" not in projection_source:
        raise AssertionError("Cost Analysis source_changed_at does not include persisted USD facts")
    if "let cost_event_at = snapshot.request.received_at" not in projection_source:
        raise AssertionError("Cost Analysis event time is not Request received_at")
    if ".upstream_request_sent_at" not in projection_source:
        raise AssertionError("Cost Analysis pricing time does not use exact dispatch evidence")

    for required in (
        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ",
        "pg_advisory_xact_lock_shared",
        "load_ready_analysis_state!",
        "filtered_parent_query!",
        "COST_ANALYSIS_QUERY_BATCH_MAX",
        "load_analysis_measures!",
        "assemble_projection_rows",
    ):
        if required not in query_source:
            raise AssertionError(f"Cost Analysis consistent query is missing {required}")
    if "pub const COST_ANALYSIS_QUERY_BATCH_MAX: usize = 5_000" not in module_source:
        raise AssertionError("Cost Analysis query batch limit must remain 5,000")
    if "pub const MAX_QUERY_SCAN_ROWS: u64 = 1_000_000" not in (
        ROOT / "server/src/service/cost_analysis/mod.rs"
    ).read_text(encoding="utf-8"):
        raise AssertionError("Cost Analysis theoretical scan cap must remain 1,000,000")
    if "RequestRecordRepository::load_by_record_ids" not in retrieval_source:
        raise AssertionError("Cost Analysis does not resolve immutable RequestRecord history")
    if "event_key = (parent.cost_event_at, parent.request_record_id)" not in retrieval_source:
        raise AssertionError("Cost Analysis historical label ordering key is missing")
    if "BTreeMap<i64, DimensionTopAccumulator>" not in aggregation_source:
        raise AssertionError("Cost Analysis physical dimensions can still split on rename")
    if (ROOT / "server/src/service/cost_analysis/scale.rs").exists():
        raise AssertionError("pre-1.0 Cost Analysis must not retain million-row fixture tests")


def assert_metrics_ingestion_source_contract() -> None:
    module_source = (ROOT / "crates/database/src/metrics/mod.rs").read_text(encoding="utf-8")
    ingestion_source = (ROOT / "crates/database/src/metrics/ingestion.rs").read_text(encoding="utf-8")
    rollup_source = (ROOT / "server/src/service/metrics/rollup.rs").read_text(encoding="utf-8")
    service_source = (ROOT / "server/src/service/metrics/service.rs").read_text(encoding="utf-8")
    reconciliation_source = (ROOT / "server/src/service/metrics/reconciliation/mod.rs").read_text(encoding="utf-8")

    expected_fields = {
        "MetricIngestedRequestRecord": 2,
        "MetricRequestRollupMinute": 18,
        "MetricUsageRollupMinute": 25,
        "MetricHttpStatusRollupMinute": 5,
    }
    for struct_name, expected in expected_fields.items():
        match = re.search(
            rf"pub struct {struct_name} \{{(?P<body>.*?)\n    \}}",
            module_source,
            re.DOTALL,
        )
        if match is None:
            raise AssertionError(f"metrics source is missing {struct_name}")
        actual = len(re.findall(r"\bpub\s+[a-z0-9_]+:", match.group("body")))
        if actual != expected:
            raise AssertionError(f"{struct_name} must contain {expected} fields, found {actual}")

    active_source = ingestion_source + rollup_source + service_source + reconciliation_source
    for required in (
        "metric_ingested_request_record::table",
        "metric_request_rollup_minute::table",
        "metric_usage_rollup_minute::table",
        "metric_http_status_rollup_minute::table",
        "checked_metric_add",
        "METRICS_INGEST_GATE",
        "operation_gate",
        "repair_in_progress",
        "METRIC_BUCKET_MS",
        "ProviderCredential",
        "ProviderModel",
        "label_received_at",
        "label_request_record_id",
    ):
        if required not in active_source:
            raise AssertionError(f"metrics ingestion contract is missing {required}")
    for retired in ("ProviderApiKey", "provider_api_key", "rollup_bucket_seconds"):
        if retired in rollup_source:
            raise AssertionError(f"metrics rollup retained retired contract {retired}")
    ingest_body = ingestion_source.split("pub async fn ingest_metric_rollups", 1)[1]
    if ingest_body.index("metric_ingested_request_record::table") > ingest_body.index("for delta in &request_rollups"):
        raise AssertionError("metrics Marker is not written before Rollup deltas")
    if "request_record::dsl::received_at" not in ingestion_source:
        raise AssertionError("metrics repair does not locate Markers through Request received_at")

    query_source = (ROOT / "crates/database/src/metrics/query.rs").read_text(encoding="utf-8")
    metrics_query_service = (ROOT / "server/src/service/metrics/query.rs").read_text(
        encoding="utf-8"
    )
    metrics_usage_service = (ROOT / "server/src/service/metrics/usage.rs").read_text(
        encoding="utf-8"
    )
    usage_controller = (ROOT / "server/src/controller/stat/usage.rs").read_text(
        encoding="utf-8"
    )
    metrics_config = (ROOT / "server/src/config/metrics.rs").read_text(encoding="utf-8")
    for required in (
        ".left_join(",
        "metric_usage_rollup_minute::dsl::usage_fact_count.nullable()",
        "MetricRequestMinuteAggregate",
        "update_historical_label",
        "checked_metric_add",
    ):
        if required not in query_source:
            raise AssertionError(f"metrics query contract is missing {required}")
    if "provider_api_key_id" in metrics_query_service + metrics_usage_service + usage_controller:
        raise AssertionError("Metrics management API retained provider_api_key_id")
    if "provider_credential_id" not in metrics_usage_service + usage_controller:
        raise AssertionError("Metrics management API is missing provider_credential_id")
    if "METRICS_ROLLUP_BUCKET_SECONDS: u64 = 60" not in metrics_config:
        raise AssertionError("Metrics bucket width is not fixed at 60 seconds")
    if "must be {METRICS_ROLLUP_BUCKET_SECONDS}" not in metrics_config:
        raise AssertionError("Metrics config does not reject alternate bucket widths")
