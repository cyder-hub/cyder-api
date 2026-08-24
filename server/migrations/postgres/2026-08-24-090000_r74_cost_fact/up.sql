-- R7.4 starts a new Request Evidence epoch. Every truncated table is an
-- explicit request-derived target; catalog, governance configuration, manager
-- credentials, and API key definitions are intentionally retained.
TRUNCATE TABLE
    request_diagnostic_source,
    request_diagnostic_acl,
    request_diagnostic_governance,
    request_diagnostic_provider_key,
    request_diagnostic_patch_evaluation,
    request_diagnostic_patch_layer,
    request_diagnostic_patch_rule,
    request_diagnostic_patch_conflict,
    request_diagnostic_transform_segment,
    request_diagnostic_transform_issue,
    request_diagnostic_truncation,
    request_diagnostic_usage,
    request_artifact,
    request_evidence_envelope_receipt,
    request_diagnostic_event,
    usage_fact,
    metric_ingested_request_record,
    metric_request_rollup_minute,
    metric_http_status_rollup_minute,
    request_record,
    api_key_rollup_daily,
    api_key_rollup_monthly
RESTART IDENTITY;

ALTER TABLE request_evidence_envelope_receipt
    DROP CONSTRAINT chk_request_evidence_receipt_schema_version,
    ADD CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (
        schema_version = 10
    );

CREATE TYPE reported_cost_profile_enum AS ENUM (
    'NONE', 'OPENROUTER_USAGE_COST_USD'
);

ALTER TABLE upstream_source
    ADD COLUMN reported_cost_profile reported_cost_profile_enum NOT NULL DEFAULT 'NONE',
    ADD CONSTRAINT chk_upstream_source_reported_cost_profile CHECK (
        reported_cost_profile IN ('NONE', 'OPENROUTER_USAGE_COST_USD')
        AND (
            reported_cost_profile = 'NONE'
            OR profile_type = 'OPENAI_COMPATIBLE'
        )
    );

CREATE TABLE promotion (
    id BIGINT PRIMARY KEY
        CONSTRAINT chk_promotion_id CHECK (id > 0),
    name TEXT NOT NULL
        CONSTRAINT chk_promotion_name CHECK (
            char_length(btrim(name)) BETWEEN 1 AND 120
        ),
    description TEXT
        CONSTRAINT chk_promotion_description CHECK (
            description IS NULL OR char_length(description) <= 1000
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
    CONSTRAINT chk_promotion_timestamps CHECK (updated_at >= created_at)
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
    id BIGINT PRIMARY KEY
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
            input_fingerprint ~ '^[0-9a-f]{64}$'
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
    version_model_kind model_kind_enum,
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
            AND char_length(btrim(reason)) BETWEEN 1 AND 500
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
            char_length(version_currency_code) = 3
            AND version_currency_code = upper(version_currency_code)
            AND version_currency_code ~ '^[A-Z]{3}$'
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
            AND version_model_kind IS NOT NULL
            AND version_currency_code IS NOT NULL
            AND version_effective_from >= 0
            AND version_effective_from <= pricing_at
            AND char_length(version_config_json) > 0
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
        char_length(currency_code) = 3
        AND currency_code = upper(currency_code)
        AND currency_code ~ '^[A-Z]{3}$'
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
            safe_message IS NULL OR char_length(safe_message) <= 512
        ),
    CONSTRAINT pk_cost_fact_issue PRIMARY KEY (cost_fact_id, ordinal)
);

CREATE TABLE reported_cost_evidence (
    request_record_id BIGINT PRIMARY KEY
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
            AND char_length(raw_scalar) BETWEEN 1 AND 128
            AND json_path = '$.usage.cost' AND error_code IS NULL
        )
        OR (
            profile = 'OPENROUTER_USAGE_COST_USD'
            AND state = 'INVALID' AND amount_picos IS NULL
            AND (raw_scalar IS NULL OR char_length(raw_scalar) BETWEEN 1 AND 128)
            AND json_path = '$.usage.cost'
            AND error_code IS NOT NULL AND char_length(error_code) BETWEEN 1 AND 64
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
            AND octet_length(details_json) <= 16384
            AND details_original_size_bytes >= octet_length(details_json)
            AND details_sha256 ~ '^[0-9a-f]{64}$'
            AND details_truncated = (
                details_original_size_bytes > octet_length(details_json)
            )
        )
    )
);

CREATE OR REPLACE FUNCTION reject_r74_append_only_mutation() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION '% is append-only', TG_TABLE_NAME;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER cost_fact_reject_mutation
BEFORE UPDATE OR DELETE ON cost_fact
FOR EACH ROW EXECUTE FUNCTION reject_r74_append_only_mutation();
CREATE TRIGGER cost_fact_line_reject_mutation
BEFORE UPDATE OR DELETE ON cost_fact_line
FOR EACH ROW EXECUTE FUNCTION reject_r74_append_only_mutation();
CREATE TRIGGER cost_fact_issue_reject_mutation
BEFORE UPDATE OR DELETE ON cost_fact_issue
FOR EACH ROW EXECUTE FUNCTION reject_r74_append_only_mutation();
CREATE TRIGGER reported_cost_evidence_reject_mutation
BEFORE UPDATE OR DELETE ON reported_cost_evidence
FOR EACH ROW EXECUTE FUNCTION reject_r74_append_only_mutation();
