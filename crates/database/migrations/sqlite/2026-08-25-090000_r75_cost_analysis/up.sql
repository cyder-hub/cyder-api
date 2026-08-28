-- R7.5 intentionally begins a fresh request-derived analysis epoch. Catalog,
-- governance, manager-auth, and secret-bearing configuration tables survive.
-- The R7.4 source facts are append-only in normal operation, so their DELETE
-- guards are removed only for this migration and restored below.
DROP TRIGGER cost_fact_issue_reject_delete;
DROP TRIGGER cost_fact_line_reject_delete;
DROP TRIGGER cost_fact_reject_delete;
DROP TRIGGER reported_cost_evidence_reject_delete;

DELETE FROM cost_fact_issue;
DELETE FROM cost_fact_line;
DELETE FROM cost_fact;
DELETE FROM reported_cost_evidence;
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
DELETE FROM request_diagnostic_usage;
DELETE FROM request_artifact;
DELETE FROM request_evidence_envelope_receipt;
DELETE FROM request_diagnostic_event;
DELETE FROM usage_fact;
DELETE FROM metric_ingested_request_record;
DELETE FROM metric_request_rollup_minute;
DELETE FROM metric_http_status_rollup_minute;
DELETE FROM api_key_rollup_daily;
DELETE FROM api_key_rollup_monthly;
DELETE FROM request_record;

DELETE FROM sqlite_sequence
WHERE name IN ('request_record', 'request_diagnostic_event');

CREATE TRIGGER cost_fact_reject_delete
BEFORE DELETE ON cost_fact BEGIN
    SELECT RAISE(ABORT, 'cost_fact is append-only');
END;
CREATE TRIGGER cost_fact_line_reject_delete
BEFORE DELETE ON cost_fact_line BEGIN
    SELECT RAISE(ABORT, 'cost_fact_line is append-only');
END;
CREATE TRIGGER cost_fact_issue_reject_delete
BEFORE DELETE ON cost_fact_issue BEGIN
    SELECT RAISE(ABORT, 'cost_fact_issue is append-only');
END;
CREATE TRIGGER reported_cost_evidence_reject_delete
BEFORE DELETE ON reported_cost_evidence BEGIN
    SELECT RAISE(ABORT, 'reported_cost_evidence is append-only');
END;

