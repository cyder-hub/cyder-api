#!/usr/bin/env python3
"""Execute the current baseline-plus-increments schema contract on SQLite or PostgreSQL 17."""

from __future__ import annotations

import argparse
import os
import pathlib
import re
import shutil
import sqlite3
import subprocess
import sys
import urllib.parse
from dataclasses import dataclass


ROOT = pathlib.Path(__file__).resolve().parents[1]
FIXTURE_DIR = ROOT / "crates/database/tests/fixtures/r99_schema"
MIGRATION_ROOT = ROOT / "crates/database/migrations"
TASK_DOCUMENT = ROOT / "task/schema-task.md"
EXPECTED_TABLES = 54
EXPECTED_COLUMNS = 618
EXPECTED_MAX_COLUMNS = 32
POSTGRES_DATABASE = "cyder_schema_test"
DEFAULT_POSTGRES_CONTAINER = "cyder-r99-postgres17"
SCHEMA_NAME = f"r99_schema_contract_{os.getpid()}"

REQUEST_LIST_PROJECTION_SQL = """
SELECT
    r.record_id, r.request_id, r.client_request_id,
    r.api_key_id, r.api_key_version_id, r.api_key_credential_id,
    r.logical_model_id, r.logical_model_version_id,
    r.provider_id, r.provider_version_id, r.model_id, r.model_version_id,
    r.source_id, r.source_version_id,
    r.operation, r.downstream_protocol, r.upstream_protocol, r.stream_mode,
    r.requested_model_name, r.requested_model_namespace, r.requested_model_variant,
    r.status, r.terminal_stage, r.visibility, r.error_code,
    r.received_at, r.persisted_at, r.total_duration_ms,
    r.upstream_request_sent_after_ms, r.first_response_body_after_ms,
    r.first_token_after_ms
FROM request_record AS r
ORDER BY r.received_at DESC, r.record_id DESC
LIMIT 51
"""

QUOTA_CURRENT_WINDOW_SQL = """
SELECT api_key_id, window_kind, window_start, request_count,
       known_token_lower_bound, token_usage_gap_count
FROM api_key_quota_rollup
WHERE (window_kind = 'DAY' AND window_start = 0)
   OR (window_kind = 'MONTH' AND window_start = 0)
ORDER BY api_key_id, window_kind
"""

METRICS_REQUEST_USAGE_QUERY_SQL = """
SELECT r.bucket_start_ms, r.scope_type, r.scope_id, r.request_count,
       u.usage_fact_count
FROM metric_request_rollup_minute AS r
LEFT JOIN metric_usage_rollup_minute AS u
  ON u.bucket_start_ms = r.bucket_start_ms
 AND u.scope_type = r.scope_type
 AND u.scope_id = r.scope_id
WHERE r.scope_type = 'GLOBAL'
  AND r.bucket_start_ms >= 0
  AND r.bucket_start_ms < 120000
ORDER BY r.bucket_start_ms, r.scope_id
"""


@dataclass(frozen=True)
class Case:
    name: str
    sql: str
    should_pass: bool
    assertion_sql: str | None = None
    assertion_value: str | None = None


CLONE_DISPATCHED_REQUEST = """
INSERT INTO request_record
SELECT 709, '00000000-0000-0000-0000-000000000709', client_request_id,
    api_key_id, api_key_version_id, api_key_credential_id,
    logical_model_id, logical_model_version_id, provider_id, provider_version_id,
    model_id, model_version_id, source_id, source_version_id, provider_credential_id,
    operation, downstream_protocol, upstream_protocol, stream_mode,
    requested_model_name, requested_model_namespace, requested_model_variant,
    status, terminal_stage, visibility, error_code, received_at, persisted_at,
    total_duration_ms, upstream_request_sent_after_ms,
    first_response_body_after_ms, first_token_after_ms
FROM request_record WHERE record_id = 701;
INSERT INTO request_record_detail
SELECT 709, evidence_schema_version, evidence_content_sha256, client_ip,
    downstream_route_id, base_requested_model_name, resolved_patch_suffix,
    source_selection_reason, upstream_request_target, upstream_request_target_truncated,
    upstream_request_target_original_bytes, upstream_outcome, actual_response_mode,
    upstream_http_status, downstream_http_status, error_http_status, timeout_phase,
    retry_after_seconds, error_summary, error_summary_truncated,
    error_summary_original_bytes, upstream_request_sent_at,
    upstream_response_headers_after_ms, upstream_first_body_chunk_after_ms,
    max_upstream_response_idle_ms
FROM request_record_detail WHERE request_record_id = 701;
"""

RATED_SAME_CURRENCY_COST = CLONE_DISPATCHED_REQUEST + """
INSERT INTO cost_fact VALUES (
    709, 2, 1, 1, 2, 'METERED', NULL, 'RATED', 'RESOLVED', 22,
    401, 411, 'STANDARD', NULL, 'USD', 7, NULL,
    {{BLOB32}}, {{BLOB32_ALT}}, '{}', 30
);
"""

PARTIAL_SAME_CURRENCY_COST = CLONE_DISPATCHED_REQUEST + """
INSERT INTO cost_fact VALUES (
    709, 2, 1, 1, 2, 'METERED', NULL, 'PARTIALLY_RATED', 'RESOLVED', 22,
    401, 411, 'STANDARD', NULL, 'USD', NULL, 5,
    {{BLOB32}}, {{BLOB32_ALT}}, '{}', 30
);
"""


