PRAGMA foreign_keys = OFF;
BEGIN IMMEDIATE;

-- Cost Analysis is a rebuildable projection. A schema upgrade deliberately
-- clears only projection rows; RequestRecord, UsageFact, CostFact, Evidence,
-- and Artifact facts remain untouched.
DROP TABLE cost_analysis_gap_projection;
DROP TABLE cost_analysis_request_projection;

CREATE TABLE cost_analysis_request_projection (
    request_record_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    projection_epoch BIGINT NOT NULL CHECK (projection_epoch > 0),
    source_fingerprint TEXT NOT NULL CHECK (
        length(source_fingerprint) = 64
        AND source_fingerprint = lower(source_fingerprint)
        AND source_fingerprint NOT GLOB '*[^0-9a-f]*'
    ),
    source_changed_at BIGINT NOT NULL CHECK (source_changed_at >= 0),
    projected_at BIGINT NOT NULL CHECK (projected_at >= 0),
    request_id TEXT NOT NULL CHECK (
        length(request_id) = 36 AND request_id = lower(request_id)
        AND substr(request_id, 9, 1) = '-' AND substr(request_id, 14, 1) = '-'
        AND substr(request_id, 19, 1) = '-' AND substr(request_id, 24, 1) = '-'
        AND length(replace(request_id, '-', '')) = 32
        AND replace(request_id, '-', '') NOT GLOB '*[^0-9a-f]*'
    ),
    api_key_id BIGINT NOT NULL CHECK (api_key_id > 0),
    api_key_name TEXT NOT NULL,
    api_key_prefix TEXT NOT NULL,
    api_key_last4 TEXT NOT NULL,
    provider_id BIGINT,
    provider_name TEXT,
    model_id BIGINT,
    model_name TEXT,
    source_id BIGINT,
    source_label TEXT,
    downstream_protocol TEXT NOT NULL CHECK (
        downstream_protocol IN ('OPENAI', 'RESPONSES', 'ANTHROPIC', 'GEMINI')
    ),
    upstream_protocol TEXT CHECK (
        upstream_protocol IS NULL OR upstream_protocol IN (
            'OPENAI', 'RESPONSES', 'ANTHROPIC', 'GEMINI'
        )
    ),
    model_kind TEXT CHECK (
        model_kind IS NULL OR model_kind IN ('CHAT', 'EMBEDDING', 'RERANK')
    ),
    request_status TEXT NOT NULL CHECK (
        request_status IN ('SUCCESS', 'ERROR', 'CANCELLED')
    ),
    upstream_dispatched BOOLEAN NOT NULL,
    received_at BIGINT NOT NULL CHECK (received_at >= 0),
    completed_at BIGINT NOT NULL,
    cost_event_at BIGINT NOT NULL CHECK (cost_event_at >= 0),
    requested_model_namespace TEXT NOT NULL CHECK (
        requested_model_namespace IN ('DIRECT', 'LOGICAL', 'UNKNOWN')
    ),
    requested_model_variant TEXT NOT NULL CHECK (
        requested_model_variant IN ('BASE', 'SUFFIX', 'UNKNOWN')
    ),
    requested_model_name TEXT,
    base_requested_model_name TEXT,
    resolved_patch_suffix TEXT,
    logical_model_id BIGINT,
    logical_model_name_snapshot TEXT,
    logical_model_revision BIGINT,
    rating_status TEXT,
    context_state TEXT,
    rate_card_id BIGINT,
    rate_card_version_id BIGINT,
    rate_card_version_number BIGINT,
    promotion_id BIGINT,
    version_currency_code TEXT,
    calculated_currency_code TEXT,
    calculated_amount_picos BIGINT,
    known_subtotal_currency_code TEXT,
    known_subtotal_amount_picos BIGINT,
    local_currency_code TEXT,
    reported_profile TEXT NOT NULL,
    reported_state TEXT NOT NULL,
    reported_currency_code TEXT,
    reported_amount_picos BIGINT,
    UNIQUE (request_record_id, projection_epoch),
    CHECK (
        (provider_id IS NULL OR provider_id > 0)
        AND (model_id IS NULL OR model_id > 0)
        AND (source_id IS NULL OR source_id > 0)
    ),
    CHECK (completed_at >= received_at AND cost_event_at >= received_at),
    CHECK (
        (logical_model_id IS NULL AND logical_model_name_snapshot IS NULL
            AND logical_model_revision IS NULL)
        OR (logical_model_id > 0 AND logical_model_name_snapshot IS NOT NULL
            AND logical_model_name_snapshot <> '' AND logical_model_revision >= 0)
    ),
    CHECK (
        (rating_status IS NULL AND context_state IS NULL AND rate_card_id IS NULL
            AND rate_card_version_id IS NULL AND rate_card_version_number IS NULL
            AND promotion_id IS NULL AND version_currency_code IS NULL
            AND calculated_currency_code IS NULL AND calculated_amount_picos IS NULL
            AND known_subtotal_currency_code IS NULL
            AND known_subtotal_amount_picos IS NULL AND local_currency_code IS NULL)
        OR rating_status IN (
            'RATED', 'PARTIALLY_RATED', 'UNRATED', 'RATING_FAILED', 'NOT_BILLABLE'
        )
    ),
    CHECK (
        (rating_status = 'RATED' AND calculated_currency_code IS NOT NULL
            AND calculated_amount_picos >= 0 AND known_subtotal_currency_code IS NULL
            AND known_subtotal_amount_picos IS NULL)
        OR (rating_status = 'PARTIALLY_RATED' AND calculated_currency_code IS NULL
            AND calculated_amount_picos IS NULL AND known_subtotal_currency_code IS NOT NULL
            AND known_subtotal_amount_picos >= 0)
        OR (rating_status IN ('UNRATED', 'NOT_BILLABLE')
            AND calculated_currency_code IS NULL AND calculated_amount_picos IS NULL
            AND known_subtotal_currency_code IS NULL AND known_subtotal_amount_picos IS NULL)
        OR (rating_status = 'RATING_FAILED' AND calculated_currency_code IS NULL
            AND calculated_amount_picos IS NULL
            AND ((known_subtotal_currency_code IS NULL AND known_subtotal_amount_picos IS NULL)
                OR (known_subtotal_currency_code IS NOT NULL
                    AND known_subtotal_amount_picos >= 0)))
        OR rating_status IS NULL
    ),
    CHECK (
        (version_currency_code IS NULL OR (
            length(version_currency_code) = 3
            AND version_currency_code = upper(version_currency_code)
            AND version_currency_code NOT GLOB '*[^A-Z]*'
            AND version_currency_code NOT IN ('XTS', 'XXX')))
        AND (local_currency_code IS NULL OR (
            length(local_currency_code) = 3
            AND local_currency_code = upper(local_currency_code)
            AND local_currency_code NOT GLOB '*[^A-Z]*'
            AND local_currency_code NOT IN ('XTS', 'XXX')))
        AND (version_currency_code IS NULL OR version_currency_code = local_currency_code)
        AND (calculated_currency_code IS NULL OR calculated_currency_code = local_currency_code)
        AND (known_subtotal_currency_code IS NULL
            OR known_subtotal_currency_code = local_currency_code)
        AND local_currency_code IS COALESCE(
            calculated_currency_code, known_subtotal_currency_code, version_currency_code
        )
    ),
    CHECK (
        (reported_profile = 'NONE' AND reported_state = 'ABSENT'
            AND reported_currency_code IS NULL AND reported_amount_picos IS NULL)
        OR (reported_profile = 'OPENROUTER_USAGE_COST_USD'
            AND reported_state IN ('ABSENT', 'INVALID')
            AND reported_currency_code = 'USD' AND reported_amount_picos IS NULL)
        OR (reported_profile = 'OPENROUTER_USAGE_COST_USD'
            AND reported_state = 'REPORTED'
            AND reported_currency_code = 'USD' AND reported_amount_picos >= 0)
    )
);