CREATE TABLE cost_analysis_request_projection (
    request_record_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    projection_epoch BIGINT NOT NULL
        CONSTRAINT chk_cost_analysis_projection_epoch CHECK (projection_epoch > 0),
    source_fingerprint TEXT NOT NULL
        CONSTRAINT chk_cost_analysis_projection_fingerprint CHECK (
            length(source_fingerprint) = 64
            AND source_fingerprint = lower(source_fingerprint)
            AND source_fingerprint NOT GLOB '*[^0-9a-f]*'
        ),
    source_cost_fact_revision BIGINT NOT NULL
        CONSTRAINT chk_cost_analysis_projection_revision CHECK (source_cost_fact_revision >= 0),
    source_changed_at BIGINT NOT NULL
        CONSTRAINT chk_cost_analysis_projection_source_changed CHECK (source_changed_at >= 0),
    projected_at BIGINT NOT NULL
        CONSTRAINT chk_cost_analysis_projection_projected CHECK (projected_at >= 0),

    request_id TEXT NOT NULL
        CONSTRAINT chk_cost_analysis_projection_request_id CHECK (
            length(request_id) = 36
            AND request_id = lower(request_id)
            AND substr(request_id, 9, 1) = '-'
            AND substr(request_id, 14, 1) = '-'
            AND substr(request_id, 19, 1) = '-'
            AND substr(request_id, 24, 1) = '-'
            AND length(replace(request_id, '-', '')) = 32
            AND replace(request_id, '-', '') NOT GLOB '*[^0-9a-f]*'
        ),
    api_key_id BIGINT NOT NULL
        CONSTRAINT chk_cost_analysis_projection_api_key_id CHECK (api_key_id > 0),
    api_key_name TEXT NOT NULL,
    api_key_prefix TEXT NOT NULL,
    api_key_last4 TEXT NOT NULL,
    provider_id BIGINT,
    provider_name TEXT,
    model_id BIGINT,
    model_name TEXT,
    source_id BIGINT,
    source_label TEXT,
    downstream_protocol TEXT NOT NULL
        CONSTRAINT chk_cost_analysis_projection_downstream CHECK (
            downstream_protocol IN ('OPENAI', 'RESPONSES', 'ANTHROPIC', 'GEMINI')
        ),
    upstream_protocol TEXT
        CONSTRAINT chk_cost_analysis_projection_upstream CHECK (
            upstream_protocol IS NULL OR upstream_protocol IN (
                'OPENAI', 'RESPONSES', 'ANTHROPIC', 'GEMINI'
            )
        ),
    model_kind TEXT
        CONSTRAINT chk_cost_analysis_projection_model_kind CHECK (
            model_kind IS NULL OR model_kind IN ('CHAT', 'EMBEDDING', 'RERANK')
        ),
    request_status TEXT NOT NULL
        CONSTRAINT chk_cost_analysis_projection_request_status CHECK (
            request_status IN ('SUCCESS', 'ERROR', 'CANCELLED')
        ),
    upstream_dispatched BOOLEAN NOT NULL,
    received_at BIGINT NOT NULL
        CONSTRAINT chk_cost_analysis_projection_received CHECK (received_at >= 0),
    completed_at BIGINT NOT NULL,
    cost_event_at BIGINT NOT NULL
        CONSTRAINT chk_cost_analysis_projection_cost_event CHECK (cost_event_at >= 0),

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

    CONSTRAINT uq_cost_analysis_projection_epoch_revision
        UNIQUE (request_record_id, projection_epoch, source_cost_fact_revision),
    CONSTRAINT chk_cost_analysis_projection_identity CHECK (
        (provider_id IS NULL OR provider_id > 0)
        AND (model_id IS NULL OR model_id > 0)
        AND (source_id IS NULL OR source_id > 0)
    ),
    CONSTRAINT chk_cost_analysis_projection_times CHECK (
        completed_at >= received_at AND cost_event_at >= received_at
    ),
    CONSTRAINT chk_cost_analysis_projection_usage_state CHECK (
        (
            usage_billability IS NULL AND usage_completeness IS NULL
            AND usage_finality IS NULL AND request_count_quantity IS NULL
            AND request_count_source IS NULL
        )
        OR (
            usage_billability IN (0, 1) AND usage_completeness IN (0, 1)
            AND usage_finality IN (0, 1) AND request_count_quantity >= 0
            AND request_count_source IN (1, 2)
        )
    ),
    CONSTRAINT chk_cost_analysis_projection_usage_values CHECK (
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
        AND ((reasoning_output_tokens_quantity IS NULL AND reasoning_output_tokens_source IS NULL)
            OR (reasoning_output_tokens_quantity IS NULL AND reasoning_output_tokens_source = 0)
            OR (reasoning_output_tokens_quantity >= 0 AND reasoning_output_tokens_source IN (1, 2)))
        AND ((image_input_tokens_quantity IS NULL AND image_input_tokens_source IS NULL)
            OR (image_input_tokens_quantity IS NULL AND image_input_tokens_source = 0)
            OR (image_input_tokens_quantity >= 0 AND image_input_tokens_source IN (1, 2)))
        AND ((image_output_tokens_quantity IS NULL AND image_output_tokens_source IS NULL)
            OR (image_output_tokens_quantity IS NULL AND image_output_tokens_source = 0)
            OR (image_output_tokens_quantity >= 0 AND image_output_tokens_source IN (1, 2)))
    ),
    CONSTRAINT chk_cost_analysis_projection_rating CHECK (
        (
            source_cost_fact_revision = 0 AND rating_status IS NULL
            AND context_state IS NULL AND rate_card_id IS NULL
            AND rate_card_version_id IS NULL AND rate_card_version_number IS NULL
            AND promotion_id IS NULL AND version_currency_code IS NULL
            AND calculated_currency_code IS NULL AND calculated_amount_picos IS NULL
            AND known_subtotal_currency_code IS NULL
            AND known_subtotal_amount_picos IS NULL AND local_currency_code IS NULL
        )
        OR (
            source_cost_fact_revision > 0 AND rating_status IN (
                'RATED', 'PARTIALLY_RATED', 'UNRATED', 'RATING_FAILED', 'NOT_BILLABLE'
            )
        )
    ),
    CONSTRAINT chk_cost_analysis_projection_amounts CHECK (
        (rating_status = 'RATED'
            AND calculated_currency_code IS NOT NULL AND calculated_amount_picos >= 0
            AND known_subtotal_currency_code IS NULL AND known_subtotal_amount_picos IS NULL)
        OR (rating_status = 'PARTIALLY_RATED'
            AND calculated_currency_code IS NULL AND calculated_amount_picos IS NULL
            AND known_subtotal_currency_code IS NOT NULL AND known_subtotal_amount_picos >= 0)
        OR (rating_status IN ('UNRATED', 'NOT_BILLABLE')
            AND calculated_currency_code IS NULL AND calculated_amount_picos IS NULL
            AND known_subtotal_currency_code IS NULL AND known_subtotal_amount_picos IS NULL)
        OR (rating_status = 'RATING_FAILED'
            AND calculated_currency_code IS NULL AND calculated_amount_picos IS NULL
            AND ((known_subtotal_currency_code IS NULL AND known_subtotal_amount_picos IS NULL)
                OR (known_subtotal_currency_code IS NOT NULL AND known_subtotal_amount_picos >= 0)))
        OR rating_status IS NULL
    ),
    CONSTRAINT chk_cost_analysis_projection_currency CHECK (
        (version_currency_code IS NULL OR (
            length(version_currency_code) = 3 AND version_currency_code = upper(version_currency_code)
            AND version_currency_code NOT GLOB '*[^A-Z]*'
            AND version_currency_code NOT IN ('XTS', 'XXX')
        ))
        AND (local_currency_code IS NULL OR (
            length(local_currency_code) = 3 AND local_currency_code = upper(local_currency_code)
            AND local_currency_code NOT GLOB '*[^A-Z]*'
            AND local_currency_code NOT IN ('XTS', 'XXX')
        ))
        AND (version_currency_code IS NULL OR version_currency_code = local_currency_code)
        AND (calculated_currency_code IS NULL OR calculated_currency_code = local_currency_code)
        AND (known_subtotal_currency_code IS NULL
            OR known_subtotal_currency_code = local_currency_code)
        AND local_currency_code IS COALESCE(
            calculated_currency_code,
            known_subtotal_currency_code,
            version_currency_code
        )
    ),
    CONSTRAINT chk_cost_analysis_projection_reported CHECK (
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

CREATE INDEX idx_cost_analysis_projection_time
    ON cost_analysis_request_projection (cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_api_key_time
    ON cost_analysis_request_projection (api_key_id, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_provider_time
    ON cost_analysis_request_projection (provider_id, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_model_time
    ON cost_analysis_request_projection (model_id, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_source_time
    ON cost_analysis_request_projection (source_id, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_status_time
    ON cost_analysis_request_projection (request_status, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_downstream_time
    ON cost_analysis_request_projection (
        downstream_protocol, cost_event_at DESC, request_record_id DESC
    );
CREATE INDEX idx_cost_analysis_projection_upstream_time
    ON cost_analysis_request_projection (
        upstream_protocol, cost_event_at DESC, request_record_id DESC
    );
CREATE INDEX idx_cost_analysis_projection_model_kind_time
    ON cost_analysis_request_projection (model_kind, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_usage_completeness_time
    ON cost_analysis_request_projection (
        usage_completeness, cost_event_at DESC, request_record_id DESC
    );
CREATE INDEX idx_cost_analysis_projection_usage_finality_time
    ON cost_analysis_request_projection (
        usage_finality, cost_event_at DESC, request_record_id DESC
    );
CREATE INDEX idx_cost_analysis_projection_rating_status_time
    ON cost_analysis_request_projection (rating_status, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_coverage_time
    ON cost_analysis_request_projection (
        upstream_dispatched, usage_billability, rating_status,
        cost_event_at DESC, request_record_id DESC
    );
CREATE INDEX idx_cost_analysis_projection_currency_time
    ON cost_analysis_request_projection (
        local_currency_code, cost_event_at DESC, request_record_id DESC
    );
CREATE INDEX idx_cost_analysis_projection_revision_audit
    ON cost_analysis_request_projection (
        source_cost_fact_revision, source_changed_at, request_record_id
    );
CREATE INDEX idx_cost_analysis_projection_freshness
    ON cost_analysis_request_projection (source_changed_at, projected_at, request_record_id);

CREATE TABLE cost_analysis_gap_projection (
    request_record_id BIGINT NOT NULL,
    ordinal SMALLINT NOT NULL
        CONSTRAINT chk_cost_analysis_gap_ordinal CHECK (ordinal >= 0),
    projection_epoch BIGINT NOT NULL
        CONSTRAINT chk_cost_analysis_gap_epoch CHECK (projection_epoch > 0),
    source_cost_fact_revision BIGINT NOT NULL
        CONSTRAINT chk_cost_analysis_gap_revision CHECK (source_cost_fact_revision >= 0),
    code TEXT NOT NULL
        CONSTRAINT chk_cost_analysis_gap_code CHECK (code IN (
            'RATING_EVIDENCE_MISSING', 'USAGE_EVIDENCE_MISSING',
            'MISSING_BINDING', 'MISSING_EFFECTIVE_VERSION', 'MISSING_USAGE',
            'MISSING_PRICE', 'TIER_BASIS_UNAVAILABLE', 'OVERFLOW',
            'CONTEXT_RESOLUTION_FAILED', 'INTERNAL_RATING_FAILURE',
            'REPORTED_COST_MISSING', 'REPORTED_COST_INVALID',
            'REPORTED_CURRENCY_MISMATCH', 'PROJECTION_INTEGRITY'
        )),
    meter TEXT
        CONSTRAINT chk_cost_analysis_gap_meter CHECK (meter IS NULL OR meter IN (
            'token.uncached_input', 'token.cache_write', 'token.cache_read',
            'token.output', 'request.count', 'image.input_count', 'image.output_count'
        )),
    rule_id BIGINT
        CONSTRAINT chk_cost_analysis_gap_rule CHECK (rule_id IS NULL OR rule_id > 0),
    safe_message TEXT
        CONSTRAINT chk_cost_analysis_gap_message CHECK (
            safe_message IS NULL OR length(safe_message) <= 512
        ),
    CONSTRAINT pk_cost_analysis_gap PRIMARY KEY (request_record_id, ordinal),
    CONSTRAINT fk_cost_analysis_gap_parent_revision
        FOREIGN KEY (request_record_id, projection_epoch, source_cost_fact_revision)
        REFERENCES cost_analysis_request_projection (
            request_record_id, projection_epoch, source_cost_fact_revision
        ) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE INDEX idx_cost_analysis_gap_code
    ON cost_analysis_gap_projection (code, meter, request_record_id);

CREATE TABLE cost_analysis_projection_state (
    id SMALLINT PRIMARY KEY NOT NULL
        CONSTRAINT chk_cost_analysis_state_singleton CHECK (id = 1),
    active_epoch BIGINT NOT NULL
        CONSTRAINT chk_cost_analysis_state_epoch CHECK (active_epoch > 0),
    mode TEXT NOT NULL
        CONSTRAINT chk_cost_analysis_state_mode CHECK (
            mode IN ('READY', 'REBUILDING', 'REBUILD_FAILED')
        ),
    health TEXT NOT NULL
        CONSTRAINT chk_cost_analysis_state_health CHECK (
            health IN ('HEALTHY', 'DEGRADED')
        ),
    rolling_audit_cursor_request_record_id BIGINT
        CONSTRAINT chk_cost_analysis_state_cursor CHECK (
            rolling_audit_cursor_request_record_id IS NULL
            OR rolling_audit_cursor_request_record_id > 0
        ),
    source_watermark_at BIGINT,
    projected_watermark_at BIGINT,
    last_success_at BIGINT,
    last_reconciliation_at BIGINT,
    last_rebuild_started_at BIGINT,
    last_rebuild_completed_at BIGINT,
    last_observed_pending BIGINT NOT NULL DEFAULT 0,
    last_observed_scanned BIGINT NOT NULL DEFAULT 0,
    last_observed_repaired BIGINT NOT NULL DEFAULT 0,
    last_observed_failed BIGINT NOT NULL DEFAULT 0,
    consecutive_failures BIGINT NOT NULL DEFAULT 0,
    last_safe_error_code TEXT
        CONSTRAINT chk_cost_analysis_state_error CHECK (
            last_safe_error_code IS NULL OR length(last_safe_error_code) BETWEEN 1 AND 64
        ),
    updated_at BIGINT NOT NULL,
    CONSTRAINT chk_cost_analysis_state_timestamps CHECK (
        (source_watermark_at IS NULL OR source_watermark_at >= 0)
        AND (projected_watermark_at IS NULL OR projected_watermark_at >= 0)
        AND (last_success_at IS NULL OR last_success_at >= 0)
        AND (last_reconciliation_at IS NULL OR last_reconciliation_at >= 0)
        AND (last_rebuild_started_at IS NULL OR last_rebuild_started_at >= 0)
        AND (last_rebuild_completed_at IS NULL OR last_rebuild_completed_at >= 0)
        AND updated_at >= 0
    ),
    CONSTRAINT chk_cost_analysis_state_counts CHECK (
        last_observed_pending >= 0 AND last_observed_scanned >= 0
        AND last_observed_repaired >= 0 AND last_observed_failed >= 0
        AND consecutive_failures >= 0
    )
);

INSERT INTO cost_analysis_projection_state (
    id, active_epoch, mode, health, updated_at
) VALUES (1, 1, 'READY', 'HEALTHY', 0);