CASES = (
    Case("valid_graph", "SELECT 1;", True),
    Case(
        "cross_provider_default_source",
        """
        INSERT INTO provider_version (
            id, provider_id, version_no, name, is_enabled,
            credential_selection_mode, default_source_id, created_at
        ) VALUES (103, 1, 2, 'Provider A v2', {{TRUE}}, 'QUEUE', 12, 4);
        """,
        False,
    ),
    Case(
        "cross_provider_binding",
        "INSERT INTO model_version_source_binding VALUES (121, 1, 12, {{FALSE}});",
        False,
    ),
    Case(
        "cross_root_request_credential",
        """
        INSERT INTO request_record
        SELECT 702, '00000000-0000-0000-0000-000000000702', client_request_id,
            api_key_id, api_key_version_id, 172, logical_model_id, logical_model_version_id,
            provider_id, provider_version_id, model_id, model_version_id, source_id,
            source_version_id, provider_credential_id, operation, downstream_protocol,
            upstream_protocol, stream_mode, requested_model_name, requested_model_namespace,
            requested_model_variant, status, terminal_stage, visibility, error_code,
            received_at, persisted_at, total_duration_ms, upstream_request_sent_after_ms,
            first_response_body_after_ms, first_token_after_ms
        FROM request_record WHERE record_id = 701;
        """,
        False,
    ),
    Case(
        "cross_root_request_provider_version",
        """
        INSERT INTO request_record
        SELECT 704, '00000000-0000-0000-0000-000000000704', client_request_id,
            api_key_id, api_key_version_id, api_key_credential_id,
            logical_model_id, logical_model_version_id, provider_id, 102, model_id,
            model_version_id, source_id, source_version_id, provider_credential_id,
            operation, downstream_protocol, upstream_protocol, stream_mode,
            requested_model_name, requested_model_namespace, requested_model_variant,
            status, terminal_stage, visibility, error_code, received_at, persisted_at,
            total_duration_ms, upstream_request_sent_after_ms,
            first_response_body_after_ms, first_token_after_ms
        FROM request_record WHERE record_id = 701;
        """,
        False,
    ),
    Case(
        "cross_root_request_model_version",
        """
        INSERT INTO request_record
        SELECT 705, '00000000-0000-0000-0000-000000000705', client_request_id,
            api_key_id, api_key_version_id, api_key_credential_id,
            logical_model_id, logical_model_version_id, provider_id, provider_version_id,
            model_id, 122, source_id, source_version_id, provider_credential_id,
            operation, downstream_protocol, upstream_protocol, stream_mode,
            requested_model_name, requested_model_namespace, requested_model_variant,
            status, terminal_stage, visibility, error_code, received_at, persisted_at,
            total_duration_ms, upstream_request_sent_after_ms,
            first_response_body_after_ms, first_token_after_ms
        FROM request_record WHERE record_id = 701;
        """,
        False,
    ),
    Case(
        "cross_root_request_source_version",
        """
        INSERT INTO request_record
        SELECT 706, '00000000-0000-0000-0000-000000000706', client_request_id,
            api_key_id, api_key_version_id, api_key_credential_id,
            logical_model_id, logical_model_version_id, provider_id, provider_version_id,
            model_id, model_version_id, source_id, 112, provider_credential_id,
            operation, downstream_protocol, upstream_protocol, stream_mode,
            requested_model_name, requested_model_namespace, requested_model_variant,
            status, terminal_stage, visibility, error_code, received_at, persisted_at,
            total_duration_ms, upstream_request_sent_after_ms,
            first_response_body_after_ms, first_token_after_ms
        FROM request_record WHERE record_id = 701;
        """,
        False,
    ),
    Case(
        "cross_root_request_provider_credential",
        """
        INSERT INTO request_record
        SELECT 707, '00000000-0000-0000-0000-000000000707', client_request_id,
            api_key_id, api_key_version_id, api_key_credential_id,
            logical_model_id, logical_model_version_id, provider_id, provider_version_id,
            model_id, model_version_id, source_id, source_version_id, 32,
            operation, downstream_protocol, upstream_protocol, stream_mode,
            requested_model_name, requested_model_namespace, requested_model_variant,
            status, terminal_stage, visibility, error_code, received_at, persisted_at,
            total_duration_ms, upstream_request_sent_after_ms,
            first_response_body_after_ms, first_token_after_ms
        FROM request_record WHERE record_id = 701;
        """,
        False,
    ),
    Case(
        "cross_key_settlement",
        """
        INSERT INTO credit_settlement (
            request_record_id, schema_version, api_key_id, credit_account_id, fx_rate_fact_id,
            status, account_currency_code, converted_amount_picos, failure_reason, created_at
        ) VALUES (701, 1, 61, 502, 611, 'UNSETTLED', 'USD', NULL, 'RATING_FAILED', 31);
        """,
        False,
    ),
    Case(
        "valid_settlement_ownership",
        """
        INSERT INTO credit_settlement (
            request_record_id, schema_version, api_key_id, credit_account_id, fx_rate_fact_id,
            status, account_currency_code, converted_amount_picos, failure_reason, created_at
        ) VALUES (701, 1, 61, 501, 611, 'UNSETTLED', 'USD', NULL, 'RATING_FAILED', 31);
        """,
        True,
    ),
    Case(
        "settlement_schema_version_rejected",
        """
        INSERT INTO credit_settlement VALUES
            (701, 2, 61, 501, 611, 'UNSETTLED', 'USD', NULL, 'RATING_FAILED', 31);
        """,
        False,
    ),
    Case(
        "settlement_missing_cost_for_request_rejected",
        CLONE_DISPATCHED_REQUEST
        + """
        INSERT INTO credit_settlement VALUES
            (709, 1, 61, 501, 611, 'UNSETTLED', 'USD', NULL, 'RATING_FAILED', 31);
        """,
        False,
    ),
    Case(
        "settlement_failure_must_match_cost_status",
        """
        INSERT INTO credit_settlement VALUES
            (701, 1, 61, 501, 611, 'UNSETTLED', 'USD', NULL, 'UNRATED', 31);
        """,
        False,
    ),
    Case(
        "rated_same_currency_settlement_retains_fx_anchor",
        RATED_SAME_CURRENCY_COST
        + """
        INSERT INTO credit_settlement VALUES
            (709, 1, 61, 501, 611, 'SETTLED', 'USD', 7, NULL, 31);
        """,
        True,
        "SELECT CAST(fx_rate_fact_id AS TEXT) || ',' || CAST(converted_amount_picos AS TEXT) FROM credit_settlement WHERE request_record_id = 709;",
        "611,7",
    ),
    Case(
        "rated_same_currency_wrong_amount_rejected",
        RATED_SAME_CURRENCY_COST
        + """
        INSERT INTO credit_settlement VALUES
            (709, 1, 61, 501, 611, 'SETTLED', 'USD', 8, NULL, 31);
        """,
        False,
    ),
    Case(
        "partial_same_currency_settlement_valid",
        PARTIAL_SAME_CURRENCY_COST
        + """
        INSERT INTO credit_settlement VALUES
            (709, 1, 61, 501, 611, 'PARTIALLY_SETTLED', 'USD', 5, NULL, 31);
        """,
        True,
    ),
    Case(
        "partial_cannot_drop_known_amount_as_unrated",
        PARTIAL_SAME_CURRENCY_COST
        + """
        INSERT INTO credit_settlement VALUES
            (709, 1, 61, 501, 611, 'UNSETTLED', 'USD', NULL, 'UNRATED', 31);
        """,
        False,
    ),
    Case(
        "unrated_settlement_valid",
        CLONE_DISPATCHED_REQUEST
        + """
        INSERT INTO cost_fact VALUES (
            709, 2, 1, NULL, 2, 'METERED', NULL, 'UNRATED', 'MISSING_BINDING', 22,
            NULL, NULL, NULL, NULL, NULL, NULL, NULL,
            {{BLOB32}}, {{BLOB32_ALT}}, '{}', 30
        );
        INSERT INTO credit_settlement VALUES
            (709, 1, 61, 501, 611, 'UNSETTLED', 'USD', NULL, 'UNRATED', 31);
        """,
        True,
    ),
    Case(
        "not_billable_must_not_create_settlement",
        CLONE_DISPATCHED_REQUEST
        + """
        INSERT INTO cost_fact VALUES (
            709, 2, 1, NULL, 2, 'FREE', 'MODEL_FREE', 'NOT_BILLABLE', NULL, NULL,
            NULL, NULL, NULL, NULL, NULL, NULL, NULL,
            {{BLOB32}}, {{BLOB32_ALT}}, '{}', 30
        );
        INSERT INTO credit_settlement VALUES
            (709, 1, 61, 501, 611, 'UNSETTLED', 'USD', NULL, 'UNRATED', 31);
        """,
        False,
    ),
    Case(
        "cross_currency_fx_pair_mismatch_rejected",
        CLONE_DISPATCHED_REQUEST
        + """
        INSERT INTO cost_fact VALUES (
            709, 2, 1, 1, 2, 'METERED', NULL, 'RATED', 'RESOLVED', 22,
            401, 411, 'STANDARD', NULL, 'EUR', 7, NULL,
            {{BLOB32}}, {{BLOB32_ALT}}, '{}', 30
        );
        INSERT INTO credit_settlement VALUES
            (709, 1, 61, 501, 611, 'SETTLED', 'USD', 49, NULL, 31);
        """,
        False,
    ),
    Case(
        "fx_fact_must_be_effective_at_pricing_time",
        RATED_SAME_CURRENCY_COST
        + """
        INSERT INTO fx_rate_fact VALUES
            (612, 601, 1, 'EUR', 'USD', 2, 1, 'DIRECT', NULL, NULL, 23);
        INSERT INTO credit_settlement VALUES
            (709, 1, 61, 501, 612, 'SETTLED', 'USD', 7, NULL, 31);
        """,
        False,
    ),
    Case(
        "fx_overflow_is_explicit_unsettled_fact",
        CLONE_DISPATCHED_REQUEST
        + """
        INSERT INTO fx_rate_fact VALUES
            (612, 601, 1, 'EUR', 'USD', 9223372036854775807, 1, 'DIRECT', NULL, NULL, 14);
        INSERT INTO cost_fact VALUES (
            709, 2, 1, 1, 2, 'METERED', NULL, 'RATED', 'RESOLVED', 22,
            401, 411, 'STANDARD', NULL, 'EUR', 9223372036854775807, NULL,
            {{BLOB32}}, {{BLOB32_ALT}}, '{}', 30
        );
        INSERT INTO credit_settlement VALUES
            (709, 1, 61, 501, 612, 'UNSETTLED', 'USD', NULL, 'FX_CONVERSION_OVERFLOW', 31);
        """,
        True,
    ),
    Case(
        "cost_debit_matches_settlement_exactly",
        RATED_SAME_CURRENCY_COST
        + """
        INSERT INTO credit_settlement VALUES
            (709, 1, 61, 501, 611, 'SETTLED', 'USD', 7, NULL, 31);
        INSERT INTO credit_transaction VALUES
            (801, 501, 'COST_DEBIT', -7, NULL, 709, NULL, 31);
        """,
        True,
    ),
    Case(
        "cost_debit_amount_mismatch_rejected",
        RATED_SAME_CURRENCY_COST
        + """
        INSERT INTO credit_settlement VALUES
            (709, 1, 61, 501, 611, 'SETTLED', 'USD', 7, NULL, 31);
        INSERT INTO credit_transaction VALUES
            (801, 501, 'COST_DEBIT', -6, NULL, 709, NULL, 31);
        """,
        False,
    ),
    Case(
        "replenishment_historical_version_and_exact_grant",
        """
        INSERT INTO credit_replenishment_plan VALUES
            (901, 501, 1, {{TRUE}}, 100, 20, 20);
        INSERT INTO credit_replenishment_plan_version VALUES
            (911, 901, 1, 1, 'FIXED_GRANT', 1000000, 3000000, 'DAILY', 'UTC', 0, 20);
        INSERT INTO credit_replenishment_cycle VALUES
            (921, 501, 901, 911, 'DAILY:1970-01-01', 100, 0, 1000000, 100);
        INSERT INTO credit_transaction VALUES
            (931, 501, 'PERIODIC_GRANT', 1000000, NULL, NULL, 921, 100);
        UPDATE credit_balance_projection
        SET revision = 1, available_amount_picos = 1000000, updated_at = 100
        WHERE credit_account_id = 501;
        UPDATE credit_replenishment_plan
        SET revision = 2, next_scheduled_at = 200, updated_at = 150
        WHERE id = 901;
        INSERT INTO credit_replenishment_plan_version VALUES
            (912, 901, 2, 1, 'TOP_UP_TO', 5000000, NULL, 'DAILY', 'UTC', 200, 150);
        """,
        True,
        """
        SELECT CAST((SELECT plan_version_id FROM credit_replenishment_cycle WHERE id = 921) AS TEXT)
            || ',' || CAST((SELECT count(*) FROM credit_replenishment_plan_version WHERE plan_id = 901) AS TEXT)
            || ',' || CAST((SELECT amount_picos FROM credit_transaction WHERE replenishment_cycle_id = 921) AS TEXT);
        """,
        "911,2,1000000",
    ),
    Case(
        "replenishment_top_up_requires_null_cap",
        """
        INSERT INTO credit_replenishment_plan VALUES
            (901, 501, 1, {{TRUE}}, 100, 20, 20);
        INSERT INTO credit_replenishment_plan_version VALUES
            (911, 901, 1, 1, 'TOP_UP_TO', 5000000, 5000000, 'MONTHLY', 'UTC', 0, 20);
        """,
        False,
    ),
    Case(
        "replenishment_plan_identity_is_immutable",
        """
        INSERT INTO credit_replenishment_plan VALUES
            (901, 501, 1, {{TRUE}}, 100, 20, 20);
        UPDATE credit_replenishment_plan SET credit_account_id = 502 WHERE id = 901;
        """,
        False,
    ),
    Case(
        "replenishment_version_requires_known_schema",
        """
        INSERT INTO credit_replenishment_plan VALUES
            (901, 501, 1, {{TRUE}}, 100, 20, 20);
        INSERT INTO credit_replenishment_plan_version VALUES
            (911, 901, 1, 2, 'TOP_UP_TO', 5000000, NULL, 'MONTHLY', 'UTC', 0, 20);
        """,
        False,
    ),
    Case(
        "replenishment_version_requires_whole_micros",
        """
        INSERT INTO credit_replenishment_plan VALUES
            (901, 501, 1, {{TRUE}}, 100, 20, 20);
        INSERT INTO credit_replenishment_plan_version VALUES
            (911, 901, 1, 1, 'FIXED_GRANT', 1000001, 3000000, 'DAILY', 'UTC', 0, 20);
        """,
        False,
    ),
    Case(
        "replenishment_cycle_uses_greatest_applicable_version",
        """
        INSERT INTO credit_replenishment_plan VALUES
            (901, 501, 1, {{TRUE}}, 100, 20, 20);
        INSERT INTO credit_replenishment_plan_version VALUES
            (911, 901, 1, 1, 'FIXED_GRANT', 1000000, 3000000, 'DAILY', 'UTC', 0, 20);
        INSERT INTO credit_replenishment_plan_version VALUES
            (912, 901, 2, 1, 'TOP_UP_TO', 5000000, NULL, 'DAILY', 'UTC', 100, 50);
        INSERT INTO credit_replenishment_cycle VALUES
            (921, 501, 901, 911, 'DAILY:1970-01-01', 100, 0, 1000000, 100);
        """,
        False,
    ),
    Case(
        "replenishment_zero_grant_keeps_cycle_without_transaction",
        """
        INSERT INTO credit_replenishment_plan VALUES
            (901, 501, 1, {{TRUE}}, 100, 20, 20);
        INSERT INTO credit_replenishment_plan_version VALUES
            (911, 901, 1, 1, 'FIXED_GRANT', 1000000, 3000000, 'WEEKLY', 'UTC', 0, 20);
        INSERT INTO credit_replenishment_cycle VALUES
            (921, 501, 901, 911, 'WEEKLY:1970-01-01', 100, 3000000, 0, 100);
        """,
        True,
        """
        SELECT CAST((SELECT count(*) FROM credit_replenishment_cycle WHERE id = 921) AS TEXT)
            || ',' || CAST((SELECT count(*) FROM credit_transaction WHERE replenishment_cycle_id = 921) AS TEXT);
        """,
        "1,0",
    ),
    Case(
        "replenishment_zero_grant_rejects_transaction",
        """
        INSERT INTO credit_replenishment_plan VALUES
            (901, 501, 1, {{TRUE}}, 100, 20, 20);
        INSERT INTO credit_replenishment_plan_version VALUES
            (911, 901, 1, 1, 'FIXED_GRANT', 1000000, 3000000, 'WEEKLY', 'UTC', 0, 20);
        INSERT INTO credit_replenishment_cycle VALUES
            (921, 501, 901, 911, 'WEEKLY:1970-01-01', 100, 3000000, 0, 100);
        INSERT INTO credit_transaction VALUES
            (931, 501, 'PERIODIC_GRANT', 1000000, NULL, NULL, 921, 100);
        """,
        False,
    ),
    Case(
        "replenishment_cycle_key_matches_interval",
        """
        INSERT INTO credit_replenishment_plan VALUES
            (901, 501, 1, {{TRUE}}, 100, 20, 20);
        INSERT INTO credit_replenishment_plan_version VALUES
            (911, 901, 1, 1, 'FIXED_GRANT', 1000000, 3000000, 'DAILY', 'UTC', 0, 20);
        INSERT INTO credit_replenishment_cycle VALUES
            (921, 501, 901, 911, 'MONTHLY:1970-01-01', 100, 0, 1000000, 100);
        """,
        False,
    ),
    Case(
        "replenishment_cycle_keeps_account_parent_chain",
        """
        INSERT INTO credit_replenishment_plan VALUES
            (901, 501, 1, {{TRUE}}, 100, 20, 20);
        INSERT INTO credit_replenishment_plan_version VALUES
            (911, 901, 1, 1, 'FIXED_GRANT', 1000000, 3000000, 'DAILY', 'UTC', 0, 20);
        INSERT INTO credit_replenishment_cycle VALUES
            (921, 502, 901, 911, 'DAILY:1970-01-01', 100, 0, 1000000, 100);
        """,
        False,
    ),
    Case(
        "replenishment_cycle_unique_per_local_key",
        """
        INSERT INTO credit_replenishment_plan VALUES
            (901, 501, 1, {{TRUE}}, 100, 20, 20);
        INSERT INTO credit_replenishment_plan_version VALUES
            (911, 901, 1, 1, 'FIXED_GRANT', 1000000, 3000000, 'DAILY', 'UTC', 0, 20);
        INSERT INTO credit_replenishment_cycle VALUES
            (921, 501, 901, 911, 'DAILY:1970-01-01', 100, 0, 1000000, 100);
        INSERT INTO credit_replenishment_cycle VALUES
            (922, 501, 901, 911, 'DAILY:1970-01-01', 100, 0, 1000000, 100);
        """,
        False,
    ),
    Case(
        "replenishment_periodic_transaction_must_equal_cycle",
        """
        INSERT INTO credit_replenishment_plan VALUES
            (901, 501, 1, {{TRUE}}, 100, 20, 20);
        INSERT INTO credit_replenishment_plan_version VALUES
            (911, 901, 1, 1, 'FIXED_GRANT', 1000000, 3000000, 'DAILY', 'UTC', 0, 20);
        INSERT INTO credit_replenishment_cycle VALUES
            (921, 501, 901, 911, 'DAILY:1970-01-01', 100, 0, 1000000, 100);
        INSERT INTO credit_transaction VALUES
            (931, 501, 'PERIODIC_GRANT', 2000000, NULL, NULL, 921, 100);
        """,
        False,
    ),
    Case(
        "cross_account_transaction_source",
        """
        INSERT INTO credit_settlement (
            request_record_id, schema_version, api_key_id, credit_account_id, fx_rate_fact_id,
            status, account_currency_code, converted_amount_picos, failure_reason, created_at
        ) VALUES (701, 1, 61, 501, 611, 'UNSETTLED', 'USD', NULL, 'RATING_FAILED', 31);
        INSERT INTO credit_transaction (
            id, credit_account_id, kind, amount_picos, manager_operation_id,
            request_record_id, replenishment_cycle_id, created_at
        ) VALUES (801, 502, 'COST_DEBIT', -1, NULL, 701, NULL, 32);
        """,
        False,
    ),
    Case(
        "credit_adjustment_add_valid",
        """
        INSERT INTO credit_adjustment_receipt VALUES (
            '123e4567-e89b-42d3-a456-426614174001', 501, 'ADD',
            1000000, 1000000, 1000000, 1, 'manual add', 20
        );
        INSERT INTO credit_transaction VALUES (
            801, 501, 'MANUAL_ADD', 1000000,
            '123e4567-e89b-42d3-a456-426614174001', NULL, NULL, 20
        );
        UPDATE credit_balance_projection SET revision = 1,
            available_amount_picos = 1000000, updated_at = 20
        WHERE credit_account_id = 501;
        """,
        True,
        """
        SELECT CAST((SELECT count(*) FROM credit_adjustment_receipt) AS TEXT) || ',' ||
               CAST((SELECT count(*) FROM credit_transaction) AS TEXT) || ',' ||
               CAST((SELECT available_amount_picos FROM credit_balance_projection WHERE credit_account_id = 501) AS TEXT) || ',' ||
               CAST((SELECT revision FROM credit_balance_projection WHERE credit_account_id = 501) AS TEXT);
        """,
        "1,1,1000000,1",
    ),
    Case(
        "credit_adjustment_signed_balance_valid",
        """
        INSERT INTO credit_adjustment_receipt VALUES (
            '123e4567-e89b-42d3-a456-426614174002', 501, 'DEDUCT',
            1000000, -1000000, -1000000, 1, 'manual deduct', 20
        );
        INSERT INTO credit_transaction VALUES (
            801, 501, 'MANUAL_DEDUCT', -1000000,
            '123e4567-e89b-42d3-a456-426614174002', NULL, NULL, 20
        );
        UPDATE credit_balance_projection SET revision = 1,
            available_amount_picos = -1000000, updated_at = 20
        WHERE credit_account_id = 501;
        """,
        True,
    ),
    Case(
        "credit_adjustment_zero_set_receipt_valid",
        """
        INSERT INTO credit_adjustment_receipt VALUES (
            '123e4567-e89b-42d3-a456-426614174003', 501, 'SET_TO',
            0, 0, 0, 0, 'already zero', 20
        );
        """,
        True,
        """
        SELECT CAST((SELECT count(*) FROM credit_transaction) AS TEXT) || ',' ||
               CAST((SELECT revision FROM credit_balance_projection WHERE credit_account_id = 501) AS TEXT);
        """,
        "0,0",
    ),
    Case(
        "credit_adjustment_noncanonical_operation_id",
        """
        INSERT INTO credit_adjustment_receipt VALUES (
            '123E4567-E89B-42D3-A456-426614174004', 501, 'SET_TO',
            0, 0, 0, 0, 'bad UUID', 20
        );
        """,
        False,
    ),
    Case(
        "credit_adjustment_fractional_micro_rejected",
        """
        INSERT INTO credit_adjustment_receipt VALUES (
            '123e4567-e89b-42d3-a456-426614174005', 501, 'ADD',
            1, 1, 1, 1, 'fractional micro', 20
        );
        """,
        False,
    ),
    Case(
        "credit_adjustment_operation_math_rejected",
        """
        INSERT INTO credit_adjustment_receipt VALUES (
            '123e4567-e89b-42d3-a456-426614174006', 501, 'DEDUCT',
            1000000, 1000000, 1000000, 1, 'wrong sign', 20
        );
        """,
        False,
    ),
    Case(
        "credit_adjustment_uncanonical_reason_rejected",
        """
        INSERT INTO credit_adjustment_receipt VALUES (
            '123e4567-e89b-42d3-a456-426614174009', 501, 'SET_TO',
            0, 0, 0, 0, ' padded ', 20
        );
        """,
        False,
    ),
    Case(
        "credit_transaction_zero_rejected",
        """
        INSERT INTO credit_transaction VALUES (
            801, 501, 'OPENING_GRANT', 0, NULL, NULL, NULL, 20
        );
        """,
        False,
    ),
    Case(
        "credit_transaction_cross_account_manager_source",
        """
        INSERT INTO credit_adjustment_receipt VALUES (
            '123e4567-e89b-42d3-a456-426614174007', 501, 'ADD',
            1000000, 1000000, 1000000, 1, 'wrong account', 20
        );
        INSERT INTO credit_transaction VALUES (
            801, 502, 'MANUAL_ADD', 1000000,
            '123e4567-e89b-42d3-a456-426614174007', NULL, NULL, 20
        );
        """,
        False,
    ),
    Case(
        "credit_transaction_multiple_sources_rejected",
        """
        INSERT INTO credit_adjustment_receipt VALUES (
            '123e4567-e89b-42d3-a456-42661417400a', 501, 'ADD',
            1000000, 1000000, 1000000, 1, 'multiple sources', 20
        );
        INSERT INTO credit_settlement (
            request_record_id, schema_version, api_key_id, credit_account_id,
            fx_rate_fact_id, status, account_currency_code,
            converted_amount_picos, failure_reason, created_at
        ) VALUES (701, 1, 61, 501, 611, 'SETTLED', 'USD', 1000000, NULL, 20);
        INSERT INTO credit_transaction VALUES (
            801, 501, 'MANUAL_ADD', 1000000,
            '123e4567-e89b-42d3-a456-42661417400a', 701, NULL, 20
        );
        """,
        False,
    ),
    Case(
        "credit_transaction_second_opening_rejected",
        """
        INSERT INTO credit_transaction VALUES
            (801, 501, 'OPENING_GRANT', 1, NULL, NULL, NULL, 20),
            (802, 501, 'OPENING_GRANT', 1, NULL, NULL, NULL, 21);
        """,
        False,
    ),
    Case(
        "immutable_credit_adjustment_receipt",
        """
        INSERT INTO credit_adjustment_receipt VALUES (
            '123e4567-e89b-42d3-a456-426614174008', 501, 'SET_TO',
            0, 0, 0, 0, 'immutable', 20
        );
        UPDATE credit_adjustment_receipt SET reason = 'changed'
        WHERE operation_id = '123e4567-e89b-42d3-a456-426614174008';
        """,
        False,
    ),
    Case(
        "immutable_credit_transaction",
        """
        INSERT INTO credit_transaction VALUES (
            801, 501, 'OPENING_GRANT', 1, NULL, NULL, NULL, 20
        );
        DELETE FROM credit_transaction WHERE id = 801;
        """,
        False,
    ),
    Case(
        "credit_account_closed_shape_rejected",
        "UPDATE credit_account SET status = 'CLOSED' WHERE id = 501;",
        False,
    ),
    Case(
        "credit_projection_negative_consumed_rejected",
        "UPDATE credit_balance_projection SET consumed_amount_picos = -1 WHERE credit_account_id = 501;",
        False,
    ),
    Case(
        "second_active_api_key_credential",
        """
        INSERT INTO api_key_credential (
            id, api_key_id, api_key_hash, key_prefix, key_last4, secret_ciphertext,
            secret_nonce, secret_format_version, secret_key_fingerprint, created_at, revoked_at
        ) VALUES (173, 61, 'hash-c', 'ck-c', '1003', NULL, NULL, NULL, NULL, 13, NULL);
        """,
        False,
    ),
    Case(
        "api_key_credential_rotation",
        """
        UPDATE api_key_credential SET api_key_hash = NULL, secret_ciphertext = NULL,
            secret_nonce = NULL, secret_format_version = NULL, secret_key_fingerprint = NULL,
            revoked_at = 20 WHERE id = 171;
        INSERT INTO api_key_credential (
            id, api_key_id, api_key_hash, key_prefix, key_last4, secret_ciphertext,
            secret_nonce, secret_format_version, secret_key_fingerprint, created_at, revoked_at
        ) VALUES (173, 61, 'hash-c', 'ck-c', '1003', NULL, NULL, NULL, NULL, 20, NULL);
        UPDATE api_key SET revision = 1, updated_at = 20 WHERE id = 61 AND revision = 0;
        """,
        True,
        """
        SELECT CAST((SELECT count(*) FROM api_key_credential WHERE api_key_id = 61) AS TEXT) || ',' ||
               CAST((SELECT count(*) FROM api_key_credential WHERE api_key_id = 61 AND revoked_at IS NULL) AS TEXT) || ',' ||
               CAST((SELECT count(*) FROM api_key_credential WHERE id = 171 AND revoked_at = 20 AND api_key_hash IS NULL) AS TEXT) || ',' ||
               CAST((SELECT revision FROM api_key WHERE id = 61) AS TEXT);
        """,
        "2,1,1,1",
    ),
    Case(
        "api_key_acl_zero_order",
        """
        INSERT INTO api_key_version (
            id, api_key_id, version_no, name, is_enabled, expires_at, default_action,
            rate_limit_rpm, max_concurrent_requests, quota_daily_requests,
            quota_daily_tokens, quota_monthly_tokens, created_at
        ) VALUES (163, 61, 2, 'Key A', {{TRUE}}, NULL, 'ALLOW', 60, 2, 100, 1000, 10000, 20);
        INSERT INTO api_key_version_acl_rule VALUES
            (163, 0, {{FALSE}}, 'ALLOW', 'PROVIDER', 1, NULL, NULL, NULL);
        """,
        False,
    ),
    Case(
        "api_key_acl_duplicate_disabled_scope",
        """
        INSERT INTO api_key_version (
            id, api_key_id, version_no, name, is_enabled, expires_at, default_action,
            rate_limit_rpm, max_concurrent_requests, quota_daily_requests,
            quota_daily_tokens, quota_monthly_tokens, created_at
        ) VALUES (163, 61, 2, 'Key A', {{TRUE}}, NULL, 'ALLOW', 60, 2, 100, 1000, 10000, 20);
        INSERT INTO api_key_version_acl_rule VALUES
            (163, 1, {{FALSE}}, 'ALLOW', 'PROVIDER', 1, NULL, NULL, NULL),
            (163, 2, {{FALSE}}, 'DENY', 'PROVIDER', 1, NULL, NULL, NULL);
        """,
        False,
    ),
    Case(
        "api_key_acl_nullable_target_shape",
        """
        INSERT INTO api_key_version (
            id, api_key_id, version_no, name, is_enabled, expires_at, default_action,
            rate_limit_rpm, max_concurrent_requests, quota_daily_requests,
            quota_daily_tokens, quota_monthly_tokens, created_at
        ) VALUES (163, 61, 2, 'Key A', {{TRUE}}, NULL, 'ALLOW', 60, 2, 100, 1000, 10000, 20);
        INSERT INTO api_key_version_acl_rule VALUES
            (163, 1, {{TRUE}}, 'ALLOW', 'MODEL', 1, 21, NULL, NULL);
        """,
        False,
    ),
    Case(
        "invalid_nullable_pair",
        """
        INSERT INTO request_record
        SELECT 703, '00000000-0000-0000-0000-000000000703', client_request_id,
            api_key_id, api_key_version_id, api_key_credential_id, 41, NULL,
            provider_id, provider_version_id, model_id, model_version_id, source_id,
            source_version_id, provider_credential_id, operation, downstream_protocol,
            upstream_protocol, stream_mode, requested_model_name, requested_model_namespace,
            requested_model_variant, status, terminal_stage, visibility, error_code,
            received_at, persisted_at, total_duration_ms, upstream_request_sent_after_ms,
            first_response_body_after_ms, first_token_after_ms
        FROM request_record WHERE record_id = 701;
        """,
        False,
    ),
    Case(
        "artifact_complete_manifest_projection_valid",
        """
        INSERT INTO request_artifact (
            request_record_id, artifact_kind, capture_outcome, storage_backend,
            object_state, object_state_updated_at, last_verified_at,
            manifest_schema_version, manifest_payload, manifest_sha256
        ) VALUES (701, 'DOWNSTREAM_REQUEST', 'COMPLETE', 'LOCAL',
            'PRESENT', 21, NULL, 4, '{}', {{BLOB32}});
        """,
        True,
        "SELECT CAST(count(*) AS TEXT) FROM request_artifact WHERE request_record_id = 701;",
        "1",
    ),
    Case(
        "artifact_failed_manifest_projection_valid",
        """
        INSERT INTO request_artifact VALUES (
            701, 'UPSTREAM_REQUEST', 'FAILED', NULL, 'NOT_CREATED', 21, NULL,
            4, '{}', {{BLOB32}}
        );
        """,
        True,
    ),
    Case(
        "artifact_schema_version_closed",
        """
        INSERT INTO request_artifact VALUES (
            701, 'UPSTREAM_REQUEST', 'FAILED', NULL, 'NOT_CREATED', 21, NULL,
            3, '{}', {{BLOB32}}
        );
        """,
        False,
    ),
    Case(
        "artifact_complete_requires_backend",
        """
        INSERT INTO request_artifact VALUES (
            701, 'UPSTREAM_REQUEST', 'COMPLETE', NULL, 'PRESENT', 21, NULL,
            4, '{}', {{BLOB32}}
        );
        """,
        False,
    ),
    Case(
        "artifact_failed_forbids_backend",
        """
        INSERT INTO request_artifact VALUES (
            701, 'UPSTREAM_REQUEST', 'FAILED', 'S3', 'NOT_CREATED', 21, NULL,
            4, '{}', {{BLOB32}}
        );
        """,
        False,
    ),
    Case(
        "artifact_initial_state_must_match_capture",
        """
        INSERT INTO request_artifact VALUES (
            701, 'UPSTREAM_RESPONSE', 'PARTIAL', 'S3', 'MISSING', 21, NULL,
            4, '{}', {{BLOB32}}
        );
        """,
        False,
    ),
    Case(
        "artifact_manifest_is_immutable",
        """
        INSERT INTO request_artifact VALUES (
            701, 'UPSTREAM_RESPONSE', 'PARTIAL', 'S3', 'PRESENT', 21, NULL,
            4, '{}', {{BLOB32}}
        );
        UPDATE request_artifact SET manifest_payload = '{"changed":true}'
        WHERE request_record_id = 701 AND artifact_kind = 'UPSTREAM_RESPONSE';
        """,
        False,
    ),
    Case(
        "artifact_lifecycle_and_verification_valid",
        """
        INSERT INTO request_artifact VALUES (
            701, 'DOWNSTREAM_RESPONSE', 'COMPLETE', 'LOCAL', 'PRESENT', 21, NULL,
            4, '{}', {{BLOB32}}
        );
        UPDATE request_artifact SET object_state = 'MISSING', object_state_updated_at = 22
        WHERE request_record_id = 701 AND artifact_kind = 'DOWNSTREAM_RESPONSE';
        UPDATE request_artifact SET object_state = 'PRESENT', object_state_updated_at = 23,
            last_verified_at = 23
        WHERE request_record_id = 701 AND artifact_kind = 'DOWNSTREAM_RESPONSE';
        UPDATE request_artifact SET object_state = 'CORRUPT', object_state_updated_at = 24
        WHERE request_record_id = 701 AND artifact_kind = 'DOWNSTREAM_RESPONSE';
        """,
        True,
        """
        SELECT object_state || ',' || CAST(object_state_updated_at AS TEXT) || ',' ||
               CAST(last_verified_at AS TEXT)
        FROM request_artifact
        WHERE request_record_id = 701 AND artifact_kind = 'DOWNSTREAM_RESPONSE';
        """,
        "CORRUPT,24,23",
    ),
    Case(
        "artifact_lifecycle_transition_closed",
        """
        INSERT INTO request_artifact VALUES (
            701, 'DOWNSTREAM_RESPONSE', 'COMPLETE', 'LOCAL', 'PRESENT', 21, NULL,
            4, '{}', {{BLOB32}}
        );
        UPDATE request_artifact SET object_state = 'NOT_CREATED', object_state_updated_at = 22
        WHERE request_record_id = 701 AND artifact_kind = 'DOWNSTREAM_RESPONSE';
        """,
        False,
    ),
    Case(
        "artifact_lifecycle_time_monotonic",
        """
        INSERT INTO request_artifact VALUES (
            701, 'DOWNSTREAM_RESPONSE', 'COMPLETE', 'LOCAL', 'PRESENT', 21, NULL,
            4, '{}', {{BLOB32}}
        );
        UPDATE request_artifact SET object_state = 'MISSING', object_state_updated_at = 20
        WHERE request_record_id = 701 AND artifact_kind = 'DOWNSTREAM_RESPONSE';
        """,
        False,
    ),
    Case(
        "artifact_verification_requires_present",
        """
        INSERT INTO request_artifact VALUES (
            701, 'DOWNSTREAM_RESPONSE', 'COMPLETE', 'LOCAL', 'PRESENT', 21, NULL,
            4, '{}', {{BLOB32}}
        );
        UPDATE request_artifact SET object_state = 'MISSING', object_state_updated_at = 22
        WHERE request_record_id = 701 AND artifact_kind = 'DOWNSTREAM_RESPONSE';
        UPDATE request_artifact SET last_verified_at = 23
        WHERE request_record_id = 701 AND artifact_kind = 'DOWNSTREAM_RESPONSE';
        """,
        False,
    ),
    Case(
        "artifact_manifest_payload_limit",
        """
        INSERT INTO request_artifact VALUES (
            701, 'UPSTREAM_REQUEST', 'FAILED', NULL, 'NOT_CREATED', 21, NULL,
            4, {{ARTIFACT_OVERSIZE}}, {{BLOB32}}
        );
        """,
        False,
    ),
    Case(
        "artifact_manifest_digest_width",
        """
        INSERT INTO request_artifact VALUES (
            701, 'UPSTREAM_REQUEST', 'FAILED', NULL, 'NOT_CREATED', 21, NULL,
            4, '{}', {{BLOB8}}
        );
        """,
        False,
    ),
    Case(
        "diagnostic_timeline_and_projections_valid",
        """
        INSERT INTO request_diagnostic VALUES (701, 1, '{}');
        INSERT INTO request_transform_segment_projection VALUES
            (701, 'REQUEST', 'LOSSY'),
            (701, 'RESPONSE', 'EXACT');
        INSERT INTO request_transform_issue_projection VALUES
            (701, 'REQUEST', 1, 'LOSSY', 'DROP', 'UNSUPPORTED_CONTENT',
             'DOWNSTREAM_INPUT', 2);
        """,
        True,
        """
        SELECT CAST((SELECT count(*) FROM request_diagnostic WHERE request_record_id = 701) AS TEXT) || ',' ||
               CAST((SELECT count(*) FROM request_transform_segment_projection WHERE request_record_id = 701) AS TEXT) || ',' ||
               CAST((SELECT count(*) FROM request_transform_issue_projection WHERE request_record_id = 701) AS TEXT);
        """,
        "1,2,1",
    ),
    Case(
        "diagnostic_issue_requires_segment_projection",
        """
        INSERT INTO request_diagnostic VALUES (701, 1, '{}');
        INSERT INTO request_transform_issue_projection VALUES
            (701, 'REQUEST', 1, 'FAILED', 'REJECT', 'INVALID_SHAPE', NULL, 1);
        """,
        False,
    ),
    Case(
        "diagnostic_issue_ordinal_out_of_range",
        """
        INSERT INTO request_diagnostic VALUES (701, 1, '{}');
        INSERT INTO request_transform_segment_projection VALUES (701, 'REQUEST', 'FAILED');
        INSERT INTO request_transform_issue_projection VALUES
            (701, 'REQUEST', 33, 'FAILED', 'REJECT', 'INVALID_SHAPE', NULL, 1);
        """,
        False,
    ),
    Case(
        "diagnostic_exact_issue_rejected",
        """
        INSERT INTO request_diagnostic VALUES (701, 1, '{}');
        INSERT INTO request_transform_segment_projection VALUES (701, 'REQUEST', 'EXACT');
        INSERT INTO request_transform_issue_projection VALUES
            (701, 'REQUEST', 1, 'EXACT', 'OBSERVE', 'CANONICALIZED', NULL, 1);
        """,
        False,
    ),
    Case(
        "diagnostic_payload_too_large",
        "INSERT INTO request_diagnostic VALUES (701, 1, {{DIAGNOSTIC_OVERSIZE}});",
        False,
    ),
    Case(
        "request_detail_dispatch_shape_mismatch",
        """
        INSERT INTO request_record
        SELECT 708, '00000000-0000-0000-0000-000000000708', client_request_id,
            api_key_id, api_key_version_id, api_key_credential_id,
            logical_model_id, logical_model_version_id, provider_id, provider_version_id,
            model_id, model_version_id, source_id, source_version_id,
            provider_credential_id, operation, downstream_protocol, upstream_protocol,
            stream_mode, requested_model_name, requested_model_namespace,
            requested_model_variant, status, terminal_stage, visibility, error_code,
            received_at, persisted_at, total_duration_ms, upstream_request_sent_after_ms,
            first_response_body_after_ms, first_token_after_ms
        FROM request_record WHERE record_id = 701;
        INSERT INTO request_record_detail
        SELECT 708, evidence_schema_version, evidence_content_sha256, client_ip,
            downstream_route_id, base_requested_model_name, resolved_patch_suffix,
            source_selection_reason, upstream_request_target,
            upstream_request_target_truncated, upstream_request_target_original_bytes,
            upstream_outcome, actual_response_mode, upstream_http_status,
            downstream_http_status, error_http_status, timeout_phase, retry_after_seconds,
            error_summary, error_summary_truncated, error_summary_original_bytes,
            NULL, upstream_response_headers_after_ms, upstream_first_body_chunk_after_ms,
            max_upstream_response_idle_ms
        FROM request_record_detail WHERE request_record_id = 701;
        """,
        False,
    ),
    Case(
        "usage_fact_all_quantity_source_shapes_valid",
        """
        INSERT INTO usage_fact (
            request_record_id, schema_version, billability, completeness, finality,
            token_uncached_input_quantity, token_uncached_input_source,
            token_cache_write_quantity, token_cache_write_source,
            token_cache_read_quantity, token_cache_read_source,
            token_output_quantity, token_output_source,
            image_input_count_quantity, image_input_count_source,
            image_output_count_quantity, image_output_count_source,
            reasoning_output_tokens_quantity, reasoning_output_tokens_source,
            image_input_tokens_quantity, image_input_tokens_source,
            image_output_tokens_quantity, image_output_tokens_source,
            known_token_lower_bound
        ) VALUES (
            701, 1, 1, 0, 1,
            4, 1, NULL, NULL, NULL, 0, 6, 2,
            0, 2, NULL, NULL, 2, 1, NULL, 0, 1, 2, 10
        );
        """,
        True,
    ),
    Case(
        "usage_fact_invalid_quantity_source_pair",
        """
        INSERT INTO usage_fact (
            request_record_id, schema_version, billability, completeness, finality,
            token_uncached_input_quantity, token_uncached_input_source,
            known_token_lower_bound
        ) VALUES (701, 1, 1, 0, 1, 5, 0, 5);
        """,
        False,
    ),
    Case(
        "usage_fact_lower_bound_mismatch",
        """
        INSERT INTO usage_fact (
            request_record_id, schema_version, billability, completeness, finality,
            token_uncached_input_quantity, token_uncached_input_source,
            token_output_quantity, token_output_source, known_token_lower_bound
        ) VALUES (701, 1, 1, 0, 1, 4, 1, 6, 2, 9);
        """,
        False,
    ),
    Case(
        "reported_cost_absent_valid",
        """
        INSERT INTO reported_cost_evidence VALUES
            (701, 1, 'OPENROUTER_USAGE_COST_USD', 'ABSENT', 'USD', NULL,
             22, 1, '{}');
        """,
        True,
    ),
    Case(
        "reported_cost_unconfigured_profile_rejected",
        """
        INSERT INTO reported_cost_evidence VALUES
            (701, 1, 'NONE', 'ABSENT', 'USD', NULL, 22, 1, '{}');
        """,
        False,
    ),
    Case(
        "reported_cost_state_amount_shape_rejected",
        """
        INSERT INTO reported_cost_evidence VALUES
            (701, 1, 'OPENROUTER_USAGE_COST_USD', 'REPORTED', 'USD', NULL,
             22, 1, '{}');
        """,
        False,
    ),
    Case(
        "reported_cost_payload_too_large",
        """
        INSERT INTO reported_cost_evidence VALUES
            (701, 1, 'OPENROUTER_USAGE_COST_USD', 'INVALID', 'USD', NULL,
             22, 1, {{REPORTED_OVERSIZE}});
        """,
        False,
    ),
    Case(
        "cost_fact_rated_shape_valid",
        CLONE_DISPATCHED_REQUEST
        + """
        INSERT INTO cost_fact VALUES (
            709, 2, 1, 1, 2, 'METERED', NULL, 'RATED', 'RESOLVED', 22,
            401, 411, 'STANDARD', NULL, 'USD', 0, NULL,
            {{BLOB32}}, {{BLOB32_ALT}}, '{}', 30
        );
        """,
        True,
    ),
    Case(
        "cost_fact_partial_shape_valid",
        CLONE_DISPATCHED_REQUEST
        + """
        INSERT INTO cost_fact VALUES (
            709, 2, 1, 1, 2, 'METERED', NULL, 'PARTIALLY_RATED', 'RESOLVED', 22,
            401, 411, 'PERIODIC_ALTERNATE', NULL, 'USD', NULL, 0,
            {{BLOB32}}, {{BLOB32_ALT}}, '{}', 30
        );
        """,
        True,
    ),
    Case(
        "cost_usd_fact_same_currency_valid",
        RATED_SAME_CURRENCY_COST
        + """
        INSERT INTO cost_usd_fact VALUES (
            709, 1, 'COMPLETE', 'USD', 7, 22,
            {{BLOB32}}, {{BLOB32_ALT}}, NULL, NULL, NULL, NULL,
            1, 1, NULL, NULL, NULL, 7, 'REALTIME', 31
        );
        """,
        True,
    ),
    Case(
        "cost_usd_fact_source_fingerprint_rejected",
        RATED_SAME_CURRENCY_COST
        + """
        INSERT INTO cost_usd_fact VALUES (
            709, 1, 'COMPLETE', 'USD', 7, 22,
            {{BLOB32_ALT}}, {{BLOB32_ALT}}, NULL, NULL, NULL, NULL,
            1, 1, NULL, NULL, NULL, 7, 'REALTIME', 31
        );
        """,
        False,
    ),
    Case(
        "cost_usd_fact_source_amount_rejected",
        RATED_SAME_CURRENCY_COST
        + """
        INSERT INTO cost_usd_fact VALUES (
            709, 1, 'COMPLETE', 'USD', 8, 22,
            {{BLOB32}}, {{BLOB32_ALT}}, NULL, NULL, NULL, NULL,
            1, 1, NULL, NULL, NULL, 8, 'REALTIME', 31
        );
        """,
        False,
    ),
    Case(
        "cost_usd_fact_is_immutable",
        RATED_SAME_CURRENCY_COST
        + """
        INSERT INTO cost_usd_fact VALUES (
            709, 1, 'COMPLETE', 'USD', 7, 22,
            {{BLOB32}}, {{BLOB32_ALT}}, NULL, NULL, NULL, NULL,
            1, 1, NULL, NULL, NULL, 7, 'REALTIME', 31
        );
        UPDATE cost_usd_fact SET usd_amount_picos = 8 WHERE request_record_id = 709;
        """,
        False,
    ),
    Case(
        "cost_usd_backfill_allows_one_running",
        """
        INSERT INTO cost_usd_backfill_run VALUES
            ('123e4567-e89b-42d3-a456-426614174001', 'RUNNING', 30, 701,
             NULL, NULL, 0, 0, 0, 0, 31, NULL, NULL, 31);
        INSERT INTO cost_usd_backfill_run VALUES
            ('123e4567-e89b-42d3-a456-426614174002', 'RUNNING', 30, 701,
             NULL, NULL, 0, 0, 0, 0, 31, NULL, NULL, 31);
        """,
        False,
    ),
    Case(
        "request_usd_initial_payload_is_immutable",
        """
        INSERT INTO request_record_usd_initial VALUES
            (701, 1, '{}', {{BLOB32}}, 31);
        UPDATE request_record_usd_initial SET payload = '{"changed":true}'
        WHERE request_record_id = 701;
        """,
        False,
    ),
    Case(
        "cost_fact_rated_without_amount_rejected",
        CLONE_DISPATCHED_REQUEST
        + """
        INSERT INTO cost_fact VALUES (
            709, 2, 1, 1, 2, 'METERED', NULL, 'RATED', 'RESOLVED', 22,
            401, 411, 'STANDARD', NULL, 'USD', NULL, NULL,
            {{BLOB32}}, {{BLOB32_ALT}}, '{}', 30
        );
        """,
        False,
    ),
    Case(
        "cost_fact_not_billable_pair_rejected",
        CLONE_DISPATCHED_REQUEST
        + """
        INSERT INTO cost_fact VALUES (
            709, 2, 1, NULL, 2, 'FREE', 'COUNT_TOKENS', 'NOT_BILLABLE', NULL, NULL,
            NULL, NULL, NULL, NULL, NULL, NULL, NULL,
            {{BLOB32}}, {{BLOB32_ALT}}, '{}', 30
        );
        """,
        False,
    ),
    Case(
        "cost_fact_missing_binding_dirty_context_rejected",
        CLONE_DISPATCHED_REQUEST
        + """
        INSERT INTO cost_fact VALUES (
            709, 2, 1, NULL, 2, 'METERED', NULL, 'UNRATED', 'MISSING_BINDING', 22,
            401, NULL, NULL, NULL, NULL, NULL, NULL,
            {{BLOB32}}, {{BLOB32_ALT}}, '{}', 30
        );
        """,
        False,
    ),
    Case(
        "cost_fact_pricing_time_mismatch_rejected",
        CLONE_DISPATCHED_REQUEST
        + """
        INSERT INTO cost_fact VALUES (
            709, 2, 1, NULL, 2, 'METERED', NULL, 'UNRATED', 'MISSING_BINDING', 23,
            NULL, NULL, NULL, NULL, NULL, NULL, NULL,
            {{BLOB32}}, {{BLOB32_ALT}}, '{}', 30
        );
        """,
        False,
    ),
    Case(
        "cost_fact_hash_length_rejected",
        CLONE_DISPATCHED_REQUEST
        + """
        INSERT INTO cost_fact VALUES (
            709, 2, 1, NULL, 2, 'METERED', NULL, 'UNRATED', 'MISSING_BINDING', 22,
            NULL, NULL, NULL, NULL, NULL, NULL, NULL,
            'bad', {{BLOB32_ALT}}, '{}', 30
        );
        """,
        False,
    ),
    Case(
        "cost_fact_detail_too_large",
        CLONE_DISPATCHED_REQUEST
        + """
        INSERT INTO cost_fact VALUES (
            709, 2, 1, NULL, 2, 'METERED', NULL, 'UNRATED', 'MISSING_BINDING', 22,
            NULL, NULL, NULL, NULL, NULL, NULL, NULL,
            {{BLOB32}}, {{BLOB32_ALT}}, {{COST_DETAIL_OVERSIZE}}, 30
        );
        """,
        False,
    ),
    Case(
        "immutable_cost_fact_update",
        "UPDATE cost_fact SET created_at = created_at WHERE request_record_id = 701;",
        False,
    ),
    Case(
        "immutable_cost_fact_delete",
        "DELETE FROM cost_fact WHERE request_record_id = 701;",
        False,
    ),
    Case(
        "invalid_digest_storage",
        """
        INSERT INTO portable_config_import_receipt (
            manifest_id, package_digest, container_version, resource_schema_version,
            exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256
        ) VALUES ('00000000-0000-4000-8000-000000000901', 'bad', 1, 2, 1, 2, 1, '{}', {{BLOB32}});
        """,
        False,
    ),
    Case(
        "portable_receipt_v2_valid",
        """
        INSERT INTO portable_config_import_receipt (
            manifest_id, package_digest, container_version, resource_schema_version,
            exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256
        ) VALUES ('00000000-0000-4000-8000-000000000903', {{BLOB32}}, 1, 2, 1, 2, 1, '{}', {{BLOB32_ALT}});
        """,
        True,
    ),
    Case(
        "portable_receipt_version_pair_rejected",
        """
        INSERT INTO portable_config_import_receipt (
            manifest_id, package_digest, container_version, resource_schema_version,
            exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256
        ) VALUES ('00000000-0000-4000-8000-000000000904', {{BLOB32}}, 2, 2, 1, 2, 1, '{}', {{BLOB32_ALT}});
        """,
        False,
    ),
    Case(
        "portable_receipt_manifest_uuid_v4_rejected",
        """
        INSERT INTO portable_config_import_receipt (
            manifest_id, package_digest, container_version, resource_schema_version,
            exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256
        ) VALUES ('00000000-0000-1000-8000-000000000905', {{BLOB32}}, 1, 2, 1, 2, 1, '{}', {{BLOB32_ALT}});
        """,
        False,
    ),
    Case(
        "portable_receipt_summary_hash_length_rejected",
        """
        INSERT INTO portable_config_import_receipt (
            manifest_id, package_digest, container_version, resource_schema_version,
            exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256
        ) VALUES ('00000000-0000-4000-8000-000000000906', {{BLOB32}}, 1, 1, 1, 2, 1, '{}', 'bad');
        """,
        False,
    ),
    Case(
        "portable_receipt_manifest_conflict",
        """
        INSERT INTO portable_config_import_receipt VALUES
            ('00000000-0000-4000-8000-000000000907', {{BLOB32}}, 1, 2, 1, 2, 1, '{}', {{BLOB32_ALT}});
        INSERT INTO portable_config_import_receipt VALUES
            ('00000000-0000-4000-8000-000000000907', {{BLOB32_ALT}}, 1, 2, 1, 2, 1, '{}', {{BLOB32}});
        """,
        False,
    ),
    Case(
        "portable_receipt_digest_conflict",
        """
        INSERT INTO portable_config_import_receipt VALUES
            ('00000000-0000-4000-8000-000000000908', {{BLOB32}}, 1, 2, 1, 2, 1, '{}', {{BLOB32_ALT}});
        INSERT INTO portable_config_import_receipt VALUES
            ('00000000-0000-4000-8000-000000000909', {{BLOB32}}, 1, 2, 1, 2, 1, '{}', {{BLOB32_ALT}});
        """,
        False,
    ),
    Case(
        "invalid_integer_storage",
        "INSERT INTO api_key_quota_rollup VALUES (61, 'DAY', 0, 'not-an-integer', 0, 0);",
        False,
    ),
    Case(
        "negative_numeric_range",
        "INSERT INTO api_key_quota_rollup VALUES (61, 'DAY', 0, -1, 0, 0);",
        False,
    ),
    Case(
        "quota_minute_window_rejected",
        "INSERT INTO api_key_quota_rollup VALUES (61, 'MINUTE', 0, 1, 0, 0);",
        False,
    ),
    Case(
        "quota_gap_cannot_exceed_requests",
        "INSERT INTO api_key_quota_rollup VALUES (61, 'DAY', 0, 1, 0, 2);",
        False,
    ),
    Case(
        "portable_receipt_payload_too_large",
        """
        INSERT INTO portable_config_import_receipt (
            manifest_id, package_digest, container_version, resource_schema_version,
            exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256
        ) VALUES ('00000000-0000-4000-8000-000000000902', {{BLOB32}}, 1, 2, 1, 2, 1, {{OVERSIZE_TEXT}}, {{BLOB32_ALT}});
        """,
        False,
    ),
    Case("immutable_provider_version", "UPDATE provider_version SET name = 'changed' WHERE id = 101;", False),
    Case(
        "immutable_model_version",
        "UPDATE model_version SET upstream_model_name = 'changed' WHERE id = 121;",
        False,
    ),
    Case(
        "immutable_logical_model_version",
        "UPDATE logical_model_version SET is_enabled = {{FALSE}} WHERE id = 141;",
        False,
    ),
    Case(
        "cross_root_model_current_pointer",
        "UPDATE model SET current_version_id = 122, revision = revision + 1 WHERE id = 21;",
        False,
    ),
    Case(
        "cross_provider_physical_public_name_reuse",
        "UPDATE model SET current_public_name = 'model-a', revision = revision + 1 WHERE id = 22;",
        True,
    ),
    Case(
        "same_provider_duplicate_live_physical_public_name",
        """
        INSERT INTO model (
            id, provider_id, current_version_id, current_public_name, model_kind,
            billing_mode, current_rate_card_id, revision, deleted_at, created_at, updated_at
        ) VALUES (23, 1, 123, 'model-a', 'CHAT', 'FREE', NULL, 0, NULL, 8, 8);
        INSERT INTO model_version (
            id, model_id, provider_id, version_no, public_name, upstream_model_name,
            source_selection_mode, is_enabled, direct_access_enabled, created_at
        ) VALUES (123, 23, 1, 1, 'model-a', 'upstream-c', 'INHERIT_ALL', {{TRUE}}, {{TRUE}}, 8);
        """,
        False,
    ),
    Case(
        "rate_card_first_cancellation",
        "UPDATE rate_card_version SET cancelled_at = 900, cancellation_reason = 'cancelled' WHERE id = 411;",
        True,
    ),
    Case(
        "rate_card_second_cancellation",
        """
        UPDATE rate_card_version SET cancelled_at = 900, cancellation_reason = 'cancelled' WHERE id = 411;
        UPDATE rate_card_version SET cancellation_reason = 'changed' WHERE id = 411;
        """,
        False,
    ),
    Case(
        "rate_card_late_cancellation",
        "UPDATE rate_card_version SET cancelled_at = 1000, cancellation_reason = 'too late' WHERE id = 411;",
        False,
    ),
    Case(
        "rate_card_cancelled_slot_reuse",
        """
        UPDATE rate_card_version SET cancelled_at = 900, cancellation_reason = 'rescheduled' WHERE id = 411;
        INSERT INTO rate_card_version (
            id, rate_card_id, version_no, effective_from, pricing_schema_version,
            pricing_payload, payload_hash, cancelled_at, cancellation_reason, created_at
        ) VALUES (412, 401, 2, 1000, 1, '{}', {{BLOB32_ALT}}, NULL, NULL, 901);
        """,
        True,
        "SELECT CAST(count(*) AS TEXT) FROM rate_card_version WHERE rate_card_id = 401 AND effective_from = 1000 AND cancelled_at IS NULL;",
        "1",
    ),
    Case(
        "rate_card_never_effective_delete",
        """
        INSERT INTO rate_card (
            id, name_key, name, description, model_kind, currency_code,
            archived_at, revision, created_at, updated_at
        ) VALUES (402, 'unused', 'Unused', NULL, 'CHAT', 'USD', NULL, 0, 50, 50);
        INSERT INTO rate_card_version (
            id, rate_card_id, version_no, effective_from, pricing_schema_version,
            pricing_payload, payload_hash, cancelled_at, cancellation_reason, created_at
        ) VALUES (413, 402, 1, 4102444800000, 1, '{}', {{BLOB32}}, NULL, NULL, 50);
        UPDATE rate_card_version SET cancelled_at = 100, cancellation_reason = 'unused' WHERE id = 413;
        DELETE FROM rate_card_version WHERE id = 413;
        DELETE FROM rate_card WHERE id = 402;
        """,
        True,
        "SELECT CAST(count(*) AS TEXT) FROM rate_card WHERE id = 402;",
        "0",
    ),
    Case(
        "archived_rate_card_keeps_existing_binding",
        "UPDATE rate_card SET archived_at = 20, revision = revision + 1, updated_at = 20 WHERE id = 401;",
        True,
        "SELECT CAST(current_rate_card_id AS TEXT) FROM model WHERE id = 21;",
        "401",
    ),
    Case(
        "invalid_rate_card_payload_hash",
        """
        INSERT INTO rate_card_version (
            id, rate_card_id, version_no, effective_from, pricing_schema_version,
            pricing_payload, payload_hash, cancelled_at, cancellation_reason, created_at
        ) VALUES (412, 401, 2, 2000, 1, '{}', 'bad', NULL, NULL, 901);
        """,
        False,
    ),
    Case("pricing_adjustment_first_stop", "UPDATE pricing_adjustment SET stopped_at = 150 WHERE id = 421;", True),
    Case(
        "pricing_adjustment_second_stop",
        """
        UPDATE pricing_adjustment SET stopped_at = 150 WHERE id = 421;
        UPDATE pricing_adjustment SET stopped_at = 151 WHERE id = 421;
        """,
        False,
    ),
    Case(
        "pricing_adjustment_overlap",
        """
        INSERT INTO pricing_adjustment (
            id, model_id, name, description, factor_ppm, starts_at, ends_at, stopped_at, created_at
        ) VALUES (422, 21, 'Overlap', NULL, 1000000, 150, 250, NULL, 16);
        """,
        False,
    ),
    Case(
        "pricing_adjustment_future_delete",
        """
        INSERT INTO pricing_adjustment (
            id, model_id, name, description, factor_ppm, starts_at, ends_at, stopped_at, created_at
        ) VALUES (422, 22, 'Future', NULL, 900000, 4102444800000, 4102448400000, NULL, 16);
        DELETE FROM pricing_adjustment WHERE id = 422;
        """,
        True,
        "SELECT CAST(count(*) AS TEXT) FROM pricing_adjustment WHERE id = 422;",
        "0",
    ),
    Case(
        "pricing_adjustment_started_delete",
        "DELETE FROM pricing_adjustment WHERE id = 421;",
        False,
    ),
    Case(
        "api_key_credential_first_revoke",
        """
        UPDATE api_key_credential SET api_key_hash = NULL, secret_ciphertext = NULL,
            secret_nonce = NULL, secret_format_version = NULL, secret_key_fingerprint = NULL,
            revoked_at = 20 WHERE id = 171;
        """,
        True,
    ),
    Case(
        "provider_credential_rewrap",
        """
        UPDATE provider_credential SET secret_ciphertext = {{BLOB8_ALT}}, secret_nonce = {{BLOB8_ALT}},
            secret_format_version = 2, secret_key_fingerprint = 'key-a-2', updated_at = 6
        WHERE id = 31;
        """,
        True,
    ),
    Case(
        "provider_credential_secret_replacement",
        "UPDATE provider_credential SET secret_hmac = 'replacement', updated_at = 6 WHERE id = 31;",
        False,
    ),
    Case(
        "patch_cross_provider_scope",
        """
        INSERT INTO request_patch_variant (
            id, source_id, model_id, current_version_id, current_suffix,
            revision, deleted_at, created_at, updated_at
        ) VALUES (52, 11, 22, 152, NULL, 0, NULL, 20, 20);
        """,
        False,
    ),
    Case(
        "immutable_request_patch_version",
        "UPDATE request_patch_variant_version SET rules_payload = '[1]' WHERE id = 151;",
        False,
    ),
    Case(
        "cross_root_request_patch_pointer",
        """
        INSERT INTO request_patch_variant (
            id, source_id, model_id, current_version_id, current_suffix,
            revision, deleted_at, created_at, updated_at
        ) VALUES (52, 12, 22, 152, 'other', 0, NULL, 20, 20);
        INSERT INTO request_patch_variant_version (
            id, variant_id, version_no, suffix, is_enabled, expose_in_models,
            rules_schema_version, rules_payload, payload_hash, created_at
        ) VALUES (152, 52, 1, 'other', {{TRUE}}, {{TRUE}}, 1, '[]', {{BLOB32}}, 20);
        UPDATE request_patch_variant SET current_version_id = 152, revision = 1 WHERE id = 51;
        """,
        False,
    ),
    Case(
        "duplicate_patch_source_suffix",
        """
        INSERT INTO request_patch_variant (
            id, source_id, model_id, current_version_id, current_suffix,
            revision, deleted_at, created_at, updated_at
        ) VALUES (52, 11, NULL, 152, 'tools', 0, NULL, 20, 20);
        INSERT INTO request_patch_variant (
            id, source_id, model_id, current_version_id, current_suffix,
            revision, deleted_at, created_at, updated_at
        ) VALUES (53, 11, NULL, 153, 'tools', 0, NULL, 20, 20);
        """,
        False,
    ),
    Case(
        "duplicate_patch_source_base",
        """
        INSERT INTO request_patch_variant (
            id, source_id, model_id, current_version_id, current_suffix,
            revision, deleted_at, created_at, updated_at
        ) VALUES (52, 11, NULL, 152, NULL, 0, NULL, 20, 20);
        INSERT INTO request_patch_variant (
            id, source_id, model_id, current_version_id, current_suffix,
            revision, deleted_at, created_at, updated_at
        ) VALUES (53, 11, NULL, 153, NULL, 0, NULL, 20, 20);
        """,
        False,
    ),
    Case(
        "duplicate_patch_model_base",
        """
        INSERT INTO request_patch_variant (
            id, source_id, model_id, current_version_id, current_suffix,
            revision, deleted_at, created_at, updated_at
        ) VALUES (52, 11, 21, 152, NULL, 0, NULL, 20, 20);
        INSERT INTO request_patch_variant (
            id, source_id, model_id, current_version_id, current_suffix,
            revision, deleted_at, created_at, updated_at
        ) VALUES (53, 11, 21, 153, NULL, 0, NULL, 20, 20);
        """,
        False,
    ),
    Case(
        "duplicate_patch_model_suffix",
        """
        INSERT INTO request_patch_variant (
            id, source_id, model_id, current_version_id, current_suffix,
            revision, deleted_at, created_at, updated_at
        ) VALUES (52, 11, 21, 152, 'tools', 0, NULL, 20, 20);
        """,
        False,
    ),
    Case(
        "invalid_patch_payload_hash_length",
        """
        INSERT INTO request_patch_variant_version (
            id, variant_id, version_no, suffix, is_enabled, expose_in_models,
            rules_schema_version, rules_payload, payload_hash, created_at
        ) VALUES (152, 51, 2, 'tools', {{TRUE}}, {{TRUE}}, 1, '[]', {{BLOB8}}, 20);
        """,
        False,
    ),
    Case(
        "invalid_patch_exposure_without_suffix",
        """
        INSERT INTO request_patch_variant_version (
            id, variant_id, version_no, suffix, is_enabled, expose_in_models,
            rules_schema_version, rules_payload, payload_hash, created_at
        ) VALUES (152, 51, 2, NULL, {{TRUE}}, {{TRUE}}, 1, '[]', {{BLOB32}}, 20);
        """,
        False,
    ),
    Case(
        "fx_identity_fact_rejected",
        """
        INSERT INTO fx_rate_fact (
            id, observation_id, ordinal, base_currency, quote_currency, rate_numerator,
            rate_denominator, derivation, parent_fact_id_a, parent_fact_id_b, effective_at
        ) VALUES (612, 601, 1, 'USD', 'USD', 1, 1, 'DIRECT', NULL, NULL, 15);
        """,
        False,
    ),
    Case(
        "fx_parent_from_other_observation_rejected",
        """
        INSERT INTO fx_rate_observation (
            id, kind, provider, provider_date, published_at, observed_at, server_local_date,
            idempotency_sha256, raw_sha256, manual_reason
        ) VALUES (602, 'MANUAL', NULL, NULL, NULL, 15, '2026-09-07', {{BLOB32_ALT}}, NULL, 'second fixture');
        INSERT INTO fx_rate_fact (
            id, observation_id, ordinal, base_currency, quote_currency, rate_numerator,
            rate_denominator, derivation, parent_fact_id_a, parent_fact_id_b, effective_at
        ) VALUES (612, 602, 1, 'CNY', 'USD', 1, 7, 'INVERSE', 611, NULL, 15);
        """,
        False,
    ),
    Case(
        "fx_parent_must_have_earlier_ordinal",
        """
        INSERT INTO fx_rate_fact (
            id, observation_id, ordinal, base_currency, quote_currency, rate_numerator,
            rate_denominator, derivation, parent_fact_id_a, parent_fact_id_b, effective_at
        ) VALUES (612, 601, 1, 'EUR', 'USD', 5, 4, 'DIRECT', NULL, NULL, 15);
        INSERT INTO fx_rate_fact (
            id, observation_id, ordinal, base_currency, quote_currency, rate_numerator,
            rate_denominator, derivation, parent_fact_id_a, parent_fact_id_b, effective_at
        ) VALUES (613, 601, 2, 'CNY', 'USD', 5, 28, 'INVERSE', 612, NULL, 15);
        """,
        True,
        "SELECT CAST((SELECT count(*) FROM fx_rate_fact WHERE observation_id = 601) AS TEXT);",
        "3",
    ),
    Case(
        "fx_later_parent_rejected",
        """
        INSERT INTO fx_rate_fact (
            id, observation_id, ordinal, base_currency, quote_currency, rate_numerator,
            rate_denominator, derivation, parent_fact_id_a, parent_fact_id_b, effective_at
        ) VALUES (612, 601, 1, 'CNY', 'USD', 1, 7, 'INVERSE', 613, NULL, 15);
        """,
        False,
    ),
    Case(
        "fx_source_state_revision_and_manual_disable",
        """
        UPDATE fx_rate_source_state
        SET automatic_enabled = {{FALSE}}, revision = 1, updated_at = 15
        WHERE id = 1 AND revision = 0;
        """,
        True,
        "SELECT CAST(CASE WHEN automatic_enabled THEN 1 ELSE 0 END AS TEXT) || ',' || CAST(revision AS TEXT) FROM fx_rate_source_state WHERE id = 1;",
        "0,1",
    ),
    Case(
        "manager_totp_complete_tuple",
        """
        INSERT INTO manager_credential (
            singleton_id, password_verifier, credential_epoch, totp_secret_ciphertext,
            totp_secret_nonce, totp_secret_format_version, totp_secret_key_fingerprint,
            totp_last_accepted_step, totp_enabled_at, created_at, updated_at
        ) VALUES (1, 'argon2id-verifier-0000', '00000000-0000-0000-0000-000000000001',
            {{BLOB8}}, {{BLOB24}}, 1, '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef',
            0, 1, 1, 1);
        INSERT INTO manager_totp_recovery_code VALUES ('ABCD', 'recovery-verifier-0000', 1);
        """,
        True,
        "SELECT CAST((SELECT count(*) FROM manager_totp_recovery_code) AS TEXT);",
        "1",
    ),
    Case(
        "manager_totp_partial_tuple_rejected",
        """
        INSERT INTO manager_credential (
            singleton_id, password_verifier, credential_epoch, totp_secret_ciphertext,
            created_at, updated_at
        ) VALUES (1, 'argon2id-verifier-0000', '00000000-0000-0000-0000-000000000001',
            {{BLOB8}}, 1, 1);
        """,
        False,
    ),
    Case(
        "manager_totp_nonce_length_rejected",
        """
        INSERT INTO manager_credential (
            singleton_id, password_verifier, credential_epoch, totp_secret_ciphertext,
            totp_secret_nonce, totp_secret_format_version, totp_secret_key_fingerprint,
            totp_last_accepted_step, totp_enabled_at, created_at, updated_at
        ) VALUES (1, 'argon2id-verifier-0000', '00000000-0000-0000-0000-000000000001',
            {{BLOB8}}, {{BLOB8}}, 1, '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef',
            0, 1, 1, 1);
        """,
        False,
    ),
    Case(
        "manager_totp_fingerprint_rejected",
        """
        INSERT INTO manager_credential (
            singleton_id, password_verifier, credential_epoch, totp_secret_ciphertext,
            totp_secret_nonce, totp_secret_format_version, totp_secret_key_fingerprint,
            totp_last_accepted_step, totp_enabled_at, created_at, updated_at
        ) VALUES (1, 'argon2id-verifier-0000', '00000000-0000-0000-0000-000000000001',
            {{BLOB8}}, {{BLOB24}}, 1, 'G123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef',
            0, 1, 1, 1);
        """,
        False,
    ),
    Case(
        "manager_recovery_code_id_rejected",
        """
        INSERT INTO manager_totp_recovery_code VALUES ('IOU1', 'recovery-verifier-0000', 1);
        """,
        False,
    ),
    Case(
        "manager_reset_cascade",
        """
        INSERT INTO manager_credential (
            singleton_id, password_verifier, credential_epoch, totp_secret_ciphertext,
            totp_secret_nonce, totp_secret_format_version, totp_secret_key_fingerprint,
            totp_last_accepted_step, totp_enabled_at, created_at, updated_at
        ) VALUES (1, 'argon2id-verifier-0000', '00000000-0000-0000-0000-000000000001',
            NULL, NULL, NULL, NULL, NULL, NULL, 1, 1);
        INSERT INTO manager_auth_instance (
            id, current_refresh_jti, refresh_generation, session_version, signing_key_id,
            credential_epoch, created_at, last_rotated_at, idle_expires_at,
            absolute_expires_at, revoked_at, revoked_reason
        ) VALUES (1, 'jti-1', 0, 1, 'signing-1', '00000000-0000-0000-0000-000000000001',
            1, 1, 2, 3, NULL, NULL);
        INSERT INTO manager_totp_recovery_code VALUES ('ABCD', 'recovery-verifier-0000', 1);
        DELETE FROM manager_credential WHERE singleton_id = 1;
        """,
        True,
        "SELECT CAST((SELECT count(*) FROM manager_credential) AS TEXT) || ',' || CAST((SELECT count(*) FROM manager_auth_instance) AS TEXT) || ',' || CAST((SELECT count(*) FROM manager_totp_recovery_code) AS TEXT);",
        "0,0,0",
    ),
)

