-- Rebuildable projection only. No RequestRecord, UsageFact, CostFact,
-- Evidence, or Artifact row is modified by this migration.
DELETE FROM cost_analysis_request_projection;

DROP INDEX idx_cost_analysis_projection_usage_completeness_time;
DROP INDEX idx_cost_analysis_projection_usage_finality_time;
DROP INDEX idx_cost_analysis_projection_coverage_time;

ALTER TABLE cost_analysis_request_projection
    DROP CONSTRAINT chk_cost_analysis_projection_usage_state,
    DROP CONSTRAINT chk_cost_analysis_projection_usage_values,
    DROP COLUMN usage_billability,
    DROP COLUMN usage_completeness,
    DROP COLUMN usage_finality,
    DROP COLUMN token_uncached_input_quantity,
    DROP COLUMN token_uncached_input_source,
    DROP COLUMN token_cache_write_quantity,
    DROP COLUMN token_cache_write_source,
    DROP COLUMN token_cache_read_quantity,
    DROP COLUMN token_cache_read_source,
    DROP COLUMN token_output_quantity,
    DROP COLUMN token_output_source,
    DROP COLUMN request_count_quantity,
    DROP COLUMN request_count_source,
    DROP COLUMN image_input_count_quantity,
    DROP COLUMN image_input_count_source,
    DROP COLUMN image_output_count_quantity,
    DROP COLUMN image_output_count_source,
    DROP COLUMN reasoning_output_tokens_quantity,
    DROP COLUMN reasoning_output_tokens_source,
    DROP COLUMN image_input_tokens_quantity,
    DROP COLUMN image_input_tokens_source,
    DROP COLUMN image_output_tokens_quantity,
    DROP COLUMN image_output_tokens_source,
    ADD COLUMN requested_model_namespace TEXT NOT NULL DEFAULT 'UNKNOWN',
    ADD COLUMN requested_model_variant TEXT NOT NULL DEFAULT 'UNKNOWN',
    ADD COLUMN requested_model_name TEXT,
    ADD COLUMN base_requested_model_name TEXT,
    ADD COLUMN resolved_patch_suffix TEXT,
    ADD COLUMN logical_model_id BIGINT,
    ADD COLUMN logical_model_name_snapshot TEXT,
    ADD COLUMN logical_model_revision BIGINT,
    ADD CONSTRAINT uq_cost_analysis_projection_identity_epoch
        UNIQUE (request_record_id, projection_epoch),
    ADD CONSTRAINT chk_cost_analysis_projection_requested_namespace CHECK (
        requested_model_namespace IN ('DIRECT', 'LOGICAL', 'UNKNOWN')
    ),
    ADD CONSTRAINT chk_cost_analysis_projection_requested_variant CHECK (
        requested_model_variant IN ('BASE', 'SUFFIX', 'UNKNOWN')
    ),
    ADD CONSTRAINT chk_cost_analysis_projection_logical_snapshot CHECK (
        (logical_model_id IS NULL AND logical_model_name_snapshot IS NULL
            AND logical_model_revision IS NULL)
        OR (logical_model_id > 0 AND logical_model_name_snapshot IS NOT NULL
            AND logical_model_name_snapshot <> '' AND logical_model_revision >= 0)
    );

ALTER TABLE cost_analysis_request_projection
    ALTER COLUMN requested_model_namespace DROP DEFAULT,
    ALTER COLUMN requested_model_variant DROP DEFAULT;

CREATE TABLE cost_analysis_usage_projection (
    request_record_id BIGINT PRIMARY KEY,
    projection_epoch BIGINT NOT NULL CHECK (projection_epoch > 0),
    usage_billability SMALLINT,
    usage_completeness SMALLINT,
    usage_finality SMALLINT,
    token_uncached_input_quantity BIGINT,
    token_uncached_input_source SMALLINT,
    token_cache_write_quantity BIGINT,
    token_cache_write_source SMALLINT,
    token_cache_read_quantity BIGINT,
    token_cache_read_source SMALLINT,
    token_output_quantity BIGINT,
    token_output_source SMALLINT,
    request_count_quantity BIGINT,
    request_count_source SMALLINT,
    image_input_count_quantity BIGINT,
    image_input_count_source SMALLINT,
    image_output_count_quantity BIGINT,
    image_output_count_source SMALLINT,
    reasoning_output_tokens_quantity BIGINT,
    reasoning_output_tokens_source SMALLINT,
    image_input_tokens_quantity BIGINT,
    image_input_tokens_source SMALLINT,
    image_output_tokens_quantity BIGINT,
    image_output_tokens_source SMALLINT,
    CONSTRAINT fk_cost_analysis_usage_parent_epoch
        FOREIGN KEY (request_record_id, projection_epoch)
        REFERENCES cost_analysis_request_projection (request_record_id, projection_epoch)
        ON DELETE CASCADE ON UPDATE RESTRICT,
    CONSTRAINT chk_cost_analysis_usage_state CHECK (
        (usage_billability IS NULL AND usage_completeness IS NULL
            AND usage_finality IS NULL AND request_count_quantity IS NULL
            AND request_count_source IS NULL)
        OR (usage_billability IN (0, 1) AND usage_completeness IN (0, 1)
            AND usage_finality IN (0, 1) AND request_count_quantity >= 0
            AND request_count_source IN (1, 2))
    ),
    CONSTRAINT chk_cost_analysis_usage_values CHECK (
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
    )
);

CREATE INDEX idx_cost_analysis_projection_logical_model_time ON cost_analysis_request_projection
    (logical_model_id, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_requested_namespace_time ON cost_analysis_request_projection
    (requested_model_namespace, cost_event_at DESC, request_record_id DESC);
CREATE INDEX idx_cost_analysis_projection_requested_variant_time ON cost_analysis_request_projection
    (requested_model_variant, cost_event_at DESC, request_record_id DESC);

CREATE INDEX idx_cost_analysis_usage_completeness ON cost_analysis_usage_projection
    (usage_completeness, projection_epoch, request_record_id);
CREATE INDEX idx_cost_analysis_usage_finality ON cost_analysis_usage_projection
    (usage_finality, projection_epoch, request_record_id);
CREATE INDEX idx_cost_analysis_usage_billability ON cost_analysis_usage_projection
    (usage_billability, projection_epoch, request_record_id);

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
