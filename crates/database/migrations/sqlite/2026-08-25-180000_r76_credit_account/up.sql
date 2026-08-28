-- R7.6 is an explicitly destructive epoch cutover. Request-derived facts,
-- old downstream API keys, ACLs, and their rollups are irreversibly cleared.
-- Provider/Source/Model catalogs, bindings, provider keys, rate cards,
-- promotions, manager auth/TOTP/session, and request-patch configuration remain.
PRAGMA foreign_keys = OFF;

DROP TRIGGER IF EXISTS cost_fact_reject_update;
DROP TRIGGER IF EXISTS cost_fact_reject_delete;
DROP TRIGGER IF EXISTS cost_fact_line_reject_update;
DROP TRIGGER IF EXISTS cost_fact_line_reject_delete;
DROP TRIGGER IF EXISTS cost_fact_issue_reject_update;
DROP TRIGGER IF EXISTS cost_fact_issue_reject_delete;
DROP TRIGGER IF EXISTS reported_cost_evidence_reject_update;
DROP TRIGGER IF EXISTS reported_cost_evidence_reject_delete;

DROP TABLE cost_analysis_gap_projection;
DROP TABLE cost_analysis_request_projection;
DROP TABLE cost_analysis_projection_state;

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
DELETE FROM cost_fact_issue;
DELETE FROM cost_fact_line;
DELETE FROM cost_fact;
DELETE FROM reported_cost_evidence;
DELETE FROM usage_fact;
DELETE FROM metric_ingested_request_record;
DELETE FROM metric_request_rollup_minute;
DELETE FROM metric_http_status_rollup_minute;
DELETE FROM api_key_rollup_daily;
DELETE FROM api_key_rollup_monthly;
DELETE FROM request_record;
DELETE FROM api_key_acl_rule;
DELETE FROM api_key;

DELETE FROM sqlite_sequence
WHERE name IN ('request_record', 'request_diagnostic_event');

-- Billing decisions extend the sealed V3 diagnostic timeline. R7.6 has just
-- cleared every request-derived row, so the existing table SQL can be changed
-- without a compatibility copy or orphan window.
PRAGMA writable_schema = ON;
UPDATE sqlite_schema
SET sql = replace(
    replace(
        replace(
            sql,
            '''TRANSFORM'', ''EVIDENCE'', ''USAGE''',
            '''TRANSFORM'', ''EVIDENCE'', ''USAGE'', ''BILLING'''
        ),
        '''COLLECTION_TRUNCATED'', ''USAGE_OBSERVATION_DEGRADED''',
        '''COLLECTION_TRUNCATED'', ''USAGE_OBSERVATION_DEGRADED'', ''BILLING_DECISION'''
    ),
    'OR (scope = ''USAGE'' AND kind = ''USAGE_OBSERVATION_DEGRADED'')',
    'OR (scope = ''USAGE'' AND kind = ''USAGE_OBSERVATION_DEGRADED'')
        OR (scope = ''BILLING'' AND kind = ''BILLING_DECISION'')'
)
WHERE type = 'table' AND name = 'request_diagnostic_event';
PRAGMA writable_schema = RESET;

