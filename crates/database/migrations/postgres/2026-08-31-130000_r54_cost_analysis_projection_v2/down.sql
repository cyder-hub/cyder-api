DELETE FROM cost_analysis_request_projection;
DROP TABLE cost_analysis_usage_projection;

ALTER TABLE cost_analysis_request_projection
    DROP CONSTRAINT chk_cost_analysis_projection_logical_snapshot,
    DROP CONSTRAINT chk_cost_analysis_projection_requested_variant,
    DROP CONSTRAINT chk_cost_analysis_projection_requested_namespace,
    DROP CONSTRAINT uq_cost_analysis_projection_identity_epoch,
    DROP COLUMN logical_model_revision,
    DROP COLUMN logical_model_name_snapshot,
    DROP COLUMN logical_model_id,
    DROP COLUMN resolved_patch_suffix,
    DROP COLUMN base_requested_model_name,
    DROP COLUMN requested_model_name,
    DROP COLUMN requested_model_variant,
    DROP COLUMN requested_model_namespace,
    ADD COLUMN usage_billability SMALLINT,
    ADD COLUMN usage_completeness SMALLINT,
    ADD COLUMN usage_finality SMALLINT,
    ADD COLUMN token_uncached_input_quantity BIGINT,
    ADD COLUMN token_uncached_input_source SMALLINT,
    ADD COLUMN token_cache_write_quantity BIGINT,
    ADD COLUMN token_cache_write_source SMALLINT,
    ADD COLUMN token_cache_read_quantity BIGINT,
    ADD COLUMN token_cache_read_source SMALLINT,
    ADD COLUMN token_output_quantity BIGINT,
    ADD COLUMN token_output_source SMALLINT,
    ADD COLUMN request_count_quantity BIGINT,
    ADD COLUMN request_count_source SMALLINT,
    ADD COLUMN image_input_count_quantity BIGINT,
    ADD COLUMN image_input_count_source SMALLINT,
    ADD COLUMN image_output_count_quantity BIGINT,
    ADD COLUMN image_output_count_source SMALLINT,
    ADD COLUMN reasoning_output_tokens_quantity BIGINT,
    ADD COLUMN reasoning_output_tokens_source SMALLINT,
    ADD COLUMN image_input_tokens_quantity BIGINT,
    ADD COLUMN image_input_tokens_source SMALLINT,
    ADD COLUMN image_output_tokens_quantity BIGINT,
    ADD COLUMN image_output_tokens_source SMALLINT,
    ADD CONSTRAINT chk_cost_analysis_projection_usage_state CHECK (
        (usage_billability IS NULL AND usage_completeness IS NULL
            AND usage_finality IS NULL AND request_count_quantity IS NULL
            AND request_count_source IS NULL)
        OR (usage_billability IN (0, 1) AND usage_completeness IN (0, 1)
            AND usage_finality IN (0, 1) AND request_count_quantity >= 0
            AND request_count_source IN (1, 2))
    ),
    ADD CONSTRAINT chk_cost_analysis_projection_usage_values CHECK (
        ((token_uncached_input_quantity IS NULL AND token_uncached_input_source IS NULL)
            OR (token_uncached_input_quantity IS NULL AND token_uncached_input_source = 0)
            OR (token_uncached_input_quantity >= 0 AND token_uncached_input_source IN (1, 2)))
        AND ((token_cache_write_quantity IS NULL AND token_cache_write_source IS NULL)
            OR (token_cache_write_quantity IS NULL AND token_cache_write_source = 0)
            OR (token_cache_write_quantity >= 0 AND token_cache_write_source IN (1, 2)))
        AND ((token_cache_read_quantity IS NULL AND token_cache_read_source IS NULL)
            OR (token_cache_read_quantity IS NULL AND token_cache_read_source = 0)
            OR (token_cache_read_quantity >= 0 AND token_cache_read_source IN (1, 2)))
        AND ((token_output_quantity IS NULL AND token_output_source IS NULL)
            OR (token_output_quantity IS NULL AND token_output_source = 0)
            OR (token_output_quantity >= 0 AND token_output_source IN (1, 2)))
        AND ((image_input_count_quantity IS NULL AND image_input_count_source IS NULL)
            OR (image_input_count_quantity IS NULL AND image_input_count_source = 0)
            OR (image_input_count_quantity >= 0 AND image_input_count_source IN (1, 2)))
        AND ((image_output_count_quantity IS NULL AND image_output_count_source IS NULL)
            OR (image_output_count_quantity IS NULL AND image_output_count_source = 0)
            OR (image_output_count_quantity >= 0 AND image_output_count_source IN (1, 2)))
        AND ((reasoning_output_tokens_quantity IS NULL
                AND reasoning_output_tokens_source IS NULL)
            OR (reasoning_output_tokens_quantity IS NULL
                AND reasoning_output_tokens_source = 0)
            OR (reasoning_output_tokens_quantity >= 0
                AND reasoning_output_tokens_source IN (1, 2)))
        AND ((image_input_tokens_quantity IS NULL AND image_input_tokens_source IS NULL)
            OR (image_input_tokens_quantity IS NULL AND image_input_tokens_source = 0)
            OR (image_input_tokens_quantity >= 0 AND image_input_tokens_source IN (1, 2)))
        AND ((image_output_tokens_quantity IS NULL AND image_output_tokens_source IS NULL)
            OR (image_output_tokens_quantity IS NULL AND image_output_tokens_source = 0)
            OR (image_output_tokens_quantity >= 0 AND image_output_tokens_source IN (1, 2)))
    );

CREATE INDEX idx_cost_analysis_projection_usage_completeness_time
    ON cost_analysis_request_projection (
        usage_completeness, cost_event_at DESC, request_record_id DESC
    );
CREATE INDEX idx_cost_analysis_projection_usage_finality_time
    ON cost_analysis_request_projection (
        usage_finality, cost_event_at DESC, request_record_id DESC
    );
CREATE INDEX idx_cost_analysis_projection_coverage_time
    ON cost_analysis_request_projection (
        upstream_dispatched, usage_billability, rating_status,
        cost_event_at DESC, request_record_id DESC
    );

UPDATE cost_analysis_projection_state
SET mode = 'REBUILD_FAILED', health = 'DEGRADED',
    rolling_audit_cursor_request_record_id = NULL,
    source_watermark_at = NULL, projected_watermark_at = NULL,
    last_observed_pending = 0, last_observed_scanned = 0,
    last_observed_repaired = 0, last_observed_failed = 0,
    consecutive_failures = consecutive_failures + 1,
    last_safe_error_code = 'SCHEMA_UPGRADE_REBUILD_REQUIRED',
    updated_at = GREATEST(updated_at + 1, 0)
WHERE id = 1;
