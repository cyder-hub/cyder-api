-- R7.1 is an irreversible removal of every legacy cost fact and contract.
-- Non-cost RequestRecord evidence, Usage counters, diagnostics, Artifacts,
-- API-key governance counters, and execution configuration are preserved.
-- This migration intentionally has no down migration.

PRAGMA foreign_keys = OFF;
BEGIN IMMEDIATE;

-- A receipt canonically commits every populated cost field. Removing the cost
-- columns without removing those receipts would leave an unverifiable digest.
DELETE FROM request_evidence_envelope_receipt
WHERE request_record_id IN (
    SELECT record_id
    FROM request_record
    WHERE estimated_cost_nanos IS NOT NULL
       OR estimated_cost_currency IS NOT NULL
       OR cost_catalog_id IS NOT NULL
       OR cost_catalog_version_id IS NOT NULL
       OR cost_snapshot_json IS NOT NULL
);

-- Budget rejections are historical monetary evidence. Remove their receipt
-- before deleting the event, then rebuild the governance detail without the
-- retired currency/dimension contract.
DELETE FROM request_evidence_envelope_receipt
WHERE request_record_id IN (
    SELECT event.request_record_id
    FROM request_diagnostic_event AS event
    JOIN request_diagnostic_governance AS governance
      ON governance.event_id = event.event_id
    WHERE governance.dimension IN ('DAILY_BUDGET', 'MONTHLY_BUDGET')
);
DELETE FROM request_diagnostic_event
WHERE event_id IN (
    SELECT event_id
    FROM request_diagnostic_governance
    WHERE dimension IN ('DAILY_BUDGET', 'MONTHLY_BUDGET')
);
DELETE FROM request_diagnostic_governance
WHERE dimension IN ('DAILY_BUDGET', 'MONTHLY_BUDGET');

