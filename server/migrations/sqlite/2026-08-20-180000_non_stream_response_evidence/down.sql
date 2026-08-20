-- R4.6 down is destructive. It restores an empty R4.5 RequestRecord,
-- Artifact schema v1, and Envelope V4 receipt shape without touching Local
-- objects; the existing reconciler owns orphan cleanup after the cutover.
DROP TABLE IF EXISTS request_evidence_envelope_receipt;
DROP TABLE IF EXISTS request_artifact;

DELETE FROM metric_ingested_request_record;
DELETE FROM metric_request_rollup_minute;
DELETE FROM metric_http_status_rollup_minute;
DELETE FROM metric_cost_rollup_minute;
DELETE FROM api_key_rollup_daily;
DELETE FROM api_key_rollup_monthly;
DELETE FROM request_record;

PRAGMA writable_schema = ON;
UPDATE sqlite_schema
SET sql = replace(
    replace(
        sql,
        'actual_response_mode = ''NON_STREAMING'' AND visibility = ''headers_committed''',
        'stream_mode = ''NON_STREAMING'' AND visibility = ''headers_committed'''
    ),
    'actual_response_mode = ''STREAMING''',
    'stream_mode = ''STREAMING'''
)
WHERE type = 'table' AND name = 'request_record';
PRAGMA writable_schema = RESET;

ALTER TABLE request_record DROP COLUMN actual_response_mode;
ALTER TABLE request_record DROP COLUMN downstream_http_status;

CREATE TABLE request_artifact (
    request_record_id BIGINT NOT NULL
        CONSTRAINT chk_request_artifact_record_id CHECK (request_record_id > 0),
    artifact_kind TEXT NOT NULL
        CONSTRAINT chk_request_artifact_kind CHECK (
            artifact_kind IN ('DOWNSTREAM_REQUEST', 'UPSTREAM_REQUEST')
        ),
    capture_outcome TEXT NOT NULL
        CONSTRAINT chk_request_artifact_capture_outcome CHECK (
            capture_outcome IN ('COMPLETE', 'FAILED')
        ),
    failure_code TEXT
        CONSTRAINT chk_request_artifact_failure_code CHECK (
            failure_code IN (
                'BODY_READ_FAILED', 'BODY_LIMIT_EXCEEDED',
                'ITEM_CAPACITY_EXHAUSTED', 'BYTE_CAPACITY_EXHAUSTED',
                'DISK_RESERVE_EXHAUSTED', 'WRITER_UNAVAILABLE',
                'COMPRESSION_FAILED', 'OBJECT_WRITE_FAILED',
                'OBJECT_FINALIZE_FAILED', 'OBJECT_CONFLICT',
                'COMPLETION_TIMEOUT', 'SHUTDOWN_INTERRUPTED'
            )
        ),
    body_representation TEXT NOT NULL
        CONSTRAINT chk_request_artifact_body_representation CHECK (
            body_representation = 'EXACT_APPLICATION_BODY_V1'
        ),
    storage_format TEXT
        CONSTRAINT chk_request_artifact_storage_format CHECK (storage_format = 'GZIP_V1'),
    content_type TEXT NOT NULL
        CONSTRAINT chk_request_artifact_content_type CHECK (
            content_type IN ('JSON', 'TEXT', 'BINARY', 'UNKNOWN')
        ),
    content_encoding TEXT NOT NULL
        CONSTRAINT chk_request_artifact_content_encoding CHECK (
            content_encoding IN ('IDENTITY', 'GZIP', 'OTHER')
        ),
    original_size_bytes BIGINT
        CONSTRAINT chk_request_artifact_original_size CHECK (
            original_size_bytes IS NULL OR original_size_bytes >= 0
        ),
    stored_size_bytes BIGINT
        CONSTRAINT chk_request_artifact_stored_size CHECK (
            stored_size_bytes IS NULL OR stored_size_bytes > 0
        ),
    content_sha256 TEXT
        CONSTRAINT chk_request_artifact_content_sha256 CHECK (
            content_sha256 IS NULL OR (
                length(content_sha256) = 64
                AND content_sha256 = lower(content_sha256)
                AND content_sha256 NOT GLOB '*[^0-9a-f]*'
            )
        ),
    object_sha256 TEXT
        CONSTRAINT chk_request_artifact_object_sha256 CHECK (
            object_sha256 IS NULL OR (
                length(object_sha256) = 64
                AND object_sha256 = lower(object_sha256)
                AND object_sha256 NOT GLOB '*[^0-9a-f]*'
            )
        ),
    storage_backend TEXT
        CONSTRAINT chk_request_artifact_storage_backend CHECK (storage_backend = 'LOCAL'),
    object_key TEXT
        CONSTRAINT chk_request_artifact_object_key CHECK (
            object_key IS NULL OR (
                substr(object_key, 1, 11) = 'objects/v1/'
                AND substr(object_key, 14, 1) = '/'
                AND substr(object_key, 17, 1) = '/'
                AND substr(object_key, 54, 1) = '/'
                AND substr(object_key, 12, 2) = substr(object_key, 18, 2)
                AND substr(object_key, 15, 2) = substr(object_key, 20, 2)
                AND length(substr(object_key, 18, 36)) = 36
                AND substr(object_key, 26, 1) = '-'
                AND substr(object_key, 31, 1) = '-'
                AND substr(object_key, 36, 1) = '-'
                AND substr(object_key, 41, 1) = '-'
                AND length(replace(substr(object_key, 18, 36), '-', '')) = 32
                AND replace(substr(object_key, 18, 36), '-', '') NOT GLOB '*[^0-9a-f]*'
                AND (
                    (artifact_kind = 'DOWNSTREAM_REQUEST'
                        AND length(object_key) = 80
                        AND substr(object_key, 55) = 'downstream-request.body.gz')
                    OR (artifact_kind = 'UPSTREAM_REQUEST'
                        AND length(object_key) = 78
                        AND substr(object_key, 55) = 'upstream-request.body.gz')
                )
            )
        ),
    object_state TEXT NOT NULL
        CONSTRAINT chk_request_artifact_object_state CHECK (
            object_state IN ('PRESENT', 'NOT_CREATED', 'MISSING', 'CORRUPT')
        ),
    captured_at BIGINT NOT NULL
        CONSTRAINT chk_request_artifact_captured_at CHECK (captured_at >= 0),
    object_state_updated_at BIGINT NOT NULL,
    last_verified_at BIGINT,
    CONSTRAINT pk_request_artifact PRIMARY KEY (request_record_id, artifact_kind),
    CONSTRAINT fk_request_artifact_record
        FOREIGN KEY (request_record_id)
        REFERENCES request_record (record_id)
        ON DELETE CASCADE ON UPDATE RESTRICT,
    CONSTRAINT chk_request_artifact_times CHECK (
        object_state_updated_at >= captured_at
        AND (last_verified_at IS NULL OR last_verified_at >= captured_at)
    ),
    CONSTRAINT chk_request_artifact_manifest_state CHECK (
        (
            capture_outcome = 'COMPLETE'
            AND failure_code IS NULL
            AND storage_format = 'GZIP_V1'
            AND original_size_bytes IS NOT NULL
            AND stored_size_bytes IS NOT NULL
            AND content_sha256 IS NOT NULL
            AND object_sha256 IS NOT NULL
            AND storage_backend = 'LOCAL'
            AND object_key IS NOT NULL
            AND object_state IN ('PRESENT', 'MISSING', 'CORRUPT')
        ) OR (
            capture_outcome = 'FAILED'
            AND failure_code IS NOT NULL
            AND storage_format IS NULL
            AND stored_size_bytes IS NULL
            AND content_sha256 IS NULL
            AND object_sha256 IS NULL
            AND storage_backend IS NULL
            AND object_key IS NULL
            AND object_state = 'NOT_CREATED'
            AND last_verified_at IS NULL
            AND (
                (failure_code IN ('BODY_READ_FAILED', 'BODY_LIMIT_EXCEEDED')
                    AND original_size_bytes IS NULL)
                OR (failure_code NOT IN ('BODY_READ_FAILED', 'BODY_LIMIT_EXCEEDED')
                    AND original_size_bytes IS NOT NULL)
            )
        )
    )
);

