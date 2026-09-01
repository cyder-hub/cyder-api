ALTER TABLE request_record
    DROP CONSTRAINT chk_request_record_source_snapshot,
    DROP CONSTRAINT chk_request_record_upstream_snapshot,
    ADD COLUMN downstream_request_url TEXT NULL,
    ADD COLUMN downstream_request_url_truncated BOOLEAN NULL,
    ADD COLUMN downstream_request_url_original_bytes BIGINT NULL,
    ADD COLUMN source_base_url TEXT NULL,
    ADD COLUMN source_base_url_truncated BOOLEAN NULL,
    ADD COLUMN source_base_url_original_bytes BIGINT NULL,
    ADD COLUMN upstream_request_url TEXT NULL,
    ADD COLUMN upstream_request_url_truncated BOOLEAN NULL,
    ADD COLUMN upstream_request_url_original_bytes BIGINT NULL;

DROP INDEX IF EXISTS idx_request_record_logical_model_time;

ALTER TABLE request_record DISABLE TRIGGER request_record_reject_update;

UPDATE request_record AS r
SET downstream_request_url = u.downstream_request_url,
    downstream_request_url_truncated = u.downstream_request_url_truncated,
    downstream_request_url_original_bytes = u.downstream_request_url_original_bytes,
    source_base_url = u.source_base_url,
    source_base_url_truncated = u.source_base_url_truncated,
    source_base_url_original_bytes = u.source_base_url_original_bytes,
    upstream_request_url = u.upstream_request_url,
    upstream_request_url_truncated = u.upstream_request_url_truncated,
    upstream_request_url_original_bytes = u.upstream_request_url_original_bytes
FROM request_record_url_snapshot AS u
WHERE u.request_record_id = r.record_id;

ALTER TABLE request_record ENABLE TRIGGER request_record_reject_update;

ALTER TABLE request_record
    ADD CONSTRAINT chk_request_record_source_snapshot CHECK (
        (
            source_id IS NULL AND source_profile_type IS NULL
            AND source_base_url IS NULL AND source_base_url_truncated IS NULL
            AND source_base_url_original_bytes IS NULL AND upstream_protocol IS NULL
            AND source_selection_reason IS NULL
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
        (
            upstream_method IS NULL AND upstream_request_url IS NULL
            AND upstream_request_url_truncated IS NULL
            AND upstream_request_url_original_bytes IS NULL
            AND upstream_http_status IS NULL
        ) OR (
            source_id IS NOT NULL
            AND (
                upstream_method IS NOT NULL OR upstream_request_url IS NOT NULL
                OR upstream_http_status IS NOT NULL
            )
            AND (upstream_method IS NULL OR upstream_method <> '')
            AND (
                (
                    upstream_request_url IS NULL
                    AND upstream_request_url_truncated IS NULL
                    AND upstream_request_url_original_bytes IS NULL
                ) OR (
                    upstream_request_url IS NOT NULL
                    AND upstream_request_url_truncated IS NOT NULL
                    AND upstream_request_url_original_bytes IS NOT NULL
                )
            )
            AND (upstream_http_status IS NULL OR upstream_http_status BETWEEN 100 AND 599)
        )
    ),
    ADD CONSTRAINT chk_request_record_downstream_url_metadata CHECK (
        (
            downstream_request_url IS NULL AND downstream_request_url_truncated IS NULL
            AND downstream_request_url_original_bytes IS NULL
        ) OR (
            downstream_request_url IS NOT NULL AND downstream_request_url_truncated IS NOT NULL
            AND downstream_request_url_original_bytes IS NOT NULL
            AND octet_length(downstream_request_url) <= 4096
            AND (
                (NOT downstream_request_url_truncated AND downstream_request_url_original_bytes = octet_length(downstream_request_url))
                OR (downstream_request_url_truncated AND downstream_request_url_original_bytes > octet_length(downstream_request_url))
            )
        )
    ),
    ADD CONSTRAINT chk_request_record_source_url_metadata CHECK (
        (
            source_base_url IS NULL AND source_base_url_truncated IS NULL
            AND source_base_url_original_bytes IS NULL
        ) OR (
            source_id IS NOT NULL AND source_base_url IS NOT NULL
            AND source_base_url_truncated IS NOT NULL
            AND source_base_url_original_bytes IS NOT NULL
            AND octet_length(source_base_url) <= 4096
            AND (
                (NOT source_base_url_truncated AND source_base_url_original_bytes = octet_length(source_base_url))
                OR (source_base_url_truncated AND source_base_url_original_bytes > octet_length(source_base_url))
            )
        )
    ),
    ADD CONSTRAINT chk_request_record_upstream_url_metadata CHECK (
        (
            upstream_request_url IS NULL AND upstream_request_url_truncated IS NULL
            AND upstream_request_url_original_bytes IS NULL
        ) OR (
            upstream_request_url IS NOT NULL AND upstream_request_url_truncated IS NOT NULL
            AND upstream_request_url_original_bytes IS NOT NULL
            AND octet_length(upstream_request_url) <= 4096
            AND (
                (NOT upstream_request_url_truncated AND upstream_request_url_original_bytes = octet_length(upstream_request_url))
                OR (upstream_request_url_truncated AND upstream_request_url_original_bytes > octet_length(upstream_request_url))
            )
        )
    );

DROP TABLE request_record_url_snapshot;
DROP FUNCTION validate_request_record_url_snapshot_source();
DROP FUNCTION reject_request_record_url_snapshot_update();