CASES = CASES + (
    Case(
        "cost_analysis_parent_measure_pair",
        """
        INSERT INTO cost_analysis_request_projection VALUES (
            701, 1, 2, {{BLOB32}}, 30, 31, 22, 61, 1, 21, 11, NULL,
            'PHYSICAL', 'BASE', 'OPENAI', 'OPENAI', 'CHAT', 'ERROR', {{TRUE}},
            NULL, NULL, NULL, 'RATING_FAILED', NULL
        );
        INSERT INTO cost_analysis_measure_projection (
            request_record_id, token_uncached_input_quantity, token_uncached_input_source,
            token_cache_write_quantity, token_cache_write_source, token_cache_read_quantity,
            token_cache_read_source, token_output_quantity, token_output_source,
            image_input_count_quantity, image_input_count_source, image_output_count_quantity,
            image_output_count_source, reasoning_output_tokens_quantity,
            reasoning_output_tokens_source, image_input_tokens_quantity, image_input_tokens_source,
            image_output_tokens_quantity, image_output_tokens_source, calculated_amount_picos,
            known_subtotal_amount_picos, reported_profile, reported_state,
            reported_currency_code, reported_amount_picos, detail_schema_version,
            detail_sha256, detail_payload, usd_coverage, usd_amount_picos, usd_capture_source
        ) VALUES (
            701,
            NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
            NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
            NULL, NULL, 'NONE', 'NOT_CONFIGURED', NULL, NULL, 1, {{BLOB32}}, '{}', NULL, NULL, NULL
        );
        """,
        True,
        "SELECT CAST((SELECT count(*) FROM cost_analysis_request_projection) AS TEXT) || ',' || CAST((SELECT count(*) FROM cost_analysis_measure_projection) AS TEXT);",
        "1,1",
    ),
    Case(
        "cost_analysis_orphan_measure_rejected",
        """
        INSERT INTO cost_analysis_measure_projection (
            request_record_id, token_uncached_input_quantity, token_uncached_input_source,
            token_cache_write_quantity, token_cache_write_source, token_cache_read_quantity,
            token_cache_read_source, token_output_quantity, token_output_source,
            image_input_count_quantity, image_input_count_source, image_output_count_quantity,
            image_output_count_source, reasoning_output_tokens_quantity,
            reasoning_output_tokens_source, image_input_tokens_quantity, image_input_tokens_source,
            image_output_tokens_quantity, image_output_tokens_source, calculated_amount_picos,
            known_subtotal_amount_picos, reported_profile, reported_state,
            reported_currency_code, reported_amount_picos, detail_schema_version,
            detail_sha256, detail_payload, usd_coverage, usd_amount_picos, usd_capture_source
        ) VALUES (
            701,
            NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
            NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
            NULL, NULL, 'NONE', 'NOT_CONFIGURED', NULL, NULL, 1, {{BLOB32}}, '{}', NULL, NULL, NULL
        );
        """,
        False,
    ),
    Case(
        "cost_analysis_invalid_usage_pair_rejected",
        """
        INSERT INTO cost_analysis_request_projection VALUES (
            701, 1, 3, {{BLOB32}}, 30, 31, 22, 61, 1, 21, 11, NULL,
            'PHYSICAL', 'BASE', 'OPENAI', 'OPENAI', 'CHAT', 'ERROR', {{TRUE}},
            1, 0, 1, 'RATING_FAILED', NULL
        );
        INSERT INTO cost_analysis_measure_projection (
            request_record_id, token_uncached_input_quantity, token_uncached_input_source,
            token_cache_write_quantity, token_cache_write_source, token_cache_read_quantity,
            token_cache_read_source, token_output_quantity, token_output_source,
            image_input_count_quantity, image_input_count_source, image_output_count_quantity,
            image_output_count_source, reasoning_output_tokens_quantity,
            reasoning_output_tokens_source, image_input_tokens_quantity, image_input_tokens_source,
            image_output_tokens_quantity, image_output_tokens_source, calculated_amount_picos,
            known_subtotal_amount_picos, reported_profile, reported_state,
            reported_currency_code, reported_amount_picos, detail_schema_version,
            detail_sha256, detail_payload, usd_coverage, usd_amount_picos, usd_capture_source
        ) VALUES (
            701,
            7, 0, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
            NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
            NULL, NULL, 'NONE', 'NOT_CONFIGURED', NULL, NULL, 1, {{BLOB32}}, '{}', NULL, NULL, NULL
        );
        """,
        False,
    ),
    Case(
        "cost_analysis_non_ready_state_must_be_degraded",
        """
        UPDATE cost_analysis_projection_state
        SET active_epoch = 2, mode = 'REBUILDING', health = 'HEALTHY',
            last_rebuild_started_at = 1, updated_at = 1
        WHERE id = 1;
        """,
        False,
    ),
)

