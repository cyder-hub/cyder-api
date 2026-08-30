PRAGMA foreign_keys = OFF;

CREATE TABLE request_evidence_envelope_receipt_r51_down (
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

INSERT INTO request_evidence_envelope_receipt_r51_down (
    request_id, request_record_id, schema_version, content_sha256,
    diagnostic_event_count, artifact_count, usage_fact_present,
    cost_fact_present, credit_settlement_present, credit_transaction_count,
    persisted_at
)
SELECT
    request_id, request_record_id, schema_version, content_sha256,
    diagnostic_event_count, artifact_count, usage_fact_present,
    cost_fact_present, credit_settlement_present, credit_transaction_count,
    persisted_at
FROM request_evidence_envelope_receipt;

DROP TABLE request_evidence_envelope_receipt;
ALTER TABLE request_evidence_envelope_receipt_r51_down
    RENAME TO request_evidence_envelope_receipt;

DELETE FROM api_key_acl_rule WHERE scope = 'LOGICAL_MODEL';

CREATE TABLE api_key_acl_rule_r51_down (
    id BIGINT PRIMARY KEY NOT NULL,
    api_key_id BIGINT NOT NULL,
    effect TEXT NOT NULL CHECK (effect IN ('ALLOW', 'DENY')),
    scope TEXT NOT NULL CHECK (scope IN ('PROVIDER', 'MODEL')),
    provider_id BIGINT,
    model_id BIGINT,
    priority INTEGER NOT NULL DEFAULT 0,
    is_enabled BOOLEAN NOT NULL DEFAULT true,
    description TEXT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    deleted_at BIGINT,
    CONSTRAINT fk_api_key_acl_rule_api_key_id
        FOREIGN KEY (api_key_id) REFERENCES api_key (id)
            ON DELETE CASCADE
            ON UPDATE CASCADE,
    CONSTRAINT fk_api_key_acl_rule_provider_id
        FOREIGN KEY (provider_id) REFERENCES provider (id)
            ON DELETE SET NULL
            ON UPDATE CASCADE,
    CONSTRAINT fk_api_key_acl_rule_model_id
        FOREIGN KEY (model_id) REFERENCES model (id)
            ON DELETE SET NULL
            ON UPDATE CASCADE,
    CONSTRAINT chk_api_key_acl_rule_scope_ids CHECK (
        (scope = 'PROVIDER' AND provider_id IS NOT NULL AND model_id IS NULL) OR
        (scope = 'MODEL' AND model_id IS NOT NULL)
    ),
    CONSTRAINT chk_api_key_acl_rule_timestamps CHECK (updated_at >= created_at)
);

INSERT INTO api_key_acl_rule_r51_down (
    id, api_key_id, effect, scope, provider_id, model_id, priority,
    is_enabled, description, created_at, updated_at, deleted_at
)
SELECT
    id, api_key_id, effect, scope, provider_id, model_id, priority,
    is_enabled, description, created_at, updated_at, deleted_at
FROM api_key_acl_rule;

DROP TABLE api_key_acl_rule;
ALTER TABLE api_key_acl_rule_r51_down RENAME TO api_key_acl_rule;

CREATE UNIQUE INDEX idx_api_key_acl_rule_logical_key
    ON api_key_acl_rule (api_key_id, effect, scope, provider_id, model_id)
    WHERE deleted_at IS NULL AND is_enabled = true;

CREATE INDEX idx_api_key_acl_rule_api_key_id
    ON api_key_acl_rule (api_key_id, priority);

ALTER TABLE request_record DROP COLUMN logical_model_revision;
ALTER TABLE request_record DROP COLUMN logical_model_name_snapshot;
ALTER TABLE request_record DROP COLUMN logical_model_id;

DROP TABLE logical_model;

PRAGMA foreign_keys = ON;
PRAGMA foreign_key_check;
