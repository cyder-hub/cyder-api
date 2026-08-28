-- R7.1 is an irreversible removal of every legacy cost fact and contract.
-- Non-cost RequestRecord evidence, Usage counters, diagnostics, Artifacts,
-- API-key governance counters, and execution configuration are preserved.
-- This migration intentionally has no down migration.

-- A receipt canonically commits every populated cost field. Removing the cost
-- columns without removing those receipts would leave an unverifiable digest.
DELETE FROM request_evidence_envelope_receipt AS receipt
USING request_record AS record
WHERE receipt.request_record_id = record.record_id
  AND (
      record.estimated_cost_nanos IS NOT NULL
      OR record.estimated_cost_currency IS NOT NULL
      OR record.cost_catalog_id IS NOT NULL
      OR record.cost_catalog_version_id IS NOT NULL
      OR record.cost_snapshot_json IS NOT NULL
  );

-- Budget rejections are historical monetary evidence. Remove their receipt
-- and event, then narrow the retained governance contract to non-monetary
-- dimensions only.
DELETE FROM request_evidence_envelope_receipt AS receipt
USING request_diagnostic_event AS event,
      request_diagnostic_governance AS governance
WHERE receipt.request_record_id = event.request_record_id
  AND governance.event_id = event.event_id
  AND governance.dimension IN ('DAILY_BUDGET', 'MONTHLY_BUDGET');
DELETE FROM request_diagnostic_event AS event
USING request_diagnostic_governance AS governance
WHERE governance.event_id = event.event_id
  AND governance.dimension IN ('DAILY_BUDGET', 'MONTHLY_BUDGET');

ALTER TABLE request_diagnostic_governance
    DROP CONSTRAINT request_diagnostic_governance_dimension_check,
    DROP CONSTRAINT chk_request_diagnostic_governance_outcome,
    DROP COLUMN currency,
    ADD CONSTRAINT chk_request_diagnostic_governance_dimension CHECK (
        dimension IN (
            'RPM', 'CONCURRENCY', 'DAILY_REQUESTS', 'DAILY_TOKENS', 'MONTHLY_TOKENS'
        )
    ),
    ADD CONSTRAINT chk_request_diagnostic_governance_outcome CHECK (
        (
            decision = 'ADMITTED' AND dimension IS NULL AND limit_value IS NULL
            AND observed_value IS NULL AND retry_after_ms IS NULL
            AND failure_kind IS NULL
        ) OR (
            decision = 'REJECTED' AND dimension IS NOT NULL
            AND limit_value IS NOT NULL AND limit_value >= 0
            AND observed_value IS NOT NULL AND observed_value >= 0
            AND (retry_after_ms IS NULL OR retry_after_ms >= 0)
            AND failure_kind IS NULL
        ) OR (
            decision = 'FAILED' AND dimension IS NULL AND limit_value IS NULL
            AND observed_value IS NULL AND retry_after_ms IS NULL
            AND failure_kind IS NOT NULL
        )
    );

ALTER TABLE api_key
    DROP CONSTRAINT chk_api_key_budget_daily_currency_len,
    DROP CONSTRAINT chk_api_key_budget_monthly_currency_len,
    DROP CONSTRAINT chk_api_key_limits_non_negative,
    DROP COLUMN budget_daily_nanos,
    DROP COLUMN budget_daily_currency,
    DROP COLUMN budget_monthly_nanos,
    DROP COLUMN budget_monthly_currency,
    ADD CONSTRAINT chk_api_key_limits_non_negative CHECK (
        (rate_limit_rpm IS NULL OR rate_limit_rpm >= 0) AND
        (max_concurrent_requests IS NULL OR max_concurrent_requests >= 0) AND
        (quota_daily_requests IS NULL OR quota_daily_requests >= 0) AND
        (quota_daily_tokens IS NULL OR quota_daily_tokens >= 0) AND
        (quota_monthly_tokens IS NULL OR quota_monthly_tokens >= 0)
    );

CREATE TEMPORARY TABLE api_key_rollup_daily_r71_keep AS
SELECT
    api_key_id,
    day_bucket,
    SUM(request_count)::BIGINT AS request_count,
    SUM(total_input_tokens)::BIGINT AS total_input_tokens,
    SUM(total_output_tokens)::BIGINT AS total_output_tokens,
    SUM(total_reasoning_tokens)::BIGINT AS total_reasoning_tokens,
    SUM(total_tokens)::BIGINT AS total_tokens,
    MAX(last_request_at)::BIGINT AS last_request_at,
    MIN(created_at)::BIGINT AS created_at,
    MAX(updated_at)::BIGINT AS updated_at
FROM api_key_rollup_daily
GROUP BY api_key_id, day_bucket;