DROP TRIGGER validate_request_diagnostic_governance_kind;
DROP TRIGGER reject_request_diagnostic_governance_update;
CREATE TABLE request_diagnostic_governance_r71_new (
    event_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_diagnostic_event(event_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    decision TEXT NOT NULL CHECK (decision IN ('ADMITTED', 'REJECTED', 'FAILED')),
    dimension TEXT CHECK (dimension IN (
        'RPM', 'CONCURRENCY', 'DAILY_REQUESTS', 'DAILY_TOKENS', 'MONTHLY_TOKENS'
    )),
    limit_value BIGINT,
    observed_value BIGINT,
    retry_after_ms BIGINT,
    failure_kind TEXT CHECK (failure_kind IN ('RUNTIME_STATE_UNAVAILABLE')),
    CONSTRAINT chk_request_diagnostic_governance_outcome CHECK (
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
    )
);
INSERT INTO request_diagnostic_governance_r71_new (
    event_id, decision, dimension, limit_value, observed_value,
    retry_after_ms, failure_kind
)
SELECT
    event_id, decision, dimension, limit_value, observed_value,
    retry_after_ms, failure_kind
FROM request_diagnostic_governance;
DROP TABLE request_diagnostic_governance;
ALTER TABLE request_diagnostic_governance_r71_new
    RENAME TO request_diagnostic_governance;
CREATE TRIGGER validate_request_diagnostic_governance_kind
BEFORE INSERT ON request_diagnostic_governance
WHEN NOT EXISTS (
    SELECT 1 FROM request_diagnostic_event e
    WHERE e.event_id = NEW.event_id
      AND e.kind = 'GOVERNANCE_' || NEW.decision
)
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_governance kind mismatch');
END;
CREATE TRIGGER reject_request_diagnostic_governance_update
BEFORE UPDATE ON request_diagnostic_governance
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_governance is immutable');
END;

CREATE TABLE api_key_r71_new (
    id BIGINT PRIMARY KEY NOT NULL,
    api_key_hash TEXT NOT NULL,
    key_prefix TEXT NOT NULL,
    key_last4 TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    default_action TEXT NOT NULL DEFAULT 'ALLOW' CHECK (default_action IN ('ALLOW', 'DENY')),
    is_enabled BOOLEAN NOT NULL DEFAULT true,
    expires_at BIGINT,
    rate_limit_rpm INTEGER,
    max_concurrent_requests INTEGER,
    quota_daily_requests BIGINT,
    quota_daily_tokens BIGINT,
    quota_monthly_tokens BIGINT,
    secret_ciphertext BLOB,
    secret_nonce BLOB,
    secret_format_version INTEGER,
    secret_key_fingerprint TEXT,
    deleted_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT chk_api_key_name_not_empty CHECK (name <> ''),
    CONSTRAINT chk_api_key_key_prefix_not_empty CHECK (key_prefix <> ''),
    CONSTRAINT chk_api_key_key_last4_not_empty CHECK (key_last4 <> ''),
    CONSTRAINT chk_api_key_expires_at_order CHECK (
        expires_at IS NULL OR expires_at >= created_at
    ),
    CONSTRAINT chk_api_key_limits_non_negative CHECK (
        (rate_limit_rpm IS NULL OR rate_limit_rpm >= 0) AND
        (max_concurrent_requests IS NULL OR max_concurrent_requests >= 0) AND
        (quota_daily_requests IS NULL OR quota_daily_requests >= 0) AND
        (quota_daily_tokens IS NULL OR quota_daily_tokens >= 0) AND
        (quota_monthly_tokens IS NULL OR quota_monthly_tokens >= 0)
    ),
    CONSTRAINT chk_api_key_secret_all_or_none CHECK (
        (
            secret_ciphertext IS NULL AND
            secret_nonce IS NULL AND
            secret_format_version IS NULL AND
            secret_key_fingerprint IS NULL
        ) OR (
            secret_ciphertext IS NOT NULL AND
            secret_nonce IS NOT NULL AND
            secret_format_version IS NOT NULL AND
            secret_key_fingerprint IS NOT NULL
        )
    ),
    CONSTRAINT chk_api_key_timestamps CHECK (updated_at >= created_at)
);

INSERT INTO api_key_r71_new (
    id, api_key_hash, key_prefix, key_last4, name, description,
    default_action, is_enabled, expires_at, rate_limit_rpm,
    max_concurrent_requests, quota_daily_requests, quota_daily_tokens,
    quota_monthly_tokens, secret_ciphertext, secret_nonce,
    secret_format_version, secret_key_fingerprint, deleted_at,
    created_at, updated_at
)
SELECT
    id, api_key_hash, key_prefix, key_last4, name, description,
    default_action, is_enabled, expires_at, rate_limit_rpm,
    max_concurrent_requests, quota_daily_requests, quota_daily_tokens,
    quota_monthly_tokens, secret_ciphertext, secret_nonce,
    secret_format_version, secret_key_fingerprint, deleted_at,
    created_at, updated_at
FROM api_key;

DROP TABLE api_key;
ALTER TABLE api_key_r71_new RENAME TO api_key;

CREATE UNIQUE INDEX idx_api_key_hash_uq_not_deleted
    ON api_key (api_key_hash)
    WHERE deleted_at IS NULL;
CREATE INDEX idx_api_key_name ON api_key (name);
CREATE INDEX idx_api_key_deleted_at ON api_key (deleted_at);
CREATE INDEX idx_api_key_expires_at ON api_key (expires_at);

CREATE TABLE api_key_rollup_daily_r71_new (
    api_key_id BIGINT NOT NULL,
    day_bucket BIGINT NOT NULL,
    request_count BIGINT NOT NULL DEFAULT 0,
    total_input_tokens BIGINT NOT NULL DEFAULT 0,
    total_output_tokens BIGINT NOT NULL DEFAULT 0,
    total_reasoning_tokens BIGINT NOT NULL DEFAULT 0,
    total_tokens BIGINT NOT NULL DEFAULT 0,
    last_request_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (api_key_id, day_bucket),
    CONSTRAINT fk_api_key_rollup_daily_api_key_id
        FOREIGN KEY (api_key_id) REFERENCES api_key (id)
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

INSERT INTO api_key_rollup_daily_r71_new (
    api_key_id, day_bucket, request_count, total_input_tokens,
    total_output_tokens, total_reasoning_tokens, total_tokens,
    last_request_at, created_at, updated_at
)
SELECT
    api_key_id,
    day_bucket,
    SUM(request_count),
    SUM(total_input_tokens),
    SUM(total_output_tokens),
    SUM(total_reasoning_tokens),
    SUM(total_tokens),
    MAX(last_request_at),
    MIN(created_at),
    MAX(updated_at)
FROM api_key_rollup_daily
GROUP BY api_key_id, day_bucket;

DROP TABLE api_key_rollup_daily;
ALTER TABLE api_key_rollup_daily_r71_new RENAME TO api_key_rollup_daily;
CREATE INDEX idx_api_key_rollup_daily_bucket
    ON api_key_rollup_daily (day_bucket, api_key_id);

CREATE TABLE api_key_rollup_monthly_r71_new (
    api_key_id BIGINT NOT NULL,
    month_bucket BIGINT NOT NULL,
    request_count BIGINT NOT NULL DEFAULT 0,
    total_input_tokens BIGINT NOT NULL DEFAULT 0,
    total_output_tokens BIGINT NOT NULL DEFAULT 0,
    total_reasoning_tokens BIGINT NOT NULL DEFAULT 0,
    total_tokens BIGINT NOT NULL DEFAULT 0,
    last_request_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (api_key_id, month_bucket),
    CONSTRAINT fk_api_key_rollup_monthly_api_key_id
        FOREIGN KEY (api_key_id) REFERENCES api_key (id)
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

INSERT INTO api_key_rollup_monthly_r71_new (
    api_key_id, month_bucket, request_count, total_input_tokens,
    total_output_tokens, total_reasoning_tokens, total_tokens,
    last_request_at, created_at, updated_at
)
SELECT
    api_key_id,
    month_bucket,
    SUM(request_count),
    SUM(total_input_tokens),
    SUM(total_output_tokens),
    SUM(total_reasoning_tokens),
    SUM(total_tokens),
    MAX(last_request_at),
    MIN(created_at),
    MAX(updated_at)
FROM api_key_rollup_monthly
GROUP BY api_key_id, month_bucket;

DROP TABLE api_key_rollup_monthly;
ALTER TABLE api_key_rollup_monthly_r71_new RENAME TO api_key_rollup_monthly;
CREATE INDEX idx_api_key_rollup_monthly_bucket
    ON api_key_rollup_monthly (month_bucket, api_key_id);

CREATE TABLE model_r71_new (
    id BIGINT PRIMARY KEY NOT NULL,
    provider_id BIGINT NOT NULL,
    model_name TEXT NOT NULL,
    real_model_name TEXT,
    model_kind TEXT NOT NULL,
    source_selection_mode TEXT NOT NULL,
    is_enabled BOOLEAN NOT NULL DEFAULT 1,
    deleted_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT fk_model_provider_id
        FOREIGN KEY (provider_id) REFERENCES provider (id)
            ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT chk_model_name_not_empty CHECK (model_name <> ''),
    CONSTRAINT chk_model_real_model_name_not_empty CHECK (
        real_model_name IS NULL OR real_model_name <> ''
    ),
    CONSTRAINT chk_model_kind CHECK (model_kind IN ('CHAT', 'EMBEDDING', 'RERANK')),
    CONSTRAINT chk_model_source_selection_mode CHECK (
        source_selection_mode IN ('INHERIT_ALL', 'EXPLICIT')
    ),
    CONSTRAINT chk_model_timestamps CHECK (updated_at >= created_at)
);

INSERT INTO model_r71_new (
    id, provider_id, model_name, real_model_name, model_kind,
    source_selection_mode, is_enabled, deleted_at, created_at, updated_at
)
SELECT
    id, provider_id, model_name, real_model_name, model_kind,
    source_selection_mode, is_enabled, deleted_at, created_at, updated_at
FROM model;

DROP TABLE model;
ALTER TABLE model_r71_new RENAME TO model;

CREATE UNIQUE INDEX idx_model_pid_name_uq_active
    ON model (provider_id, model_name)
    WHERE deleted_at IS NULL AND is_enabled = 1;
CREATE INDEX idx_model_provider_id ON model (provider_id);

CREATE TABLE request_record_r71_new (
    record_id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL,
    request_id TEXT NOT NULL UNIQUE
        CONSTRAINT chk_request_record_request_id CHECK (
            length(request_id) = 36
            AND request_id = lower(request_id)
            AND substr(request_id, 9, 1) = '-'
            AND substr(request_id, 14, 1) = '-'
            AND substr(request_id, 19, 1) = '-'
            AND substr(request_id, 24, 1) = '-'
            AND length(replace(request_id, '-', '')) = 32
            AND replace(request_id, '-', '') NOT GLOB '*[^0-9a-f]*'
        ),
    client_request_id TEXT
        CONSTRAINT chk_request_record_client_request_id CHECK (
            client_request_id IS NULL
            OR (
                length(client_request_id) BETWEEN 1 AND 64
                AND client_request_id NOT GLOB '*[^A-Za-z0-9._:-]*'
            )
        ),
    api_key_id BIGINT NOT NULL,
    api_key_name TEXT NOT NULL,
    api_key_prefix TEXT NOT NULL,
    api_key_last4 TEXT NOT NULL,
    client_ip TEXT,

    operation TEXT NOT NULL,
    downstream_protocol TEXT NOT NULL,
    stream_mode TEXT NOT NULL,
    downstream_method TEXT NOT NULL,
    downstream_request_url TEXT,
    downstream_request_url_truncated BOOLEAN,
    downstream_request_url_original_bytes BIGINT,
    requested_model_name TEXT,
    base_requested_model_name TEXT,
    resolved_patch_suffix TEXT,

    provider_id BIGINT,
    provider_key TEXT,
    provider_name TEXT,
    model_id BIGINT,
    model_name TEXT,
    real_model_name TEXT,
    model_kind TEXT,
    source_id BIGINT,
    source_profile_type TEXT,
    source_base_url TEXT,
    source_base_url_truncated BOOLEAN,
    source_base_url_original_bytes BIGINT,
    upstream_protocol TEXT,
    source_selection_reason TEXT,
    provider_key_id BIGINT,
    provider_key_prefix TEXT,
    provider_key_last4 TEXT,

    upstream_method TEXT,
    upstream_request_url TEXT,
    upstream_request_url_truncated BOOLEAN,
    upstream_request_url_original_bytes BIGINT,
    upstream_http_status INTEGER,

    status TEXT NOT NULL,
    terminal_stage TEXT NOT NULL,
    visibility TEXT NOT NULL,
    error_code TEXT,
    error_http_status INTEGER,
    timeout_phase TEXT,
    retry_after_seconds BIGINT,
    error_summary TEXT,
    error_summary_truncated BOOLEAN,
    error_summary_original_bytes BIGINT,

    received_at BIGINT NOT NULL,
    completed_at BIGINT NOT NULL,
    persisted_at BIGINT NOT NULL DEFAULT (
        CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER)
    ),
    total_duration_ms BIGINT NOT NULL,
    upstream_request_sent_after_ms BIGINT,
    upstream_response_headers_after_ms BIGINT,
    upstream_first_body_chunk_after_ms BIGINT,
    first_response_body_after_ms BIGINT,
    first_token_after_ms BIGINT,
    max_upstream_response_idle_ms BIGINT,

    total_input_tokens BIGINT,
    total_output_tokens BIGINT,
    input_text_tokens BIGINT,
    output_text_tokens BIGINT,
    input_image_tokens BIGINT,
    output_image_tokens BIGINT,
    cache_read_tokens BIGINT,
    cache_write_tokens BIGINT,
    reasoning_tokens BIGINT,
    total_tokens BIGINT,

    actual_response_mode TEXT NOT NULL DEFAULT 'NOT_FORMED'
        CONSTRAINT chk_request_record_actual_response CHECK (
            (actual_response_mode = 'NOT_FORMED' AND downstream_http_status IS NULL)
            OR (
                actual_response_mode IN ('NON_STREAMING', 'STREAMING')
                AND downstream_http_status IS NOT NULL
                AND downstream_http_status BETWEEN 100 AND 599
            )
        ),
    downstream_http_status INTEGER
        CONSTRAINT chk_request_record_downstream_http_status CHECK (
            downstream_http_status IS NULL
            OR downstream_http_status BETWEEN 100 AND 599
        ),

    CONSTRAINT chk_request_record_required_identity CHECK (
        api_key_id > 0
        AND api_key_name <> ''
        AND api_key_prefix <> ''
        AND api_key_last4 <> ''
        AND downstream_method <> ''
    ),
    CONSTRAINT chk_request_record_operation CHECK (
        operation IN ('GENERATION', 'EMBEDDING', 'RERANK', 'COUNT_TOKENS', 'MODELS_LIST')
    ),
    CONSTRAINT chk_request_record_downstream_protocol CHECK (
        downstream_protocol IN ('OPENAI', 'RESPONSES', 'ANTHROPIC', 'GEMINI')
    ),
    CONSTRAINT chk_request_record_stream_mode CHECK (
        stream_mode IN ('STREAMING', 'NON_STREAMING', 'UNKNOWN')
        AND (operation = 'GENERATION' OR stream_mode = 'NON_STREAMING')
        AND (
            stream_mode <> 'UNKNOWN'
            OR (operation = 'GENERATION' AND status <> 'SUCCESS' AND terminal_stage = 'parse')
        )
    ),
    CONSTRAINT chk_request_record_status CHECK (
        status IN ('SUCCESS', 'ERROR', 'CANCELLED')
    ),
    CONSTRAINT chk_request_record_terminal_stage CHECK (
        terminal_stage IN (
            'receive', 'authentication', 'parse', 'capability', 'patch', 'transform',
            'materialize', 'governance', 'connect', 'upstream_response', 'downstream_send'
        )
    ),
    CONSTRAINT chk_request_record_visibility CHECK (
        visibility IN ('not_visible', 'headers_committed', 'body_started', 'unknown')
    ),
    CONSTRAINT chk_request_record_timeout_phase CHECK (
        timeout_phase IS NULL
        OR timeout_phase IN ('connect', 'request_send', 'first_byte', 'response_idle', 'total')
    ),
    CONSTRAINT chk_request_record_outcome CHECK (
        (
            status = 'SUCCESS'
            AND terminal_stage = 'downstream_send'
            AND error_code IS NULL
            AND error_http_status IS NULL
            AND timeout_phase IS NULL
            AND retry_after_seconds IS NULL
            AND error_summary IS NULL
            AND error_summary_truncated IS NULL
            AND error_summary_original_bytes IS NULL
            AND (
                (actual_response_mode = 'NON_STREAMING' AND visibility = 'headers_committed')
                OR (
                    actual_response_mode = 'STREAMING'
                    AND visibility IN ('headers_committed', 'body_started')
                )
            )
        )
        OR (
            status = 'ERROR'
            AND error_code IS NOT NULL
            AND error_code <> ''
            AND error_code <> 'client_cancelled_error'
            AND error_http_status BETWEEN 400 AND 599
            AND error_summary IS NOT NULL
            AND error_summary <> ''
            AND error_summary_truncated IS NOT NULL
            AND error_summary_original_bytes IS NOT NULL
        )
        OR (
            status = 'CANCELLED'
            AND error_code = 'client_cancelled_error'
            AND error_http_status BETWEEN 400 AND 599
            AND error_summary IS NOT NULL
            AND error_summary <> ''
            AND error_summary_truncated IS NOT NULL
            AND error_summary_original_bytes IS NOT NULL
        )
    ),
    CONSTRAINT chk_request_record_retry_after CHECK (
        retry_after_seconds IS NULL OR retry_after_seconds > 0
    ),
    CONSTRAINT chk_request_record_provider_model_snapshot CHECK (
        (
            provider_id IS NULL AND provider_key IS NULL AND provider_name IS NULL
            AND model_id IS NULL AND model_name IS NULL AND real_model_name IS NULL
            AND model_kind IS NULL
        )
        OR (
            provider_id IS NOT NULL AND provider_id > 0
            AND provider_key IS NOT NULL AND provider_key <> ''
            AND provider_name IS NOT NULL AND provider_name <> ''
            AND model_id IS NOT NULL AND model_id > 0
            AND model_name IS NOT NULL AND model_name <> ''
            AND real_model_name IS NOT NULL AND real_model_name <> ''
            AND model_kind IS NOT NULL AND model_kind IN ('CHAT', 'EMBEDDING', 'RERANK')
        )
    ),
    CONSTRAINT chk_request_record_source_snapshot CHECK (
        (
            source_id IS NULL AND source_profile_type IS NULL
            AND source_base_url IS NULL AND source_base_url_truncated IS NULL
            AND source_base_url_original_bytes IS NULL AND upstream_protocol IS NULL
            AND source_selection_reason IS NULL
        )
        OR (
            provider_id IS NOT NULL
            AND source_id IS NOT NULL AND source_id > 0
            AND source_profile_type IS NOT NULL AND source_profile_type IN (
                'OPENAI', 'OPENAI_COMPATIBLE', 'GEMINI', 'VERTEX',
                'ANTHROPIC', 'RESPONSES', 'GEMINI_OPENAI'
            )
            AND upstream_protocol IS NOT NULL
            AND upstream_protocol IN ('OPENAI', 'RESPONSES', 'ANTHROPIC', 'GEMINI')
            AND source_selection_reason IS NOT NULL
            AND source_selection_reason IN (
                'protocol_match', 'provider_default_transform', 'model_default_transform'
            )
        )
    ),
    CONSTRAINT chk_request_record_provider_key_snapshot CHECK (
        (
            provider_key_id IS NULL
            AND provider_key_prefix IS NULL
            AND provider_key_last4 IS NULL
        )
        OR (
            source_id IS NOT NULL
            AND provider_key_id IS NOT NULL AND provider_key_id > 0
            AND provider_key_prefix IS NOT NULL AND provider_key_prefix <> ''
            AND provider_key_last4 IS NOT NULL AND provider_key_last4 <> ''
        )
    ),
    CONSTRAINT chk_request_record_upstream_snapshot CHECK (
        (
            upstream_method IS NULL
            AND upstream_request_url IS NULL
            AND upstream_request_url_truncated IS NULL
            AND upstream_request_url_original_bytes IS NULL
            AND upstream_http_status IS NULL
        )
        OR (
            source_id IS NOT NULL
            AND (
                upstream_method IS NOT NULL
                OR upstream_request_url IS NOT NULL
                OR upstream_http_status IS NOT NULL
            )
            AND (upstream_method IS NULL OR upstream_method <> '')
            AND (
                (
                    upstream_request_url IS NULL
                    AND upstream_request_url_truncated IS NULL
                    AND upstream_request_url_original_bytes IS NULL
                )
                OR (
                    upstream_request_url IS NOT NULL
                    AND upstream_request_url_truncated IS NOT NULL
                    AND upstream_request_url_original_bytes IS NOT NULL
                )
            )
            AND (upstream_http_status IS NULL OR upstream_http_status BETWEEN 100 AND 599)
        )
    ),
    CONSTRAINT chk_request_record_downstream_url_metadata CHECK (
        (
            downstream_request_url IS NULL
            AND downstream_request_url_truncated IS NULL
            AND downstream_request_url_original_bytes IS NULL
        )
        OR (
            downstream_request_url IS NOT NULL
            AND downstream_request_url_truncated IS NOT NULL
            AND downstream_request_url_original_bytes IS NOT NULL
            AND length(CAST(downstream_request_url AS BLOB)) <= 4096
            AND (
                (downstream_request_url_truncated = 0 AND downstream_request_url_original_bytes = length(CAST(downstream_request_url AS BLOB)))
                OR (downstream_request_url_truncated = 1 AND downstream_request_url_original_bytes > length(CAST(downstream_request_url AS BLOB)))
            )
        )
    ),
    CONSTRAINT chk_request_record_source_url_metadata CHECK (
        (
            source_base_url IS NULL
            AND source_base_url_truncated IS NULL
            AND source_base_url_original_bytes IS NULL
        )
        OR (
            source_id IS NOT NULL
            AND source_base_url IS NOT NULL
            AND source_base_url_truncated IS NOT NULL
            AND source_base_url_original_bytes IS NOT NULL
            AND length(CAST(source_base_url AS BLOB)) <= 4096
            AND (
                (source_base_url_truncated = 0 AND source_base_url_original_bytes = length(CAST(source_base_url AS BLOB)))
                OR (source_base_url_truncated = 1 AND source_base_url_original_bytes > length(CAST(source_base_url AS BLOB)))
            )
        )
    ),
    CONSTRAINT chk_request_record_upstream_url_metadata CHECK (
        (
            upstream_request_url IS NULL
            AND upstream_request_url_truncated IS NULL
            AND upstream_request_url_original_bytes IS NULL
        )
        OR (
            upstream_request_url IS NOT NULL
            AND upstream_request_url_truncated IS NOT NULL
            AND upstream_request_url_original_bytes IS NOT NULL
            AND length(CAST(upstream_request_url AS BLOB)) <= 4096
            AND (
                (upstream_request_url_truncated = 0 AND upstream_request_url_original_bytes = length(CAST(upstream_request_url AS BLOB)))
                OR (upstream_request_url_truncated = 1 AND upstream_request_url_original_bytes > length(CAST(upstream_request_url AS BLOB)))
            )
        )
    ),
    CONSTRAINT chk_request_record_error_summary_metadata CHECK (
        error_summary IS NULL
        OR (
            length(CAST(error_summary AS BLOB)) <= 2048
            AND (
                (error_summary_truncated = 0 AND error_summary_original_bytes = length(CAST(error_summary AS BLOB)))
                OR (error_summary_truncated = 1 AND error_summary_original_bytes > length(CAST(error_summary AS BLOB)))
            )
        )
    ),
    CONSTRAINT chk_request_record_timing CHECK (
        received_at >= 0
        AND completed_at >= received_at
        AND total_duration_ms >= 0
        AND completed_at - received_at = total_duration_ms
        AND (upstream_request_sent_after_ms IS NULL OR upstream_request_sent_after_ms BETWEEN 0 AND total_duration_ms)
        AND (upstream_response_headers_after_ms IS NULL OR upstream_response_headers_after_ms BETWEEN 0 AND total_duration_ms)
        AND (upstream_first_body_chunk_after_ms IS NULL OR upstream_first_body_chunk_after_ms BETWEEN 0 AND total_duration_ms)
        AND (first_response_body_after_ms IS NULL OR first_response_body_after_ms BETWEEN 0 AND total_duration_ms)
        AND (first_token_after_ms IS NULL OR first_token_after_ms BETWEEN 0 AND total_duration_ms)
        AND (max_upstream_response_idle_ms IS NULL OR max_upstream_response_idle_ms BETWEEN 0 AND total_duration_ms)
        AND (upstream_request_sent_after_ms IS NULL OR upstream_response_headers_after_ms IS NULL OR upstream_request_sent_after_ms <= upstream_response_headers_after_ms)
        AND (upstream_response_headers_after_ms IS NULL OR upstream_first_body_chunk_after_ms IS NULL OR upstream_response_headers_after_ms <= upstream_first_body_chunk_after_ms)
        AND (upstream_request_sent_after_ms IS NULL OR first_response_body_after_ms IS NULL OR upstream_request_sent_after_ms <= first_response_body_after_ms)
        AND (first_response_body_after_ms IS NULL OR first_token_after_ms IS NULL OR first_response_body_after_ms <= first_token_after_ms)
        AND (upstream_request_sent_after_ms IS NULL OR upstream_method IS NOT NULL)
    ),
    CONSTRAINT chk_request_record_usage_summary CHECK (
        (
            total_input_tokens IS NULL AND total_output_tokens IS NULL
            AND input_text_tokens IS NULL AND output_text_tokens IS NULL
            AND input_image_tokens IS NULL AND output_image_tokens IS NULL
            AND cache_read_tokens IS NULL AND cache_write_tokens IS NULL
            AND reasoning_tokens IS NULL AND total_tokens IS NULL
        )
        OR (
            status = 'SUCCESS'
            AND total_input_tokens IS NOT NULL AND total_input_tokens >= 0
            AND total_output_tokens IS NOT NULL AND total_output_tokens >= 0
            AND input_text_tokens IS NOT NULL AND input_text_tokens >= 0
            AND output_text_tokens IS NOT NULL AND output_text_tokens >= 0
            AND input_image_tokens IS NOT NULL AND input_image_tokens >= 0
            AND output_image_tokens IS NOT NULL AND output_image_tokens >= 0
            AND cache_read_tokens IS NOT NULL AND cache_read_tokens >= 0
            AND cache_write_tokens IS NOT NULL AND cache_write_tokens >= 0
            AND reasoning_tokens IS NOT NULL AND reasoning_tokens >= 0
            AND total_tokens IS NOT NULL AND total_tokens >= 0
        )
    ),
    CONSTRAINT chk_request_record_models_list CHECK (
        operation <> 'MODELS_LIST'
        OR (
            stream_mode = 'NON_STREAMING'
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
    ),
    CONSTRAINT chk_request_record_success_target CHECK (
        status <> 'SUCCESS'
        OR operation = 'MODELS_LIST'
        OR (
            provider_id IS NOT NULL
            AND model_id IS NOT NULL
            AND source_id IS NOT NULL
            AND upstream_method IS NOT NULL
        )
    )
);

INSERT INTO request_record_r71_new (
    record_id, request_id, client_request_id, api_key_id, api_key_name,
    api_key_prefix, api_key_last4, client_ip, operation, downstream_protocol,
    stream_mode, downstream_method, downstream_request_url,
    downstream_request_url_truncated, downstream_request_url_original_bytes,
    requested_model_name, base_requested_model_name, resolved_patch_suffix,
    provider_id, provider_key, provider_name, model_id, model_name,
    real_model_name, model_kind, source_id, source_profile_type,
    source_base_url, source_base_url_truncated, source_base_url_original_bytes,
    upstream_protocol, source_selection_reason, provider_key_id,
    provider_key_prefix, provider_key_last4, upstream_method,
    upstream_request_url, upstream_request_url_truncated,
    upstream_request_url_original_bytes, upstream_http_status, status,
    terminal_stage, visibility, error_code, error_http_status, timeout_phase,
    retry_after_seconds, error_summary, error_summary_truncated,
    error_summary_original_bytes, received_at, completed_at, persisted_at,
    total_duration_ms, upstream_request_sent_after_ms,
    upstream_response_headers_after_ms, upstream_first_body_chunk_after_ms,
    first_response_body_after_ms, first_token_after_ms,
    max_upstream_response_idle_ms, total_input_tokens, total_output_tokens,
    input_text_tokens, output_text_tokens, input_image_tokens,
    output_image_tokens, cache_read_tokens, cache_write_tokens,
    reasoning_tokens, total_tokens, actual_response_mode,
    downstream_http_status
)
SELECT
    record_id, request_id, client_request_id, api_key_id, api_key_name,
    api_key_prefix, api_key_last4, client_ip, operation, downstream_protocol,
    stream_mode, downstream_method, downstream_request_url,
    downstream_request_url_truncated, downstream_request_url_original_bytes,
    requested_model_name, base_requested_model_name, resolved_patch_suffix,
    provider_id, provider_key, provider_name, model_id, model_name,
    real_model_name, model_kind, source_id, source_profile_type,
    source_base_url, source_base_url_truncated, source_base_url_original_bytes,
    upstream_protocol, source_selection_reason, provider_key_id,
    provider_key_prefix, provider_key_last4, upstream_method,
    upstream_request_url, upstream_request_url_truncated,
    upstream_request_url_original_bytes, upstream_http_status, status,
    terminal_stage, visibility, error_code, error_http_status, timeout_phase,
    retry_after_seconds, error_summary, error_summary_truncated,
    error_summary_original_bytes, received_at, completed_at, persisted_at,
    total_duration_ms, upstream_request_sent_after_ms,
    upstream_response_headers_after_ms, upstream_first_body_chunk_after_ms,
    first_response_body_after_ms, first_token_after_ms,
    max_upstream_response_idle_ms, total_input_tokens, total_output_tokens,
    input_text_tokens, output_text_tokens, input_image_tokens,
    output_image_tokens, cache_read_tokens, cache_write_tokens,
    reasoning_tokens, total_tokens, actual_response_mode,
    downstream_http_status
FROM request_record;

DROP TABLE request_record;
ALTER TABLE request_record_r71_new RENAME TO request_record;

-- Preserve surviving historical V7 receipts byte-for-byte while allowing all
-- new cost-free Evidence writes to commit V8 receipts.
CREATE TABLE request_evidence_envelope_receipt_r71_new (
    request_id TEXT PRIMARY KEY NOT NULL
        CONSTRAINT chk_request_evidence_receipt_request_id CHECK (
            length(request_id) = 36
            AND request_id = lower(request_id)
            AND substr(request_id, 9, 1) = '-'
            AND substr(request_id, 14, 1) = '-'
            AND substr(request_id, 19, 1) = '-'
            AND substr(request_id, 24, 1) = '-'
            AND length(replace(request_id, '-', '')) = 32
            AND replace(request_id, '-', '') NOT GLOB '*[^0-9a-f]*'
        ),
    request_record_id BIGINT NOT NULL UNIQUE
        CONSTRAINT chk_request_evidence_receipt_record_id CHECK (request_record_id > 0),
    schema_version INTEGER NOT NULL
        CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (
            schema_version IN (7, 8)
        ),
    content_sha256 TEXT NOT NULL
        CONSTRAINT chk_request_evidence_receipt_sha256 CHECK (
            length(content_sha256) = 64
            AND content_sha256 = lower(content_sha256)
            AND content_sha256 NOT GLOB '*[^0-9a-f]*'
        ),
    diagnostic_event_count INTEGER NOT NULL
        CONSTRAINT chk_request_evidence_receipt_event_count CHECK (
            diagnostic_event_count BETWEEN 0 AND 128
        ),
    artifact_count INTEGER NOT NULL
        CONSTRAINT chk_request_evidence_receipt_artifact_count CHECK (
            artifact_count BETWEEN 0 AND 4
        ),
    persisted_at BIGINT NOT NULL
        CONSTRAINT chk_request_evidence_receipt_persisted_at CHECK (persisted_at >= 0),
    CONSTRAINT fk_request_evidence_receipt_record_identity
        FOREIGN KEY (request_id, request_record_id)
        REFERENCES request_record (request_id, record_id)
        ON DELETE CASCADE ON UPDATE RESTRICT
);

INSERT INTO request_evidence_envelope_receipt_r71_new (
    request_id, request_record_id, schema_version, content_sha256,
    diagnostic_event_count, artifact_count, persisted_at
)
SELECT
    request_id, request_record_id, schema_version, content_sha256,
    diagnostic_event_count, artifact_count, persisted_at
FROM request_evidence_envelope_receipt;

DROP TABLE request_evidence_envelope_receipt;
ALTER TABLE request_evidence_envelope_receipt_r71_new
    RENAME TO request_evidence_envelope_receipt;

CREATE TRIGGER request_record_reject_update
BEFORE UPDATE ON request_record
BEGIN
    SELECT RAISE(ABORT, 'request_record is immutable');
END;

CREATE INDEX idx_request_record_received_keyset
    ON request_record (received_at DESC, record_id DESC);
CREATE INDEX idx_request_record_client_request_time
    ON request_record (client_request_id, received_at DESC, record_id DESC)
    WHERE client_request_id IS NOT NULL;
CREATE INDEX idx_request_record_api_key_time
    ON request_record (api_key_id, received_at DESC, record_id DESC);
CREATE INDEX idx_request_record_provider_time
    ON request_record (provider_id, received_at DESC, record_id DESC);
CREATE INDEX idx_request_record_model_time
    ON request_record (model_id, received_at DESC, record_id DESC);
CREATE INDEX idx_request_record_source_time
    ON request_record (source_id, received_at DESC, record_id DESC);
CREATE INDEX idx_request_record_provider_key_time
    ON request_record (provider_key_id, received_at DESC, record_id DESC);
CREATE INDEX idx_request_record_status_time
    ON request_record (status, received_at DESC, record_id DESC);
CREATE INDEX idx_request_record_operation_time
    ON request_record (operation, received_at DESC, record_id DESC);
CREATE INDEX idx_request_record_terminal_stage_time
    ON request_record (terminal_stage, received_at DESC, record_id DESC);
CREATE INDEX idx_request_record_error_code_time
    ON request_record (error_code, received_at DESC, record_id DESC)
    WHERE error_code IS NOT NULL;
CREATE UNIQUE INDEX uq_request_record_request_id_record_id
    ON request_record (request_id, record_id);

DROP TABLE metric_cost_rollup_minute;
DROP TABLE cost_components;
DROP TABLE cost_catalog_versions;
DROP TABLE cost_catalogs;

PRAGMA foreign_key_check;
COMMIT;
PRAGMA foreign_keys = ON;
