-- Downgrade is intentionally lossless: PostgreSQL rejects the restored
-- constraint if immutable gateway-shutdown evidence is already present.
ALTER TABLE request_record
    DROP CONSTRAINT chk_request_record_outcome,
    ADD CONSTRAINT chk_request_record_outcome CHECK (
        (
            status = 'SUCCESS'::request_record_status_enum
            AND terminal_stage = 'downstream_send'::execution_stage_enum
            AND error_code IS NULL
            AND error_http_status IS NULL
            AND timeout_phase IS NULL
            AND retry_after_seconds IS NULL
            AND error_summary IS NULL
            AND error_summary_truncated IS NULL
            AND error_summary_original_bytes IS NULL
            AND (
                (
                    actual_response_mode = 'NON_STREAMING'::actual_response_mode_enum
                    AND visibility = 'headers_committed'::response_visibility_enum
                )
                OR (
                    actual_response_mode = 'STREAMING'::actual_response_mode_enum
                    AND visibility IN (
                        'headers_committed'::response_visibility_enum,
                        'body_started'::response_visibility_enum
                    )
                )
            )
        )
        OR (
            status = 'ERROR'::request_record_status_enum
            AND error_code IS NOT NULL
            AND error_code <> ''
            AND error_code <> 'client_cancelled_error'
            AND error_http_status BETWEEN 400 AND 599
            AND error_summary IS NOT NULL
            AND error_summary <> ''
            AND error_summary_truncated IS NOT NULL
            AND error_summary_original_bytes IS NOT NULL
        )
        OR (
            status = 'CANCELLED'::request_record_status_enum
            AND error_code = 'client_cancelled_error'
            AND error_http_status BETWEEN 400 AND 599
            AND error_summary IS NOT NULL
            AND error_summary <> ''
            AND error_summary_truncated IS NOT NULL
            AND error_summary_original_bytes IS NOT NULL
        )
    );

