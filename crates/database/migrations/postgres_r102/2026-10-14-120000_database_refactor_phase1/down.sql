-- Restore the matching binary, database, Artifact and configuration backup.
DO $$ BEGIN RAISE EXCEPTION 'phase1 rollback is lossy; restore the matching backup'; END $$;
