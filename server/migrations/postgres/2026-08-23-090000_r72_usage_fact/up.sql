-- R7.2 is a deliberate destructive cutover. Diesel migration history is not
-- part of this explicit application-table target set.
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
    request_artifact,
    request_evidence_envelope_receipt,
    request_diagnostic_event,
    metric_ingested_request_record,
    metric_request_rollup_minute,
    metric_http_status_rollup_minute,
    request_record,
    api_key_rollup_daily,
    api_key_rollup_monthly,
    api_key_acl_rule,
    request_patch_rule,
    request_patch_variant,
    model_source_binding,
    provider_api_key,
    model,
    upstream_source,
    provider,
    api_key,
    manager_auth_instance,
    manager_totp_recovery_code,
    manager_credential
RESTART IDENTITY CASCADE;

DROP TABLE request_evidence_envelope_receipt;
DROP TABLE metric_request_rollup_minute;
DROP TABLE api_key_rollup_daily;
DROP TABLE api_key_rollup_monthly;

CREATE TYPE upstream_outcome_enum AS ENUM (
    'NOT_DISPATCHED', 'SUCCEEDED', 'FAILED', 'INDETERMINATE'
);

ALTER TABLE request_record
    DROP CONSTRAINT chk_request_record_usage_summary,
    DROP CONSTRAINT chk_request_record_models_list,
    DROP COLUMN total_input_tokens,
    DROP COLUMN total_output_tokens,
    DROP COLUMN input_text_tokens,
    DROP COLUMN output_text_tokens,
    DROP COLUMN input_image_tokens,
    DROP COLUMN output_image_tokens,
    DROP COLUMN cache_read_tokens,
    DROP COLUMN cache_write_tokens,
    DROP COLUMN reasoning_tokens,
    DROP COLUMN total_tokens,
    ADD COLUMN upstream_outcome upstream_outcome_enum NOT NULL,
    ADD CONSTRAINT chk_request_record_upstream_outcome CHECK (
        (upstream_outcome = 'NOT_DISPATCHED' AND upstream_request_sent_after_ms IS NULL)
        OR (upstream_outcome <> 'NOT_DISPATCHED' AND upstream_request_sent_after_ms IS NOT NULL)
    ),
    ADD CONSTRAINT chk_request_record_models_list CHECK (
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
    );

