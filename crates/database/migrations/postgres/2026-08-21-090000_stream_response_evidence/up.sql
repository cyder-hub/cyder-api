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

ALTER TABLE request_artifact
    DROP CONSTRAINT chk_request_artifact_capture_outcome,
    DROP CONSTRAINT chk_request_artifact_manifest_state,
    ADD COLUMN partial_reason TEXT
        CONSTRAINT chk_request_artifact_partial_reason CHECK (
            partial_reason IN (
                'EXECUTION_INTERRUPTED', 'CLIENT_CANCELLED', 'TIMEOUT',
                'BODY_LIMIT_EXCEEDED', 'CAPTURE_CAPACITY_EXHAUSTED',
                'CAPTURE_STORAGE_INTERRUPTED', 'SHUTDOWN_INTERRUPTED'
            )
        ),
    ADD CONSTRAINT chk_request_artifact_capture_outcome CHECK (
        capture_outcome IN ('COMPLETE', 'PARTIAL', 'FAILED')
    ),
    ADD CONSTRAINT chk_request_artifact_manifest_state CHECK (
        (
            capture_outcome IN ('COMPLETE', 'PARTIAL')
            AND (
                (capture_outcome = 'COMPLETE' AND partial_reason IS NULL)
                OR (capture_outcome = 'PARTIAL' AND partial_reason IS NOT NULL)
            )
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
            AND partial_reason IS NULL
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
                (failure_code IN (
                    'BODY_READ_FAILED', 'BODY_DECODE_FAILED',
                    'BODY_LIMIT_EXCEEDED', 'BODY_BUILD_FAILED'
                ) AND original_size_bytes IS NULL)
                OR (failure_code NOT IN (
                    'BODY_READ_FAILED', 'BODY_DECODE_FAILED',
                    'BODY_LIMIT_EXCEEDED', 'BODY_BUILD_FAILED'
                ) AND original_size_bytes IS NOT NULL)
            )
        )
    );

CREATE OR REPLACE FUNCTION validate_request_artifact_insert() RETURNS trigger AS $$
BEGIN
    IF NEW.object_state_updated_at <> NEW.captured_at
        OR NEW.last_verified_at IS NOT NULL
        OR (NEW.capture_outcome IN ('COMPLETE', 'PARTIAL')
            AND NEW.object_state <> 'PRESENT')
        OR (NEW.capture_outcome = 'FAILED' AND NEW.object_state <> 'NOT_CREATED')
    THEN
        RAISE EXCEPTION 'request_artifact initial lifecycle state is invalid';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION validate_request_artifact_update() RETURNS trigger AS $$
BEGIN
    IF OLD.request_record_id IS DISTINCT FROM NEW.request_record_id
        OR OLD.artifact_kind IS DISTINCT FROM NEW.artifact_kind
        OR OLD.capture_outcome IS DISTINCT FROM NEW.capture_outcome
        OR OLD.partial_reason IS DISTINCT FROM NEW.partial_reason
        OR OLD.failure_code IS DISTINCT FROM NEW.failure_code
        OR OLD.body_representation IS DISTINCT FROM NEW.body_representation
        OR OLD.storage_format IS DISTINCT FROM NEW.storage_format
        OR OLD.content_type IS DISTINCT FROM NEW.content_type
        OR OLD.content_encoding IS DISTINCT FROM NEW.content_encoding
        OR OLD.original_size_bytes IS DISTINCT FROM NEW.original_size_bytes
        OR OLD.stored_size_bytes IS DISTINCT FROM NEW.stored_size_bytes
        OR OLD.content_sha256 IS DISTINCT FROM NEW.content_sha256
        OR OLD.object_sha256 IS DISTINCT FROM NEW.object_sha256
        OR OLD.storage_backend IS DISTINCT FROM NEW.storage_backend
        OR OLD.object_key IS DISTINCT FROM NEW.object_key
        OR OLD.captured_at IS DISTINCT FROM NEW.captured_at
    THEN
        RAISE EXCEPTION 'request_artifact initial manifest is immutable';
    END IF;
    IF NEW.object_state_updated_at < OLD.object_state_updated_at
        OR (OLD.last_verified_at IS NOT NULL AND (
            NEW.last_verified_at IS NULL OR NEW.last_verified_at < OLD.last_verified_at
        ))
        OR NOT (
            NEW.object_state = OLD.object_state
            OR (OLD.object_state = 'PRESENT' AND NEW.object_state IN ('MISSING', 'CORRUPT'))
            OR (OLD.object_state = 'MISSING' AND NEW.object_state IN ('PRESENT', 'CORRUPT'))
        )
    THEN
        RAISE EXCEPTION 'request_artifact lifecycle transition is invalid';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TABLE request_evidence_envelope_receipt (
    request_id TEXT PRIMARY KEY
        CONSTRAINT chk_request_evidence_receipt_request_id CHECK (
            request_id ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
        ),
    request_record_id BIGINT NOT NULL UNIQUE
        CONSTRAINT chk_request_evidence_receipt_record_id CHECK (request_record_id > 0),
    schema_version INTEGER NOT NULL
        CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (schema_version = 6),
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
    persisted_at BIGINT NOT NULL
        CONSTRAINT chk_request_evidence_receipt_persisted_at CHECK (persisted_at >= 0),
    CONSTRAINT fk_request_evidence_receipt_record_identity
        FOREIGN KEY (request_id, request_record_id)
        REFERENCES request_record (request_id, record_id)
        ON DELETE CASCADE ON UPDATE RESTRICT
);
