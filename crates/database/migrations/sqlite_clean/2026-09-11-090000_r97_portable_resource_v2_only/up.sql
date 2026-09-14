DROP TRIGGER trg_immutable_portable_receipt_update;
DROP TRIGGER trg_immutable_portable_receipt_delete;

CREATE TABLE portable_config_import_receipt_r97 (
    manifest_id TEXT PRIMARY KEY CHECK (
        length(manifest_id) = 36
        AND manifest_id = lower(manifest_id)
        AND manifest_id NOT GLOB '*[^0-9a-f-]*'
        AND substr(manifest_id, 9, 1) = '-'
        AND substr(manifest_id, 14, 1) = '-'
        AND substr(manifest_id, 15, 1) = '4'
        AND substr(manifest_id, 19, 1) = '-'
        AND substr(manifest_id, 20, 1) IN ('8', '9', 'a', 'b')
        AND substr(manifest_id, 24, 1) = '-'
    ),
    package_digest BLOB NOT NULL UNIQUE CHECK (typeof(package_digest) = 'blob' AND length(package_digest) = 32),
    container_version INTEGER NOT NULL CHECK (typeof(container_version) = 'integer' AND container_version = 1),
    resource_schema_version INTEGER NOT NULL CHECK (typeof(resource_schema_version) = 'integer' AND resource_schema_version = 2),
    exported_at INTEGER NOT NULL CHECK (typeof(exported_at) = 'integer' AND exported_at >= 0),
    applied_at INTEGER NOT NULL CHECK (typeof(applied_at) = 'integer' AND applied_at >= exported_at),
    payload_schema_version INTEGER NOT NULL CHECK (typeof(payload_schema_version) = 'integer' AND payload_schema_version = 1),
    summary_payload TEXT NOT NULL CHECK (length(CAST(summary_payload AS BLOB)) <= 16384),
    summary_sha256 BLOB NOT NULL CHECK (typeof(summary_sha256) = 'blob' AND length(summary_sha256) = 32)
);

INSERT INTO portable_config_import_receipt_r97 (
    manifest_id, package_digest, container_version, resource_schema_version,
    exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256
)
SELECT
    manifest_id, package_digest, container_version, resource_schema_version,
    exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256
FROM portable_config_import_receipt
WHERE resource_schema_version = 2;

DROP TABLE portable_config_import_receipt;
ALTER TABLE portable_config_import_receipt_r97 RENAME TO portable_config_import_receipt;

CREATE TRIGGER trg_immutable_portable_receipt_update BEFORE UPDATE ON portable_config_import_receipt
BEGIN SELECT RAISE(ABORT, 'portable_config_import_receipt is immutable'); END;
CREATE TRIGGER trg_immutable_portable_receipt_delete BEFORE DELETE ON portable_config_import_receipt
BEGIN SELECT RAISE(ABORT, 'portable_config_import_receipt is immutable'); END;
