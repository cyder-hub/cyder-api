PRAGMA foreign_keys = OFF;
BEGIN IMMEDIATE;

CREATE TABLE request_record_url_snapshot (
    request_record_id BIGINT PRIMARY KEY NOT NULL
        CONSTRAINT chk_request_record_url_snapshot_id CHECK (request_record_id > 0)
        REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    downstream_request_url TEXT,
    downstream_request_url_truncated BOOLEAN,
    downstream_request_url_original_bytes BIGINT,
    source_base_url TEXT,
    source_base_url_truncated BOOLEAN,
    source_base_url_original_bytes BIGINT,
    upstream_request_url TEXT,
    upstream_request_url_truncated BOOLEAN,
    upstream_request_url_original_bytes BIGINT,
    CONSTRAINT chk_request_record_url_snapshot_downstream CHECK (
        (
            downstream_request_url IS NULL
            AND downstream_request_url_truncated IS NULL
            AND downstream_request_url_original_bytes IS NULL
        ) OR (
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
    CONSTRAINT chk_request_record_url_snapshot_source CHECK (
        (
            source_base_url IS NULL
            AND source_base_url_truncated IS NULL
            AND source_base_url_original_bytes IS NULL
        ) OR (
            source_base_url IS NOT NULL
            AND source_base_url_truncated IS NOT NULL
            AND source_base_url_original_bytes IS NOT NULL
            AND length(CAST(source_base_url AS BLOB)) <= 4096
            AND (
                (source_base_url_truncated = 0 AND source_base_url_original_bytes = length(CAST(source_base_url AS BLOB)))
                OR (source_base_url_truncated = 1 AND source_base_url_original_bytes > length(CAST(source_base_url AS BLOB)))
            )
        )
    ),
    CONSTRAINT chk_request_record_url_snapshot_upstream CHECK (
        (
            upstream_request_url IS NULL
            AND upstream_request_url_truncated IS NULL
            AND upstream_request_url_original_bytes IS NULL
        ) OR (
            upstream_request_url IS NOT NULL
            AND upstream_request_url_truncated IS NOT NULL
            AND upstream_request_url_original_bytes IS NOT NULL
            AND length(CAST(upstream_request_url AS BLOB)) <= 4096
            AND (
                (upstream_request_url_truncated = 0 AND upstream_request_url_original_bytes = length(CAST(upstream_request_url AS BLOB)))
                OR (upstream_request_url_truncated = 1 AND upstream_request_url_original_bytes > length(CAST(upstream_request_url AS BLOB)))
            )
        )
    )
);

INSERT INTO request_record_url_snapshot (
    request_record_id,
    downstream_request_url, downstream_request_url_truncated,
    downstream_request_url_original_bytes,
    source_base_url, source_base_url_truncated, source_base_url_original_bytes,
    upstream_request_url, upstream_request_url_truncated,
    upstream_request_url_original_bytes
)
SELECT
    record_id,
    downstream_request_url, downstream_request_url_truncated,
    downstream_request_url_original_bytes,
    source_base_url, source_base_url_truncated, source_base_url_original_bytes,
    upstream_request_url, upstream_request_url_truncated,
    upstream_request_url_original_bytes
FROM request_record;

CREATE TABLE request_record_r54_new (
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
    requested_model_name TEXT,
    base_requested_model_name TEXT,
    resolved_patch_suffix TEXT,
    logical_model_id BIGINT,
    logical_model_name_snapshot TEXT,
    logical_model_revision BIGINT,
    provider_id BIGINT,
    provider_key TEXT,
    provider_name TEXT,
    model_id BIGINT,
    model_name TEXT,
    real_model_name TEXT,
    model_kind TEXT,
    source_id BIGINT,
    source_profile_type TEXT,
    upstream_protocol TEXT,
    source_selection_reason TEXT,
    provider_key_id BIGINT,
    provider_key_prefix TEXT,
    provider_key_last4 TEXT,
    upstream_method TEXT,
    upstream_http_status INTEGER,
    upstream_outcome TEXT NOT NULL,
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
    CONSTRAINT chk_request_record_required_identity CHECK (
        api_key_id > 0 AND api_key_name <> '' AND api_key_prefix <> ''
        AND api_key_last4 <> '' AND downstream_method <> ''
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
    CONSTRAINT chk_request_record_status CHECK (status IN ('SUCCESS', 'ERROR', 'CANCELLED')),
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
            status = 'SUCCESS' AND terminal_stage = 'downstream_send'
            AND error_code IS NULL AND error_http_status IS NULL
            AND timeout_phase IS NULL AND retry_after_seconds IS NULL
            AND error_summary IS NULL AND error_summary_truncated IS NULL
            AND error_summary_original_bytes IS NULL
            AND (
                (actual_response_mode = 'NON_STREAMING' AND visibility = 'headers_committed')
                OR (actual_response_mode = 'STREAMING' AND visibility IN ('headers_committed', 'body_started'))
            )
        ) OR (
            status = 'ERROR' AND error_code IS NOT NULL AND error_code <> ''
            AND error_code <> 'client_cancelled_error'
            AND error_http_status BETWEEN 400 AND 599
            AND error_summary IS NOT NULL AND error_summary <> ''
            AND error_summary_truncated IS NOT NULL AND error_summary_original_bytes IS NOT NULL
        ) OR (
            status = 'CANCELLED' AND error_code = 'client_cancelled_error'
            AND error_http_status BETWEEN 400 AND 599
            AND error_summary IS NOT NULL AND error_summary <> ''
            AND error_summary_truncated IS NOT NULL AND error_summary_original_bytes IS NOT NULL
        )
    ),
    CONSTRAINT chk_request_record_retry_after CHECK (
        retry_after_seconds IS NULL OR retry_after_seconds > 0
    ),
    CONSTRAINT chk_request_record_logical_model_snapshot CHECK (
        (
            logical_model_id IS NULL AND logical_model_name_snapshot IS NULL
            AND logical_model_revision IS NULL
        ) OR (
            logical_model_id IS NOT NULL AND logical_model_id > 0
            AND logical_model_name_snapshot IS NOT NULL
            AND length(logical_model_name_snapshot) BETWEEN 1 AND 128
            AND logical_model_name_snapshot NOT GLOB '*[^A-Za-z0-9._-]*'
            AND substr(logical_model_name_snapshot, 1, 1) GLOB '[A-Za-z0-9]'
            AND substr(logical_model_name_snapshot, -1, 1) GLOB '[A-Za-z0-9]'
            AND logical_model_revision IS NOT NULL AND logical_model_revision >= 0
        )
    ),
    CONSTRAINT chk_request_record_provider_model_snapshot CHECK (
        (
            provider_id IS NULL AND provider_key IS NULL AND provider_name IS NULL
            AND model_id IS NULL AND model_name IS NULL AND real_model_name IS NULL
            AND model_kind IS NULL
        ) OR (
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
            AND upstream_protocol IS NULL AND source_selection_reason IS NULL
        ) OR (
            provider_id IS NOT NULL AND source_id IS NOT NULL AND source_id > 0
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
            provider_key_id IS NULL AND provider_key_prefix IS NULL AND provider_key_last4 IS NULL
        ) OR (
            source_id IS NOT NULL AND provider_key_id IS NOT NULL AND provider_key_id > 0
            AND provider_key_prefix IS NOT NULL AND provider_key_prefix <> ''
            AND provider_key_last4 IS NOT NULL AND provider_key_last4 <> ''
        )
    ),
    CONSTRAINT chk_request_record_upstream_snapshot CHECK (
        (upstream_method IS NULL AND upstream_http_status IS NULL)
        OR (
            source_id IS NOT NULL
            AND (upstream_method IS NOT NULL OR upstream_http_status IS NOT NULL)
            AND (upstream_method IS NULL OR upstream_method <> '')
            AND (upstream_http_status IS NULL OR upstream_http_status BETWEEN 100 AND 599)
        )
    ),
    CONSTRAINT chk_request_record_error_summary_metadata CHECK (
        error_summary IS NULL OR (
            length(CAST(error_summary AS BLOB)) <= 2048
            AND (
                (error_summary_truncated = 0 AND error_summary_original_bytes = length(CAST(error_summary AS BLOB)))
                OR (error_summary_truncated = 1 AND error_summary_original_bytes > length(CAST(error_summary AS BLOB)))
            )
        )
    ),
    CONSTRAINT chk_request_record_timing CHECK (
        received_at >= 0 AND completed_at >= received_at AND total_duration_ms >= 0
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
        operation <> 'MODELS_LIST' OR (
            stream_mode = 'NON_STREAMING'
            AND provider_id IS NULL AND model_id IS NULL AND source_id IS NULL
            AND provider_key_id IS NULL AND upstream_method IS NULL
            AND upstream_request_sent_after_ms IS NULL
            AND upstream_response_headers_after_ms IS NULL
            AND upstream_first_body_chunk_after_ms IS NULL
            AND first_response_body_after_ms IS NULL AND first_token_after_ms IS NULL
            AND max_upstream_response_idle_ms IS NULL
            AND upstream_outcome = 'NOT_DISPATCHED'
        )
    ),
    CONSTRAINT chk_request_record_success_target CHECK (
        status <> 'SUCCESS' OR operation = 'MODELS_LIST' OR (
            provider_id IS NOT NULL AND model_id IS NOT NULL
            AND source_id IS NOT NULL AND upstream_method IS NOT NULL
        )
    )
);

INSERT INTO request_record_r54_new (
    record_id, request_id, client_request_id, api_key_id, api_key_name,
    api_key_prefix, api_key_last4, client_ip, operation, downstream_protocol,
    stream_mode, downstream_method, requested_model_name,
    base_requested_model_name, resolved_patch_suffix, logical_model_id,
    logical_model_name_snapshot, logical_model_revision, provider_id,
    provider_key, provider_name, model_id, model_name, real_model_name,
    model_kind, source_id, source_profile_type, upstream_protocol,
    source_selection_reason, provider_key_id, provider_key_prefix,
    provider_key_last4, upstream_method, upstream_http_status,
    upstream_outcome, actual_response_mode, downstream_http_status, status,
    terminal_stage, visibility, error_code, error_http_status, timeout_phase,
    retry_after_seconds, error_summary, error_summary_truncated,
    error_summary_original_bytes, received_at, completed_at, persisted_at,
    total_duration_ms, upstream_request_sent_after_ms,
    upstream_response_headers_after_ms, upstream_first_body_chunk_after_ms,
    first_response_body_after_ms, first_token_after_ms,
    max_upstream_response_idle_ms
)
SELECT
    record_id, request_id, client_request_id, api_key_id, api_key_name,
    api_key_prefix, api_key_last4, client_ip, operation, downstream_protocol,
    stream_mode, downstream_method, requested_model_name,
    base_requested_model_name, resolved_patch_suffix, logical_model_id,
    logical_model_name_snapshot, logical_model_revision, provider_id,
    provider_key, provider_name, model_id, model_name, real_model_name,
    model_kind, source_id, source_profile_type, upstream_protocol,
    source_selection_reason, provider_key_id, provider_key_prefix,
    provider_key_last4, upstream_method, upstream_http_status,
    upstream_outcome, actual_response_mode, downstream_http_status, status,
    terminal_stage, visibility, error_code, error_http_status, timeout_phase,
    retry_after_seconds, error_summary, error_summary_truncated,
    error_summary_original_bytes, received_at, completed_at, persisted_at,
    total_duration_ms, upstream_request_sent_after_ms,
    upstream_response_headers_after_ms, upstream_first_body_chunk_after_ms,
    first_response_body_after_ms, first_token_after_ms,
    max_upstream_response_idle_ms
FROM request_record;

DROP TRIGGER request_record_reject_update;
DROP TABLE request_record;
ALTER TABLE request_record_r54_new RENAME TO request_record;

CREATE TRIGGER request_record_reject_update
BEFORE UPDATE ON request_record
BEGIN
    SELECT RAISE(ABORT, 'request_record is immutable');
END;

CREATE TRIGGER request_record_url_snapshot_reject_update
BEFORE UPDATE ON request_record_url_snapshot
BEGIN
    SELECT RAISE(ABORT, 'request_record_url_snapshot is immutable');
END;

CREATE TRIGGER request_record_url_snapshot_validate_source
BEFORE INSERT ON request_record_url_snapshot
WHEN (NEW.source_base_url IS NOT NULL OR NEW.upstream_request_url IS NOT NULL)
     AND NOT EXISTS (
         SELECT 1 FROM request_record
         WHERE record_id = NEW.request_record_id AND source_id IS NOT NULL
     )
BEGIN
    SELECT RAISE(ABORT, 'source URL requires a source snapshot');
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
CREATE INDEX idx_request_record_logical_model_time
    ON request_record (logical_model_id, received_at DESC, record_id DESC)
    WHERE logical_model_id IS NOT NULL;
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

COMMIT;
PRAGMA foreign_keys = ON;
PRAGMA foreign_key_check;
