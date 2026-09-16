DROP TRIGGER trg_provider_identity ON provider;
ALTER TABLE provider DROP COLUMN balance_query_config_json;
CREATE TRIGGER trg_provider_identity BEFORE UPDATE ON provider FOR EACH ROW
    EXECUTE FUNCTION r99_allow_only_columns(
        'current_version_id',
        'current_name',
        'revision',
        'deleted_at',
        'updated_at'
    );