CASES = CASES + (
    Case(
        "metrics_complete_four_table_graph",
        """
        INSERT INTO metric_ingested_request_record VALUES (701, 40);
        INSERT INTO metric_request_rollup_minute VALUES (
            0, 'GLOBAL', 'global', NULL, NULL, NULL,
            1, 1, 0, 0, 5, 1, 3, 1, 9, 1, 40, 40
        );
        INSERT INTO metric_usage_rollup_minute (
            bucket_start_ms, scope_type, scope_id,
            token_uncached_input_sum, token_uncached_input_known_count,
            token_cache_write_sum, token_cache_write_known_count,
            token_cache_read_sum, token_cache_read_known_count,
            token_output_sum, token_output_known_count,
            image_input_count_sum, image_input_count_known_count,
            image_output_count_sum, image_output_count_known_count,
            reasoning_output_tokens_sum, reasoning_output_tokens_known_count,
            image_input_tokens_sum, image_input_tokens_known_count,
            image_output_tokens_sum, image_output_tokens_known_count,
            usage_fact_count, usage_partial_count, usage_non_final_count,
            token_usage_gap_count
        ) VALUES (
            0, 'GLOBAL', 'global',
            7, 1, 0, 0, 0, 0, 2, 1, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 1, 0, 0, 0
        );
        INSERT INTO metric_http_status_rollup_minute VALUES (0, 'GLOBAL', 'global', 200, 1);
        """,
        True,
        "SELECT CAST((SELECT count(*) FROM metric_ingested_request_record) AS TEXT) || ',' || CAST((SELECT count(*) FROM metric_request_rollup_minute) AS TEXT) || ',' || CAST((SELECT count(*) FROM metric_usage_rollup_minute) AS TEXT) || ',' || CAST((SELECT count(*) FROM metric_http_status_rollup_minute) AS TEXT);",
        "1,1,1,1",
    ),
    Case(
        "metrics_non_global_label_provenance",
        """
        INSERT INTO metric_request_rollup_minute VALUES (
            0, 'PROVIDER_CREDENTIAL', '51', 'pk…1234', 10, 701,
            1, 0, 1, 0, 0, 0, 0, 0, 9, 1, 40, 40
        );
        """,
        True,
    ),
    Case(
        "metrics_legacy_scope_rejected",
        """
        INSERT INTO metric_request_rollup_minute VALUES (
            0, 'LOGICAL_MODEL', '41', 'legacy', 10, 701,
            1, 1, 0, 0, 0, 0, 0, 0, 1, 1, 40, 40
        );
        """,
        False,
    ),
    Case(
        "metrics_unaligned_bucket_rejected",
        """
        INSERT INTO metric_request_rollup_minute VALUES (
            1, 'GLOBAL', 'global', NULL, NULL, NULL,
            1, 1, 0, 0, 0, 0, 0, 0, 1, 1, 40, 40
        );
        """,
        False,
    ),
    Case(
        "metrics_outcome_partition_rejected",
        """
        INSERT INTO metric_request_rollup_minute VALUES (
            0, 'GLOBAL', 'global', NULL, NULL, NULL,
            1, 1, 1, 0, 0, 0, 0, 0, 1, 1, 40, 40
        );
        """,
        False,
    ),
    Case(
        "metrics_unknown_sum_without_known_count_rejected",
        """
        INSERT INTO metric_request_rollup_minute VALUES (
            0, 'GLOBAL', 'global', NULL, NULL, NULL,
            1, 1, 0, 0, 0, 0, 0, 0, 1, 1, 40, 40
        );
        INSERT INTO metric_usage_rollup_minute (
            bucket_start_ms, scope_type, scope_id,
            token_uncached_input_sum, token_uncached_input_known_count,
            token_cache_write_sum, token_cache_write_known_count,
            token_cache_read_sum, token_cache_read_known_count,
            token_output_sum, token_output_known_count,
            image_input_count_sum, image_input_count_known_count,
            image_output_count_sum, image_output_count_known_count,
            reasoning_output_tokens_sum, reasoning_output_tokens_known_count,
            image_input_tokens_sum, image_input_tokens_known_count,
            image_output_tokens_sum, image_output_tokens_known_count,
            usage_fact_count, usage_partial_count, usage_non_final_count,
            token_usage_gap_count
        ) VALUES (
            0, 'GLOBAL', 'global',
            7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 1, 0, 0, 0
        );
        """,
        False,
    ),
)


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser()
    parser.add_argument("--backend", choices=("sqlite", "postgres"), required=True)
    parser.add_argument("--postgres-url", default=os.environ.get("CYDER_TEST_POSTGRES_URL"))
    parser.add_argument(
        "--postgres-container",
        default=os.environ.get("R99_POSTGRES_CONTAINER", DEFAULT_POSTGRES_CONTAINER),
    )
    return parser.parse_args()


