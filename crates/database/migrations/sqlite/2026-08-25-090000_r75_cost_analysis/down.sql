-- The request-derived reset is irreversible. The down migration removes only
-- the R7.5 projection schema and leaves the R7.4 source schema protected.
DROP TABLE cost_analysis_gap_projection;
DROP TABLE cost_analysis_request_projection;
DROP TABLE cost_analysis_projection_state;
