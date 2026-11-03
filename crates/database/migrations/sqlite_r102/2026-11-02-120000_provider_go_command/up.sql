-- Bootstrap owns the outer transaction and registration.
CREATE TABLE "provider32_new_provider_version" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    provider_id INTEGER NOT NULL CHECK (provider_id > 0),
    is_enabled BOOLEAN NOT NULL,
    credential_selection_mode TEXT NOT NULL CHECK (credential_selection_mode IN ('QUEUE','RANDOM')),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    channel_type TEXT NOT NULL CHECK (channel_type IN ('OPENAI','ANTHROPIC','GEMINI','VERTEX_AI','OPENAI_COMPATIBLE','RESPONSES_COMPATIBLE','ANTHROPIC_COMPATIBLE','GEMINI_COMPATIBLE','DEEPSEEK','CLINEPASS','CLIPROXYAPI','SILICONFLOW','OPENROUTER','OPENCODE_ZEN','XAI','NEW_API','OPENCODE_GO','COMMAND_CODE')),
    config_structure_version INTEGER NOT NULL CHECK (config_structure_version IN (1,2)),
    config_json TEXT NOT NULL CHECK (length(config_json) <= 8192),
    CHECK (channel_type NOT IN ('XAI','NEW_API','OPENCODE_GO','COMMAND_CODE') OR config_structure_version = 2),
    UNIQUE (provider_id, id),
    UNIQUE (provider_id, id, channel_type),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT
);
INSERT INTO provider32_new_provider_version("id","provider_id","is_enabled","credential_selection_mode","created_at","channel_type","config_structure_version","config_json") SELECT "id","provider_id","is_enabled","credential_selection_mode","created_at","channel_type","config_structure_version","config_json" FROM provider_version;
-- PROVIDER32_AFTER_COPY
DROP TABLE provider_version;
ALTER TABLE provider32_new_provider_version RENAME TO provider_version;
CREATE TRIGGER trg_immutable_provider_version_delete
BEFORE DELETE ON provider_version
BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;
CREATE TRIGGER trg_immutable_provider_version_update
BEFORE UPDATE ON provider_version
BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;
