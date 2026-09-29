-- User login 17 -> 18. Startup supplies one temporary parameter row after
-- validating the 17-step source; the registry marker follows the audit.
ALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT 'user'
    CHECK (role IN ('admin','user') AND (role <> 'admin' OR is_enabled = 1));
ALTER TABLE users ADD COLUMN password_verifier TEXT
    CHECK (password_verifier IS NULL OR
           (length(password_verifier) BETWEEN 20 AND 1024 AND substr(password_verifier,1,10)='$argon2id$'));
ALTER TABLE users ADD COLUMN credential_epoch TEXT NOT NULL
    DEFAULT '00000000-0000-0000-0000-000000000000'
    CHECK (length(credential_epoch)=36 AND credential_epoch=lower(credential_epoch));
ALTER TABLE users ADD COLUMN credential_revision INTEGER NOT NULL DEFAULT 0
    CHECK (credential_revision >= 0);
ALTER TABLE users ADD COLUMN credential_created_at INTEGER
    CHECK (credential_created_at IS NULL OR credential_created_at >= 0);
ALTER TABLE users ADD COLUMN credential_updated_at INTEGER
    CHECK (credential_updated_at IS NULL OR credential_updated_at >= credential_created_at);
CREATE UNIQUE INDEX uq_users_single_admin ON users(role) WHERE role='admin';
CREATE TRIGGER trg_user_role_immutable BEFORE UPDATE OF role ON users
WHEN NEW.role <> OLD.role BEGIN SELECT RAISE(ABORT,'User role is immutable'); END;
CREATE TRIGGER trg_admin_enabled BEFORE UPDATE OF is_enabled ON users
WHEN OLD.role='admin' AND NEW.is_enabled<>1 BEGIN SELECT RAISE(ABORT,'admin cannot be disabled'); END;
CREATE TRIGGER trg_user_disable_epoch BEFORE UPDATE OF is_enabled ON users
WHEN OLD.role='user' AND OLD.is_enabled=1 AND NEW.is_enabled=0
    AND NEW.credential_epoch=OLD.credential_epoch
BEGIN SELECT RAISE(ABORT,'disabling User requires a new credential epoch'); END;
CREATE TRIGGER trg_user_credential_required BEFORE INSERT ON users
WHEN NEW.credential_epoch='00000000-0000-0000-0000-000000000000'
BEGIN SELECT RAISE(ABORT,'new User requires credential epoch'); END;
CREATE TRIGGER trg_user_credential_state_insert BEFORE INSERT ON users
WHEN NOT (
    (NEW.password_verifier IS NULL AND NEW.role='user' AND NEW.credential_revision=0
        AND NEW.credential_created_at IS NULL AND NEW.credential_updated_at IS NULL)
    OR
    (NEW.password_verifier IS NOT NULL AND NEW.credential_revision>=1
        AND NEW.credential_created_at IS NOT NULL AND NEW.credential_updated_at IS NOT NULL)
)
BEGIN SELECT RAISE(ABORT,'User credential state is invalid'); END;
CREATE TRIGGER trg_user_credential_state_update BEFORE UPDATE OF role,password_verifier,credential_revision,credential_created_at,credential_updated_at ON users
WHEN NOT (
    (NEW.password_verifier IS NULL AND NEW.role='user' AND NEW.credential_revision=0
        AND NEW.credential_created_at IS NULL AND NEW.credential_updated_at IS NULL)
    OR
    (NEW.password_verifier IS NOT NULL AND NEW.credential_revision>=1
        AND NEW.credential_created_at IS NOT NULL AND NEW.credential_updated_at IS NOT NULL)
)
BEGIN SELECT RAISE(ABORT,'User credential state is invalid'); END;

INSERT INTO users(id,username,nickname,is_enabled,rate_limit_rpm,max_concurrent_requests,
                  revision,created_at,updated_at,role,password_verifier,credential_epoch,
                  credential_revision,credential_created_at,credential_updated_at)
SELECT p.admin_id,'admin','Administrator',1,NULL,NULL,0,p.now_ms,p.now_ms,'admin',
       m.password_verifier,m.credential_epoch,1,m.created_at,m.updated_at
FROM manager_credential m CROSS JOIN user_login_parameters p;
INSERT INTO credit_account(id,user_id,currency_code,status,revision,created_at,updated_at,closed_at)
SELECT p.account_id,p.admin_id,p.currency_code,'OPEN',0,p.now_ms,p.now_ms,NULL
FROM manager_credential m CROSS JOIN user_login_parameters p;
INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,
                                      consumed_amount_picos,unknown_exposure_count,updated_at)
SELECT p.account_id,0,0,0,0,p.now_ms
FROM manager_credential m CROSS JOIN user_login_parameters p;