def schema_sql(backend: str) -> str:
    root = MIGRATION_ROOT / f"{backend}_clean"
    paths = sorted(root.glob("*/up.sql"))
    expected_names = [
        "2026-09-07-090000_r99_terminal_baseline",
        "2026-09-11-090000_r97_portable_resource_v2_only",
        "2026-09-15-090000_request_usd_cost",
        "2026-09-15-100000_cost_analysis_usd_projection",
        "2026-09-15-120000_provider_balance_query",
    ]
    if [path.parent.name for path in paths] != expected_names:
        raise AssertionError(
            f"unexpected {backend} migration sequence: {[path.parent.name for path in paths]}"
        )
    return "\n".join(path.read_text(encoding="utf-8") for path in paths)


def expected_layout() -> dict[str, list[str]]:
    document = TASK_DOCUMENT.read_text(encoding="utf-8")
    heading = re.compile(r"\*\*`([a-z0-9_]+)`：([0-9]+) 列")
    matches = list(heading.finditer(document))
    layout: dict[str, list[str]] = {}
    for index, match in enumerate(matches):
        end = matches[index + 1].start() if index + 1 < len(matches) else len(document)
        section = document[match.end() : end]
        block = re.search(r"```text\n(.*?)\n```", section, re.DOTALL)
        if block is None:
            raise AssertionError(f"missing field block for {match.group(1)}")
        expected_count = int(match.group(2))
        fields = re.findall(r"^  ([a-z][a-z0-9_]*)\s+", block.group(1), re.MULTILINE)
        if len(fields) != expected_count:
            raise AssertionError(
                f"document field count drift for {match.group(1)}: {len(fields)} != {expected_count}"
            )
        layout[match.group(1)] = fields
    counts = [len(fields) for fields in layout.values()]
    if len(layout) != EXPECTED_TABLES or sum(counts) != EXPECTED_COLUMNS or max(counts) != EXPECTED_MAX_COLUMNS:
        raise AssertionError(
            f"document layout drift: tables={len(layout)} columns={sum(counts)} max={max(counts)}"
        )
    return layout