CREATE TABLE cost_analysis_usage_projection (
    request_record_id BIGINT PRIMARY KEY NOT NULL,
    projection_epoch BIGINT NOT NULL CHECK (projection_epoch > 0),
    usage_billability SMALLINT,
    usage_completeness SMALLINT,
    usage_finality SMALLINT,
    token_uncached_input_quantity BIGINT,
    token_uncached_input_source SMALLINT,
    token_cache_write_quantity BIGINT,
    token_cache_write_source SMALLINT,
    token_cache_read_quantity BIGINT,
    token_cache_read_source SMALLINT,
    token_output_quantity BIGINT,
    token_output_source SMALLINT,
    request_count_quantity BIGINT,
    request_count_source SMALLINT,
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
    FOREIGN KEY (request_record_id, projection_epoch)
        REFERENCES cost_analysis_request_projection (request_record_id, projection_epoch)
        ON DELETE CASCADE ON UPDATE RESTRICT,
    CHECK (
        (usage_billability IS NULL AND usage_completeness IS NULL
            AND usage_finality IS NULL AND request_count_quantity IS NULL
            AND request_count_source IS NULL)
        OR (usage_billability IN (0, 1) AND usage_completeness IN (0, 1)
            AND usage_finality IN (0, 1) AND request_count_quantity >= 0
            AND request_count_source IN (1, 2))
    ),
    CHECK (
        ((token_uncached_input_quantity IS NULL AND token_uncached_input_source IS NULL)
            OR (token_uncached_input_quantity IS NULL AND token_uncached_input_source = 0)
            OR (token_uncached_input_quantity >= 0 AND token_uncached_input_source IN (1, 2)))
        AND ((token_cache_write_quantity IS NULL AND token_cache_write_source IS NULL)
            OR (token_cache_write_quantity IS NULL AND token_cache_write_source = 0)
            OR (token_cache_write_quantity >= 0 AND token_cache_write_source IN (1, 2)))
        AND ((token_cache_read_quantity IS NULL AND token_cache_read_source IS NULL)
            OR (token_cache_read_quantity IS NULL AND token_cache_read_source = 0)
            OR (token_cache_read_quantity >= 0 AND token_cache_read_source IN (1, 2)))
        AND ((token_output_quantity IS NULL AND token_output_source IS NULL)
            OR (token_output_quantity IS NULL AND token_output_source = 0)
            OR (token_output_quantity >= 0 AND token_output_source IN (1, 2)))
        AND ((image_input_count_quantity IS NULL AND image_input_count_source IS NULL)
            OR (image_input_count_quantity IS NULL AND image_input_count_source = 0)
            OR (image_input_count_quantity >= 0 AND image_input_count_source IN (1, 2)))
        AND ((image_output_count_quantity IS NULL AND image_output_count_source IS NULL)
            OR (image_output_count_quantity IS NULL AND image_output_count_source = 0)
            OR (image_output_count_quantity >= 0 AND image_output_count_source IN (1, 2)))
        AND ((reasoning_output_tokens_quantity IS NULL
                AND reasoning_output_tokens_source IS NULL)
            OR (reasoning_output_tokens_quantity IS NULL
                AND reasoning_output_tokens_source = 0)
            OR (reasoning_output_tokens_quantity >= 0
                AND reasoning_output_tokens_source IN (1, 2)))
        AND ((image_input_tokens_quantity IS NULL AND image_input_tokens_source IS NULL)
            OR (image_input_tokens_quantity IS NULL AND image_input_tokens_source = 0)
            OR (image_input_tokens_quantity >= 0 AND image_input_tokens_source IN (1, 2)))
        AND ((image_output_tokens_quantity IS NULL AND image_output_tokens_source IS NULL)
            OR (image_output_tokens_quantity IS NULL AND image_output_tokens_source = 0)
            OR (image_output_tokens_quantity >= 0 AND image_output_tokens_source IN (1, 2)))
    )
);