CREATE TABLE user_auth_session (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    user_id INTEGER NOT NULL CHECK (user_id > 0),
    current_refresh_jti TEXT NOT NULL UNIQUE CHECK (length(current_refresh_jti) BETWEEN 1 AND 128),
    refresh_generation INTEGER NOT NULL CHECK (refresh_generation >= 0),
    session_version INTEGER NOT NULL CHECK (session_version > 0),
    signing_key_id TEXT NOT NULL CHECK (length(signing_key_id) BETWEEN 1 AND 128),
    credential_epoch TEXT NOT NULL CHECK (length(credential_epoch)=36 AND credential_epoch=lower(credential_epoch)),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    last_rotated_at INTEGER NOT NULL CHECK (last_rotated_at >= created_at),
    idle_expires_at INTEGER NOT NULL CHECK (idle_expires_at >= last_rotated_at),
    absolute_expires_at INTEGER NOT NULL CHECK (absolute_expires_at >= idle_expires_at),
    revoked_at INTEGER CHECK (revoked_at IS NULL OR revoked_at >= created_at),
    revoked_reason TEXT CHECK (revoked_reason IS NULL OR length(revoked_reason) BETWEEN 1 AND 128),
    CHECK ((revoked_at IS NULL) = (revoked_reason IS NULL)),
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT
);
CREATE INDEX idx_user_auth_session_user_idle ON user_auth_session(user_id,idle_expires_at,id);

CREATE TABLE user_totp (
    user_id INTEGER PRIMARY KEY CHECK (user_id > 0),
    secret_ciphertext BLOB NOT NULL CHECK (length(secret_ciphertext) BETWEEN 1 AND 4096),
    secret_nonce BLOB NOT NULL CHECK (length(secret_nonce)=24),
    secret_format_version INTEGER NOT NULL CHECK (secret_format_version=1),
    secret_key_fingerprint TEXT NOT NULL CHECK (length(secret_key_fingerprint)=64 AND secret_key_fingerprint=lower(secret_key_fingerprint) AND secret_key_fingerprint NOT GLOB '*[^0-9a-f]*'),
    last_accepted_step INTEGER NOT NULL CHECK (last_accepted_step >= 0),
    enabled_at INTEGER NOT NULL CHECK (enabled_at >= 0),
    binding_version TEXT NOT NULL CHECK (binding_version IN ('LEGACY_MANAGER_V1','USER_V1')),
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT
);
CREATE TRIGGER trg_user_totp_admin_insert BEFORE INSERT ON user_totp
WHEN NOT EXISTS(SELECT 1 FROM users WHERE id=NEW.user_id AND role='admin' AND is_enabled=1)
BEGIN SELECT RAISE(ABORT,'TOTP requires administrator'); END;
CREATE TRIGGER trg_user_totp_owner_immutable BEFORE UPDATE OF user_id ON user_totp
WHEN NEW.user_id<>OLD.user_id BEGIN SELECT RAISE(ABORT,'TOTP owner is immutable'); END;
INSERT INTO user_totp(user_id,secret_ciphertext,secret_nonce,secret_format_version,
                      secret_key_fingerprint,last_accepted_step,enabled_at,binding_version)
SELECT p.admin_id,m.totp_secret_ciphertext,m.totp_secret_nonce,m.totp_secret_format_version,
       m.totp_secret_key_fingerprint,m.totp_last_accepted_step,m.totp_enabled_at,'LEGACY_MANAGER_V1'
FROM manager_credential m CROSS JOIN user_login_parameters p
WHERE m.totp_secret_ciphertext IS NOT NULL;
CREATE TRIGGER trg_user_totp_no_new_legacy BEFORE INSERT ON user_totp
WHEN NEW.binding_version='LEGACY_MANAGER_V1'
BEGIN SELECT RAISE(ABORT,'legacy TOTP binding is migration-only'); END;
CREATE TRIGGER trg_user_totp_no_return_to_legacy BEFORE UPDATE OF binding_version ON user_totp
WHEN NEW.binding_version='LEGACY_MANAGER_V1'
BEGIN SELECT RAISE(ABORT,'legacy TOTP binding is migration-only'); END;

CREATE TABLE user_totp_recovery_code (
    user_id INTEGER NOT NULL CHECK (user_id > 0),
    code_id TEXT NOT NULL CHECK (length(code_id)=4 AND code_id=upper(code_id) AND code_id NOT GLOB '*[^0123456789ABCDEFGHJKMNPQRSTVWXYZ]*'),
    code_verifier TEXT NOT NULL CHECK (length(code_verifier) BETWEEN 20 AND 1024),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    PRIMARY KEY (user_id,code_id),
    FOREIGN KEY (user_id) REFERENCES user_totp(user_id) ON DELETE RESTRICT
);
INSERT INTO user_totp_recovery_code(user_id,code_id,code_verifier,created_at)
SELECT p.admin_id,r.code_id,r.code_verifier,r.created_at
FROM manager_totp_recovery_code r CROSS JOIN user_login_parameters p;

DROP TABLE manager_auth_instance;
DROP TABLE manager_totp_recovery_code;
DROP TABLE manager_credential;