def render(sql: str, backend: str) -> str:
    replacements = {
        "sqlite": {
            "{{TRUE}}": "1",
            "{{FALSE}}": "0",
            "{{BLOB8}}": "zeroblob(8)",
            "{{BLOB8_ALT}}": "x'0101010101010101'",
            "{{BLOB24}}": "zeroblob(24)",
            "{{BLOB32}}": "zeroblob(32)",
            "{{BLOB32_ALT}}": "x'0101010101010101010101010101010101010101010101010101010101010101'",
            "{{DIAGNOSTIC_OVERSIZE}}": "printf('%.*c', 262145, 'x')",
            "{{ARTIFACT_OVERSIZE}}": "printf('%.*c', 16385, 'x')",
            "{{REPORTED_OVERSIZE}}": "printf('%.*c', 100481, 'x')",
            "{{COST_DETAIL_OVERSIZE}}": "printf('%.*c', 65537, 'x')",
        },
        "postgres": {
            "{{TRUE}}": "TRUE",
            "{{FALSE}}": "FALSE",
            "{{BLOB8}}": "decode(repeat('00', 8), 'hex')",
            "{{BLOB8_ALT}}": "decode(repeat('01', 8), 'hex')",
            "{{BLOB24}}": "decode(repeat('00', 24), 'hex')",
            "{{BLOB32}}": "decode(repeat('00', 32), 'hex')",
            "{{BLOB32_ALT}}": "decode(repeat('01', 32), 'hex')",
            "{{DIAGNOSTIC_OVERSIZE}}": "repeat('x', 262145)",
            "{{ARTIFACT_OVERSIZE}}": "repeat('x', 16385)",
            "{{REPORTED_OVERSIZE}}": "repeat('x', 100481)",
            "{{COST_DETAIL_OVERSIZE}}": "repeat('x', 65537)",
        },
    }[backend]
    oversized = "'" + ("界" * 5_462) + "'"
    replacements["{{OVERSIZE_TEXT}}"] = oversized
    for token, value in replacements.items():
        sql = sql.replace(token, value)
    if "{{" in sql:
        raise AssertionError("unrendered SQL fixture token")
    return sql


def assert_layout(actual: dict[str, list[str]], expected: dict[str, list[str]]) -> None:
    if actual != expected:
        missing = sorted(set(expected) - set(actual))
        extra = sorted(set(actual) - set(expected))
        mismatched = sorted(
            name for name in set(actual) & set(expected) if actual[name] != expected[name]
        )
        raise AssertionError(
            f"schema layout mismatch: missing={missing} extra={extra} fields={mismatched}"
        )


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
    if history_source.count(".eq_any(") < 11:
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

    if field_count("CostAnalysisRequestProjectionRow") != 24:
        raise AssertionError("Cost Analysis request projection must contain 24 fields")
    measure_source = re.search(
        r"pub struct CostAnalysisMeasureProjectionRow \{(?P<body>.*?)\n    \}",
        module_source,
        re.DOTALL,
    )
    if measure_source is None or field_count("CostAnalysisMeasureProjectionRow") != 31:
        raise AssertionError("Cost Analysis measure projection must contain 31 fields")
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


def sqlite_layout(connection: sqlite3.Connection) -> dict[str, list[str]]:
    tables = [
        row[0]
        for row in connection.execute(
            "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name"
        )
    ]
    return {
        table: [row[1] for row in connection.execute(f'PRAGMA table_info("{table}")')]
        for table in tables
    }


def assert_sqlite_foreign_key_parents(connection: sqlite3.Connection) -> None:
    layout = sqlite_layout(connection)
    unique_keys: dict[str, set[tuple[str, ...]]] = {}
    for table in layout:
        table_info = list(connection.execute(f'PRAGMA table_info("{table}")'))
        primary = tuple(
            row[1] for row in sorted((row for row in table_info if row[5]), key=lambda row: row[5])
        )
        keys = {primary} if primary else set()
        for index in connection.execute(f'PRAGMA index_list("{table}")'):
            if not index[2] or index[4]:
                continue
            columns = tuple(
                row[2]
                for row in sorted(
                    connection.execute(f'PRAGMA index_info("{index[1]}")'),
                    key=lambda row: row[0],
                )
            )
            keys.add(columns)
        unique_keys[table] = keys

    for child in layout:
        grouped: dict[int, list[tuple[int, str, str]]] = {}
        parents: dict[int, str] = {}
        for row in connection.execute(f'PRAGMA foreign_key_list("{child}")'):
            grouped.setdefault(row[0], []).append((row[1], row[3], row[4]))
            parents[row[0]] = row[2]
        for foreign_key_id, columns in grouped.items():
            ordered = sorted(columns)
            parent_columns = tuple(column[2] for column in ordered)
            parent = parents[foreign_key_id]
            if parent_columns not in unique_keys[parent]:
                raise AssertionError(
                    f"SQLite FK {child} -> {parent}{parent_columns} has no same-order parent key"
                )


def sqlite_connection() -> sqlite3.Connection:
    connection = sqlite3.connect(":memory:")
    connection.execute("PRAGMA foreign_keys = ON")
    connection.executescript(schema_sql("sqlite"))
    return connection


def run_sqlite(expected: dict[str, list[str]]) -> int:
    structure = sqlite_connection()
    assert_layout(sqlite_layout(structure), expected)
    assert_sqlite_foreign_key_parents(structure)
    assert structure.execute("SELECT count(*) FROM manager_credential").fetchone()[0] == 0
    assert structure.execute(
        "SELECT active_epoch, mode, health FROM cost_analysis_projection_state"
    ).fetchone() == (1, "READY", "HEALTHY")
    assert structure.execute(
        "SELECT automatic_enabled, revision, updated_at FROM fx_rate_source_state"
    ).fetchone() == (1, 0, 0)
    structure.close()

    graph = render((FIXTURE_DIR / "valid_graph.sql").read_text(encoding="utf-8"), "sqlite")
    for case in CASES:
        connection = sqlite_connection()
        script = "BEGIN;\n" + graph + "\n" + render(case.sql, "sqlite") + "\nCOMMIT;"
        failed = False
        try:
            connection.executescript(script)
        except sqlite3.DatabaseError:
            failed = True
            connection.rollback()
        if failed == case.should_pass:
            raise AssertionError(f"SQLite case {case.name} had unexpected outcome")
        if not failed and case.assertion_sql is not None:
            value = connection.execute(case.assertion_sql).fetchone()[0]
            if str(value) != case.assertion_value:
                raise AssertionError(f"SQLite case {case.name} assertion failed: {value}")
        connection.execute("SELECT 1").fetchone()
        connection.close()

    sqlite_api_key_rotation_rollback(graph)
    sqlite_deferred_reuse()
    sqlite_overflow_rollback(graph)
    sqlite_credit_settlement_rollback(graph)
    sqlite_evidence_graph_rollback(graph)
    sqlite_metrics_overflow_rollback(graph)
    sqlite_request_list_query_shape(graph)
    sqlite_quota_current_window_query_shape(graph)
    sqlite_metrics_request_usage_query_shape(graph)
    print(
        f"schema-contract backend=sqlite tables={EXPECTED_TABLES} columns={EXPECTED_COLUMNS} "
        f"max_columns={EXPECTED_MAX_COLUMNS} cases={len(CASES) + 9} status=passed"
    )
    return len(CASES) + 9


