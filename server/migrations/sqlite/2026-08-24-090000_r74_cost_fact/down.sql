-- The R7.4 evidence epoch reset is irreversible. This down migration removes
-- only the new schema; it cannot recreate deleted request-derived rows.
DROP TRIGGER reported_cost_evidence_reject_delete;
DROP TRIGGER reported_cost_evidence_reject_update;
DROP TRIGGER cost_fact_issue_reject_delete;
DROP TRIGGER cost_fact_issue_reject_update;
DROP TRIGGER cost_fact_line_reject_delete;
DROP TRIGGER cost_fact_line_reject_update;
DROP TRIGGER cost_fact_reject_delete;
DROP TRIGGER cost_fact_reject_update;

DROP TABLE reported_cost_evidence;
DROP TABLE cost_fact_issue;
DROP TABLE cost_fact_line;
DROP TABLE cost_fact;
DROP TABLE promotion;

ALTER TABLE upstream_source DROP COLUMN reported_cost_profile;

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
        CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (schema_version = 9),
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
