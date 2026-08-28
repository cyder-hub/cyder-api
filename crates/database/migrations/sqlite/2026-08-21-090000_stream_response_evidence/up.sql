-- R4.7 is a deliberate pre-1.0 destructive evidence boundary. Artifact
-- schema v2 and Envelope V5 cannot represent readable streaming prefixes, so
-- request-derived evidence is cleared while management and governance data is
-- retained. Local Artifact objects are not deleted by this migration.
DROP TABLE IF EXISTS request_evidence_envelope_receipt;

DELETE FROM metric_ingested_request_record;
DELETE FROM metric_request_rollup_minute;
DELETE FROM metric_http_status_rollup_minute;
DELETE FROM metric_cost_rollup_minute;
DELETE FROM api_key_rollup_daily;
DELETE FROM api_key_rollup_monthly;
DELETE FROM request_record;

ALTER TABLE request_artifact ADD COLUMN partial_reason TEXT
    CONSTRAINT chk_request_artifact_partial_reason CHECK (
        partial_reason IN (
            'EXECUTION_INTERRUPTED', 'CLIENT_CANCELLED', 'TIMEOUT',
            'BODY_LIMIT_EXCEEDED', 'CAPTURE_CAPACITY_EXHAUSTED',
            'CAPTURE_STORAGE_INTERRUPTED', 'SHUTDOWN_INTERRUPTED'
        )
    );

-- SQLite cannot replace named CHECK constraints. The table is empty above,
-- so update only the closed outcome/reason matrix and force a schema reparse.
PRAGMA writable_schema = ON;
UPDATE sqlite_schema
SET sql = replace(
    replace(
        replace(
            sql,
            'capture_outcome IN (''COMPLETE'', ''FAILED'')',
            'capture_outcome IN (''COMPLETE'', ''PARTIAL'', ''FAILED'')'
        ),
        'capture_outcome = ''COMPLETE''
            AND failure_code IS NULL',
        'capture_outcome IN (''COMPLETE'', ''PARTIAL'')
            AND ((capture_outcome = ''COMPLETE'' AND partial_reason IS NULL)
                OR (capture_outcome = ''PARTIAL'' AND partial_reason IS NOT NULL))
            AND failure_code IS NULL'
    ),
    'capture_outcome = ''FAILED''
            AND failure_code IS NOT NULL',
    'capture_outcome = ''FAILED''
            AND partial_reason IS NULL
            AND failure_code IS NOT NULL'
)
WHERE type = 'table' AND name = 'request_artifact';
PRAGMA writable_schema = RESET;

DROP TRIGGER IF EXISTS validate_request_artifact_initial_insert;
CREATE TRIGGER validate_request_artifact_initial_insert
BEFORE INSERT ON request_artifact
WHEN NEW.object_state_updated_at <> NEW.captured_at
    OR NEW.last_verified_at IS NOT NULL
    OR (NEW.capture_outcome IN ('COMPLETE', 'PARTIAL')
        AND NEW.object_state <> 'PRESENT')
    OR (NEW.capture_outcome = 'FAILED' AND NEW.object_state <> 'NOT_CREATED')
BEGIN
    SELECT RAISE(ABORT, 'request_artifact initial lifecycle state is invalid');
END;

DROP TRIGGER IF EXISTS reject_request_artifact_initial_update;
CREATE TRIGGER reject_request_artifact_initial_update
BEFORE UPDATE ON request_artifact
WHEN OLD.request_record_id IS NOT NEW.request_record_id
    OR OLD.artifact_kind IS NOT NEW.artifact_kind
    OR OLD.capture_outcome IS NOT NEW.capture_outcome
    OR OLD.partial_reason IS NOT NEW.partial_reason
    OR OLD.failure_code IS NOT NEW.failure_code
    OR OLD.body_representation IS NOT NEW.body_representation
    OR OLD.storage_format IS NOT NEW.storage_format
    OR OLD.content_type IS NOT NEW.content_type
    OR OLD.content_encoding IS NOT NEW.content_encoding
    OR OLD.original_size_bytes IS NOT NEW.original_size_bytes
    OR OLD.stored_size_bytes IS NOT NEW.stored_size_bytes
    OR OLD.content_sha256 IS NOT NEW.content_sha256
    OR OLD.object_sha256 IS NOT NEW.object_sha256
    OR OLD.storage_backend IS NOT NEW.storage_backend
    OR OLD.object_key IS NOT NEW.object_key
    OR OLD.captured_at IS NOT NEW.captured_at
BEGIN
    SELECT RAISE(ABORT, 'request_artifact initial manifest is immutable');
END;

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
        CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (schema_version = 6),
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
    persisted_at BIGINT NOT NULL
        CONSTRAINT chk_request_evidence_receipt_persisted_at CHECK (persisted_at >= 0),
    CONSTRAINT fk_request_evidence_receipt_record_identity
        FOREIGN KEY (request_id, request_record_id)
        REFERENCES request_record (request_id, record_id)
        ON DELETE CASCADE ON UPDATE RESTRICT
);