CREATE TABLE request_diagnostic_billing (
    event_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_diagnostic_event(event_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    reason TEXT NOT NULL CHECK (reason IN (
        'MODEL_FREE', 'RATE_CARD_NOT_READY', 'FX_RATE_MISSING', 'FX_PAIR_MISSING',
        'CREDIT_BALANCE_EXHAUSTED', 'CREDIT_STATE_UNAVAILABLE', 'SETTLEMENT_UNKNOWN'
    ))
);

CREATE TRIGGER validate_request_diagnostic_billing_kind
BEFORE INSERT ON request_diagnostic_billing
WHEN NOT EXISTS (
    SELECT 1 FROM request_diagnostic_event e
    WHERE e.event_id = NEW.event_id
      AND e.scope = 'BILLING'
      AND e.kind = 'BILLING_DECISION'
)
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_billing kind mismatch');
END;

CREATE TRIGGER reject_request_diagnostic_billing_update
BEFORE UPDATE ON request_diagnostic_billing
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_billing is immutable');
END;

DROP TABLE request_evidence_envelope_receipt;
DROP TABLE cost_fact_issue;
DROP TABLE cost_fact_line;
DROP TABLE cost_fact;

ALTER TABLE model ADD COLUMN billing_mode TEXT NOT NULL DEFAULT 'METERED'
    CONSTRAINT chk_model_billing_mode CHECK (billing_mode IN ('FREE', 'METERED'));

CREATE TABLE request_evidence_envelope_receipt (
    request_id TEXT PRIMARY KEY NOT NULL
        CONSTRAINT chk_request_evidence_receipt_request_id CHECK (
            length(request_id) = 36 AND request_id = lower(request_id)
            AND substr(request_id, 9, 1) = '-' AND substr(request_id, 14, 1) = '-'
            AND substr(request_id, 19, 1) = '-' AND substr(request_id, 24, 1) = '-'
            AND length(replace(request_id, '-', '')) = 32
            AND replace(request_id, '-', '') NOT GLOB '*[^0-9a-f]*'
        ),
    request_record_id BIGINT NOT NULL UNIQUE
        CONSTRAINT chk_request_evidence_receipt_record_id CHECK (request_record_id > 0),
    schema_version INTEGER NOT NULL
        CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (schema_version = 11),
    content_sha256 TEXT NOT NULL
        CONSTRAINT chk_request_evidence_receipt_sha256 CHECK (
            length(content_sha256) = 64 AND content_sha256 = lower(content_sha256)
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
    cost_fact_present BOOLEAN NOT NULL,
    credit_settlement_present BOOLEAN NOT NULL,
    credit_transaction_count INTEGER NOT NULL
        CONSTRAINT chk_request_evidence_receipt_credit_transaction_count CHECK (
            credit_transaction_count BETWEEN 0 AND 1
        ),
    persisted_at BIGINT NOT NULL
        CONSTRAINT chk_request_evidence_receipt_persisted_at CHECK (persisted_at >= 0),
    CONSTRAINT chk_request_evidence_receipt_credit_shape CHECK (
        (credit_settlement_present = 0 AND credit_transaction_count = 0)
        OR credit_settlement_present = 1
    ),
    CONSTRAINT fk_request_evidence_receipt_record_identity
        FOREIGN KEY (request_id, request_record_id)
        REFERENCES request_record (request_id, record_id)
        ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE TABLE cost_fact (
    id BIGINT PRIMARY KEY NOT NULL CONSTRAINT chk_cost_fact_id CHECK (id > 0),
    request_record_id BIGINT NOT NULL UNIQUE
        REFERENCES request_record(record_id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    billing_mode TEXT NOT NULL
        CONSTRAINT chk_cost_fact_billing_mode CHECK (billing_mode IN ('FREE', 'METERED')),
    non_billable_reason TEXT
        CONSTRAINT chk_cost_fact_non_billable_reason CHECK (
            non_billable_reason IS NULL
            OR non_billable_reason IN ('MODEL_FREE', 'COUNT_TOKENS')
        ),
    status TEXT NOT NULL
        CONSTRAINT chk_cost_fact_status CHECK (status IN (
            'RATED', 'PARTIALLY_RATED', 'UNRATED', 'RATING_FAILED', 'NOT_BILLABLE'
        )),
    pricing_at BIGINT,
    schema_version SMALLINT NOT NULL
        CONSTRAINT chk_cost_fact_schema_version CHECK (schema_version = 2),
    engine_version SMALLINT NOT NULL
        CONSTRAINT chk_cost_fact_engine_version CHECK (engine_version = 1),
    input_fingerprint TEXT NOT NULL,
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
    created_at BIGINT NOT NULL CONSTRAINT chk_cost_fact_created_at CHECK (created_at >= 0),
    CONSTRAINT chk_cost_fact_fingerprint CHECK (
        length(input_fingerprint) = 64 AND input_fingerprint = lower(input_fingerprint)
        AND input_fingerprint NOT GLOB '*[^0-9a-f]*'
    ),
    CONSTRAINT chk_cost_fact_billability CHECK (
        (billing_mode = 'FREE' AND status = 'NOT_BILLABLE'
            AND non_billable_reason = 'MODEL_FREE')
        OR (billing_mode = 'METERED' AND (
            (status = 'NOT_BILLABLE' AND non_billable_reason = 'COUNT_TOKENS')
            OR (status <> 'NOT_BILLABLE' AND non_billable_reason IS NULL)
        ))
    ),
    CONSTRAINT chk_cost_fact_amounts CHECK (
        (status = 'RATED' AND calculated_currency_code IS NOT NULL
            AND calculated_amount_picos >= 0
            AND known_subtotal_currency_code IS NULL
            AND known_subtotal_amount_picos IS NULL)
        OR (status = 'PARTIALLY_RATED' AND calculated_currency_code IS NULL
            AND calculated_amount_picos IS NULL
            AND known_subtotal_currency_code IS NOT NULL
            AND known_subtotal_amount_picos >= 0)
        OR (status IN ('UNRATED', 'NOT_BILLABLE')
            AND calculated_currency_code IS NULL AND calculated_amount_picos IS NULL
            AND known_subtotal_currency_code IS NULL
            AND known_subtotal_amount_picos IS NULL)
        OR (status = 'RATING_FAILED' AND calculated_currency_code IS NULL
            AND calculated_amount_picos IS NULL
            AND (known_subtotal_amount_picos IS NULL OR known_subtotal_amount_picos >= 0))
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
    )
);
CREATE UNIQUE INDEX idx_cost_fact_request ON cost_fact (request_record_id);

CREATE TABLE cost_fact_line (
    cost_fact_id BIGINT NOT NULL
        REFERENCES cost_fact(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    ordinal SMALLINT NOT NULL CONSTRAINT chk_cost_fact_line_ordinal CHECK (ordinal >= 0),
    meter TEXT NOT NULL,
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
    CONSTRAINT chk_cost_fact_line_values CHECK (
        band_min_total_input_tokens >= 0 AND quoted_amount_picos >= 0
        AND pricing_quantity > 0 AND tou_multiplier_ppm >= 0
        AND promotion_multiplier_ppm BETWEEN 0 AND 1000000 AND amount_picos >= 0
    )
);

CREATE TABLE cost_fact_issue (
    cost_fact_id BIGINT NOT NULL
        REFERENCES cost_fact(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    ordinal SMALLINT NOT NULL CONSTRAINT chk_cost_fact_issue_ordinal CHECK (ordinal >= 0),
    code TEXT NOT NULL,
    meter TEXT,
    rule_id BIGINT,
    safe_message TEXT,
    CONSTRAINT pk_cost_fact_issue PRIMARY KEY (cost_fact_id, ordinal)
);

CREATE TABLE credit_account (
    id BIGINT PRIMARY KEY NOT NULL CONSTRAINT chk_credit_account_id CHECK (id > 0),
    api_key_id BIGINT NOT NULL UNIQUE
        REFERENCES api_key(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    currency TEXT NOT NULL CONSTRAINT chk_credit_account_currency CHECK (currency IN ('CNY', 'USD')),
    status TEXT NOT NULL CONSTRAINT chk_credit_account_status CHECK (status IN ('OPEN', 'CLOSED')),
    revision BIGINT NOT NULL CONSTRAINT chk_credit_account_revision CHECK (revision >= 0),
    created_at BIGINT NOT NULL CONSTRAINT chk_credit_account_created_at CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL,
    closed_at BIGINT,
    CONSTRAINT chk_credit_account_timestamps CHECK (
        updated_at >= created_at AND (closed_at IS NULL OR closed_at >= created_at)
    ),
    CONSTRAINT chk_credit_account_state CHECK (
        (status = 'OPEN' AND closed_at IS NULL)
        OR (status = 'CLOSED' AND closed_at IS NOT NULL)
    )
);
CREATE INDEX idx_credit_account_status ON credit_account (status, id);

CREATE TABLE credit_replenishment_plan (
    id BIGINT PRIMARY KEY NOT NULL CONSTRAINT chk_credit_plan_id CHECK (id > 0),
    credit_account_id BIGINT NOT NULL UNIQUE
        REFERENCES credit_account(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    revision BIGINT NOT NULL CONSTRAINT chk_credit_plan_revision CHECK (revision > 0),
    enabled BOOLEAN NOT NULL,
    next_scheduled_at BIGINT,
    created_at BIGINT NOT NULL CONSTRAINT chk_credit_plan_created_at CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CONSTRAINT chk_credit_plan_updated CHECK (updated_at >= created_at)
);
CREATE INDEX idx_credit_plan_due
    ON credit_replenishment_plan (enabled, next_scheduled_at, id);

CREATE TABLE credit_replenishment_plan_version (
    id BIGINT PRIMARY KEY NOT NULL CONSTRAINT chk_credit_plan_version_id CHECK (id > 0),
    plan_id BIGINT NOT NULL
        REFERENCES credit_replenishment_plan(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    version BIGINT NOT NULL CONSTRAINT chk_credit_plan_version CHECK (version > 0),
    mode TEXT NOT NULL
        CONSTRAINT chk_credit_plan_mode CHECK (mode IN ('FIXED_GRANT', 'TOP_UP_TO')),
    amount_picos BIGINT NOT NULL CONSTRAINT chk_credit_plan_amount CHECK (amount_picos >= 0),
    cap_amount_picos BIGINT,
    interval_kind TEXT NOT NULL
        CONSTRAINT chk_credit_plan_interval CHECK (interval_kind IN ('DAILY', 'WEEKLY', 'MONTHLY')),
    timezone TEXT NOT NULL CONSTRAINT chk_credit_plan_timezone CHECK (length(trim(timezone)) > 0),
    effective_from BIGINT NOT NULL
        CONSTRAINT chk_credit_plan_effective_from CHECK (effective_from >= 0),
    created_at BIGINT NOT NULL CONSTRAINT chk_credit_plan_version_created CHECK (created_at >= 0),
    CONSTRAINT uq_credit_plan_version UNIQUE (plan_id, version),
    CONSTRAINT chk_credit_plan_shape CHECK (
        (mode = 'FIXED_GRANT' AND cap_amount_picos IS NOT NULL
            AND cap_amount_picos >= amount_picos)
        OR (mode = 'TOP_UP_TO' AND cap_amount_picos IS NULL)
    )
);
CREATE INDEX idx_credit_plan_version_latest
    ON credit_replenishment_plan_version (plan_id, version DESC);

CREATE TABLE credit_replenishment_cycle (
    id BIGINT PRIMARY KEY NOT NULL CONSTRAINT chk_credit_cycle_id CHECK (id > 0),
    plan_id BIGINT NOT NULL
        REFERENCES credit_replenishment_plan(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    plan_version_id BIGINT NOT NULL
        REFERENCES credit_replenishment_plan_version(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    local_cycle_key TEXT NOT NULL,
    scheduled_at BIGINT NOT NULL CONSTRAINT chk_credit_cycle_scheduled CHECK (scheduled_at >= 0),
    balance_before_picos BIGINT NOT NULL,
    balance_after_picos BIGINT NOT NULL,
    granted_amount_picos BIGINT NOT NULL
        CONSTRAINT chk_credit_cycle_granted CHECK (granted_amount_picos >= 0),
    created_at BIGINT NOT NULL CONSTRAINT chk_credit_cycle_created CHECK (created_at >= 0),
    CONSTRAINT uq_credit_cycle_key UNIQUE (plan_id, local_cycle_key),
    CONSTRAINT chk_credit_cycle_key CHECK (
        local_cycle_key GLOB 'DAILY:????-??-??'
        OR local_cycle_key GLOB 'WEEKLY:????-??-??'
        OR local_cycle_key GLOB 'MONTHLY:????-??-??'
    )
);

CREATE TABLE fx_rate_source_state (
    id SMALLINT PRIMARY KEY NOT NULL
        CONSTRAINT chk_fx_source_state_singleton CHECK (id = 1),
    automatic_enabled BOOLEAN NOT NULL,
    active_provider TEXT NOT NULL CONSTRAINT chk_fx_active_provider CHECK (active_provider = 'ECB'),
    pending_provider TEXT CONSTRAINT chk_fx_pending_provider CHECK (
        pending_provider IS NULL OR pending_provider = 'ECB'
    ),
    manual_override BOOLEAN NOT NULL,
    revision BIGINT NOT NULL CONSTRAINT chk_fx_source_revision CHECK (revision >= 0),
    last_attempt_at BIGINT,
    last_success_at BIGINT,
    last_error_code TEXT,
    updated_at BIGINT NOT NULL CONSTRAINT chk_fx_source_updated CHECK (updated_at >= 0)
);
INSERT INTO fx_rate_source_state (
    id, automatic_enabled, active_provider, pending_provider, manual_override,
    revision, last_attempt_at, last_success_at, last_error_code, updated_at
) VALUES (1, 1, 'ECB', NULL, 0, 0, NULL, NULL, NULL, 0);

CREATE TABLE fx_rate_observation (
    id BIGINT PRIMARY KEY NOT NULL CONSTRAINT chk_fx_observation_id CHECK (id > 0),
    kind TEXT NOT NULL CONSTRAINT chk_fx_observation_kind CHECK (kind IN ('AUTOMATIC', 'MANUAL')),
    provider TEXT NOT NULL CONSTRAINT chk_fx_observation_provider CHECK (provider = 'ECB'),
    provider_date TEXT NOT NULL
        CONSTRAINT chk_fx_observation_provider_date CHECK (provider_date GLOB '????-??-??'),
    published_at BIGINT NOT NULL CONSTRAINT chk_fx_observation_published CHECK (published_at >= 0),
    fetched_at BIGINT NOT NULL CONSTRAINT chk_fx_observation_fetched CHECK (fetched_at >= 0),
    effective_at BIGINT NOT NULL CONSTRAINT chk_fx_observation_effective CHECK (effective_at >= 0),
    server_local_date TEXT NOT NULL
        CONSTRAINT chk_fx_observation_local_date CHECK (server_local_date GLOB '????-??-??'),
    fingerprint TEXT NOT NULL UNIQUE,
    raw_sha256 TEXT,
    manual_reason TEXT,
    created_at BIGINT NOT NULL CONSTRAINT chk_fx_observation_created CHECK (created_at >= 0),
    CONSTRAINT chk_fx_observation_shape CHECK (
        (kind = 'AUTOMATIC' AND manual_reason IS NULL)
        OR (kind = 'MANUAL' AND length(trim(manual_reason)) BETWEEN 1 AND 500)
    )
);

CREATE TABLE fx_rate_fact (
    id BIGINT PRIMARY KEY NOT NULL CONSTRAINT chk_fx_fact_id CHECK (id > 0),
    observation_id BIGINT NOT NULL
        REFERENCES fx_rate_observation(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    base_currency TEXT NOT NULL,
    quote_currency TEXT NOT NULL,
    rate_numerator BIGINT NOT NULL CONSTRAINT chk_fx_fact_numerator CHECK (rate_numerator > 0),
    rate_denominator BIGINT NOT NULL CONSTRAINT chk_fx_fact_denominator CHECK (rate_denominator > 0),
    derivation TEXT NOT NULL
        CONSTRAINT chk_fx_fact_derivation CHECK (
            derivation IN ('DIRECT', 'INVERSE', 'TRIANGULATED')
        ),
    parent_fact_id_a BIGINT REFERENCES fx_rate_fact(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    parent_fact_id_b BIGINT REFERENCES fx_rate_fact(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    provider_date TEXT NOT NULL,
    published_at BIGINT NOT NULL,
    effective_at BIGINT NOT NULL,
    fingerprint TEXT NOT NULL UNIQUE,
    created_at BIGINT NOT NULL CONSTRAINT chk_fx_fact_created CHECK (created_at >= 0),
    CONSTRAINT uq_fx_fact_pair UNIQUE (observation_id, base_currency, quote_currency),
    CONSTRAINT chk_fx_fact_pair CHECK (
        length(base_currency) = 3 AND base_currency = upper(base_currency)
        AND length(quote_currency) = 3 AND quote_currency = upper(quote_currency)
        AND base_currency <> quote_currency
    ),
    CONSTRAINT chk_fx_fact_parents CHECK (
        (derivation = 'DIRECT' AND parent_fact_id_a IS NULL AND parent_fact_id_b IS NULL)
        OR (derivation = 'INVERSE' AND parent_fact_id_a IS NOT NULL AND parent_fact_id_b IS NULL)
        OR (derivation = 'TRIANGULATED'
            AND parent_fact_id_a IS NOT NULL AND parent_fact_id_b IS NOT NULL
            AND parent_fact_id_a <> parent_fact_id_b)
    )
);
CREATE INDEX idx_fx_fact_pair_latest
    ON fx_rate_fact (base_currency, quote_currency, effective_at DESC, id DESC);

CREATE TABLE credit_transaction (
    id BIGINT PRIMARY KEY NOT NULL CONSTRAINT chk_credit_transaction_id CHECK (id > 0),
    credit_account_id BIGINT NOT NULL
        REFERENCES credit_account(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    kind TEXT NOT NULL CONSTRAINT chk_credit_transaction_kind CHECK (kind IN (
        'OPENING_GRANT', 'PERIODIC_GRANT', 'MANUAL_ADD',
        'MANUAL_DEDUCT', 'MANUAL_SET', 'COST_DEBIT'
    )),
    amount_picos BIGINT NOT NULL CONSTRAINT chk_credit_transaction_nonzero CHECK (amount_picos <> 0),
    operation_id TEXT,
    reason TEXT,
    request_record_id BIGINT UNIQUE
        REFERENCES request_record(record_id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    replenishment_cycle_id BIGINT UNIQUE
        REFERENCES credit_replenishment_cycle(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    created_at BIGINT NOT NULL CONSTRAINT chk_credit_transaction_created CHECK (created_at >= 0),
    CONSTRAINT uq_credit_transaction_operation UNIQUE (operation_id),
    CONSTRAINT chk_credit_transaction_shape CHECK (
        (kind = 'OPENING_GRANT' AND amount_picos > 0
            AND operation_id IS NULL AND request_record_id IS NULL
            AND replenishment_cycle_id IS NULL)
        OR (kind = 'PERIODIC_GRANT' AND amount_picos > 0
            AND operation_id IS NULL AND request_record_id IS NULL
            AND replenishment_cycle_id IS NOT NULL)
        OR (kind IN ('MANUAL_ADD', 'MANUAL_DEDUCT', 'MANUAL_SET')
            AND operation_id IS NOT NULL AND length(operation_id) = 36
            AND reason IS NOT NULL AND length(trim(reason)) BETWEEN 1 AND 500
            AND request_record_id IS NULL AND replenishment_cycle_id IS NULL)
        OR (kind = 'COST_DEBIT' AND amount_picos < 0
            AND operation_id IS NULL AND request_record_id IS NOT NULL
            AND replenishment_cycle_id IS NULL)
    )
);
CREATE INDEX idx_credit_transaction_account_time
    ON credit_transaction (credit_account_id, created_at DESC, id DESC);

CREATE TABLE credit_operation_receipt (
    operation_id TEXT PRIMARY KEY NOT NULL
        CONSTRAINT chk_credit_operation_id CHECK (
            length(operation_id) = 36
            AND operation_id = lower(operation_id)
        ),
    credit_account_id BIGINT NOT NULL
        REFERENCES credit_account(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    operation TEXT NOT NULL
        CONSTRAINT chk_credit_operation_kind CHECK (operation IN ('ADD', 'DEDUCT', 'SET_TO')),
    amount_micros BIGINT NOT NULL
        CONSTRAINT chk_credit_operation_amount CHECK (
            amount_micros BETWEEN 0 AND 9223372036854
        ),
    reason TEXT NOT NULL
        CONSTRAINT chk_credit_operation_reason CHECK (length(trim(reason)) BETWEEN 1 AND 500),
    payload_fingerprint TEXT NOT NULL
        CONSTRAINT chk_credit_operation_fingerprint CHECK (
            length(payload_fingerprint) = 64
            AND payload_fingerprint = lower(payload_fingerprint)
            AND payload_fingerprint NOT GLOB '*[^0-9a-f]*'
        ),
    credit_transaction_id BIGINT UNIQUE
        REFERENCES credit_transaction(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    resulting_available_amount_picos BIGINT NOT NULL,
    projection_revision BIGINT NOT NULL
        CONSTRAINT chk_credit_operation_projection_revision CHECK (projection_revision >= 0),
    created_at BIGINT NOT NULL CONSTRAINT chk_credit_operation_created CHECK (created_at >= 0)
);
CREATE INDEX idx_credit_operation_account_time
    ON credit_operation_receipt (credit_account_id, created_at DESC, operation_id DESC);

CREATE TABLE credit_balance_projection (
    credit_account_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES credit_account(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    revision BIGINT NOT NULL CONSTRAINT chk_credit_projection_revision CHECK (revision >= 0),
    available_amount_picos BIGINT NOT NULL,
    consumed_amount_picos BIGINT NOT NULL
        CONSTRAINT chk_credit_projection_consumed CHECK (consumed_amount_picos >= 0),
    unknown_exposure_count BIGINT NOT NULL
        CONSTRAINT chk_credit_projection_unknown CHECK (unknown_exposure_count >= 0),
    last_transaction_id BIGINT UNIQUE
        REFERENCES credit_transaction(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    updated_at BIGINT NOT NULL CONSTRAINT chk_credit_projection_updated CHECK (updated_at >= 0),
    CONSTRAINT chk_credit_projection_last_transaction CHECK (
        revision > 0 OR last_transaction_id IS NULL
    )
);

CREATE TABLE credit_settlement (
    id BIGINT PRIMARY KEY NOT NULL CONSTRAINT chk_credit_settlement_id CHECK (id > 0),
    request_record_id BIGINT NOT NULL UNIQUE
        REFERENCES request_record(record_id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    cost_fact_id BIGINT NOT NULL UNIQUE
        REFERENCES cost_fact(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    credit_account_id BIGINT NOT NULL
        REFERENCES credit_account(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    fx_rate_fact_id BIGINT NOT NULL
        REFERENCES fx_rate_fact(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    status TEXT NOT NULL
        CONSTRAINT chk_credit_settlement_status CHECK (
            status IN ('SETTLED', 'PARTIALLY_SETTLED', 'UNSETTLED')
        ),
    source_currency TEXT,
    source_amount_picos BIGINT,
    account_currency TEXT NOT NULL
        CONSTRAINT chk_credit_settlement_currency CHECK (account_currency IN ('CNY', 'USD')),
    converted_amount_picos BIGINT,
    credit_transaction_id BIGINT UNIQUE
        REFERENCES credit_transaction(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    unknown_exposure_delta BIGINT NOT NULL
        CONSTRAINT chk_credit_settlement_unknown CHECK (unknown_exposure_delta BETWEEN 0 AND 1),
    failure_reason TEXT,
    created_at BIGINT NOT NULL CONSTRAINT chk_credit_settlement_created CHECK (created_at >= 0),
    CONSTRAINT chk_credit_settlement_amounts CHECK (
        (source_amount_picos IS NULL OR source_amount_picos >= 0)
        AND (converted_amount_picos IS NULL OR converted_amount_picos >= 0)
        AND (
            (converted_amount_picos IS NULL AND credit_transaction_id IS NULL)
            OR converted_amount_picos = 0
            OR credit_transaction_id IS NOT NULL
        )
    )
);

CREATE TRIGGER cost_fact_reject_update BEFORE UPDATE ON cost_fact
BEGIN SELECT RAISE(ABORT, 'cost_fact is append-only'); END;
CREATE TRIGGER cost_fact_reject_delete BEFORE DELETE ON cost_fact
BEGIN SELECT RAISE(ABORT, 'cost_fact is append-only'); END;
CREATE TRIGGER cost_fact_line_reject_update BEFORE UPDATE ON cost_fact_line
BEGIN SELECT RAISE(ABORT, 'cost_fact_line is append-only'); END;
CREATE TRIGGER cost_fact_line_reject_delete BEFORE DELETE ON cost_fact_line
BEGIN SELECT RAISE(ABORT, 'cost_fact_line is append-only'); END;
CREATE TRIGGER cost_fact_issue_reject_update BEFORE UPDATE ON cost_fact_issue
BEGIN SELECT RAISE(ABORT, 'cost_fact_issue is append-only'); END;
CREATE TRIGGER cost_fact_issue_reject_delete BEFORE DELETE ON cost_fact_issue
BEGIN SELECT RAISE(ABORT, 'cost_fact_issue is append-only'); END;
CREATE TRIGGER reported_cost_evidence_reject_update BEFORE UPDATE ON reported_cost_evidence
BEGIN SELECT RAISE(ABORT, 'reported_cost_evidence is append-only'); END;
CREATE TRIGGER reported_cost_evidence_reject_delete BEFORE DELETE ON reported_cost_evidence
BEGIN SELECT RAISE(ABORT, 'reported_cost_evidence is append-only'); END;
CREATE TRIGGER credit_transaction_reject_update BEFORE UPDATE ON credit_transaction
BEGIN SELECT RAISE(ABORT, 'credit_transaction is append-only'); END;
CREATE TRIGGER credit_transaction_reject_delete BEFORE DELETE ON credit_transaction
BEGIN SELECT RAISE(ABORT, 'credit_transaction is append-only'); END;
CREATE TRIGGER credit_operation_receipt_reject_update BEFORE UPDATE ON credit_operation_receipt
BEGIN SELECT RAISE(ABORT, 'credit_operation_receipt is append-only'); END;
CREATE TRIGGER credit_operation_receipt_reject_delete BEFORE DELETE ON credit_operation_receipt
BEGIN SELECT RAISE(ABORT, 'credit_operation_receipt is append-only'); END;
CREATE TRIGGER credit_settlement_reject_update BEFORE UPDATE ON credit_settlement
BEGIN SELECT RAISE(ABORT, 'credit_settlement is append-only'); END;
CREATE TRIGGER credit_settlement_reject_delete BEFORE DELETE ON credit_settlement
BEGIN SELECT RAISE(ABORT, 'credit_settlement is append-only'); END;
CREATE TRIGGER credit_plan_version_reject_update BEFORE UPDATE ON credit_replenishment_plan_version
BEGIN SELECT RAISE(ABORT, 'credit_replenishment_plan_version is append-only'); END;
CREATE TRIGGER credit_plan_version_reject_delete BEFORE DELETE ON credit_replenishment_plan_version
BEGIN SELECT RAISE(ABORT, 'credit_replenishment_plan_version is append-only'); END;
CREATE TRIGGER credit_cycle_reject_update BEFORE UPDATE ON credit_replenishment_cycle
BEGIN SELECT RAISE(ABORT, 'credit_replenishment_cycle is append-only'); END;
CREATE TRIGGER credit_cycle_reject_delete BEFORE DELETE ON credit_replenishment_cycle
BEGIN SELECT RAISE(ABORT, 'credit_replenishment_cycle is append-only'); END;
CREATE TRIGGER fx_observation_reject_update BEFORE UPDATE ON fx_rate_observation
BEGIN SELECT RAISE(ABORT, 'fx_rate_observation is append-only'); END;
CREATE TRIGGER fx_observation_reject_delete BEFORE DELETE ON fx_rate_observation
BEGIN SELECT RAISE(ABORT, 'fx_rate_observation is append-only'); END;
CREATE TRIGGER fx_fact_reject_update BEFORE UPDATE ON fx_rate_fact
BEGIN SELECT RAISE(ABORT, 'fx_rate_fact is append-only'); END;
CREATE TRIGGER fx_fact_reject_delete BEFORE DELETE ON fx_rate_fact
BEGIN SELECT RAISE(ABORT, 'fx_rate_fact is append-only'); END;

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
            rating_status IS NULL
            AND context_state IS NULL AND rate_card_id IS NULL
            AND rate_card_version_id IS NULL AND rate_card_version_number IS NULL
            AND promotion_id IS NULL AND version_currency_code IS NULL
            AND calculated_currency_code IS NULL AND calculated_amount_picos IS NULL
            AND known_subtotal_currency_code IS NULL
            AND known_subtotal_amount_picos IS NULL AND local_currency_code IS NULL
        )
        OR (
            rating_status IN (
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
CREATE INDEX idx_cost_analysis_projection_freshness
    ON cost_analysis_request_projection (source_changed_at, projected_at, request_record_id);

CREATE TABLE cost_analysis_gap_projection (
    request_record_id BIGINT NOT NULL,
    ordinal SMALLINT NOT NULL
        CONSTRAINT chk_cost_analysis_gap_ordinal CHECK (ordinal >= 0),
    projection_epoch BIGINT NOT NULL
        CONSTRAINT chk_cost_analysis_gap_epoch CHECK (projection_epoch > 0),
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
    CONSTRAINT fk_cost_analysis_gap_parent
        FOREIGN KEY (request_record_id)
        REFERENCES cost_analysis_request_projection (request_record_id)
        ON DELETE CASCADE ON UPDATE RESTRICT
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

PRAGMA foreign_keys = ON;
