-- R7.4 starts a new Request Evidence epoch. The target set is intentionally
-- explicit: catalog, governance configuration, manager credentials, and API
-- key definitions survive; request-derived facts and rollups do not.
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
DELETE FROM request_record;
DELETE FROM api_key_rollup_daily;
DELETE FROM api_key_rollup_monthly;

DELETE FROM sqlite_sequence
WHERE name IN ('request_record', 'request_diagnostic_event');

DROP TABLE request_evidence_envelope_receipt;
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
        CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (schema_version = 10),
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

ALTER TABLE upstream_source
    ADD COLUMN reported_cost_profile TEXT NOT NULL DEFAULT 'NONE'
    CONSTRAINT chk_upstream_source_reported_cost_profile CHECK (
        reported_cost_profile IN ('NONE', 'OPENROUTER_USAGE_COST_USD')
        AND (
            reported_cost_profile = 'NONE'
            OR profile_type = 'OPENAI_COMPATIBLE'
        )
    );

CREATE TABLE promotion (
    id BIGINT PRIMARY KEY NOT NULL
        CONSTRAINT chk_promotion_id CHECK (id > 0),
    name TEXT NOT NULL
        CONSTRAINT chk_promotion_name CHECK (
            length(trim(name)) BETWEEN 1 AND 120
        ),
    description TEXT
        CONSTRAINT chk_promotion_description CHECK (
            description IS NULL OR length(description) <= 1000
        ),
    scope TEXT NOT NULL
        CONSTRAINT chk_promotion_scope CHECK (scope IN ('PROVIDER', 'MODEL')),
    provider_id BIGINT,
    model_id BIGINT,
    multiplier_ppm BIGINT NOT NULL
        CONSTRAINT chk_promotion_multiplier CHECK (
            multiplier_ppm BETWEEN 0 AND 1000000
        ),
    starts_at BIGINT NOT NULL
        CONSTRAINT chk_promotion_starts_at CHECK (starts_at >= 0),
    ends_at BIGINT,
    revision BIGINT NOT NULL
        CONSTRAINT chk_promotion_revision CHECK (revision >= 0),
    cancelled_at BIGINT,
    terminated_at BIGINT,
    created_at BIGINT NOT NULL
        CONSTRAINT chk_promotion_created_at CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL,
    CONSTRAINT chk_promotion_target_xor CHECK (
        (scope = 'PROVIDER' AND provider_id > 0 AND model_id IS NULL)
        OR (scope = 'MODEL' AND model_id > 0 AND provider_id IS NULL)
    ),
    CONSTRAINT chk_promotion_interval CHECK (
        ends_at IS NULL OR ends_at > starts_at
    ),
    CONSTRAINT chk_promotion_terminal_state CHECK (
        (cancelled_at IS NULL OR cancelled_at >= 0)
        AND (terminated_at IS NULL OR terminated_at >= 0)
        AND NOT (cancelled_at IS NOT NULL AND terminated_at IS NOT NULL)
        AND (cancelled_at IS NULL OR cancelled_at < starts_at)
        AND (
            terminated_at IS NULL
            OR (ends_at = terminated_at AND terminated_at >= starts_at)
        )
    ),
    CONSTRAINT chk_promotion_timestamps CHECK (
        updated_at >= created_at
    )
);

CREATE INDEX idx_promotion_provider_timeline
    ON promotion (provider_id, starts_at, ends_at, id)
    WHERE scope = 'PROVIDER' AND cancelled_at IS NULL;
CREATE INDEX idx_promotion_model_timeline
    ON promotion (model_id, starts_at, ends_at, id)
    WHERE scope = 'MODEL' AND cancelled_at IS NULL;
CREATE INDEX idx_promotion_list
    ON promotion (updated_at DESC, id DESC);

