ALTER TABLE cost_analysis_measure_projection
    ADD COLUMN usd_coverage TEXT
        CHECK (usd_coverage IS NULL OR usd_coverage IN ('COMPLETE', 'PARTIAL'));

ALTER TABLE cost_analysis_measure_projection
    ADD COLUMN usd_amount_picos INTEGER
        CHECK (usd_amount_picos IS NULL OR (typeof(usd_amount_picos) = 'integer' AND usd_amount_picos >= 0));

ALTER TABLE cost_analysis_measure_projection
    ADD COLUMN usd_capture_source TEXT
        CHECK (usd_capture_source IS NULL OR usd_capture_source IN ('REALTIME', 'HISTORICAL_BACKFILL'));

UPDATE cost_analysis_projection_state
SET mode = 'REBUILD_FAILED',
    health = 'DEGRADED',
    last_safe_error_code = 'COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED',
    updated_at = updated_at + 1
WHERE id = 1
  AND EXISTS (SELECT 1 FROM cost_analysis_request_projection LIMIT 1);
