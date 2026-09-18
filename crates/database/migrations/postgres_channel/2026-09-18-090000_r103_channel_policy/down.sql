-- R10.3 is an irreversible evidence/config version increment.
DO $$ BEGIN RAISE EXCEPTION 'R10.3 cannot be downgraded'; END $$;