CREATE TABLE cost_fact (
    id BIGINT PRIMARY KEY NOT NULL
        CONSTRAINT chk_cost_fact_id CHECK (id > 0),
    request_record_id BIGINT NOT NULL
        REFERENCES request_record(record_id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    revision BIGINT NOT NULL
        CONSTRAINT chk_cost_fact_revision CHECK (revision > 0),
    trigger TEXT NOT NULL
        CONSTRAINT chk_cost_fact_trigger CHECK (
            trigger IN ('INITIAL', 'MANUAL_RERATE')
        ),
    reason TEXT,
    status TEXT NOT NULL
        CONSTRAINT chk_cost_fact_status CHECK (status IN (
            'RATED', 'PARTIALLY_RATED', 'UNRATED',
            'RATING_FAILED', 'NOT_BILLABLE'
        )),
    pricing_at BIGINT,
    schema_version SMALLINT NOT NULL
        CONSTRAINT chk_cost_fact_schema_version CHECK (schema_version = 1),
    engine_version SMALLINT NOT NULL
        CONSTRAINT chk_cost_fact_engine_version CHECK (engine_version = 1),
    input_fingerprint TEXT NOT NULL
        CONSTRAINT chk_cost_fact_fingerprint CHECK (
            length(input_fingerprint) = 64
            AND input_fingerprint = lower(input_fingerprint)
            AND input_fingerprint NOT GLOB '*[^0-9a-f]*'
        ),
    context_state TEXT,
    provider_id BIGINT,
    model_id BIGINT,
    source_id BIGINT,
    binding_revision BIGINT,
    rate_card_id BIGINT,
    version_id BIGINT,
    version_number BIGINT,
    version_revision BIGINT,
    version_model_kind TEXT,
    version_currency_code TEXT,
    version_effective_from BIGINT,
    version_config_json TEXT,
    promotion_id BIGINT,
    promotion_revision BIGINT,
    promotion_scope TEXT,
    promotion_target_id BIGINT,
    promotion_multiplier_ppm BIGINT,
    promotion_starts_at BIGINT,
    promotion_ends_at BIGINT,
    calculated_currency_code TEXT,
    calculated_amount_picos BIGINT,
    known_subtotal_currency_code TEXT,
    known_subtotal_amount_picos BIGINT,
    created_at BIGINT NOT NULL
        CONSTRAINT chk_cost_fact_created_at CHECK (created_at >= 0),
    CONSTRAINT uq_cost_fact_revision UNIQUE (request_record_id, revision),
    CONSTRAINT uq_cost_fact_fingerprint UNIQUE (request_record_id, input_fingerprint),
    CONSTRAINT chk_cost_fact_reason CHECK (
        (trigger = 'INITIAL' AND reason IS NULL)
        OR (
            trigger = 'MANUAL_RERATE'
            AND length(trim(reason)) BETWEEN 1 AND 500
        )
    ),
    CONSTRAINT chk_cost_fact_amounts CHECK (
        (
            status = 'RATED'
            AND calculated_currency_code IS NOT NULL
            AND calculated_amount_picos >= 0
            AND known_subtotal_currency_code IS NULL
            AND known_subtotal_amount_picos IS NULL
        )
        OR (
            status = 'PARTIALLY_RATED'
            AND calculated_currency_code IS NULL
            AND calculated_amount_picos IS NULL
            AND known_subtotal_currency_code IS NOT NULL
            AND known_subtotal_amount_picos >= 0
        )
        OR (
            status IN ('UNRATED', 'NOT_BILLABLE')
            AND calculated_currency_code IS NULL
            AND calculated_amount_picos IS NULL
            AND known_subtotal_currency_code IS NULL
            AND known_subtotal_amount_picos IS NULL
        )
        OR (
            status = 'RATING_FAILED'
            AND calculated_currency_code IS NULL
            AND calculated_amount_picos IS NULL
            AND (
                (known_subtotal_currency_code IS NULL
                    AND known_subtotal_amount_picos IS NULL)
                OR (known_subtotal_currency_code IS NOT NULL
                    AND known_subtotal_amount_picos >= 0)
            )
        )
    ),
    CONSTRAINT chk_cost_fact_currency CHECK (
        (version_currency_code IS NULL OR (
            length(version_currency_code) = 3
            AND version_currency_code = upper(version_currency_code)
            AND version_currency_code NOT GLOB '*[^A-Z]*'
            AND version_currency_code NOT IN ('XTS', 'XXX')
        ))
        AND (calculated_currency_code IS NULL
            OR calculated_currency_code = version_currency_code)
        AND (known_subtotal_currency_code IS NULL
            OR known_subtotal_currency_code = version_currency_code)
    ),
    CONSTRAINT chk_cost_fact_context_identity CHECK (
        (
            status = 'NOT_BILLABLE'
            AND pricing_at IS NULL AND context_state IS NULL
            AND provider_id IS NULL AND model_id IS NULL AND source_id IS NULL
            AND binding_revision IS NULL AND rate_card_id IS NULL
            AND version_id IS NULL AND version_number IS NULL
            AND version_revision IS NULL AND version_model_kind IS NULL
            AND version_currency_code IS NULL AND version_effective_from IS NULL
            AND version_config_json IS NULL
        )
        OR (
            status <> 'NOT_BILLABLE'
            AND pricing_at >= 0
            AND provider_id > 0 AND model_id > 0 AND source_id > 0
            AND context_state IN (
                'RESOLVED', 'MISSING_BINDING',
                'MISSING_EFFECTIVE_VERSION', 'RESOLUTION_FAILED'
            )
        )
    ),
    CONSTRAINT chk_cost_fact_binding_snapshot CHECK (
        (
            context_state = 'MISSING_BINDING'
            AND binding_revision IS NULL AND rate_card_id IS NULL
        )
        OR (
            context_state IN ('RESOLVED', 'MISSING_EFFECTIVE_VERSION')
            AND binding_revision >= 0 AND rate_card_id > 0
        )
        OR (
            context_state = 'RESOLUTION_FAILED'
            AND (
                (binding_revision IS NULL AND rate_card_id IS NULL)
                OR (binding_revision >= 0 AND rate_card_id > 0)
            )
        )
        OR context_state IS NULL
    ),
    CONSTRAINT chk_cost_fact_version_snapshot CHECK (
        (
            context_state = 'RESOLVED'
            AND version_id > 0 AND version_number > 0 AND version_revision >= 0
            AND version_model_kind IN ('CHAT', 'EMBEDDING', 'RERANK')
            AND version_currency_code IS NOT NULL
            AND version_effective_from >= 0
            AND version_effective_from <= pricing_at
            AND length(version_config_json) > 0
        )
        OR (
            context_state <> 'RESOLVED'
            AND version_id IS NULL AND version_number IS NULL
            AND version_revision IS NULL AND version_model_kind IS NULL
            AND version_currency_code IS NULL AND version_effective_from IS NULL
            AND version_config_json IS NULL
        )
        OR context_state IS NULL
    ),
    CONSTRAINT chk_cost_fact_status_context CHECK (
        (status IN ('RATED', 'PARTIALLY_RATED') AND context_state = 'RESOLVED')
        OR status IN ('UNRATED', 'RATING_FAILED', 'NOT_BILLABLE')
    ),
    CONSTRAINT chk_cost_fact_promotion_snapshot CHECK (
        (
            promotion_id IS NULL AND promotion_revision IS NULL
            AND promotion_scope IS NULL AND promotion_target_id IS NULL
            AND promotion_multiplier_ppm IS NULL
            AND promotion_starts_at IS NULL AND promotion_ends_at IS NULL
        )
        OR (
            context_state = 'RESOLVED'
            AND promotion_id > 0 AND promotion_revision >= 0
            AND promotion_scope IN ('PROVIDER', 'MODEL')
            AND promotion_target_id > 0
            AND promotion_multiplier_ppm BETWEEN 0 AND 1000000
            AND promotion_starts_at >= 0
            AND promotion_starts_at <= pricing_at
            AND (promotion_ends_at IS NULL OR (
                promotion_ends_at > pricing_at
                AND promotion_ends_at > promotion_starts_at
            ))
            AND (
                (promotion_scope = 'PROVIDER' AND promotion_target_id = provider_id)
                OR (promotion_scope = 'MODEL' AND promotion_target_id = model_id)
            )
        )
    )
);

CREATE INDEX idx_cost_fact_request_latest
    ON cost_fact (request_record_id, revision DESC, id DESC);

CREATE TABLE cost_fact_line (
    cost_fact_id BIGINT NOT NULL
        REFERENCES cost_fact(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    ordinal SMALLINT NOT NULL
        CONSTRAINT chk_cost_fact_line_ordinal CHECK (ordinal >= 0),
    meter TEXT NOT NULL
        CONSTRAINT chk_cost_fact_line_meter CHECK (meter IN (
            'token.uncached_input', 'token.cache_write', 'token.cache_read',
            'token.output', 'request.count', 'image.input_count',
            'image.output_count'
        )),
    usage_quantity BIGINT,
    usage_source TEXT,
    band_min_total_input_tokens BIGINT NOT NULL,
    band_is_tier BOOLEAN NOT NULL,
    quoted_amount_picos BIGINT NOT NULL,
    pricing_quantity BIGINT NOT NULL,
    charge_trigger TEXT,
    trigger_matched BOOLEAN,
    tou_weekday SMALLINT,
    tou_start_minute SMALLINT,
    tou_end_minute SMALLINT,
    tou_multiplier_ppm BIGINT NOT NULL,
    promotion_multiplier_ppm BIGINT NOT NULL,
    currency_code TEXT NOT NULL,
    amount_picos BIGINT NOT NULL,
    CONSTRAINT pk_cost_fact_line PRIMARY KEY (cost_fact_id, ordinal),
    CONSTRAINT chk_cost_fact_line_usage CHECK (
        (usage_quantity IS NULL AND usage_source IS NULL)
        OR (usage_quantity >= 0
            AND usage_source IN ('PROVIDER_REPORTED', 'DERIVED_EXACT'))
    ),
    CONSTRAINT chk_cost_fact_line_band CHECK (
        band_min_total_input_tokens >= 0
        AND band_is_tier = (band_min_total_input_tokens > 0)
    ),
    CONSTRAINT chk_cost_fact_line_formula CHECK (
        quoted_amount_picos >= 0 AND pricing_quantity > 0
        AND tou_multiplier_ppm >= 0
        AND promotion_multiplier_ppm BETWEEN 0 AND 1000000
        AND amount_picos >= 0
    ),
    CONSTRAINT chk_cost_fact_line_trigger CHECK (
        (meter = 'request.count'
            AND charge_trigger IN ('UPSTREAM_SUCCESS', 'UPSTREAM_DISPATCHED')
            AND trigger_matched IS NOT NULL)
        OR (meter <> 'request.count'
            AND charge_trigger IS NULL AND trigger_matched IS NULL)
    ),
    CONSTRAINT chk_cost_fact_line_tou CHECK (
        (
            tou_weekday IS NULL AND tou_start_minute IS NULL
            AND tou_end_minute IS NULL
        )
        OR (
            tou_weekday BETWEEN 1 AND 7
            AND tou_start_minute >= 0 AND tou_start_minute < tou_end_minute
            AND tou_end_minute <= 1440
        )
    ),
    CONSTRAINT chk_cost_fact_line_currency CHECK (
        length(currency_code) = 3
        AND currency_code = upper(currency_code)
        AND currency_code NOT GLOB '*[^A-Z]*'
        AND currency_code NOT IN ('XTS', 'XXX')
    )
);

CREATE TABLE cost_fact_issue (
    cost_fact_id BIGINT NOT NULL
        REFERENCES cost_fact(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    ordinal SMALLINT NOT NULL
        CONSTRAINT chk_cost_fact_issue_ordinal CHECK (ordinal >= 0),
    code TEXT NOT NULL
        CONSTRAINT chk_cost_fact_issue_code CHECK (code IN (
            'MISSING_BINDING', 'MISSING_EFFECTIVE_VERSION',
            'MISSING_USAGE', 'MISSING_PRICE', 'TIER_BASIS_UNAVAILABLE',
            'OVERFLOW', 'CONTEXT_RESOLUTION_FAILED', 'INTERNAL_RATING_FAILURE'
        )),
    meter TEXT
        CONSTRAINT chk_cost_fact_issue_meter CHECK (meter IS NULL OR meter IN (
            'token.uncached_input', 'token.cache_write', 'token.cache_read',
            'token.output', 'request.count', 'image.input_count',
            'image.output_count'
        )),
    rule_id BIGINT
        CONSTRAINT chk_cost_fact_issue_rule CHECK (rule_id IS NULL OR rule_id > 0),
    safe_message TEXT
        CONSTRAINT chk_cost_fact_issue_message CHECK (
            safe_message IS NULL OR length(safe_message) <= 512
        ),
    CONSTRAINT pk_cost_fact_issue PRIMARY KEY (cost_fact_id, ordinal)
);

CREATE TABLE reported_cost_evidence (
    request_record_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_record(record_id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    profile TEXT NOT NULL
        CONSTRAINT chk_reported_cost_profile CHECK (
            profile IN ('NONE', 'OPENROUTER_USAGE_COST_USD')
        ),
    state TEXT NOT NULL
        CONSTRAINT chk_reported_cost_state CHECK (
            state IN ('ABSENT', 'REPORTED', 'INVALID')
        ),
    amount_picos BIGINT,
    raw_scalar TEXT,
    json_path TEXT,
    details_json TEXT,
    details_original_size_bytes BIGINT,
    details_sha256 TEXT,
    details_truncated BOOLEAN NOT NULL DEFAULT FALSE,
    error_code TEXT,
    observed_at BIGINT NOT NULL
        CONSTRAINT chk_reported_cost_observed_at CHECK (observed_at >= 0),
    CONSTRAINT chk_reported_cost_value CHECK (
        (
            profile = 'NONE' AND state = 'ABSENT'
            AND amount_picos IS NULL AND raw_scalar IS NULL
            AND json_path IS NULL AND error_code IS NULL
        )
        OR (
            profile = 'OPENROUTER_USAGE_COST_USD'
            AND state = 'ABSENT' AND amount_picos IS NULL
            AND raw_scalar IS NULL AND json_path = '$.usage.cost'
            AND error_code IS NULL
        )
        OR (
            profile = 'OPENROUTER_USAGE_COST_USD'
            AND state = 'REPORTED' AND amount_picos IS NOT NULL
            AND amount_picos >= 0 AND raw_scalar IS NOT NULL
            AND length(raw_scalar) BETWEEN 1 AND 128
            AND json_path = '$.usage.cost' AND error_code IS NULL
        )
        OR (
            profile = 'OPENROUTER_USAGE_COST_USD'
            AND state = 'INVALID' AND amount_picos IS NULL
            AND (raw_scalar IS NULL OR length(raw_scalar) BETWEEN 1 AND 128)
            AND json_path = '$.usage.cost'
            AND error_code IS NOT NULL AND length(error_code) BETWEEN 1 AND 64
        )
    ),
    CONSTRAINT chk_reported_cost_details CHECK (
        (
            details_json IS NULL AND details_original_size_bytes IS NULL
            AND details_sha256 IS NULL AND details_truncated = FALSE
        )
        OR (
            profile = 'OPENROUTER_USAGE_COST_USD'
            AND details_json IS NOT NULL
            AND details_original_size_bytes IS NOT NULL
            AND details_sha256 IS NOT NULL
            AND length(CAST(details_json AS BLOB)) <= 16384
            AND details_original_size_bytes >= length(CAST(details_json AS BLOB))
            AND length(details_sha256) = 64
            AND details_sha256 = lower(details_sha256)
            AND details_sha256 NOT GLOB '*[^0-9a-f]*'
            AND details_truncated = (
                details_original_size_bytes > length(CAST(details_json AS BLOB))
            )
        )
    )
);

CREATE TRIGGER cost_fact_reject_update
BEFORE UPDATE ON cost_fact BEGIN
    SELECT RAISE(ABORT, 'cost_fact is append-only');
END;
CREATE TRIGGER cost_fact_reject_delete
BEFORE DELETE ON cost_fact BEGIN
    SELECT RAISE(ABORT, 'cost_fact is append-only');
END;
CREATE TRIGGER cost_fact_line_reject_update
BEFORE UPDATE ON cost_fact_line BEGIN
    SELECT RAISE(ABORT, 'cost_fact_line is append-only');
END;
CREATE TRIGGER cost_fact_line_reject_delete
BEFORE DELETE ON cost_fact_line BEGIN
    SELECT RAISE(ABORT, 'cost_fact_line is append-only');
END;
CREATE TRIGGER cost_fact_issue_reject_update
BEFORE UPDATE ON cost_fact_issue BEGIN
    SELECT RAISE(ABORT, 'cost_fact_issue is append-only');
END;
CREATE TRIGGER cost_fact_issue_reject_delete
BEFORE DELETE ON cost_fact_issue BEGIN
    SELECT RAISE(ABORT, 'cost_fact_issue is append-only');
END;
CREATE TRIGGER reported_cost_evidence_reject_update
BEFORE UPDATE ON reported_cost_evidence BEGIN
    SELECT RAISE(ABORT, 'reported_cost_evidence is append-only');
END;
CREATE TRIGGER reported_cost_evidence_reject_delete
BEFORE DELETE ON reported_cost_evidence BEGIN
    SELECT RAISE(ABORT, 'reported_cost_evidence is append-only');
END;
