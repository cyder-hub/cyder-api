ALTER TABLE model
ADD COLUMN is_direct_access_enabled INTEGER NOT NULL DEFAULT 1
    CONSTRAINT chk_model_direct_access_boolean
        CHECK (is_direct_access_enabled IN (0, 1));
