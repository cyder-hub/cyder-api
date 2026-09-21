-- R10.4/R10.7 retained-data increment: fourteen channel identities and Rules V5.
--
-- Only the two channel-identity tables are rebuilt, and every retained row is
-- copied column by column. No column, table, index or business row is added,
-- removed or rewritten; historical Provider-version JSON, Rules V3/V4
-- snapshots, Secrets, stable IDs and relationships keep their original bytes.
CREATE TEMP TABLE r10407_keep_provider_version AS
SELECT * FROM provider_version;

CREATE TEMP TABLE r10407_keep_request_channel_api_snapshot AS
SELECT * FROM request_channel_api_snapshot;

DROP TABLE request_channel_api_snapshot;
DROP TABLE provider_version;

CREATE TABLE provider_version (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    provider_id INTEGER NOT NULL CHECK (provider_id > 0),
    version_no INTEGER NOT NULL CHECK (version_no > 0),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    is_enabled BOOLEAN NOT NULL,
    credential_selection_mode TEXT NOT NULL CHECK (credential_selection_mode IN ('QUEUE','RANDOM')),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    channel_type TEXT NOT NULL CHECK (channel_type IN ('OPENAI','ANTHROPIC','GEMINI','VERTEX_AI','OPENAI_COMPATIBLE','RESPONSES_COMPATIBLE','ANTHROPIC_COMPATIBLE','GEMINI_COMPATIBLE','DEEPSEEK','CLINEPASS','CLIPROXYAPI','SILICONFLOW','OPENROUTER','OPENCODE_ZEN')),
    config_structure_version INTEGER NOT NULL CHECK (config_structure_version IN (1,2)),
    config_json TEXT NOT NULL CHECK (length(config_json) <= 8192),
    UNIQUE (provider_id, version_no),
    UNIQUE (provider_id, id),
    UNIQUE (provider_id, id, channel_type),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT
);

INSERT INTO provider_version (
    id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,
    channel_type,config_structure_version,config_json
)
SELECT id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,
       channel_type,config_structure_version,config_json
FROM r10407_keep_provider_version
ORDER BY provider_id,version_no;

CREATE TABLE request_channel_api_snapshot (
    request_record_id INTEGER PRIMARY KEY,
    provider_id INTEGER NOT NULL,
    provider_version_id INTEGER NOT NULL,
    channel_type TEXT NOT NULL,
    api_id TEXT NOT NULL,
    request_contract TEXT NOT NULL,
    rules_version INTEGER NOT NULL CHECK (rules_version IN (3,4,5)),
    selection_reason TEXT NOT NULL,
    provider_credential_id INTEGER NOT NULL,
    credential_form TEXT NOT NULL,
    credential_key_prefix TEXT NOT NULL,
    credential_key_last4 TEXT NOT NULL,
    patch_snapshot_schema_version INTEGER,
    patch_snapshot_payload TEXT,
    patch_snapshot_sha256 BLOB,
    actual_upstream_method TEXT NOT NULL,
    actual_upstream_url TEXT NOT NULL,
    actual_upstream_url_truncated BOOLEAN NOT NULL,
    actual_upstream_url_original_bytes INTEGER NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    FOREIGN KEY (provider_id,provider_version_id,channel_type) REFERENCES provider_version(provider_id,id,channel_type),
    FOREIGN KEY (provider_id,provider_credential_id,credential_form) REFERENCES provider_credential(provider_id,id,credential_form)
);

INSERT INTO request_channel_api_snapshot (
    request_record_id,provider_id,provider_version_id,channel_type,api_id,request_contract,
    rules_version,selection_reason,provider_credential_id,credential_form,credential_key_prefix,
    credential_key_last4,patch_snapshot_schema_version,patch_snapshot_payload,
    patch_snapshot_sha256,actual_upstream_method,actual_upstream_url,
    actual_upstream_url_truncated,actual_upstream_url_original_bytes
)
SELECT request_record_id,provider_id,provider_version_id,channel_type,api_id,request_contract,
       rules_version,selection_reason,provider_credential_id,credential_form,credential_key_prefix,
       credential_key_last4,patch_snapshot_schema_version,patch_snapshot_payload,
       patch_snapshot_sha256,actual_upstream_method,actual_upstream_url,
       actual_upstream_url_truncated,actual_upstream_url_original_bytes
FROM r10407_keep_request_channel_api_snapshot
ORDER BY request_record_id;

CREATE TRIGGER trg_immutable_provider_version_update
BEFORE UPDATE ON provider_version
BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;

CREATE TRIGGER trg_immutable_provider_version_delete
BEFORE DELETE ON provider_version
BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;

DROP TABLE r10407_keep_request_channel_api_snapshot;
DROP TABLE r10407_keep_provider_version;