def sqlite_request_list_query_shape(graph: str) -> None:
    connection = sqlite_connection()
    connection.executescript("BEGIN;\n" + graph + "\nCOMMIT;")
    plan = "\n".join(
        str(row[3])
        for row in connection.execute("EXPLAIN QUERY PLAN " + REQUEST_LIST_PROJECTION_SQL)
    )
    if "idx_request_record_received_keyset" not in plan:
        raise AssertionError(f"SQLite RequestRecord list missed keyset index:\n{plan}")
    row = connection.execute(REQUEST_LIST_PROJECTION_SQL).fetchone()
    if row is None or len(row) != 31:
        raise AssertionError("SQLite RequestRecord list projection is not 31 columns")
    connection.close()


def sqlite_quota_current_window_query_shape(graph: str) -> None:
    connection = sqlite_connection()
    connection.executescript(
        "BEGIN;\n"
        + graph
        + "\nINSERT INTO api_key_quota_rollup VALUES "
        + "(61, 'DAY', 0, 2, 7, 1), (61, 'MONTH', 0, 3, 11, 1);\nCOMMIT;"
    )
    plan = "\n".join(
        str(row[3])
        for row in connection.execute("EXPLAIN QUERY PLAN " + QUOTA_CURRENT_WINDOW_SQL)
    )
    if "idx_api_key_quota_current_window" not in plan:
        raise AssertionError(f"SQLite quota reconciliation missed current-window index:\n{plan}")
    rows = connection.execute(QUOTA_CURRENT_WINDOW_SQL).fetchall()
    if len(rows) != 2 or {row[1] for row in rows} != {"DAY", "MONTH"}:
        raise AssertionError("SQLite quota reconciliation did not return both current windows")
    connection.close()


def sqlite_metrics_request_usage_query_shape(graph: str) -> None:
    connection = sqlite_connection()
    connection.executescript(
        "BEGIN;\n"
        + graph
        + "\nINSERT INTO metric_request_rollup_minute VALUES "
        + "(0, 'GLOBAL', 'global', NULL, NULL, NULL, 1, 1, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1);\nCOMMIT;"
    )
    plan = "\n".join(
        str(row[3])
        for row in connection.execute(
            "EXPLAIN QUERY PLAN " + METRICS_REQUEST_USAGE_QUERY_SQL
        )
    )
    if "idx_metric_request_scope_time" not in plan:
        raise AssertionError(f"SQLite Metrics query missed scope/time index:\n{plan}")
    row = connection.execute(METRICS_REQUEST_USAGE_QUERY_SQL).fetchone()
    if row is None or len(row) != 5 or row[3] != 1 or row[4] is not None:
        raise AssertionError("SQLite Metrics LEFT JOIN lost a Request without Usage")
    connection.close()


def sqlite_api_key_rotation_rollback(graph: str) -> None:
    connection = sqlite_connection()
    connection.executescript("BEGIN;\n" + graph + "\nCOMMIT;")
    connection.execute("BEGIN")
    connection.execute(
        """
        UPDATE api_key_credential SET api_key_hash = NULL, secret_ciphertext = NULL,
            secret_nonce = NULL, secret_format_version = NULL, secret_key_fingerprint = NULL,
            revoked_at = 20 WHERE id = 171
        """
    )
    try:
        connection.execute(
            """
            INSERT INTO api_key_credential (
                id, api_key_id, api_key_hash, key_prefix, key_last4, secret_ciphertext,
                secret_nonce, secret_format_version, secret_key_fingerprint, created_at, revoked_at
            ) VALUES (172, 61, 'hash-c', 'ck-c', '1003', NULL, NULL, NULL, NULL, 20, NULL)
            """
        )
    except sqlite3.IntegrityError:
        connection.rollback()
    else:
        raise AssertionError("SQLite failed API Key rotation unexpectedly committed")
    assert connection.execute(
        "SELECT count(*) FROM api_key_credential WHERE id = 171 AND revoked_at IS NULL AND api_key_hash = 'hash-a'"
    ).fetchone()[0] == 1
    connection.close()


def sqlite_deferred_reuse() -> None:
    connection = sqlite_connection()
    connection.execute("BEGIN")
    connection.execute(
        "INSERT INTO provider VALUES (99, 999, 'deferred', 'Deferred', 0, NULL, 1, 1, NULL)"
    )
    try:
        connection.commit()
    except sqlite3.IntegrityError:
        connection.rollback()
    else:
        raise AssertionError("SQLite deferred current pointer unexpectedly committed")
    assert connection.execute("SELECT count(*) FROM provider WHERE id = 99").fetchone()[0] == 0
    assert connection.execute("SELECT 1").fetchone()[0] == 1
    connection.close()


def sqlite_overflow_rollback(graph: str) -> None:
    connection = sqlite_connection()
    script = (
        "BEGIN;\n"
        + graph
        + "\nINSERT INTO manager_totp_recovery_code VALUES "
        "('overflow-marker', 'recovery-verifier-0000', 1);\n"
        "INSERT INTO api_key_quota_rollup VALUES (61, 'DAY', 0, 9223372036854775807, 0, 0);\n"
        "UPDATE api_key_quota_rollup SET request_count = request_count + 1 "
        "WHERE api_key_id = 61 AND window_kind = 'DAY' AND window_start = 0;\nCOMMIT;"
    )
    try:
        connection.executescript(script)
    except sqlite3.DatabaseError:
        connection.rollback()
    else:
        raise AssertionError("SQLite BIGINT overflow unexpectedly committed")
    assert connection.execute(
        "SELECT count(*) FROM manager_totp_recovery_code WHERE code_id = 'overflow-marker'"
    ).fetchone()[0] == 0
    assert connection.execute("SELECT 1").fetchone()[0] == 1
    connection.close()


def sqlite_credit_settlement_rollback(graph: str) -> None:
    connection = sqlite_connection()
    connection.executescript("BEGIN;\n" + graph + "\nCOMMIT;")
    script = (
        "BEGIN;\n"
        + render(RATED_SAME_CURRENCY_COST, "sqlite")
        + "\nINSERT INTO credit_settlement VALUES "
        "(709, 1, 61, 501, 611, 'SETTLED', 'USD', 7, NULL, 31);\n"
        "INSERT INTO credit_transaction VALUES "
        "(801, 501, 'COST_DEBIT', -7, NULL, 709, NULL, 31);\n"
        "UPDATE credit_balance_projection SET revision = 1, "
        "available_amount_picos = -7, consumed_amount_picos = 7, updated_at = 31 "
        "WHERE credit_account_id = 501;\n"
        "INSERT INTO credit_transaction VALUES "
        "(802, 501, 'COST_DEBIT', -6, NULL, 709, NULL, 31);\nCOMMIT;"
    )
    try:
        connection.executescript(script)
    except sqlite3.DatabaseError:
        connection.rollback()
    else:
        raise AssertionError("SQLite failed CreditSettlement transaction unexpectedly committed")
    assert connection.execute(
        "SELECT CAST((SELECT count(*) FROM request_record WHERE record_id = 709) AS TEXT) || ',' || "
        "CAST((SELECT count(*) FROM cost_fact WHERE request_record_id = 709) AS TEXT) || ',' || "
        "CAST((SELECT count(*) FROM credit_settlement WHERE request_record_id = 709) AS TEXT) || ',' || "
        "CAST((SELECT count(*) FROM credit_transaction WHERE request_record_id = 709) AS TEXT) || ',' || "
        "CAST((SELECT revision FROM credit_balance_projection WHERE credit_account_id = 501) AS TEXT)"
    ).fetchone()[0] == "0,0,0,0,0"
    connection.close()


def sqlite_evidence_graph_rollback(graph: str) -> None:
    connection = sqlite_connection()
    connection.executescript("BEGIN;\n" + graph + "\nCOMMIT;")
    script = (
        "BEGIN;\n"
        + render(RATED_SAME_CURRENCY_COST, "sqlite")
        + "\nINSERT INTO request_diagnostic VALUES (709, 1, '{}');\n"
        "INSERT INTO usage_fact (request_record_id, schema_version, billability, completeness, "
        "finality, token_uncached_input_quantity, token_uncached_input_source, "
        "known_token_lower_bound) VALUES (709, 1, 1, 0, 1, 7, 1, 7);\n"
        "INSERT INTO reported_cost_evidence VALUES "
        "(709, 1, 'OPENROUTER_USAGE_COST_USD', 'ABSENT', 'USD', NULL, 22, 1, '{}');\n"
        "INSERT INTO credit_settlement VALUES "
        "(709, 1, 61, 501, 611, 'SETTLED', 'USD', 7, NULL, 31);\n"
        "INSERT INTO credit_transaction VALUES "
        "(801, 501, 'COST_DEBIT', -7, NULL, 709, NULL, 31);\n"
        "UPDATE credit_balance_projection SET revision = 1, available_amount_picos = -7, "
        "consumed_amount_picos = 7, updated_at = 31 WHERE credit_account_id = 501;\n"
        "INSERT INTO api_key_quota_rollup VALUES "
        "(61, 'DAY', 0, 1, 7, 0), (61, 'MONTH', 0, 1, 7, 0);\n"
        "INSERT INTO request_artifact VALUES "
        "(709, 'DOWNSTREAM_REQUEST', 'FAILED', NULL, 'NOT_CREATED', 31, NULL, 4, '{}', {{BLOB32}});\n"
        "INSERT INTO request_artifact VALUES "
        "(709, 'DOWNSTREAM_REQUEST', 'FAILED', NULL, 'NOT_CREATED', 31, NULL, 4, '{}', {{BLOB32}});\n"
        "COMMIT;"
    )
    try:
        connection.executescript(render(script, "sqlite"))
    except sqlite3.DatabaseError:
        connection.rollback()
    else:
        raise AssertionError("SQLite failed Evidence graph unexpectedly committed")
    value = connection.execute(
        "SELECT CAST((SELECT count(*) FROM request_record WHERE record_id = 709) AS TEXT) || ',' || "
        "CAST((SELECT count(*) FROM request_record_detail WHERE request_record_id = 709) AS TEXT) || ',' || "
        "CAST((SELECT count(*) FROM request_diagnostic WHERE request_record_id = 709) AS TEXT) || ',' || "
        "CAST((SELECT count(*) FROM usage_fact WHERE request_record_id = 709) AS TEXT) || ',' || "
        "CAST((SELECT count(*) FROM cost_fact WHERE request_record_id = 709) AS TEXT) || ',' || "
        "CAST((SELECT count(*) FROM reported_cost_evidence WHERE request_record_id = 709) AS TEXT) || ',' || "
        "CAST((SELECT count(*) FROM credit_settlement WHERE request_record_id = 709) AS TEXT) || ',' || "
        "CAST((SELECT count(*) FROM credit_transaction WHERE request_record_id = 709) AS TEXT) || ',' || "
        "CAST((SELECT count(*) FROM api_key_quota_rollup WHERE api_key_id = 61) AS TEXT) || ',' || "
        "CAST((SELECT count(*) FROM request_artifact WHERE request_record_id = 709) AS TEXT) || ',' || "
        "CAST((SELECT revision FROM credit_balance_projection WHERE credit_account_id = 501) AS TEXT)"
    ).fetchone()[0]
    assert value == "0,0,0,0,0,0,0,0,0,0,0"
    connection.close()


def sqlite_metrics_overflow_rollback(graph: str) -> None:
    connection = sqlite_connection()
    connection.executescript("BEGIN;\n" + graph + "\nCOMMIT;")
    failed = False
    try:
        connection.execute("BEGIN")
        connection.execute(
            "INSERT INTO metric_ingested_request_record VALUES (701, 40)"
        )
        connection.execute(
            "INSERT INTO metric_request_rollup_minute VALUES "
            "(0, 'GLOBAL', 'global', NULL, NULL, NULL, "
            "9223372036854775807, 9223372036854775807, 0, 0, "
            "0, 0, 0, 0, 0, 0, 40, 40)"
        )
        connection.execute(
            "UPDATE metric_request_rollup_minute "
            "SET request_count = request_count + 1, success_count = success_count + 1"
        )
        connection.commit()
    except sqlite3.DatabaseError:
        failed = True
        connection.rollback()
    if not failed:
        raise AssertionError("SQLite metrics overflow unexpectedly committed")
    counts = connection.execute(
        "SELECT (SELECT count(*) FROM metric_ingested_request_record), "
        "(SELECT count(*) FROM metric_request_rollup_minute)"
    ).fetchone()
    if counts != (0, 0):
        raise AssertionError(f"SQLite metrics overflow retained Marker/Rollup: {counts}")
    connection.close()


class PostgresRunner:
    def __init__(self, url: str | None, container: str) -> None:
        if not url:
            url = f"postgresql://postgres@127.0.0.1:55499/{POSTGRES_DATABASE}"
        parsed = urllib.parse.urlparse(url)
        database = parsed.path.removeprefix("/")
        if (
            parsed.scheme not in ("postgres", "postgresql")
            or parsed.hostname not in ("127.0.0.1", "localhost", "::1")
            or database != POSTGRES_DATABASE
        ):
            raise AssertionError(
                "PostgreSQL contract check requires a loopback PostgreSQL 17 cyder_schema_test database"
            )
        self.database = database
        self.user = parsed.username or "postgres"
        self.password = parsed.password
        self.host = parsed.hostname or "127.0.0.1"
        self.port = parsed.port or 5432
        self.container = container
        self.local_psql = shutil.which("psql")
        if self.local_psql is None and shutil.which("docker") is None:
            raise AssertionError("psql is unavailable locally and Docker fallback is unavailable")

    def run(
        self,
        sql: str,
        *,
        search_path: bool = True,
        stop_on_error: bool = True,
    ) -> subprocess.CompletedProcess[str]:
        options = ["-X", "-q", "-At", "-U", self.user, "-d", self.database]
        if stop_on_error:
            options.extend(("-v", "ON_ERROR_STOP=1"))
        environment = os.environ.copy()
        if self.local_psql is not None:
            command = [self.local_psql, *options, "-h", self.host, "-p", str(self.port)]
            if self.password:
                environment["PGPASSWORD"] = self.password
            if search_path:
                environment["PGOPTIONS"] = f"-c search_path={SCHEMA_NAME}"
        else:
            command = ["docker", "exec", "-i"]
            if search_path:
                command.extend(("-e", f"PGOPTIONS=-csearch_path={SCHEMA_NAME}"))
            command.extend((self.container, "psql", *options))
        return subprocess.run(
            command,
            input=sql,
            text=True,
            capture_output=True,
            env=environment,
            check=False,
        )

    def checked(self, sql: str, *, search_path: bool = True) -> str:
        result = self.run(sql, search_path=search_path)
        if result.returncode != 0:
            tail = "\n".join(result.stderr.splitlines()[-8:])
            raise AssertionError(f"PostgreSQL command failed:\n{tail}")
        return result.stdout.strip()

    def reset(self) -> None:
        self.checked(
            f'DROP SCHEMA IF EXISTS "{SCHEMA_NAME}" CASCADE; CREATE SCHEMA "{SCHEMA_NAME}";',
            search_path=False,
        )
        self.checked(schema_sql("postgres"))

    def close(self) -> None:
        self.checked(f'DROP SCHEMA IF EXISTS "{SCHEMA_NAME}" CASCADE;', search_path=False)


def postgres_layout(runner: PostgresRunner) -> dict[str, list[str]]:
    output = runner.checked(
        """
        SELECT table_name || ':' || string_agg(column_name, ',' ORDER BY ordinal_position)
        FROM information_schema.columns
        WHERE table_schema = current_schema()
        GROUP BY table_name
        ORDER BY table_name;
        """
    )
    layout: dict[str, list[str]] = {}
    for line in output.splitlines():
        table, columns = line.split(":", 1)
        layout[table] = columns.split(",")
    return layout