CREATE TABLE usage_fact (
    request_record_id BIGINT PRIMARY KEY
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
            AND (token_output_source = 0
                 OR reasoning_output_tokens_quantity <= token_output_quantity)
        )
    ),
    CONSTRAINT chk_usage_fact_image_output_parent CHECK (
        image_output_tokens_quantity IS NULL
        OR (
            token_output_source IS NOT NULL
            AND (token_output_source = 0
                 OR image_output_tokens_quantity <= token_output_quantity)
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

CREATE OR REPLACE FUNCTION reject_usage_fact_update() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'usage_fact is immutable';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER usage_fact_reject_update
BEFORE UPDATE ON usage_fact
FOR EACH ROW EXECUTE FUNCTION reject_usage_fact_update();

CREATE INDEX idx_usage_fact_known_token_lower_bound
ON usage_fact ((
    COALESCE(token_uncached_input_quantity, 0)
    + COALESCE(token_cache_write_quantity, 0)
    + COALESCE(token_cache_read_quantity, 0)
    + COALESCE(token_output_quantity, 0)
));

CREATE TABLE request_evidence_envelope_receipt (
    request_id TEXT PRIMARY KEY
        CONSTRAINT chk_request_evidence_receipt_request_id CHECK (
            request_id ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
        ),
    request_record_id BIGINT NOT NULL UNIQUE
        CONSTRAINT chk_request_evidence_receipt_record_id CHECK (request_record_id > 0),
    schema_version INTEGER NOT NULL
        CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (schema_version = 9),
    content_sha256 TEXT NOT NULL
        CONSTRAINT chk_request_evidence_receipt_sha256 CHECK (
            content_sha256 ~ '^[0-9a-f]{64}$'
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

ALTER TABLE request_diagnostic_event
    DROP CONSTRAINT chk_request_diagnostic_event_scope,
    DROP CONSTRAINT chk_request_diagnostic_event_kind,
    DROP CONSTRAINT chk_request_diagnostic_event_schema,
    DROP CONSTRAINT chk_request_diagnostic_event_scope_kind,
    ADD CONSTRAINT chk_request_diagnostic_event_scope CHECK (scope IN (
        'SOURCE', 'API_KEY_ACL', 'API_KEY_GOVERNANCE', 'PROVIDER_KEY',
        'REQUEST_PATCH', 'TRANSFORM', 'EVIDENCE', 'USAGE'
    )),
    ADD CONSTRAINT chk_request_diagnostic_event_kind CHECK (kind IN (
        'SOURCE_SELECTED', 'SOURCE_SELECTION_FAILED',
        'ACL_ALLOWED', 'ACL_DENIED',
        'GOVERNANCE_ADMITTED', 'GOVERNANCE_REJECTED', 'GOVERNANCE_FAILED',
        'PROVIDER_KEY_SELECTED', 'PROVIDER_KEY_SELECTION_FAILED',
        'PATCH_EVALUATED', 'PATCH_LAYER', 'PATCH_RULE_APPLIED',
        'PATCH_RULE_OVERRIDDEN', 'PATCH_CONFLICT',
        'TRANSFORM_SEGMENT_SUMMARIZED', 'TRANSFORM_ISSUE_GROUPED',
        'COLLECTION_TRUNCATED', 'USAGE_OBSERVATION_DEGRADED'
    )),
    ADD CONSTRAINT chk_request_diagnostic_event_schema CHECK (event_schema_version = 3),
    ADD CONSTRAINT chk_request_diagnostic_event_scope_kind CHECK (
        (scope = 'SOURCE' AND kind IN ('SOURCE_SELECTED', 'SOURCE_SELECTION_FAILED'))
        OR (scope = 'API_KEY_ACL' AND kind IN ('ACL_ALLOWED', 'ACL_DENIED'))
        OR (scope = 'API_KEY_GOVERNANCE' AND kind IN (
            'GOVERNANCE_ADMITTED', 'GOVERNANCE_REJECTED', 'GOVERNANCE_FAILED'
        ))
        OR (scope = 'PROVIDER_KEY' AND kind IN (
            'PROVIDER_KEY_SELECTED', 'PROVIDER_KEY_SELECTION_FAILED'
        ))
        OR (scope = 'REQUEST_PATCH' AND kind IN (
            'PATCH_EVALUATED', 'PATCH_LAYER', 'PATCH_RULE_APPLIED',
            'PATCH_RULE_OVERRIDDEN', 'PATCH_CONFLICT'
        ))
        OR (scope = 'TRANSFORM' AND kind IN (
            'TRANSFORM_SEGMENT_SUMMARIZED', 'TRANSFORM_ISSUE_GROUPED'
        ))
        OR (scope = 'EVIDENCE' AND kind = 'COLLECTION_TRUNCATED')
        OR (scope = 'USAGE' AND kind = 'USAGE_OBSERVATION_DEGRADED')
    );

CREATE TABLE request_diagnostic_usage (
    event_id BIGINT PRIMARY KEY
        REFERENCES request_diagnostic_event(event_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    reason TEXT NOT NULL CHECK (reason IN (
        'EXPECTED_FIELD_MISSING', 'MALFORMED_VALUE', 'ARITHMETIC_OVERFLOW',
        'COMPONENT_CONFLICT', 'SNAPSHOT_REGRESSION', 'TERMINAL_USAGE_NOT_OBSERVED'
    )),
    affected_fields BIGINT NOT NULL CHECK (affected_fields BETWEEN 1 AND 1023)
);

CREATE OR REPLACE FUNCTION validate_request_diagnostic_usage_insert() RETURNS trigger AS $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM request_diagnostic_event e
        WHERE e.event_id = NEW.event_id
          AND e.scope = 'USAGE'
          AND e.kind = 'USAGE_OBSERVATION_DEGRADED'
    ) THEN
        RAISE EXCEPTION 'request_diagnostic_usage kind mismatch';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER validate_request_diagnostic_usage_kind
BEFORE INSERT ON request_diagnostic_usage
FOR EACH ROW EXECUTE FUNCTION validate_request_diagnostic_usage_insert();

CREATE TRIGGER reject_request_diagnostic_usage_update
BEFORE UPDATE ON request_diagnostic_usage
FOR EACH ROW EXECUTE FUNCTION reject_request_diagnostic_update();

CREATE TABLE api_key_rollup_daily (
    api_key_id BIGINT NOT NULL REFERENCES api_key(id) ON DELETE CASCADE ON UPDATE CASCADE,
    day_bucket BIGINT NOT NULL,
    request_count BIGINT NOT NULL DEFAULT 0,
    known_token_lower_bound BIGINT NOT NULL DEFAULT 0,
    token_usage_gap_count BIGINT NOT NULL DEFAULT 0,
    last_request_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (api_key_id, day_bucket),
    CONSTRAINT chk_api_key_rollup_daily_non_negative CHECK (
        request_count >= 0 AND known_token_lower_bound >= 0 AND token_usage_gap_count >= 0
    ),
    CONSTRAINT chk_api_key_rollup_daily_gap_count CHECK (token_usage_gap_count <= request_count),
    CONSTRAINT chk_api_key_rollup_daily_timestamps CHECK (updated_at >= created_at)
);
CREATE INDEX idx_api_key_rollup_daily_bucket
    ON api_key_rollup_daily (day_bucket, api_key_id);

CREATE TABLE api_key_rollup_monthly (
    api_key_id BIGINT NOT NULL REFERENCES api_key(id) ON DELETE CASCADE ON UPDATE CASCADE,
    month_bucket BIGINT NOT NULL,
    request_count BIGINT NOT NULL DEFAULT 0,
    known_token_lower_bound BIGINT NOT NULL DEFAULT 0,
    token_usage_gap_count BIGINT NOT NULL DEFAULT 0,
    last_request_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (api_key_id, month_bucket),
    CONSTRAINT chk_api_key_rollup_monthly_non_negative CHECK (
        request_count >= 0 AND known_token_lower_bound >= 0 AND token_usage_gap_count >= 0
    ),
    CONSTRAINT chk_api_key_rollup_monthly_gap_count CHECK (token_usage_gap_count <= request_count),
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
