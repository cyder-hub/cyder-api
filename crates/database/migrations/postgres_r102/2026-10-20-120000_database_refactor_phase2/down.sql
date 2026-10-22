-- Lossy request and financial reset is not recoverable by SQL.
-- Stop the new process and restore matched binary/database/bodies/config and Secrets.
DO $phase2$ BEGIN RAISE EXCEPTION 'phase2 rollback requires a complete matched backup restore'; END $phase2$;
