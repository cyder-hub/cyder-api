-- R4.1 is an intentional destructive pre-1.0 replacement. Request Log rows
-- and derived observations are not migrated into the immutable Record model.
DROP TABLE IF EXISTS metric_ingested_request_log;
DROP TABLE IF EXISTS request_log;

DELETE FROM metric_request_rollup_minute;
DELETE FROM metric_http_status_rollup_minute;
DELETE FROM metric_cost_rollup_minute;

CREATE TABLE request_record (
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

    estimated_cost_nanos BIGINT,
    estimated_cost_currency TEXT,
    cost_catalog_id BIGINT,
    cost_catalog_version_id BIGINT,
    cost_snapshot_json TEXT,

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
                (stream_mode = 'NON_STREAMING' AND visibility = 'headers_committed')
                OR (
                    stream_mode = 'STREAMING'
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
    CONSTRAINT chk_request_record_cost_summary CHECK (
        (
            estimated_cost_nanos IS NULL AND estimated_cost_currency IS NULL
            AND cost_catalog_id IS NULL AND cost_catalog_version_id IS NULL
            AND cost_snapshot_json IS NULL
        )
        OR (
            status = 'SUCCESS'
            AND estimated_cost_nanos IS NOT NULL AND estimated_cost_nanos >= 0
            AND estimated_cost_currency IS NOT NULL AND length(estimated_cost_currency) = 3
            AND cost_catalog_id IS NOT NULL AND cost_catalog_id > 0
            AND cost_catalog_version_id IS NOT NULL AND cost_catalog_version_id > 0
            AND cost_snapshot_json IS NOT NULL AND cost_snapshot_json <> ''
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
            AND estimated_cost_nanos IS NULL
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

CREATE TABLE metric_ingested_request_record (
    request_record_id BIGINT PRIMARY KEY NOT NULL,
    received_at BIGINT NOT NULL,
    completed_at BIGINT NOT NULL,
    ingested_at BIGINT NOT NULL,
    CONSTRAINT fk_metric_ingested_request_record
        FOREIGN KEY (request_record_id) REFERENCES request_record(record_id)
            ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE INDEX idx_metric_ingested_request_record_received_at
    ON metric_ingested_request_record (received_at);
