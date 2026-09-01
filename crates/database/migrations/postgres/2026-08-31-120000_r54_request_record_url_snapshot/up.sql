CREATE TABLE request_record_url_snapshot (
    request_record_id BIGINT PRIMARY KEY
        CONSTRAINT chk_request_record_url_snapshot_id CHECK (request_record_id > 0)
        REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    downstream_request_url TEXT NULL,
    downstream_request_url_truncated BOOLEAN NULL,
    downstream_request_url_original_bytes BIGINT NULL,
    source_base_url TEXT NULL,
    source_base_url_truncated BOOLEAN NULL,
    source_base_url_original_bytes BIGINT NULL,
    upstream_request_url TEXT NULL,
    upstream_request_url_truncated BOOLEAN NULL,
    upstream_request_url_original_bytes BIGINT NULL,
    CONSTRAINT chk_request_record_url_snapshot_downstream CHECK (
        (
            downstream_request_url IS NULL
            AND downstream_request_url_truncated IS NULL
            AND downstream_request_url_original_bytes IS NULL
        ) OR (
            downstream_request_url IS NOT NULL
            AND downstream_request_url_truncated IS NOT NULL
            AND downstream_request_url_original_bytes IS NOT NULL
            AND octet_length(downstream_request_url) <= 4096
            AND (
                (NOT downstream_request_url_truncated AND downstream_request_url_original_bytes = octet_length(downstream_request_url))
                OR (downstream_request_url_truncated AND downstream_request_url_original_bytes > octet_length(downstream_request_url))
            )
        )
    ),
    CONSTRAINT chk_request_record_url_snapshot_source CHECK (
        (
            source_base_url IS NULL
            AND source_base_url_truncated IS NULL
            AND source_base_url_original_bytes IS NULL
        ) OR (
            source_base_url IS NOT NULL
            AND source_base_url_truncated IS NOT NULL
            AND source_base_url_original_bytes IS NOT NULL
            AND octet_length(source_base_url) <= 4096
            AND (
                (NOT source_base_url_truncated AND source_base_url_original_bytes = octet_length(source_base_url))
                OR (source_base_url_truncated AND source_base_url_original_bytes > octet_length(source_base_url))
            )
        )
    ),
    CONSTRAINT chk_request_record_url_snapshot_upstream CHECK (
        (
            upstream_request_url IS NULL
            AND upstream_request_url_truncated IS NULL
            AND upstream_request_url_original_bytes IS NULL
        ) OR (
            upstream_request_url IS NOT NULL
            AND upstream_request_url_truncated IS NOT NULL
            AND upstream_request_url_original_bytes IS NOT NULL
            AND octet_length(upstream_request_url) <= 4096
            AND (
                (NOT upstream_request_url_truncated AND upstream_request_url_original_bytes = octet_length(upstream_request_url))
                OR (upstream_request_url_truncated AND upstream_request_url_original_bytes > octet_length(upstream_request_url))
            )
        )
    )
);

INSERT INTO request_record_url_snapshot (
    request_record_id,
    downstream_request_url, downstream_request_url_truncated,
    downstream_request_url_original_bytes,
    source_base_url, source_base_url_truncated, source_base_url_original_bytes,
    upstream_request_url, upstream_request_url_truncated,
    upstream_request_url_original_bytes
)
SELECT
    record_id,
    downstream_request_url, downstream_request_url_truncated,
    downstream_request_url_original_bytes,
    source_base_url, source_base_url_truncated, source_base_url_original_bytes,
    upstream_request_url, upstream_request_url_truncated,
    upstream_request_url_original_bytes
FROM request_record;

CREATE FUNCTION reject_request_record_url_snapshot_update() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'request_record_url_snapshot is immutable';
END;
$$;

CREATE TRIGGER request_record_url_snapshot_reject_update
BEFORE UPDATE ON request_record_url_snapshot
FOR EACH ROW EXECUTE FUNCTION reject_request_record_url_snapshot_update();

CREATE FUNCTION validate_request_record_url_snapshot_source() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.source_base_url IS NOT NULL OR NEW.upstream_request_url IS NOT NULL) AND NOT EXISTS (
        SELECT 1 FROM request_record
        WHERE record_id = NEW.request_record_id AND source_id IS NOT NULL
    ) THEN
        RAISE EXCEPTION 'source URL requires a source snapshot';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER request_record_url_snapshot_validate_source
BEFORE INSERT ON request_record_url_snapshot
FOR EACH ROW EXECUTE FUNCTION validate_request_record_url_snapshot_source();

ALTER TABLE request_record
    DROP CONSTRAINT chk_request_record_source_snapshot,
    DROP CONSTRAINT chk_request_record_upstream_snapshot,
    DROP CONSTRAINT chk_request_record_downstream_url_metadata,
    DROP CONSTRAINT chk_request_record_source_url_metadata,
    DROP CONSTRAINT chk_request_record_upstream_url_metadata,
    DROP COLUMN downstream_request_url,
    DROP COLUMN downstream_request_url_truncated,
    DROP COLUMN downstream_request_url_original_bytes,
    DROP COLUMN source_base_url,
    DROP COLUMN source_base_url_truncated,
    DROP COLUMN source_base_url_original_bytes,
    DROP COLUMN upstream_request_url,
    DROP COLUMN upstream_request_url_truncated,
    DROP COLUMN upstream_request_url_original_bytes,
    ADD CONSTRAINT chk_request_record_source_snapshot CHECK (
        (
            source_id IS NULL AND source_profile_type IS NULL
            AND upstream_protocol IS NULL AND source_selection_reason IS NULL
        ) OR (
            provider_id IS NOT NULL AND source_id IS NOT NULL AND source_id > 0
            AND source_profile_type IS NOT NULL AND upstream_protocol IS NOT NULL
            AND source_selection_reason IS NOT NULL
            AND source_selection_reason IN (
                'protocol_match', 'provider_default_transform', 'model_default_transform'
            )
        )
    ),
    ADD CONSTRAINT chk_request_record_upstream_snapshot CHECK (
        (upstream_method IS NULL AND upstream_http_status IS NULL)
        OR (
            source_id IS NOT NULL
            AND (upstream_method IS NOT NULL OR upstream_http_status IS NOT NULL)
            AND (upstream_method IS NULL OR upstream_method <> '')
            AND (upstream_http_status IS NULL OR upstream_http_status BETWEEN 100 AND 599)
        )
    );

CREATE INDEX idx_request_record_logical_model_time
    ON request_record (logical_model_id, received_at DESC, record_id DESC)
    WHERE logical_model_id IS NOT NULL;
