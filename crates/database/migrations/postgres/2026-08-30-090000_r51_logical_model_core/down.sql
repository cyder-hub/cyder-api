ALTER TABLE request_evidence_envelope_receipt
    DROP CONSTRAINT chk_request_evidence_receipt_schema_version,
    ADD CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (schema_version = 11);

ALTER TABLE request_record
    DROP CONSTRAINT chk_request_record_logical_model_snapshot,
    DROP COLUMN logical_model_revision,
    DROP COLUMN logical_model_name_snapshot,
    DROP COLUMN logical_model_id;

DELETE FROM api_key_acl_rule WHERE scope = 'LOGICAL_MODEL';

DROP INDEX idx_api_key_acl_rule_logical_model_key;

ALTER TABLE api_key_acl_rule
    DROP CONSTRAINT chk_api_key_acl_rule_scope_ids,
    DROP CONSTRAINT fk_api_key_acl_rule_logical_model_id,
    DROP COLUMN logical_model_id;

CREATE TYPE rule_scope_enum_r51_down AS ENUM ('PROVIDER', 'MODEL');

ALTER TABLE api_key_acl_rule
    ALTER COLUMN scope TYPE rule_scope_enum_r51_down
    USING scope::text::rule_scope_enum_r51_down;

DROP TYPE rule_scope_enum;
ALTER TYPE rule_scope_enum_r51_down RENAME TO rule_scope_enum;

ALTER TABLE api_key_acl_rule
    ADD CONSTRAINT chk_api_key_acl_rule_scope_ids CHECK (
        (scope = 'PROVIDER' AND provider_id IS NOT NULL AND model_id IS NULL) OR
        (scope = 'MODEL' AND model_id IS NOT NULL)
    );

DROP TABLE logical_model;