DROP TABLE api_key_rollup_daily;
CREATE TABLE api_key_rollup_daily (
    api_key_id BIGINT NOT NULL,
    day_bucket BIGINT NOT NULL,
    request_count BIGINT NOT NULL DEFAULT 0,
    total_input_tokens BIGINT NOT NULL DEFAULT 0,
    total_output_tokens BIGINT NOT NULL DEFAULT 0,
    total_reasoning_tokens BIGINT NOT NULL DEFAULT 0,
    total_tokens BIGINT NOT NULL DEFAULT 0,
    last_request_at BIGINT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (api_key_id, day_bucket),
    CONSTRAINT fk_api_key_rollup_daily_api_key_id
        FOREIGN KEY (api_key_id) REFERENCES api_key(id)
            ON DELETE CASCADE
            ON UPDATE CASCADE,
    CONSTRAINT chk_api_key_rollup_daily_non_negative CHECK (
        request_count >= 0 AND
        total_input_tokens >= 0 AND
        total_output_tokens >= 0 AND
        total_reasoning_tokens >= 0 AND
        total_tokens >= 0
    ),
    CONSTRAINT chk_api_key_rollup_daily_timestamps CHECK (updated_at >= created_at)
);
INSERT INTO api_key_rollup_daily (
    api_key_id, day_bucket, request_count, total_input_tokens,
    total_output_tokens, total_reasoning_tokens, total_tokens,
    last_request_at, created_at, updated_at
)
SELECT
    api_key_id, day_bucket, request_count, total_input_tokens,
    total_output_tokens, total_reasoning_tokens, total_tokens,
    last_request_at, created_at, updated_at
FROM api_key_rollup_daily_r71_keep;
DROP TABLE api_key_rollup_daily_r71_keep;
CREATE INDEX idx_api_key_rollup_daily_bucket
    ON api_key_rollup_daily (day_bucket, api_key_id);

CREATE TEMPORARY TABLE api_key_rollup_monthly_r71_keep AS
SELECT
    api_key_id,
    month_bucket,
    SUM(request_count)::BIGINT AS request_count,
    SUM(total_input_tokens)::BIGINT AS total_input_tokens,
    SUM(total_output_tokens)::BIGINT AS total_output_tokens,
    SUM(total_reasoning_tokens)::BIGINT AS total_reasoning_tokens,
    SUM(total_tokens)::BIGINT AS total_tokens,
    MAX(last_request_at)::BIGINT AS last_request_at,
    MIN(created_at)::BIGINT AS created_at,
    MAX(updated_at)::BIGINT AS updated_at
FROM api_key_rollup_monthly
GROUP BY api_key_id, month_bucket;

DROP TABLE api_key_rollup_monthly;
CREATE TABLE api_key_rollup_monthly (
    api_key_id BIGINT NOT NULL,
    month_bucket BIGINT NOT NULL,
    request_count BIGINT NOT NULL DEFAULT 0,
    total_input_tokens BIGINT NOT NULL DEFAULT 0,
    total_output_tokens BIGINT NOT NULL DEFAULT 0,
    total_reasoning_tokens BIGINT NOT NULL DEFAULT 0,
    total_tokens BIGINT NOT NULL DEFAULT 0,
    last_request_at BIGINT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (api_key_id, month_bucket),
    CONSTRAINT fk_api_key_rollup_monthly_api_key_id
        FOREIGN KEY (api_key_id) REFERENCES api_key(id)
            ON DELETE CASCADE
            ON UPDATE CASCADE,
    CONSTRAINT chk_api_key_rollup_monthly_non_negative CHECK (
        request_count >= 0 AND
        total_input_tokens >= 0 AND
        total_output_tokens >= 0 AND
        total_reasoning_tokens >= 0 AND
        total_tokens >= 0
    ),
    CONSTRAINT chk_api_key_rollup_monthly_timestamps CHECK (updated_at >= created_at)
);
INSERT INTO api_key_rollup_monthly (
    api_key_id, month_bucket, request_count, total_input_tokens,
    total_output_tokens, total_reasoning_tokens, total_tokens,
    last_request_at, created_at, updated_at
)
SELECT
    api_key_id, month_bucket, request_count, total_input_tokens,
    total_output_tokens, total_reasoning_tokens, total_tokens,
    last_request_at, created_at, updated_at
FROM api_key_rollup_monthly_r71_keep;
DROP TABLE api_key_rollup_monthly_r71_keep;
CREATE INDEX idx_api_key_rollup_monthly_bucket
    ON api_key_rollup_monthly (month_bucket, api_key_id);

ALTER TABLE model
    DROP COLUMN cost_catalog_id;

ALTER TABLE request_record
    DROP CONSTRAINT chk_request_record_cost_summary,
    DROP CONSTRAINT chk_request_record_models_list,
    DROP COLUMN estimated_cost_nanos,
    DROP COLUMN estimated_cost_currency,
    DROP COLUMN cost_catalog_id,
    DROP COLUMN cost_catalog_version_id,
    DROP COLUMN cost_snapshot_json,
    ADD CONSTRAINT chk_request_record_models_list CHECK (
        operation <> 'MODELS_LIST'::request_operation_enum
        OR (
            stream_mode = 'NON_STREAMING'::request_stream_mode_enum
            AND provider_id IS NULL AND model_id IS NULL AND source_id IS NULL
            AND provider_key_id IS NULL AND upstream_method IS NULL
            AND upstream_request_sent_after_ms IS NULL
            AND upstream_response_headers_after_ms IS NULL
            AND upstream_first_body_chunk_after_ms IS NULL
            AND first_response_body_after_ms IS NULL
            AND first_token_after_ms IS NULL
            AND max_upstream_response_idle_ms IS NULL
            AND total_tokens IS NULL
        )
    );

-- Preserve surviving historical V7 receipts byte-for-byte while allowing all
-- new cost-free Evidence writes to commit V8 receipts.
ALTER TABLE request_evidence_envelope_receipt
    DROP CONSTRAINT chk_request_evidence_receipt_schema_version,
    ADD CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (
        schema_version IN (7, 8)
    );

DROP TABLE metric_cost_rollup_minute;
DROP TABLE cost_components;
DROP TABLE cost_catalog_versions;
DROP TABLE cost_catalogs;
