-- R4.4 down is destructive and restores the empty R4.3 Event V1 / Envelope V2 shape.
-- are cleared instead of guessed or converted.
DROP TABLE IF EXISTS request_evidence_envelope_receipt;

DELETE FROM metric_ingested_request_record;
DELETE FROM metric_request_rollup_minute;
DELETE FROM metric_http_status_rollup_minute;
DELETE FROM metric_cost_rollup_minute;
DELETE FROM api_key_rollup_daily;
DELETE FROM api_key_rollup_monthly;
DELETE FROM request_record;

DROP TABLE IF EXISTS request_diagnostic_transform_issue;
DROP TABLE IF EXISTS request_diagnostic_transform_segment;
DROP TABLE IF EXISTS request_diagnostic_truncation;
DROP TABLE IF EXISTS request_diagnostic_patch_conflict;
DROP TABLE IF EXISTS request_diagnostic_patch_rule;
DROP TABLE IF EXISTS request_diagnostic_patch_layer;
DROP TABLE IF EXISTS request_diagnostic_patch_evaluation;
DROP TABLE IF EXISTS request_diagnostic_provider_key;
DROP TABLE IF EXISTS request_diagnostic_governance;
DROP TABLE IF EXISTS request_diagnostic_acl;
DROP TABLE IF EXISTS request_diagnostic_source;
DROP TABLE IF EXISTS request_diagnostic_event;

-- Preserve exact client correlation plus the list's keyset order for databases
-- that applied R4.1 before this index was part of its clean-install schema.
CREATE INDEX IF NOT EXISTS idx_request_record_client_request_time
    ON request_record (client_request_id, received_at DESC, record_id DESC)
    WHERE client_request_id IS NOT NULL;

