-- User console phase 2: append-only group access and Key count policy.
CREATE TABLE user_group (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0 AND name = trim(name)),
    description TEXT,
    default_action TEXT NOT NULL DEFAULT 'DENY' CHECK (default_action IN ('ALLOW','DENY')),
    is_enabled INTEGER NOT NULL DEFAULT 1 CHECK (is_enabled IN (0,1)),
    revision INTEGER NOT NULL DEFAULT 0 CHECK (revision >= 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
    deleted_at INTEGER CHECK (deleted_at IS NULL OR deleted_at >= created_at)
);
CREATE UNIQUE INDEX uq_user_group_live_name ON user_group(name) WHERE deleted_at IS NULL;

CREATE TABLE user_group_model_rule (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    group_id INTEGER NOT NULL REFERENCES user_group(id) ON DELETE RESTRICT,
    effect TEXT NOT NULL CHECK (effect IN ('ALLOW','DENY')),
    target_kind TEXT NOT NULL CHECK (target_kind IN ('PROVIDER','MODEL','LOGICAL_MODEL')),
    provider_id INTEGER REFERENCES provider(id) ON DELETE RESTRICT,
    model_id INTEGER REFERENCES model(id) ON DELETE RESTRICT,
    logical_model_id INTEGER REFERENCES logical_model(id) ON DELETE RESTRICT,
    CHECK (
        (target_kind='PROVIDER' AND provider_id IS NOT NULL AND provider_id > 0 AND model_id IS NULL AND logical_model_id IS NULL)
        OR (target_kind='MODEL' AND provider_id IS NULL AND model_id IS NOT NULL AND model_id > 0 AND logical_model_id IS NULL)
        OR (target_kind='LOGICAL_MODEL' AND provider_id IS NULL AND model_id IS NULL AND logical_model_id IS NOT NULL AND logical_model_id > 0)
    )
);
CREATE UNIQUE INDEX uq_user_group_provider_rule ON user_group_model_rule(group_id,effect,provider_id) WHERE target_kind='PROVIDER';
CREATE UNIQUE INDEX uq_user_group_model_rule ON user_group_model_rule(group_id,effect,model_id) WHERE target_kind='MODEL';
CREATE UNIQUE INDEX uq_user_group_logical_rule ON user_group_model_rule(group_id,effect,logical_model_id) WHERE target_kind='LOGICAL_MODEL';
CREATE INDEX idx_user_group_model_rule_group ON user_group_model_rule(group_id);

CREATE TABLE user_group_member (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    group_id INTEGER NOT NULL REFERENCES user_group(id) ON DELETE RESTRICT,
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    PRIMARY KEY (user_id,group_id)
);
CREATE INDEX idx_user_group_member_group ON user_group_member(group_id,user_id);

CREATE TABLE user_model_access_policy (
    id INTEGER PRIMARY KEY CHECK (id=1),
    default_group_id INTEGER REFERENCES user_group(id) ON DELETE RESTRICT,
    access_revision INTEGER NOT NULL CHECK (access_revision >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
);
INSERT INTO user_model_access_policy(id,default_group_id,access_revision,updated_at)
VALUES(1,NULL,0,0);

CREATE TABLE user_key_policy (
    id INTEGER PRIMARY KEY CHECK (id=1),
    max_keys_per_user INTEGER NOT NULL CHECK (max_keys_per_user BETWEEN 1 AND 2147483647),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
);
INSERT INTO user_key_policy(id,max_keys_per_user,revision,updated_at) VALUES(1,5,0,0);
