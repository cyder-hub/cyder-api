-- Step 21. Bootstrap owns the outer transaction, foreign_keys=OFF,
-- legacy_alter_table=ON and the final foreign_key_check. No facts are rewritten.
CREATE TABLE users_role_migration (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    username TEXT COLLATE BINARY NOT NULL UNIQUE
        CHECK (length(username) BETWEEN 1 AND 64 AND username NOT GLOB '*[^a-z0-9_-]*'),
    nickname TEXT NOT NULL CHECK (length(trim(nickname,
        char(9,10,11,12,13,32,133,160,5760,8192,8193,8194,8195,8196,8197,
             8198,8199,8200,8201,8202,8232,8233,8239,8287,12288))) > 0),
    is_enabled BOOLEAN NOT NULL CHECK (is_enabled IN (0,1)),
    rate_limit_rpm INTEGER CHECK (rate_limit_rpm IS NULL OR rate_limit_rpm > 0),
    max_concurrent_requests INTEGER CHECK (max_concurrent_requests IS NULL OR max_concurrent_requests > 0),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
    role TEXT NOT NULL DEFAULT 'user'
        CHECK (role IN ('admin','manager','user') AND (role <> 'admin' OR is_enabled=1)),
    password_verifier TEXT CHECK (password_verifier IS NULL OR
        (length(password_verifier) BETWEEN 20 AND 1024 AND substr(password_verifier,1,10)='$argon2id$')),
    credential_epoch TEXT NOT NULL CHECK (length(credential_epoch)=36 AND credential_epoch=lower(credential_epoch)),
    credential_revision INTEGER NOT NULL DEFAULT 0 CHECK (credential_revision >= 0),
    credential_created_at INTEGER CHECK (credential_created_at IS NULL OR credential_created_at >= 0),
    credential_updated_at INTEGER CHECK (credential_updated_at IS NULL OR credential_updated_at >= credential_created_at),
    CHECK (
        (password_verifier IS NULL AND role='user' AND credential_revision=0
            AND credential_created_at IS NULL AND credential_updated_at IS NULL)
        OR
        (password_verifier IS NOT NULL AND credential_revision>=1
            AND credential_created_at IS NOT NULL AND credential_updated_at IS NOT NULL)
    ),
    UNIQUE (id,username)
);
INSERT INTO users_role_migration(id,username,nickname,is_enabled,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision,credential_created_at,credential_updated_at) SELECT id,username,nickname,is_enabled,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision,credential_created_at,credential_updated_at FROM users;
DROP TABLE users;
ALTER TABLE users_role_migration RENAME TO users;
CREATE UNIQUE INDEX uq_users_single_admin ON users(role) WHERE role='admin';
CREATE TRIGGER trg_user_identity_immutable BEFORE UPDATE OF id,username ON users
WHEN NEW.id<>OLD.id OR NEW.username<>OLD.username
BEGIN SELECT RAISE(ABORT,'User identity is immutable'); END;
CREATE TRIGGER trg_user_role_change BEFORE UPDATE OF role ON users
WHEN NEW.role<>OLD.role AND (
    OLD.role='admin' OR NEW.role='admin'
    OR NEW.revision<>OLD.revision+1 OR NEW.credential_revision<>OLD.credential_revision+1
    OR NEW.credential_epoch=OLD.credential_epoch
    OR NEW.updated_at<OLD.updated_at OR NEW.credential_updated_at<OLD.credential_updated_at
    OR NEW.password_verifier IS NOT OLD.password_verifier
    OR NEW.credential_created_at IS NOT OLD.credential_created_at
    OR NEW.nickname IS NOT OLD.nickname OR NEW.is_enabled IS NOT OLD.is_enabled
    OR NEW.rate_limit_rpm IS NOT OLD.rate_limit_rpm
    OR NEW.max_concurrent_requests IS NOT OLD.max_concurrent_requests)
BEGIN SELECT RAISE(ABORT,'role change requires both revisions and a new credential epoch'); END;
CREATE TRIGGER trg_admin_enabled BEFORE UPDATE OF is_enabled ON users
WHEN OLD.role='admin' AND NEW.is_enabled<>1
BEGIN SELECT RAISE(ABORT,'admin cannot be disabled'); END;
CREATE TRIGGER trg_admin_no_delete BEFORE DELETE ON users WHEN OLD.role='admin'
BEGIN SELECT RAISE(ABORT,'admin cannot be deleted'); END;
CREATE TRIGGER trg_user_disable_epoch BEFORE UPDATE OF is_enabled ON users
WHEN OLD.role IN ('user','manager') AND OLD.is_enabled=1 AND NEW.is_enabled=0
    AND NEW.credential_epoch=OLD.credential_epoch
BEGIN SELECT RAISE(ABORT,'disabling User requires a new credential epoch'); END;
CREATE TRIGGER trg_user_credential_required BEFORE INSERT ON users
WHEN NEW.credential_epoch='00000000-0000-0000-0000-000000000000'
BEGIN SELECT RAISE(ABORT,'new User requires credential epoch'); END;
DROP TRIGGER trg_user_totp_admin_insert;
CREATE TRIGGER trg_user_totp_enabled_insert BEFORE INSERT ON user_totp
WHEN NOT EXISTS(SELECT 1 FROM users WHERE id=NEW.user_id AND is_enabled=1)
BEGIN SELECT RAISE(ABORT,'TOTP requires enabled User'); END;