CREATE TABLE request_diagnostic_event (
    event_id INTEGER PRIMARY KEY AUTOINCREMENT,
    request_id TEXT NOT NULL
        CONSTRAINT chk_request_diagnostic_event_request_id CHECK (
            length(request_id) = 36
            AND request_id = lower(request_id)
            AND substr(request_id, 9, 1) = '-'
            AND substr(request_id, 14, 1) = '-'
            AND substr(request_id, 19, 1) = '-'
            AND substr(request_id, 24, 1) = '-'
            AND length(replace(request_id, '-', '')) = 32
            AND replace(request_id, '-', '') NOT GLOB '*[^0-9a-f]*'
        ),
    request_record_id BIGINT NOT NULL
        CONSTRAINT chk_request_diagnostic_event_record_id CHECK (request_record_id > 0),
    sequence INTEGER NOT NULL
        CONSTRAINT chk_request_diagnostic_event_sequence CHECK (sequence BETWEEN 1 AND 256),
    scope TEXT NOT NULL
        CONSTRAINT chk_request_diagnostic_event_scope CHECK (scope IN (
            'SOURCE', 'API_KEY_ACL', 'API_KEY_GOVERNANCE',
            'PROVIDER_KEY', 'REQUEST_PATCH', 'EVIDENCE'
        )),
    stage TEXT NOT NULL
        CONSTRAINT chk_request_diagnostic_event_stage CHECK (stage IN (
            'receive', 'authentication', 'parse', 'capability', 'patch',
            'transform', 'materialize', 'governance', 'connect',
            'upstream_response', 'downstream_send'
        )),
    kind TEXT NOT NULL
        CONSTRAINT chk_request_diagnostic_event_kind CHECK (kind IN (
            'SOURCE_SELECTED', 'SOURCE_SELECTION_FAILED',
            'ACL_ALLOWED', 'ACL_DENIED',
            'GOVERNANCE_ADMITTED', 'GOVERNANCE_REJECTED', 'GOVERNANCE_FAILED',
            'PROVIDER_KEY_SELECTED', 'PROVIDER_KEY_SELECTION_FAILED',
            'PATCH_EVALUATED', 'PATCH_LAYER', 'PATCH_RULE_APPLIED',
            'PATCH_RULE_OVERRIDDEN', 'PATCH_CONFLICT', 'COLLECTION_TRUNCATED'
        )),
    event_schema_version INTEGER NOT NULL
        CONSTRAINT chk_request_diagnostic_event_schema CHECK (event_schema_version = 1),
    occurred_after_ms BIGINT NOT NULL
        CONSTRAINT chk_request_diagnostic_event_occurred CHECK (occurred_after_ms >= 0),
    summary TEXT NOT NULL,
    summary_truncated BOOLEAN NOT NULL,
    summary_original_bytes BIGINT NOT NULL,
    CONSTRAINT chk_request_diagnostic_event_summary CHECK (
        summary_truncated IN (0, 1)
        AND length(CAST(summary AS BLOB)) <= 512
        AND summary_original_bytes >= length(CAST(summary AS BLOB))
        AND (
            (summary_truncated = 0 AND summary_original_bytes = length(CAST(summary AS BLOB)))
            OR (summary_truncated = 1 AND summary_original_bytes > length(CAST(summary AS BLOB)))
        )
    ),
    CONSTRAINT chk_request_diagnostic_event_scope_kind CHECK (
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
        OR (scope = 'EVIDENCE' AND kind = 'COLLECTION_TRUNCATED')
    ),
    CONSTRAINT uq_request_diagnostic_event_record_sequence
        UNIQUE (request_record_id, sequence),
    CONSTRAINT fk_request_diagnostic_event_record_identity
        FOREIGN KEY (request_id, request_record_id)
        REFERENCES request_record (request_id, record_id)
        ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE INDEX ix_request_diagnostic_event_request_sequence
    ON request_diagnostic_event (request_id, sequence);

CREATE TABLE request_diagnostic_source (
    event_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_diagnostic_event(event_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    selected BOOLEAN NOT NULL CHECK (selected IN (0, 1)),
    selection_mode TEXT NOT NULL CHECK (selection_mode IN ('INHERIT_ALL', 'EXPLICIT')),
    downstream_protocol TEXT NOT NULL CHECK (
        downstream_protocol IN ('OPENAI', 'RESPONSES', 'ANTHROPIC', 'GEMINI')
    ),
    selection_reason TEXT CHECK (selection_reason IN (
        'PROTOCOL_MATCH', 'PROVIDER_DEFAULT_TRANSFORM', 'MODEL_DEFAULT_TRANSFORM'
    )),
    selection_failure TEXT CHECK (selection_failure IN (
        'INVALID_MODE_BINDING_STATE', 'BINDING_PROVIDER_MISMATCH',
        'BINDING_SOURCE_MISSING', 'DUPLICATE_SOURCE', 'DUPLICATE_DEFAULT',
        'EXPLICIT_EMPTY', 'NO_ENABLED_SOURCE', 'NO_PROTOCOL_MATCH',
        'PROVIDER_DEFAULT_MISSING', 'PROVIDER_DEFAULT_UNAVAILABLE',
        'MODEL_DEFAULT_MISSING', 'MODEL_DEFAULT_UNAVAILABLE'
    )),
    source_id BIGINT,
    total_count BIGINT NOT NULL CHECK (total_count >= 0),
    eligible_count BIGINT NOT NULL CHECK (eligible_count >= 0 AND eligible_count <= total_count),
    protocol_match_count BIGINT NOT NULL CHECK (
        protocol_match_count >= 0 AND protocol_match_count <= eligible_count
    ),
    CONSTRAINT chk_request_diagnostic_source_outcome CHECK (
        (
            selected = 1 AND source_id IS NOT NULL AND source_id > 0 AND selection_reason IS NOT NULL
            AND selection_failure IS NULL AND eligible_count > 0
            AND (selection_reason <> 'PROTOCOL_MATCH' OR protocol_match_count > 0)
        ) OR (
            selected = 0 AND source_id IS NULL AND selection_reason IS NULL
            AND selection_failure IS NOT NULL
        )
    )
);

CREATE TABLE request_diagnostic_acl (
    event_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_diagnostic_event(event_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    allowed BOOLEAN NOT NULL CHECK (allowed IN (0, 1)),
    decision_origin TEXT NOT NULL CHECK (decision_origin IN ('RULE', 'DEFAULT')),
    effect TEXT NOT NULL CHECK (effect IN ('ALLOW', 'DENY')),
    rule_id BIGINT,
    rule_scope TEXT CHECK (rule_scope IN ('PROVIDER', 'MODEL')),
    CONSTRAINT chk_request_diagnostic_acl_effect CHECK (
        (allowed = 1 AND effect = 'ALLOW') OR (allowed = 0 AND effect = 'DENY')
    ),
    CONSTRAINT chk_request_diagnostic_acl_origin CHECK (
        (decision_origin = 'RULE' AND rule_id IS NOT NULL AND rule_id > 0 AND rule_scope IS NOT NULL)
        OR (decision_origin = 'DEFAULT' AND rule_id IS NULL AND rule_scope IS NULL)
    )
);

CREATE TABLE request_diagnostic_governance (
    event_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_diagnostic_event(event_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    decision TEXT NOT NULL CHECK (decision IN ('ADMITTED', 'REJECTED', 'FAILED')),
    dimension TEXT CHECK (dimension IN (
        'RPM', 'CONCURRENCY', 'DAILY_REQUESTS', 'DAILY_TOKENS',
        'MONTHLY_TOKENS', 'DAILY_BUDGET', 'MONTHLY_BUDGET'
    )),
    limit_value BIGINT,
    observed_value BIGINT,
    currency TEXT,
    retry_after_ms BIGINT,
    failure_kind TEXT CHECK (failure_kind IN ('RUNTIME_STATE_UNAVAILABLE')),
    CONSTRAINT chk_request_diagnostic_governance_outcome CHECK (
        (
            decision = 'ADMITTED' AND dimension IS NULL AND limit_value IS NULL
            AND observed_value IS NULL AND currency IS NULL
            AND retry_after_ms IS NULL AND failure_kind IS NULL
        ) OR (
            decision = 'REJECTED' AND dimension IS NOT NULL
            AND limit_value IS NOT NULL AND limit_value >= 0
            AND observed_value IS NOT NULL AND observed_value >= 0
            AND (retry_after_ms IS NULL OR retry_after_ms >= 0)
            AND failure_kind IS NULL
            AND (
                (dimension IN ('DAILY_BUDGET', 'MONTHLY_BUDGET')
                    AND length(currency) = 3
                    AND currency = upper(currency)
                    AND currency NOT GLOB '*[^A-Z]*')
                OR (dimension NOT IN ('DAILY_BUDGET', 'MONTHLY_BUDGET') AND currency IS NULL)
            )
        ) OR (
            decision = 'FAILED' AND dimension IS NULL AND limit_value IS NULL
            AND observed_value IS NULL AND currency IS NULL
            AND retry_after_ms IS NULL AND failure_kind IS NOT NULL
        )
    )
);

CREATE TABLE request_diagnostic_provider_key (
    event_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_diagnostic_event(event_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    selected BOOLEAN NOT NULL CHECK (selected IN (0, 1)),
    strategy TEXT NOT NULL CHECK (strategy IN ('QUEUE', 'RANDOM')),
    eligible_count BIGINT NOT NULL CHECK (eligible_count >= 0),
    provider_key_id BIGINT,
    failure_kind TEXT CHECK (failure_kind IN ('NO_ENABLED_KEY', 'RUNTIME_STATE_UNAVAILABLE')),
    CONSTRAINT chk_request_diagnostic_provider_key_outcome CHECK (
        (selected = 1 AND eligible_count > 0 AND provider_key_id IS NOT NULL
            AND provider_key_id > 0 AND failure_kind IS NULL)
        OR (
            selected = 0 AND provider_key_id IS NULL AND failure_kind IS NOT NULL
            AND (failure_kind <> 'NO_ENABLED_KEY' OR eligible_count = 0)
        )
    )
);

CREATE TABLE request_diagnostic_patch_evaluation (
    event_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_diagnostic_event(event_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    source_id BIGINT NOT NULL CHECK (source_id > 0),
    model_id BIGINT CHECK (model_id > 0),
    suffix TEXT,
    suffix_truncated BOOLEAN,
    suffix_original_bytes BIGINT,
    executable BOOLEAN NOT NULL CHECK (executable IN (0, 1)),
    relevant_layer_count BIGINT NOT NULL CHECK (relevant_layer_count BETWEEN 0 AND 4),
    applied_count BIGINT NOT NULL CHECK (applied_count >= 0),
    overridden_count BIGINT NOT NULL CHECK (overridden_count >= 0),
    conflict_count BIGINT NOT NULL CHECK (conflict_count >= 0),
    failure_kind TEXT CHECK (failure_kind IN ('CONFLICT', 'INVALID_CONFIGURATION')),
    CONSTRAINT chk_request_diagnostic_patch_evaluation_suffix CHECK (
        (suffix IS NULL AND suffix_truncated IS NULL AND suffix_original_bytes IS NULL)
        OR (
            suffix IS NOT NULL AND suffix_truncated IN (0, 1)
            AND length(CAST(suffix AS BLOB)) <= 1024
            AND suffix_original_bytes >= length(CAST(suffix AS BLOB))
            AND (
                (suffix_truncated = 0 AND suffix_original_bytes = length(CAST(suffix AS BLOB)))
                OR (suffix_truncated = 1 AND suffix_original_bytes > length(CAST(suffix AS BLOB)))
            )
        )
    ),
    CONSTRAINT chk_request_diagnostic_patch_evaluation_outcome CHECK (
        (executable = 1 AND failure_kind IS NULL)
        OR (executable = 0 AND failure_kind IS NOT NULL)
    )
);

CREATE TABLE request_diagnostic_patch_layer (
    event_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_diagnostic_event(event_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    variant_id BIGINT NOT NULL CHECK (variant_id > 0),
    origin TEXT NOT NULL CHECK (origin IN (
        'SOURCE_BASE', 'MODEL_BASE', 'SOURCE_SUFFIX', 'MODEL_SUFFIX'
    )),
    status TEXT NOT NULL CHECK (status IN (
        'EFFECTIVE', 'OVERRIDDEN', 'CONFLICTED', 'MASKED', 'DORMANT'
    )),
    rule_count BIGINT NOT NULL CHECK (rule_count >= 0),
    enabled BOOLEAN NOT NULL CHECK (enabled IN (0, 1)),
    tombstone BOOLEAN NOT NULL CHECK (tombstone IN (0, 1)),
    CONSTRAINT chk_request_diagnostic_patch_layer_state CHECK (
        (tombstone = 1 AND enabled = 0 AND origin = 'MODEL_SUFFIX')
        OR (tombstone = 0 AND enabled = 1)
    )
);

CREATE TABLE request_diagnostic_patch_rule (
    event_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_diagnostic_event(event_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    disposition TEXT NOT NULL CHECK (disposition IN ('APPLIED', 'OVERRIDDEN')),
    variant_id BIGINT NOT NULL CHECK (variant_id > 0),
    rule_id BIGINT NOT NULL CHECK (rule_id > 0),
    origin TEXT NOT NULL CHECK (origin IN (
        'SOURCE_BASE', 'MODEL_BASE', 'SOURCE_SUFFIX', 'MODEL_SUFFIX'
    )),
    placement TEXT NOT NULL CHECK (placement IN ('HEADER', 'QUERY', 'BODY')),
    target TEXT NOT NULL,
    target_truncated BOOLEAN NOT NULL CHECK (target_truncated IN (0, 1)),
    target_original_bytes BIGINT NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('SET', 'REMOVE')),
    application_order BIGINT,
    effective_rule_id BIGINT,
    CONSTRAINT chk_request_diagnostic_patch_rule_target CHECK (
        length(CAST(target AS BLOB)) <= 1024
        AND target_original_bytes >= length(CAST(target AS BLOB))
        AND (
            (target_truncated = 0 AND target_original_bytes = length(CAST(target AS BLOB)))
            OR (target_truncated = 1 AND target_original_bytes > length(CAST(target AS BLOB)))
        )
    ),
    CONSTRAINT chk_request_diagnostic_patch_rule_disposition CHECK (
        (disposition = 'APPLIED' AND application_order IS NOT NULL
            AND application_order > 0 AND effective_rule_id IS NULL)
        OR (disposition = 'OVERRIDDEN' AND application_order IS NULL
            AND effective_rule_id IS NOT NULL AND effective_rule_id > 0)
    )
);

CREATE TABLE request_diagnostic_patch_conflict (
    event_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_diagnostic_event(event_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    lower_variant_id BIGINT NOT NULL CHECK (lower_variant_id > 0),
    lower_rule_id BIGINT NOT NULL CHECK (lower_rule_id > 0),
    lower_origin TEXT NOT NULL CHECK (lower_origin IN (
        'SOURCE_BASE', 'MODEL_BASE', 'SOURCE_SUFFIX', 'MODEL_SUFFIX'
    )),
    higher_variant_id BIGINT NOT NULL CHECK (higher_variant_id > 0),
    higher_rule_id BIGINT NOT NULL CHECK (higher_rule_id > 0),
    higher_origin TEXT NOT NULL CHECK (higher_origin IN (
        'SOURCE_BASE', 'MODEL_BASE', 'SOURCE_SUFFIX', 'MODEL_SUFFIX'
    )),
    placement TEXT NOT NULL CHECK (placement = 'BODY'),
    lower_target TEXT NOT NULL,
    lower_target_truncated BOOLEAN NOT NULL CHECK (lower_target_truncated IN (0, 1)),
    lower_target_original_bytes BIGINT NOT NULL,
    higher_target TEXT NOT NULL,
    higher_target_truncated BOOLEAN NOT NULL CHECK (higher_target_truncated IN (0, 1)),
    higher_target_original_bytes BIGINT NOT NULL,
    target_relation TEXT NOT NULL CHECK (target_relation IN (
        'EQUAL', 'LOWER_ANCESTOR_OF_HIGHER', 'LOWER_DESCENDANT_OF_HIGHER'
    )),
    CONSTRAINT chk_request_diagnostic_patch_conflict_lower_target CHECK (
        length(CAST(lower_target AS BLOB)) <= 1024
        AND lower_target_original_bytes >= length(CAST(lower_target AS BLOB))
        AND (
            (lower_target_truncated = 0
                AND lower_target_original_bytes = length(CAST(lower_target AS BLOB)))
            OR (lower_target_truncated = 1
                AND lower_target_original_bytes > length(CAST(lower_target AS BLOB)))
        )
    ),
    CONSTRAINT chk_request_diagnostic_patch_conflict_higher_target CHECK (
        length(CAST(higher_target AS BLOB)) <= 1024
        AND higher_target_original_bytes >= length(CAST(higher_target AS BLOB))
        AND (
            (higher_target_truncated = 0
                AND higher_target_original_bytes = length(CAST(higher_target AS BLOB)))
            OR (higher_target_truncated = 1
                AND higher_target_original_bytes > length(CAST(higher_target AS BLOB)))
        )
    )
);

CREATE TABLE request_diagnostic_truncation (
    event_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES request_diagnostic_event(event_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    event_limit BIGINT NOT NULL CHECK (event_limit = 256),
    observed BIGINT NOT NULL CHECK (observed >= 0),
    recorded BIGINT NOT NULL CHECK (recorded BETWEEN 0 AND 255),
    omitted BIGINT NOT NULL CHECK (omitted > 0),
    omitted_applied BIGINT NOT NULL CHECK (omitted_applied >= 0),
    omitted_overridden BIGINT NOT NULL CHECK (omitted_overridden >= 0),
    omitted_conflict BIGINT NOT NULL CHECK (omitted_conflict >= 0),
    CONSTRAINT chk_request_diagnostic_truncation_counts CHECK (
        recorded + omitted = observed
        AND omitted_applied + omitted_overridden + omitted_conflict <= omitted
        AND recorded + 1 <= event_limit
    )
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
        CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (schema_version = 2),
    content_sha256 TEXT NOT NULL
        CONSTRAINT chk_request_evidence_receipt_sha256 CHECK (
            length(content_sha256) = 64
            AND content_sha256 = lower(content_sha256)
            AND content_sha256 NOT GLOB '*[^0-9a-f]*'
        ),
    diagnostic_event_count INTEGER NOT NULL
        CONSTRAINT chk_request_evidence_receipt_event_count CHECK (
            diagnostic_event_count BETWEEN 0 AND 256
        ),
    persisted_at BIGINT NOT NULL
        CONSTRAINT chk_request_evidence_receipt_persisted_at CHECK (persisted_at >= 0),
    CONSTRAINT fk_request_evidence_receipt_record_identity
        FOREIGN KEY (request_id, request_record_id)
        REFERENCES request_record (request_id, record_id)
        ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE TRIGGER reject_request_diagnostic_event_update
BEFORE UPDATE ON request_diagnostic_event
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_event is immutable');
END;

CREATE TRIGGER validate_request_diagnostic_source_kind
BEFORE INSERT ON request_diagnostic_source
WHEN NOT EXISTS (
    SELECT 1 FROM request_diagnostic_event e
    WHERE e.event_id = NEW.event_id
      AND e.kind = CASE WHEN NEW.selected = 1 THEN 'SOURCE_SELECTED' ELSE 'SOURCE_SELECTION_FAILED' END
)
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_source kind mismatch');
END;

CREATE TRIGGER validate_request_diagnostic_acl_kind
BEFORE INSERT ON request_diagnostic_acl
WHEN NOT EXISTS (
    SELECT 1 FROM request_diagnostic_event e
    WHERE e.event_id = NEW.event_id
      AND e.kind = CASE WHEN NEW.allowed = 1 THEN 'ACL_ALLOWED' ELSE 'ACL_DENIED' END
)
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_acl kind mismatch');
END;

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

CREATE TRIGGER validate_request_diagnostic_provider_key_kind
BEFORE INSERT ON request_diagnostic_provider_key
WHEN NOT EXISTS (
    SELECT 1 FROM request_diagnostic_event e
    WHERE e.event_id = NEW.event_id
      AND e.kind = CASE WHEN NEW.selected = 1
          THEN 'PROVIDER_KEY_SELECTED' ELSE 'PROVIDER_KEY_SELECTION_FAILED' END
)
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_provider_key kind mismatch');
END;

CREATE TRIGGER validate_request_diagnostic_patch_evaluation_kind
BEFORE INSERT ON request_diagnostic_patch_evaluation
WHEN NOT EXISTS (
    SELECT 1 FROM request_diagnostic_event e
    WHERE e.event_id = NEW.event_id AND e.kind = 'PATCH_EVALUATED'
)
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_patch_evaluation kind mismatch');
END;

CREATE TRIGGER validate_request_diagnostic_patch_layer_kind
BEFORE INSERT ON request_diagnostic_patch_layer
WHEN NOT EXISTS (
    SELECT 1 FROM request_diagnostic_event e
    WHERE e.event_id = NEW.event_id AND e.kind = 'PATCH_LAYER'
)
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_patch_layer kind mismatch');
END;

CREATE TRIGGER validate_request_diagnostic_patch_rule_kind
BEFORE INSERT ON request_diagnostic_patch_rule
WHEN NOT EXISTS (
    SELECT 1 FROM request_diagnostic_event e
    WHERE e.event_id = NEW.event_id
      AND e.kind = 'PATCH_RULE_' || NEW.disposition
)
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_patch_rule kind mismatch');
END;

CREATE TRIGGER validate_request_diagnostic_patch_conflict_kind
BEFORE INSERT ON request_diagnostic_patch_conflict
WHEN NOT EXISTS (
    SELECT 1 FROM request_diagnostic_event e
    WHERE e.event_id = NEW.event_id AND e.kind = 'PATCH_CONFLICT'
)
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_patch_conflict kind mismatch');
END;

CREATE TRIGGER validate_request_diagnostic_truncation_kind
BEFORE INSERT ON request_diagnostic_truncation
WHEN NOT EXISTS (
    SELECT 1 FROM request_diagnostic_event e
    WHERE e.event_id = NEW.event_id AND e.kind = 'COLLECTION_TRUNCATED'
)
BEGIN
    SELECT RAISE(ABORT, 'request_diagnostic_truncation kind mismatch');
END;

CREATE TRIGGER reject_request_diagnostic_source_update
BEFORE UPDATE ON request_diagnostic_source BEGIN SELECT RAISE(ABORT, 'request_diagnostic_source is immutable'); END;
CREATE TRIGGER reject_request_diagnostic_acl_update
BEFORE UPDATE ON request_diagnostic_acl BEGIN SELECT RAISE(ABORT, 'request_diagnostic_acl is immutable'); END;
CREATE TRIGGER reject_request_diagnostic_governance_update
BEFORE UPDATE ON request_diagnostic_governance BEGIN SELECT RAISE(ABORT, 'request_diagnostic_governance is immutable'); END;
CREATE TRIGGER reject_request_diagnostic_provider_key_update
BEFORE UPDATE ON request_diagnostic_provider_key BEGIN SELECT RAISE(ABORT, 'request_diagnostic_provider_key is immutable'); END;
CREATE TRIGGER reject_request_diagnostic_patch_evaluation_update
BEFORE UPDATE ON request_diagnostic_patch_evaluation BEGIN SELECT RAISE(ABORT, 'request_diagnostic_patch_evaluation is immutable'); END;
CREATE TRIGGER reject_request_diagnostic_patch_layer_update
BEFORE UPDATE ON request_diagnostic_patch_layer BEGIN SELECT RAISE(ABORT, 'request_diagnostic_patch_layer is immutable'); END;
CREATE TRIGGER reject_request_diagnostic_patch_rule_update
BEFORE UPDATE ON request_diagnostic_patch_rule BEGIN SELECT RAISE(ABORT, 'request_diagnostic_patch_rule is immutable'); END;
CREATE TRIGGER reject_request_diagnostic_patch_conflict_update
BEFORE UPDATE ON request_diagnostic_patch_conflict BEGIN SELECT RAISE(ABORT, 'request_diagnostic_patch_conflict is immutable'); END;
CREATE TRIGGER reject_request_diagnostic_truncation_update
BEFORE UPDATE ON request_diagnostic_truncation BEGIN SELECT RAISE(ABORT, 'request_diagnostic_truncation is immutable'); END;
