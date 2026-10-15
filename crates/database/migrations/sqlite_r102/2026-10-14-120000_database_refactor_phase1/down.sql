-- Lossy historical and financial reset cannot be undone by SQL.
-- Restore the matching binary + database + Artifact + config backup instead.
CREATE TEMP TABLE phase1_no_lossless_down(value INTEGER CONSTRAINT restore_matched_binary_database_artifact_config_backup CHECK(FALSE));
INSERT INTO phase1_no_lossless_down VALUES(NULL);
