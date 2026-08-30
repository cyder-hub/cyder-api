CREATE TABLE logical_model (
    id BIGINT PRIMARY KEY
        CONSTRAINT chk_logical_model_id CHECK (id > 0),
    name TEXT NOT NULL
        CONSTRAINT chk_logical_model_name CHECK (
            char_length(name) BETWEEN 1 AND 128
            AND (
                name ~ '^[A-Za-z0-9]$'
                OR name ~ '^[A-Za-z0-9][A-Za-z0-9._-]{0,126}[A-Za-z0-9]$'
            )
        ),
    description TEXT NULL
        CONSTRAINT chk_logical_model_description CHECK (
            description IS NULL
            OR (
                char_length(description) BETWEEN 1 AND 500
                AND description !~ '[[:cntrl:]]'
            )
        ),
    model_kind model_kind_enum NOT NULL,
    target_model_id BIGINT NOT NULL,
    is_enabled BOOLEAN NOT NULL,
    revision BIGINT NOT NULL DEFAULT 0
        CONSTRAINT chk_logical_model_revision CHECK (revision >= 0),
    deleted_at BIGINT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT fk_logical_model_target_model_id
        FOREIGN KEY (target_model_id) REFERENCES model (id)
            ON DELETE RESTRICT
            ON UPDATE CASCADE,
    CONSTRAINT chk_logical_model_timestamps CHECK (
        updated_at >= created_at
        AND (deleted_at IS NULL OR deleted_at >= created_at)
    )
);

CREATE UNIQUE INDEX idx_logical_model_name_uq_active
    ON logical_model (name)
    WHERE deleted_at IS NULL;

CREATE INDEX idx_logical_model_target_model_id_active
    ON logical_model (target_model_id)
    WHERE deleted_at IS NULL;

ALTER TABLE api_key_acl_rule
    DROP CONSTRAINT chk_api_key_acl_rule_scope_ids;

CREATE TYPE rule_scope_enum_r51 AS ENUM ('PROVIDER', 'MODEL', 'LOGICAL_MODEL');

ALTER TABLE api_key_acl_rule
    ALTER COLUMN scope TYPE rule_scope_enum_r51
    USING scope::text::rule_scope_enum_r51;

DROP TYPE rule_scope_enum;
ALTER TYPE rule_scope_enum_r51 RENAME TO rule_scope_enum;

ALTER TABLE api_key_acl_rule
    ADD COLUMN logical_model_id BIGINT NULL,
    ADD CONSTRAINT fk_api_key_acl_rule_logical_model_id
        FOREIGN KEY (logical_model_id) REFERENCES logical_model (id)
            ON DELETE RESTRICT
            ON UPDATE CASCADE,
    ADD CONSTRAINT chk_api_key_acl_rule_scope_ids CHECK (
        (
            scope = 'PROVIDER'
            AND provider_id IS NOT NULL
            AND model_id IS NULL
            AND logical_model_id IS NULL
        ) OR (
            scope = 'MODEL'
            AND model_id IS NOT NULL
            AND logical_model_id IS NULL
        ) OR (
            scope = 'LOGICAL_MODEL'
            AND provider_id IS NULL
            AND model_id IS NULL
            AND logical_model_id IS NOT NULL
        )
    );

CREATE UNIQUE INDEX idx_api_key_acl_rule_logical_model_key
    ON api_key_acl_rule (api_key_id, effect, logical_model_id)
    WHERE deleted_at IS NULL
      AND is_enabled = TRUE
      AND scope = 'LOGICAL_MODEL';

ALTER TABLE request_record
    ADD COLUMN logical_model_id BIGINT NULL,
    ADD COLUMN logical_model_name_snapshot TEXT NULL,
    ADD COLUMN logical_model_revision BIGINT NULL,
    ADD CONSTRAINT chk_request_record_logical_model_snapshot CHECK (
        (
            logical_model_id IS NULL
            AND logical_model_name_snapshot IS NULL
            AND logical_model_revision IS NULL
        ) OR (
            logical_model_id IS NOT NULL
            AND logical_model_id > 0
            AND logical_model_name_snapshot IS NOT NULL
            AND char_length(logical_model_name_snapshot) BETWEEN 1 AND 128
            AND (
                logical_model_name_snapshot ~ '^[A-Za-z0-9]$'
                OR logical_model_name_snapshot
                    ~ '^[A-Za-z0-9][A-Za-z0-9._-]{0,126}[A-Za-z0-9]$'
            )
            AND logical_model_revision IS NOT NULL
            AND logical_model_revision >= 0
        )
    );

ALTER TABLE request_evidence_envelope_receipt
    DROP CONSTRAINT chk_request_evidence_receipt_schema_version,
    ADD CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (
        schema_version IN (11, 12)
    );