CREATE TABLE cost_analysis_gap_projection (
    request_record_id BIGINT NOT NULL,
    ordinal SMALLINT NOT NULL CHECK (ordinal >= 0),
    projection_epoch BIGINT NOT NULL CHECK (projection_epoch > 0),
    code TEXT NOT NULL CHECK (code IN (
        'RATING_EVIDENCE_MISSING', 'USAGE_EVIDENCE_MISSING',
        'MISSING_BINDING', 'MISSING_EFFECTIVE_VERSION', 'MISSING_USAGE',
        'MISSING_PRICE', 'TIER_BASIS_UNAVAILABLE', 'OVERFLOW',
        'CONTEXT_RESOLUTION_FAILED', 'INTERNAL_RATING_FAILURE',
        'REPORTED_COST_MISSING', 'REPORTED_COST_INVALID',
        'REPORTED_CURRENCY_MISMATCH', 'PROJECTION_INTEGRITY'
    )),
    meter TEXT CHECK (meter IS NULL OR meter IN (
        'token.uncached_input', 'token.cache_write', 'token.cache_read',
        'token.output', 'request.count', 'image.input_count', 'image.output_count'
    )),
    rule_id BIGINT CHECK (rule_id IS NULL OR rule_id > 0),
    safe_message TEXT CHECK (safe_message IS NULL OR length(safe_message) <= 512),
    PRIMARY KEY (request_record_id, ordinal),
    FOREIGN KEY (request_record_id) REFERENCES cost_analysis_request_projection(request_record_id)
        ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE INDEX idx_cost_analysis_projection_time ON cost_analysis_request_projection
    (cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_api_key_time ON cost_analysis_request_projection
    (api_key_id, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_provider_time ON cost_analysis_request_projection
    (provider_id, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_model_time ON cost_analysis_request_projection
    (model_id, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_source_time ON cost_analysis_request_projection
    (source_id, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_logical_model_time ON cost_analysis_request_projection
    (logical_model_id, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_requested_namespace_time ON cost_analysis_request_projection
    (requested_model_namespace, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_requested_variant_time ON cost_analysis_request_projection
    (requested_model_variant, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_status_time ON cost_analysis_request_projection
    (request_status, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_downstream_time ON cost_analysis_request_projection
    (downstream_protocol, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_upstream_time ON cost_analysis_request_projection
    (upstream_protocol, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_model_kind_time ON cost_analysis_request_projection
    (model_kind, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_rating_status_time ON cost_analysis_request_projection
    (rating_status, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_currency_time ON cost_analysis_request_projection
    (local_currency_code, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_freshness ON cost_analysis_request_projection
    (source_changed_at, projected_at, request_record_id);
CREATE INDEX idx_cost_analysis_usage_completeness ON cost_analysis_usage_projection
    (usage_completeness, projection_epoch, request_record_id);
CREATE INDEX idx_cost_analysis_usage_finality ON cost_analysis_usage_projection
    (usage_finality, projection_epoch, request_record_id);
CREATE INDEX idx_cost_analysis_usage_billability ON cost_analysis_usage_projection
    (usage_billability, projection_epoch, request_record_id);
CREATE INDEX idx_cost_analysis_gap_code ON cost_analysis_gap_projection
    (code, meter, request_record_id);

UPDATE cost_analysis_projection_state
SET mode = 'REBUILD_FAILED', health = 'DEGRADED',
    rolling_audit_cursor_request_record_id = NULL,
    source_watermark_at = NULL, projected_watermark_at = NULL,
    last_observed_pending = 0, last_observed_scanned = 0,
    last_observed_repaired = 0, last_observed_failed = 0,
    consecutive_failures = consecutive_failures + 1,
    last_safe_error_code = 'SCHEMA_UPGRADE_REBUILD_REQUIRED',
    updated_at = CASE WHEN updated_at < 0 THEN 0 ELSE updated_at + 1 END
WHERE id = 1;

COMMIT;
PRAGMA foreign_keys = ON;
PRAGMA foreign_key_check;
