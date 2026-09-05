CREATE TABLE portable_config_import_receipt (
    manifest_id TEXT PRIMARY KEY NOT NULL,
    package_digest TEXT NOT NULL UNIQUE,
    container_version INTEGER NOT NULL CHECK (container_version = 1),
    resource_schema_version INTEGER NOT NULL CHECK (resource_schema_version = 1),
    exported_at INTEGER NOT NULL CHECK (exported_at >= 0),
    applied_at INTEGER NOT NULL CHECK (applied_at >= 0),
    module_counts_json TEXT NOT NULL,
    apply_summary_json TEXT NOT NULL
);