CREATE INDEX ix_request_artifact_object_state
    ON request_artifact (object_state, request_record_id, artifact_kind);

CREATE TRIGGER validate_request_artifact_initial_insert
BEFORE INSERT ON request_artifact
WHEN NEW.object_state_updated_at <> NEW.captured_at
    OR NEW.last_verified_at IS NOT NULL
    OR (NEW.capture_outcome = 'COMPLETE' AND NEW.object_state <> 'PRESENT')
    OR (NEW.capture_outcome = 'FAILED' AND NEW.object_state <> 'NOT_CREATED')
BEGIN
    SELECT RAISE(ABORT, 'request_artifact initial lifecycle state is invalid');
END;

CREATE TRIGGER reject_request_artifact_initial_update
BEFORE UPDATE ON request_artifact
WHEN OLD.request_record_id IS NOT NEW.request_record_id
    OR OLD.artifact_kind IS NOT NEW.artifact_kind
    OR OLD.capture_outcome IS NOT NEW.capture_outcome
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

CREATE TRIGGER validate_request_artifact_lifecycle_update
BEFORE UPDATE ON request_artifact
WHEN NEW.object_state_updated_at < OLD.object_state_updated_at
    OR (OLD.last_verified_at IS NOT NULL AND (
        NEW.last_verified_at IS NULL OR NEW.last_verified_at < OLD.last_verified_at
    ))
    OR NOT (
        NEW.object_state = OLD.object_state
        OR (OLD.object_state = 'PRESENT' AND NEW.object_state IN ('MISSING', 'CORRUPT'))
        OR (OLD.object_state = 'MISSING' AND NEW.object_state IN ('PRESENT', 'CORRUPT'))
    )
BEGIN
    SELECT RAISE(ABORT, 'request_artifact lifecycle transition is invalid');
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
        CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (schema_version = 4),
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
            artifact_count BETWEEN 0 AND 2
        ),
    persisted_at BIGINT NOT NULL
        CONSTRAINT chk_request_evidence_receipt_persisted_at CHECK (persisted_at >= 0),
    CONSTRAINT fk_request_evidence_receipt_record_identity
        FOREIGN KEY (request_id, request_record_id)
        REFERENCES request_record (request_id, record_id)
        ON DELETE CASCADE ON UPDATE RESTRICT
);
