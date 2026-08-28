-- R7.2 is a deliberate destructive cutover. Only Diesel migration history is
-- retained; every application business row is removed before the trusted
-- UsageFact schema is installed.
PRAGMA foreign_keys = OFF;
BEGIN IMMEDIATE;

DELETE FROM request_diagnostic_source;
DELETE FROM request_diagnostic_acl;
DELETE FROM request_diagnostic_governance;
DELETE FROM request_diagnostic_provider_key;
DELETE FROM request_diagnostic_patch_evaluation;
DELETE FROM request_diagnostic_patch_layer;
DELETE FROM request_diagnostic_patch_rule;
DELETE FROM request_diagnostic_patch_conflict;
DELETE FROM request_diagnostic_transform_segment;
DELETE FROM request_diagnostic_transform_issue;
DELETE FROM request_diagnostic_truncation;
DELETE FROM request_artifact;
DELETE FROM request_evidence_envelope_receipt;
DELETE FROM request_diagnostic_event;
DELETE FROM metric_ingested_request_record;
DELETE FROM metric_request_rollup_minute;
DELETE FROM metric_http_status_rollup_minute;
DELETE FROM request_record;
DELETE FROM api_key_rollup_daily;
DELETE FROM api_key_rollup_monthly;
DELETE FROM api_key_acl_rule;
DELETE FROM request_patch_rule;
DELETE FROM request_patch_variant;
DELETE FROM model_source_binding;
DELETE FROM provider_api_key;
DELETE FROM model;
DELETE FROM upstream_source;
DELETE FROM provider;
DELETE FROM api_key;
DELETE FROM manager_auth_instance;
DELETE FROM manager_totp_recovery_code;
DELETE FROM manager_credential;

DELETE FROM sqlite_sequence
WHERE name IN ('request_record', 'request_diagnostic_event');

DROP TABLE request_evidence_envelope_receipt;
DROP TABLE metric_request_rollup_minute;
DROP TABLE api_key_rollup_daily;
DROP TABLE api_key_rollup_monthly;
DROP TRIGGER request_record_reject_update;

