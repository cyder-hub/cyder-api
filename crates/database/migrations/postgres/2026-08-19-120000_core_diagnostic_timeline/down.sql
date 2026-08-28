-- R4.3 down is intentionally destructive: return to an empty R4.2 evidence
-- shape instead of inventing V1 receipts for V2 envelopes.
DROP TABLE request_evidence_envelope_receipt;

DELETE FROM metric_ingested_request_record;
DELETE FROM metric_request_rollup_minute;
DELETE FROM metric_http_status_rollup_minute;
DELETE FROM metric_cost_rollup_minute;
DELETE FROM api_key_rollup_daily;
DELETE FROM api_key_rollup_monthly;
DELETE FROM request_record;

DROP TABLE request_diagnostic_truncation;
DROP TABLE request_diagnostic_patch_conflict;
DROP TABLE request_diagnostic_patch_rule;
DROP TABLE request_diagnostic_patch_layer;
DROP TABLE request_diagnostic_patch_evaluation;
DROP TABLE request_diagnostic_provider_key;
DROP TABLE request_diagnostic_governance;
DROP TABLE request_diagnostic_acl;
DROP TABLE request_diagnostic_source;
DROP TABLE request_diagnostic_event;

DROP FUNCTION validate_request_diagnostic_patch_rule_kind();
DROP FUNCTION validate_request_diagnostic_fixed_kind();
DROP FUNCTION validate_request_diagnostic_provider_key_kind();
DROP FUNCTION validate_request_diagnostic_governance_kind();
DROP FUNCTION validate_request_diagnostic_acl_kind();
DROP FUNCTION validate_request_diagnostic_source_kind();
DROP FUNCTION reject_request_diagnostic_update();

CREATE TABLE request_evidence_envelope_receipt (
    request_id TEXT PRIMARY KEY
        CONSTRAINT chk_request_evidence_receipt_request_id CHECK (
            request_id ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
        ),
    request_record_id BIGINT NOT NULL UNIQUE
        CONSTRAINT chk_request_evidence_receipt_record_id CHECK (request_record_id > 0),
    schema_version INTEGER NOT NULL
        CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (schema_version = 1),
    content_sha256 TEXT NOT NULL
        CONSTRAINT chk_request_evidence_receipt_sha256 CHECK (
            content_sha256 ~ '^[0-9a-f]{64}$'
        ),
    persisted_at BIGINT NOT NULL
        CONSTRAINT chk_request_evidence_receipt_persisted_at CHECK (persisted_at >= 0),
    CONSTRAINT fk_request_evidence_receipt_record_identity
        FOREIGN KEY (request_id, request_record_id)
        REFERENCES request_record (request_id, record_id)
        ON DELETE CASCADE ON UPDATE RESTRICT
);