def run_postgres(expected: dict[str, list[str]], url: str | None, container: str) -> int:
    runner = PostgresRunner(url, container)
    identity = runner.checked(
        "SHOW server_version_num; SHOW server_encoding; SELECT current_database();",
        search_path=False,
    ).splitlines()
    version = int(identity[0])
    if not (170000 <= version < 180000) or identity[1] != "UTF8" or identity[2] != POSTGRES_DATABASE:
        raise AssertionError(f"unexpected PostgreSQL test identity: {identity}")

    graph = render((FIXTURE_DIR / "valid_graph.sql").read_text(encoding="utf-8"), "postgres")
    try:
        runner.reset()
        assert_layout(postgres_layout(runner), expected)
        deferred = runner.checked(
            """
            SELECT count(*) FROM pg_constraint
            WHERE connamespace = current_schema()::regnamespace
              AND conname IN (
                'fk_provider_current_version', 'fk_source_current_version',
                'fk_model_current_version', 'fk_api_key_current_version',
                'fk_logical_model_current_version', 'fk_patch_current_version'
              ) AND condeferrable AND condeferred;
            """
        )
        if deferred != "6":
            raise AssertionError(f"expected six deferred current-pointer constraints, got {deferred}")
        state = runner.checked(
            """
            SELECT (SELECT count(*) FROM manager_credential)::text || ';' ||
                   (SELECT active_epoch::text || ',' || mode || ',' || health FROM cost_analysis_projection_state) || ';' ||
                   (SELECT automatic_enabled::int::text || ',' || revision::text || ',' || updated_at::text FROM fx_rate_source_state);
            """
        )
        if state != "0;1,READY,HEALTHY;1,0,0":
            raise AssertionError(f"unexpected initial singleton state: {state}")

        for case in CASES:
            runner.reset()
            sql = "BEGIN;\n" + graph + "\n" + render(case.sql, "postgres") + "\nCOMMIT;"
            result = runner.run(sql)
            failed = result.returncode != 0
            if failed == case.should_pass:
                tail = "\n".join(result.stderr.splitlines()[-6:])
                raise AssertionError(f"PostgreSQL case {case.name} had unexpected outcome:\n{tail}")
            if not failed and case.assertion_sql is not None:
                value = runner.checked(case.assertion_sql)
                if value != case.assertion_value:
                    raise AssertionError(f"PostgreSQL case {case.name} assertion failed: {value}")

        postgres_api_key_rotation_rollback(runner, graph)
        postgres_deferred_reuse(runner)
        postgres_overflow_rollback(runner, graph)
        postgres_credit_settlement_rollback(runner, graph)
        postgres_evidence_graph_rollback(runner, graph)
        postgres_metrics_overflow_rollback(runner, graph)
        postgres_request_list_query_shape(runner, graph)
        postgres_quota_current_window_query_shape(runner, graph)
        postgres_metrics_request_usage_query_shape(runner, graph)
    finally:
        runner.close()
    print(
        f"schema-contract backend=postgres postgres_major=17 tables={EXPECTED_TABLES} "
        f"columns={EXPECTED_COLUMNS} max_columns={EXPECTED_MAX_COLUMNS} "
        f"cases={len(CASES) + 9} status=passed"
    )
    return len(CASES) + 9


def postgres_request_list_query_shape(runner: PostgresRunner, graph: str) -> None:
    runner.reset()
    runner.checked("BEGIN;\n" + graph + "\nCOMMIT;")
    plan = runner.checked(
        "SET enable_seqscan = off; EXPLAIN (FORMAT TEXT, COSTS OFF) "
        + REQUEST_LIST_PROJECTION_SQL
    )
    if "idx_request_record_received_keyset" not in plan:
        raise AssertionError(f"PostgreSQL RequestRecord list missed keyset index:\n{plan}")
    width = runner.checked(
        "SELECT count(*) FROM (" + REQUEST_LIST_PROJECTION_SQL + ") AS request_page"
    )
    if width != "1":
        raise AssertionError(f"PostgreSQL RequestRecord list fixture returned {width} rows")


def postgres_quota_current_window_query_shape(runner: PostgresRunner, graph: str) -> None:
    runner.reset()
    runner.checked(
        "BEGIN;\n"
        + graph
        + "\nINSERT INTO api_key_quota_rollup VALUES "
        + "(61, 'DAY', 0, 2, 7, 1), (61, 'MONTH', 0, 3, 11, 1);\nCOMMIT;"
    )
    plan = runner.checked(
        "SET enable_seqscan = off; EXPLAIN (FORMAT TEXT, COSTS OFF) "
        + QUOTA_CURRENT_WINDOW_SQL
    )
    if "idx_api_key_quota_current_window" not in plan:
        raise AssertionError(
            f"PostgreSQL quota reconciliation missed current-window index:\n{plan}"
        )
    rows = runner.checked(
        "SELECT count(*)::text || ',' || count(DISTINCT window_kind)::text FROM ("
        + QUOTA_CURRENT_WINDOW_SQL
        + ") AS current_quota"
    )
    if rows != "2,2":
        raise AssertionError(f"PostgreSQL quota reconciliation returned {rows}")


def postgres_metrics_request_usage_query_shape(runner: PostgresRunner, graph: str) -> None:
    runner.reset()
    runner.checked(
        "BEGIN;\n"
        + graph
        + "\nINSERT INTO metric_request_rollup_minute VALUES "
        + "(0, 'GLOBAL', 'global', NULL, NULL, NULL, 1, 1, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1);\nCOMMIT;"
    )
    plan = runner.checked(
        "SET enable_seqscan = off; EXPLAIN (FORMAT TEXT, COSTS OFF) "
        + METRICS_REQUEST_USAGE_QUERY_SQL
    )
    if "idx_metric_request_scope_time" not in plan:
        raise AssertionError(f"PostgreSQL Metrics query missed scope/time index:\n{plan}")
    row = runner.checked(
        "SELECT request_count::text || ',' || COALESCE(usage_fact_count::text, 'NULL') FROM ("
        + METRICS_REQUEST_USAGE_QUERY_SQL
        + ") AS metric_rows"
    )
    if row != "1,NULL":
        raise AssertionError(f"PostgreSQL Metrics LEFT JOIN returned {row}")


def postgres_api_key_rotation_rollback(runner: PostgresRunner, graph: str) -> None:
    runner.reset()
    runner.checked("BEGIN;\n" + graph + "\nCOMMIT;")
    sql = r"""
    \set ON_ERROR_STOP off
    BEGIN;
    UPDATE api_key_credential SET api_key_hash = NULL, secret_ciphertext = NULL,
        secret_nonce = NULL, secret_format_version = NULL, secret_key_fingerprint = NULL,
        revoked_at = 20 WHERE id = 171;
    INSERT INTO api_key_credential (
        id, api_key_id, api_key_hash, key_prefix, key_last4, secret_ciphertext,
        secret_nonce, secret_format_version, secret_key_fingerprint, created_at, revoked_at
    ) VALUES (172, 61, 'hash-c', 'ck-c', '1003', NULL, NULL, NULL, NULL, 20, NULL);
    COMMIT;
    \set ON_ERROR_STOP on
    SELECT 'R99_ROTATION_OK:' || count(*)::text FROM api_key_credential
    WHERE id = 171 AND revoked_at IS NULL AND api_key_hash = 'hash-a';
    """
    result = runner.run(sql, stop_on_error=False)
    if "ERROR:" not in result.stderr or "R99_ROTATION_OK:1" not in result.stdout:
        raise AssertionError("PostgreSQL failed API Key rotation did not restore the old Credential")


def postgres_deferred_reuse(runner: PostgresRunner) -> None:
    runner.reset()
    sql = r"""
    \set ON_ERROR_STOP off
    BEGIN;
    INSERT INTO provider VALUES (99, 999, 'deferred', 'Deferred', 0, NULL, 1, 1, NULL);
    COMMIT;
    \set ON_ERROR_STOP on
    SELECT 'R99_REUSE_OK:' || count(*)::text FROM provider WHERE id = 99;
    """
    result = runner.run(sql, stop_on_error=False)
    if "ERROR:" not in result.stderr or "R99_REUSE_OK:0" not in result.stdout:
        raise AssertionError("PostgreSQL deferred failure did not roll back and reuse the same session")


def postgres_overflow_rollback(runner: PostgresRunner, graph: str) -> None:
    runner.reset()
    sql = (
        "\\set ON_ERROR_STOP off\nBEGIN;\n"
        + graph
        + "\nINSERT INTO manager_totp_recovery_code VALUES "
        "('overflow-marker', 'recovery-verifier-0000', 1);\n"
        "INSERT INTO api_key_quota_rollup VALUES (61, 'DAY', 0, 9223372036854775807, 0, 0);\n"
        "UPDATE api_key_quota_rollup SET request_count = request_count + 1 "
        "WHERE api_key_id = 61 AND window_kind = 'DAY' AND window_start = 0;\n"
        "COMMIT;\n\\set ON_ERROR_STOP on\n"
        "SELECT 'R99_OVERFLOW_OK:' || (SELECT count(*) FROM manager_totp_recovery_code "
        "WHERE code_id = 'overflow-marker')::text || ',' || "
        "(SELECT count(*) FROM api_key_quota_rollup WHERE api_key_id = 61)::text;\n"
    )
    result = runner.run(sql, stop_on_error=False)
    if "ERROR:" not in result.stderr or "R99_OVERFLOW_OK:0,0" not in result.stdout:
        raise AssertionError("PostgreSQL overflow did not roll back the marker and reuse the session")


def postgres_credit_settlement_rollback(runner: PostgresRunner, graph: str) -> None:
    runner.reset()
    runner.checked("BEGIN;\n" + graph + "\nCOMMIT;")
    sql = (
        "\\set ON_ERROR_STOP off\nBEGIN;\n"
        + render(RATED_SAME_CURRENCY_COST, "postgres")
        + "\nINSERT INTO credit_settlement VALUES "
        "(709, 1, 61, 501, 611, 'SETTLED', 'USD', 7, NULL, 31);\n"
        "INSERT INTO credit_transaction VALUES "
        "(801, 501, 'COST_DEBIT', -7, NULL, 709, NULL, 31);\n"
        "UPDATE credit_balance_projection SET revision = 1, "
        "available_amount_picos = -7, consumed_amount_picos = 7, updated_at = 31 "
        "WHERE credit_account_id = 501;\n"
        "INSERT INTO credit_transaction VALUES "
        "(802, 501, 'COST_DEBIT', -6, NULL, 709, NULL, 31);\n"
        "COMMIT;\n\\set ON_ERROR_STOP on\n"
        "SELECT 'R99_SETTLEMENT_ROLLBACK_OK:' || "
        "(SELECT count(*) FROM request_record WHERE record_id = 709)::text || ',' || "
        "(SELECT count(*) FROM cost_fact WHERE request_record_id = 709)::text || ',' || "
        "(SELECT count(*) FROM credit_settlement WHERE request_record_id = 709)::text || ',' || "
        "(SELECT count(*) FROM credit_transaction WHERE request_record_id = 709)::text || ',' || "
        "(SELECT revision FROM credit_balance_projection WHERE credit_account_id = 501)::text;\n"
    )
    result = runner.run(sql, stop_on_error=False)
    if "ERROR:" not in result.stderr or "R99_SETTLEMENT_ROLLBACK_OK:0,0,0,0,0" not in result.stdout:
        raise AssertionError(
            "PostgreSQL failed CreditSettlement transaction did not roll back every fact"
        )


def postgres_evidence_graph_rollback(runner: PostgresRunner, graph: str) -> None:
    runner.reset()
    runner.checked("BEGIN;\n" + graph + "\nCOMMIT;")
    sql = (
        "\\set ON_ERROR_STOP off\nBEGIN;\n"
        + render(RATED_SAME_CURRENCY_COST, "postgres")
        + "\nINSERT INTO request_diagnostic VALUES (709, 1, '{}');\n"
        "INSERT INTO usage_fact (request_record_id, schema_version, billability, completeness, "
        "finality, token_uncached_input_quantity, token_uncached_input_source, "
        "known_token_lower_bound) VALUES (709, 1, 1, 0, 1, 7, 1, 7);\n"
        "INSERT INTO reported_cost_evidence VALUES "
        "(709, 1, 'OPENROUTER_USAGE_COST_USD', 'ABSENT', 'USD', NULL, 22, 1, '{}');\n"
        "INSERT INTO credit_settlement VALUES "
        "(709, 1, 61, 501, 611, 'SETTLED', 'USD', 7, NULL, 31);\n"
        "INSERT INTO credit_transaction VALUES "
        "(801, 501, 'COST_DEBIT', -7, NULL, 709, NULL, 31);\n"
        "UPDATE credit_balance_projection SET revision = 1, available_amount_picos = -7, "
        "consumed_amount_picos = 7, updated_at = 31 WHERE credit_account_id = 501;\n"
        "INSERT INTO api_key_quota_rollup VALUES "
        "(61, 'DAY', 0, 1, 7, 0), (61, 'MONTH', 0, 1, 7, 0);\n"
        "INSERT INTO request_artifact VALUES "
        "(709, 'DOWNSTREAM_REQUEST', 'FAILED', NULL, 'NOT_CREATED', 31, NULL, 4, '{}', {{BLOB32}});\n"
        "INSERT INTO request_artifact VALUES "
        "(709, 'DOWNSTREAM_REQUEST', 'FAILED', NULL, 'NOT_CREATED', 31, NULL, 4, '{}', {{BLOB32}});\n"
        "COMMIT;\n\\set ON_ERROR_STOP on\n"
        "SELECT 'R99_EVIDENCE_ROLLBACK_OK:' || "
        "(SELECT count(*) FROM request_record WHERE record_id = 709)::text || ',' || "
        "(SELECT count(*) FROM request_record_detail WHERE request_record_id = 709)::text || ',' || "
        "(SELECT count(*) FROM request_diagnostic WHERE request_record_id = 709)::text || ',' || "
        "(SELECT count(*) FROM usage_fact WHERE request_record_id = 709)::text || ',' || "
        "(SELECT count(*) FROM cost_fact WHERE request_record_id = 709)::text || ',' || "
        "(SELECT count(*) FROM reported_cost_evidence WHERE request_record_id = 709)::text || ',' || "
        "(SELECT count(*) FROM credit_settlement WHERE request_record_id = 709)::text || ',' || "
        "(SELECT count(*) FROM credit_transaction WHERE request_record_id = 709)::text || ',' || "
        "(SELECT count(*) FROM api_key_quota_rollup WHERE api_key_id = 61)::text || ',' || "
        "(SELECT count(*) FROM request_artifact WHERE request_record_id = 709)::text || ',' || "
        "(SELECT revision FROM credit_balance_projection WHERE credit_account_id = 501)::text;\n"
    )
    result = runner.run(render(sql, "postgres"), stop_on_error=False)
    if "ERROR:" not in result.stderr or "R99_EVIDENCE_ROLLBACK_OK:0,0,0,0,0,0,0,0,0,0,0" not in result.stdout:
        raise AssertionError("PostgreSQL failed Evidence graph did not roll back every write")


def postgres_metrics_overflow_rollback(runner: PostgresRunner, graph: str) -> None:
    runner.reset()
    runner.checked("BEGIN;\n" + graph + "\nCOMMIT;")
    sql = r"""
    \set ON_ERROR_STOP off
    BEGIN;
    INSERT INTO metric_ingested_request_record VALUES (701, 40);
    INSERT INTO metric_request_rollup_minute VALUES (
        0, 'GLOBAL', 'global', NULL, NULL, NULL,
        9223372036854775807, 9223372036854775807, 0, 0,
        0, 0, 0, 0, 0, 0, 40, 40
    );
    UPDATE metric_request_rollup_minute
    SET request_count = request_count + 1, success_count = success_count + 1;
    COMMIT;
    \set ON_ERROR_STOP on
    SELECT 'R99_METRICS_OVERFLOW_OK:' ||
        (SELECT count(*) FROM metric_ingested_request_record)::text || ',' ||
        (SELECT count(*) FROM metric_request_rollup_minute)::text;
    """
    result = runner.run(sql, stop_on_error=False)
    if "ERROR:" not in result.stderr or "R99_METRICS_OVERFLOW_OK:0,0" not in result.stdout:
        raise AssertionError("PostgreSQL metrics overflow retained Marker/Rollup")


def main() -> int:
    args = parse_args()
    assert_request_list_source_contract()
    assert_quota_rollup_source_contract()
    assert_cost_analysis_projection_source_contract()
    assert_metrics_ingestion_source_contract()
    expected = expected_layout()
    if args.backend == "sqlite":
        run_sqlite(expected)
    else:
        run_postgres(expected, args.postgres_url, args.postgres_container)
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (AssertionError, OSError, sqlite3.DatabaseError) as error:
        print(f"schema-contract failed: {error}", file=sys.stderr)
        raise SystemExit(1)
