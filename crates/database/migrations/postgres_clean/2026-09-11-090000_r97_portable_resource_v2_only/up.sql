DROP TRIGGER trg_immutable_portable_receipt ON portable_config_import_receipt;

DELETE FROM portable_config_import_receipt
WHERE resource_schema_version = 1;

ALTER TABLE portable_config_import_receipt
    DROP CONSTRAINT portable_config_import_receipt_resource_schema_version_check,
    ADD CONSTRAINT portable_config_import_receipt_resource_schema_version_check
        CHECK (resource_schema_version = 2);

CREATE TRIGGER trg_immutable_portable_receipt BEFORE UPDATE OR DELETE ON portable_config_import_receipt
    FOR EACH ROW EXECUTE FUNCTION r99_reject_mutation();
