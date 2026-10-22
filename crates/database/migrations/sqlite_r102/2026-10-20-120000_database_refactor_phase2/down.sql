-- Phase2 intentionally removed request/financial history. SQL cannot reconstruct it.
-- Stop the new process and restore the matched old database, bodies, binary and config/Secrets.
-- This deliberate failure leaves the marker and new schema intact.
CREATE TEMP TABLE phase2_rollback_is_not_restore (restore_required INTEGER CHECK(restore_required=1));
INSERT INTO phase2_rollback_is_not_restore VALUES(0);
