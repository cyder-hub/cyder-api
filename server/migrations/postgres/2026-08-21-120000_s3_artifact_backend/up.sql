-- R4.8 is a deliberate pre-1.0 destructive evidence boundary. Artifact v3
-- and Envelope V6 cannot identify S3-backed objects, so request-derived
-- evidence is cleared while management and governance data is retained.
-- Neither Local files nor S3 objects are accessed or deleted here.
DROP TABLE IF EXISTS request_evidence_envelope_receipt;

DELETE FROM metric_ingested_request_record;
DELETE FROM metric_request_rollup_minute;
DELETE FROM metric_http_status_rollup_minute;
DELETE FROM metric_cost_rollup_minute;
DELETE FROM api_key_rollup_daily;
DELETE FROM api_key_rollup_monthly;
DELETE FROM request_record;

ALTER TABLE request_artifact
    DROP CONSTRAINT chk_request_artifact_storage_backend,
    DROP CONSTRAINT chk_request_artifact_manifest_state,
    ADD CONSTRAINT chk_request_artifact_storage_backend CHECK (
        storage_backend IN ('LOCAL', 'S3')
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
            AND storage_backend IN ('LOCAL', 'S3')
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

CREATE TABLE request_evidence_envelope_receipt (
    request_id TEXT PRIMARY KEY
        CONSTRAINT chk_request_evidence_receipt_request_id CHECK (
            request_id ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
        ),
    request_record_id BIGINT NOT NULL UNIQUE
        CONSTRAINT chk_request_evidence_receipt_record_id CHECK (request_record_id > 0),
    schema_version INTEGER NOT NULL
        CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (schema_version = 7),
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