CREATE TABLE request_record_r72_new (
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
    upstream_outcome TEXT NOT NULL,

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
    CONSTRAINT chk_request_record_upstream_outcome CHECK (
        upstream_outcome IN ('NOT_DISPATCHED', 'SUCCEEDED', 'FAILED', 'INDETERMINATE')
        AND (
            (upstream_outcome = 'NOT_DISPATCHED' AND upstream_request_sent_after_ms IS NULL)
            OR (upstream_outcome <> 'NOT_DISPATCHED' AND upstream_request_sent_after_ms IS NOT NULL)
        )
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
            AND upstream_outcome = 'NOT_DISPATCHED'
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

DROP TABLE request_record;
ALTER TABLE request_record_r72_new RENAME TO request_record;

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

-- Compact quantity/source pairs: NULL/NULL is not applicable, NULL/0 is
-- applicable but unavailable, and a non-negative quantity with source 1 or 2
-- is provider-reported or exactly derived.
CREATE TABLE usage_fact (
    request_record_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    schema_version SMALLINT NOT NULL CHECK (schema_version = 1),
    billability SMALLINT NOT NULL CHECK (billability IN (0, 1)),
    completeness SMALLINT NOT NULL CHECK (completeness IN (0, 1)),
    finality SMALLINT NOT NULL CHECK (finality IN (0, 1)),

    token_uncached_input_quantity BIGINT,
    token_uncached_input_source SMALLINT,
    token_cache_write_quantity BIGINT,
    token_cache_write_source SMALLINT,
    token_cache_read_quantity BIGINT,
    token_cache_read_source SMALLINT,
    token_output_quantity BIGINT,
    token_output_source SMALLINT,
    request_count_quantity BIGINT NOT NULL,
    request_count_source SMALLINT NOT NULL,
    image_input_count_quantity BIGINT,
    image_input_count_source SMALLINT,
    image_output_count_quantity BIGINT,
    image_output_count_source SMALLINT,
    reasoning_output_tokens_quantity BIGINT,
    reasoning_output_tokens_source SMALLINT,
    image_input_tokens_quantity BIGINT,
    image_input_tokens_source SMALLINT,
    image_output_tokens_quantity BIGINT,
    image_output_tokens_source SMALLINT,

    CONSTRAINT chk_usage_fact_token_uncached_input CHECK (
        (token_uncached_input_quantity IS NULL AND token_uncached_input_source IS NULL)
        OR (token_uncached_input_quantity IS NULL AND token_uncached_input_source = 0)
        OR (token_uncached_input_quantity IS NOT NULL
            AND token_uncached_input_source IS NOT NULL
            AND token_uncached_input_quantity >= 0
            AND token_uncached_input_source IN (1, 2))
    ),
    CONSTRAINT chk_usage_fact_token_cache_write CHECK (
        (token_cache_write_quantity IS NULL AND token_cache_write_source IS NULL)
        OR (token_cache_write_quantity IS NULL AND token_cache_write_source = 0)
        OR (token_cache_write_quantity IS NOT NULL
            AND token_cache_write_source IS NOT NULL
            AND token_cache_write_quantity >= 0
            AND token_cache_write_source IN (1, 2))
    ),
    CONSTRAINT chk_usage_fact_token_cache_read CHECK (
        (token_cache_read_quantity IS NULL AND token_cache_read_source IS NULL)
        OR (token_cache_read_quantity IS NULL AND token_cache_read_source = 0)
        OR (token_cache_read_quantity IS NOT NULL
            AND token_cache_read_source IS NOT NULL
            AND token_cache_read_quantity >= 0
            AND token_cache_read_source IN (1, 2))
    ),
    CONSTRAINT chk_usage_fact_token_output CHECK (
        (token_output_quantity IS NULL AND token_output_source IS NULL)
        OR (token_output_quantity IS NULL AND token_output_source = 0)
        OR (token_output_quantity IS NOT NULL
            AND token_output_source IS NOT NULL
            AND token_output_quantity >= 0
            AND token_output_source IN (1, 2))
    ),
    CONSTRAINT chk_usage_fact_request_count CHECK (
        request_count_quantity = 1 AND request_count_source = 2
    ),
    CONSTRAINT chk_usage_fact_image_input_count CHECK (
        (image_input_count_quantity IS NULL AND image_input_count_source IS NULL)
        OR (image_input_count_quantity IS NULL AND image_input_count_source = 0)
        OR (image_input_count_quantity IS NOT NULL
            AND image_input_count_source IS NOT NULL
            AND image_input_count_quantity >= 0
            AND image_input_count_source = 2)
    ),
    CONSTRAINT chk_usage_fact_image_output_count CHECK (
        (image_output_count_quantity IS NULL AND image_output_count_source IS NULL)
        OR (image_output_count_quantity IS NULL AND image_output_count_source = 0)
        OR (image_output_count_quantity IS NOT NULL
            AND image_output_count_source IS NOT NULL
            AND image_output_count_quantity >= 0
            AND image_output_count_source = 2)
    ),
    CONSTRAINT chk_usage_fact_reasoning_output_tokens CHECK (
        (reasoning_output_tokens_quantity IS NULL AND reasoning_output_tokens_source IS NULL)
        OR (reasoning_output_tokens_quantity IS NULL AND reasoning_output_tokens_source = 0)
        OR (reasoning_output_tokens_quantity IS NOT NULL
            AND reasoning_output_tokens_source IS NOT NULL
            AND reasoning_output_tokens_quantity >= 0
            AND reasoning_output_tokens_source IN (1, 2))
    ),
    CONSTRAINT chk_usage_fact_image_input_tokens CHECK (
        (image_input_tokens_quantity IS NULL AND image_input_tokens_source IS NULL)
        OR (image_input_tokens_quantity IS NULL AND image_input_tokens_source = 0)
        OR (image_input_tokens_quantity IS NOT NULL
            AND image_input_tokens_source IS NOT NULL
            AND image_input_tokens_quantity >= 0
            AND image_input_tokens_source IN (1, 2))
    ),
    CONSTRAINT chk_usage_fact_image_output_tokens CHECK (
        (image_output_tokens_quantity IS NULL AND image_output_tokens_source IS NULL)
        OR (image_output_tokens_quantity IS NULL AND image_output_tokens_source = 0)
        OR (image_output_tokens_quantity IS NOT NULL
            AND image_output_tokens_source IS NOT NULL
            AND image_output_tokens_quantity >= 0
            AND image_output_tokens_source IN (1, 2))
    ),
    CONSTRAINT chk_usage_fact_completeness CHECK (
        completeness = CASE WHEN
            token_uncached_input_source = 0 OR token_cache_write_source = 0
            OR token_cache_read_source = 0 OR token_output_source = 0
            OR image_input_count_source = 0 OR image_output_count_source = 0
            OR reasoning_output_tokens_source = 0 OR image_input_tokens_source = 0
            OR image_output_tokens_source = 0
        THEN 0 ELSE 1 END
    ),
    CONSTRAINT chk_usage_fact_reasoning_parent CHECK (
        reasoning_output_tokens_quantity IS NULL
        OR (
            token_output_source IS NOT NULL
            AND (
                token_output_source = 0
                OR reasoning_output_tokens_quantity <= token_output_quantity
            )
        )
    ),
    CONSTRAINT chk_usage_fact_image_output_parent CHECK (
        image_output_tokens_quantity IS NULL
        OR (
            token_output_source IS NOT NULL
            AND (
                token_output_source = 0
                OR image_output_tokens_quantity <= token_output_quantity
            )
        )
    ),
    CONSTRAINT chk_usage_fact_image_input_parent CHECK (
        image_input_tokens_quantity IS NULL
        OR (
            COALESCE(token_uncached_input_source, token_cache_write_source,
                     token_cache_read_source) IS NOT NULL
            AND (
                COALESCE(token_uncached_input_source = 0, FALSE)
                OR COALESCE(token_cache_write_source = 0, FALSE)
                OR COALESCE(token_cache_read_source = 0, FALSE)
                OR image_input_tokens_quantity <=
                    COALESCE(token_uncached_input_quantity, 0)
                    + COALESCE(token_cache_write_quantity, 0)
                    + COALESCE(token_cache_read_quantity, 0)
            )
        )
    )
);

CREATE TRIGGER usage_fact_reject_update
BEFORE UPDATE ON usage_fact
BEGIN
    SELECT RAISE(ABORT, 'usage_fact is immutable');
END;

CREATE INDEX idx_usage_fact_known_token_lower_bound
ON usage_fact (
    COALESCE(token_uncached_input_quantity, 0)
    + COALESCE(token_cache_write_quantity, 0)
    + COALESCE(token_cache_read_quantity, 0)
    + COALESCE(token_output_quantity, 0)
);

CREATE TABLE request_evidence_envelope_receipt (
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
        CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (schema_version = 9),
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
    usage_fact_present BOOLEAN NOT NULL,
    persisted_at BIGINT NOT NULL
        CONSTRAINT chk_request_evidence_receipt_persisted_at CHECK (persisted_at >= 0),
    CONSTRAINT fk_request_evidence_receipt_record_identity
        FOREIGN KEY (request_id, request_record_id)
        REFERENCES request_record (request_id, record_id)
        ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE TABLE request_diagnostic_usage (
    event_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_diagnostic_event(event_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    reason TEXT NOT NULL CHECK (reason IN (
        'EXPECTED_FIELD_MISSING', 'MALFORMED_VALUE', 'ARITHMETIC_OVERFLOW',
        'COMPONENT_CONFLICT', 'SNAPSHOT_REGRESSION', 'TERMINAL_USAGE_NOT_OBSERVED'
    )),
    affected_fields BIGINT NOT NULL CHECK (affected_fields BETWEEN 1 AND 1023)
);

CREATE TRIGGER validate_request_diagnostic_usage_kind
BEFORE INSERT ON request_diagnostic_usage
WHEN NOT EXISTS (
    SELECT 1 FROM request_diagnostic_event e
    WHERE e.event_id = NEW.event_id
      AND e.scope = 'USAGE'
      AND e.kind = 'USAGE_OBSERVATION_DEGRADED'
)
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_usage kind mismatch');
END;

CREATE TRIGGER reject_request_diagnostic_usage_update
BEFORE UPDATE ON request_diagnostic_usage
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_usage is immutable');
END;

PRAGMA writable_schema = ON;
UPDATE sqlite_schema
SET sql = replace(
    replace(
        replace(
            replace(
                sql,
                '''PROVIDER_KEY'', ''REQUEST_PATCH'', ''TRANSFORM'', ''EVIDENCE''',
                '''PROVIDER_KEY'', ''REQUEST_PATCH'', ''TRANSFORM'', ''EVIDENCE'', ''USAGE'''
            ),
            '''COLLECTION_TRUNCATED''
        ))',
            '''COLLECTION_TRUNCATED'', ''USAGE_OBSERVATION_DEGRADED''
        ))'
        ),
        'event_schema_version = 2',
        'event_schema_version = 3'
    ),
    'OR (scope = ''EVIDENCE'' AND kind = ''COLLECTION_TRUNCATED'')',
    'OR (scope = ''EVIDENCE'' AND kind = ''COLLECTION_TRUNCATED'')
        OR (scope = ''USAGE'' AND kind = ''USAGE_OBSERVATION_DEGRADED'')'
)
WHERE type = 'table' AND name = 'request_diagnostic_event';
PRAGMA writable_schema = RESET;

CREATE TABLE api_key_rollup_daily (
    api_key_id BIGINT NOT NULL,
    day_bucket BIGINT NOT NULL,
    request_count BIGINT NOT NULL DEFAULT 0,
    known_token_lower_bound BIGINT NOT NULL DEFAULT 0,
    token_usage_gap_count BIGINT NOT NULL DEFAULT 0,
    last_request_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (api_key_id, day_bucket),
    FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT chk_api_key_rollup_daily_non_negative CHECK (
        request_count >= 0 AND known_token_lower_bound >= 0 AND token_usage_gap_count >= 0
    ),
    CONSTRAINT chk_api_key_rollup_daily_gap_count CHECK (
        token_usage_gap_count <= request_count
    ),
    CONSTRAINT chk_api_key_rollup_daily_timestamps CHECK (updated_at >= created_at)
);
CREATE INDEX idx_api_key_rollup_daily_bucket
    ON api_key_rollup_daily (day_bucket, api_key_id);

CREATE TABLE api_key_rollup_monthly (
    api_key_id BIGINT NOT NULL,
    month_bucket BIGINT NOT NULL,
    request_count BIGINT NOT NULL DEFAULT 0,
    known_token_lower_bound BIGINT NOT NULL DEFAULT 0,
    token_usage_gap_count BIGINT NOT NULL DEFAULT 0,
    last_request_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (api_key_id, month_bucket),
    FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT chk_api_key_rollup_monthly_non_negative CHECK (
        request_count >= 0 AND known_token_lower_bound >= 0 AND token_usage_gap_count >= 0
    ),
    CONSTRAINT chk_api_key_rollup_monthly_gap_count CHECK (
        token_usage_gap_count <= request_count
    ),
    CONSTRAINT chk_api_key_rollup_monthly_timestamps CHECK (updated_at >= created_at)
);
CREATE INDEX idx_api_key_rollup_monthly_bucket
    ON api_key_rollup_monthly (month_bucket, api_key_id);

CREATE TABLE metric_request_rollup_minute (
    bucket_start_ms BIGINT NOT NULL,
    scope_type TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    scope_label TEXT,
    request_count BIGINT NOT NULL,
    success_count BIGINT NOT NULL,
    error_count BIGINT NOT NULL,
    cancelled_count BIGINT NOT NULL,
    time_to_first_response_body_sum_ms BIGINT NOT NULL,
    time_to_first_response_body_count BIGINT NOT NULL,
    ttft_sum_ms BIGINT NOT NULL,
    ttft_count BIGINT NOT NULL,
    total_latency_sum_ms BIGINT NOT NULL,
    total_latency_count BIGINT NOT NULL,
    token_uncached_input_sum BIGINT NOT NULL,
    token_uncached_input_known_count BIGINT NOT NULL,
    token_cache_write_sum BIGINT NOT NULL,
    token_cache_write_known_count BIGINT NOT NULL,
    token_cache_read_sum BIGINT NOT NULL,
    token_cache_read_known_count BIGINT NOT NULL,
    token_output_sum BIGINT NOT NULL,
    token_output_known_count BIGINT NOT NULL,
    request_meter_sum BIGINT NOT NULL,
    request_meter_known_count BIGINT NOT NULL,
    image_input_count_sum BIGINT NOT NULL,
    image_input_count_known_count BIGINT NOT NULL,
    image_output_count_sum BIGINT NOT NULL,
    image_output_count_known_count BIGINT NOT NULL,
    reasoning_output_tokens_sum BIGINT NOT NULL,
    reasoning_output_tokens_known_count BIGINT NOT NULL,
    image_input_tokens_sum BIGINT NOT NULL,
    image_input_tokens_known_count BIGINT NOT NULL,
    image_output_tokens_sum BIGINT NOT NULL,
    image_output_tokens_known_count BIGINT NOT NULL,
    usage_fact_count BIGINT NOT NULL,
    usage_complete_count BIGINT NOT NULL,
    usage_partial_count BIGINT NOT NULL,
    usage_non_final_count BIGINT NOT NULL,
    token_usage_gap_count BIGINT NOT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (bucket_start_ms, scope_type, scope_id),
    CONSTRAINT chk_metric_request_rollup_scope CHECK (
        (scope_type = 'global' AND scope_id = 'global' AND scope_label IS NULL)
        OR (scope_type IN (
                'provider', 'source', 'model', 'api_key',
                'provider_api_key', 'provider_model'
            )
            AND scope_id <> ''
            AND (scope_label IS NULL OR scope_label <> ''))
    ),
    CONSTRAINT chk_metric_request_rollup_non_negative CHECK (
        request_count >= 0 AND success_count >= 0 AND error_count >= 0
        AND cancelled_count >= 0
        AND time_to_first_response_body_sum_ms >= 0
        AND time_to_first_response_body_count >= 0
        AND ttft_sum_ms >= 0 AND ttft_count >= 0
        AND total_latency_sum_ms >= 0 AND total_latency_count >= 0
        AND token_uncached_input_sum >= 0 AND token_uncached_input_known_count >= 0
        AND token_cache_write_sum >= 0 AND token_cache_write_known_count >= 0
        AND token_cache_read_sum >= 0 AND token_cache_read_known_count >= 0
        AND token_output_sum >= 0 AND token_output_known_count >= 0
        AND request_meter_sum >= 0 AND request_meter_known_count >= 0
        AND image_input_count_sum >= 0 AND image_input_count_known_count >= 0
        AND image_output_count_sum >= 0 AND image_output_count_known_count >= 0
        AND reasoning_output_tokens_sum >= 0 AND reasoning_output_tokens_known_count >= 0
        AND image_input_tokens_sum >= 0 AND image_input_tokens_known_count >= 0
        AND image_output_tokens_sum >= 0 AND image_output_tokens_known_count >= 0
        AND usage_fact_count >= 0 AND usage_complete_count >= 0
        AND usage_partial_count >= 0 AND usage_non_final_count >= 0
        AND token_usage_gap_count >= 0
    ),
    CONSTRAINT chk_metric_request_rollup_counts CHECK (
        success_count + error_count + cancelled_count = request_count
        AND usage_complete_count + usage_partial_count = usage_fact_count
        AND usage_fact_count <= request_count
        AND usage_non_final_count <= usage_fact_count
        AND token_usage_gap_count <= usage_fact_count
        AND token_uncached_input_known_count <= usage_fact_count
        AND token_cache_write_known_count <= usage_fact_count
        AND token_cache_read_known_count <= usage_fact_count
        AND token_output_known_count <= usage_fact_count
        AND request_meter_known_count <= usage_fact_count
        AND image_input_count_known_count <= usage_fact_count
        AND image_output_count_known_count <= usage_fact_count
        AND reasoning_output_tokens_known_count <= usage_fact_count
        AND image_input_tokens_known_count <= usage_fact_count
        AND image_output_tokens_known_count <= usage_fact_count
    ),
    CONSTRAINT chk_metric_request_rollup_timestamps CHECK (updated_at >= created_at)
);
CREATE INDEX idx_metric_request_rollup_scope_bucket
    ON metric_request_rollup_minute (scope_type, bucket_start_ms, scope_id);

COMMIT;
PRAGMA foreign_keys = ON;
PRAGMA foreign_key_check;
