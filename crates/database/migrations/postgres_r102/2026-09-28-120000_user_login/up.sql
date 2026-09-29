-- User login 17 -> 18. Startup supplies one temporary parameter row after
-- validating the 17-step source; the registry marker follows the audit.
ALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT 'user';
ALTER TABLE users ADD CONSTRAINT users_role_check
    CHECK (role IN ('admin','user') AND (role <> 'admin' OR is_enabled));
ALTER TABLE users ADD COLUMN password_verifier TEXT;
ALTER TABLE users ADD CONSTRAINT users_password_verifier_check
    CHECK (password_verifier IS NULL OR
           (length(password_verifier) BETWEEN 20 AND 1024 AND left(password_verifier,10)='$argon2id$'));
ALTER TABLE users ADD COLUMN credential_epoch TEXT NOT NULL
    DEFAULT '00000000-0000-0000-0000-000000000000';
ALTER TABLE users ADD CONSTRAINT users_credential_epoch_check
    CHECK (length(credential_epoch)=36 AND credential_epoch=lower(credential_epoch));
ALTER TABLE users ADD COLUMN credential_revision BIGINT NOT NULL DEFAULT 0
    CHECK (credential_revision >= 0);
ALTER TABLE users ADD COLUMN credential_created_at BIGINT
    CHECK (credential_created_at IS NULL OR credential_created_at >= 0);
ALTER TABLE users ADD COLUMN credential_updated_at BIGINT
    CHECK (credential_updated_at IS NULL OR credential_updated_at >= credential_created_at);
ALTER TABLE users ADD CONSTRAINT users_credential_state_check CHECK (
    (password_verifier IS NULL AND role='user' AND credential_revision=0
        AND credential_created_at IS NULL AND credential_updated_at IS NULL)
    OR
    (password_verifier IS NOT NULL AND credential_revision>=1
        AND credential_created_at IS NOT NULL AND credential_updated_at IS NOT NULL)
);
CREATE UNIQUE INDEX uq_users_single_admin ON users(role) WHERE role='admin';
CREATE FUNCTION guard_user_login_role() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.role<>OLD.role THEN RAISE EXCEPTION 'User role is immutable'; END IF;
    IF OLD.role='admin' AND NOT NEW.is_enabled THEN RAISE EXCEPTION 'admin cannot be disabled'; END IF;
    IF OLD.role='user' AND OLD.is_enabled AND NOT NEW.is_enabled
        AND NEW.credential_epoch=OLD.credential_epoch THEN
        RAISE EXCEPTION 'disabling User requires a new credential epoch';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_user_login_role BEFORE UPDATE OF role,is_enabled ON users
FOR EACH ROW EXECUTE FUNCTION guard_user_login_role();
CREATE FUNCTION guard_user_login_credential_epoch() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.credential_epoch='00000000-0000-0000-0000-000000000000' THEN
        RAISE EXCEPTION 'new User requires credential epoch';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_user_login_credential_epoch BEFORE INSERT ON users
FOR EACH ROW EXECUTE FUNCTION guard_user_login_credential_epoch();

INSERT INTO users(id,username,nickname,is_enabled,rate_limit_rpm,max_concurrent_requests,
                  revision,created_at,updated_at,role,password_verifier,credential_epoch,
                  credential_revision,credential_created_at,credential_updated_at)
SELECT p.admin_id,'admin','Administrator',TRUE,NULL,NULL,0,p.now_ms,p.now_ms,'admin',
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
    id BIGINT PRIMARY KEY CHECK (id > 0),
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    current_refresh_jti TEXT NOT NULL UNIQUE CHECK (length(current_refresh_jti) BETWEEN 1 AND 128),
    refresh_generation BIGINT NOT NULL CHECK (refresh_generation >= 0),
    session_version BIGINT NOT NULL CHECK (session_version > 0),
    signing_key_id TEXT NOT NULL CHECK (length(signing_key_id) BETWEEN 1 AND 128),
    credential_epoch TEXT NOT NULL CHECK (length(credential_epoch)=36 AND credential_epoch=lower(credential_epoch)),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    last_rotated_at BIGINT NOT NULL CHECK (last_rotated_at >= created_at),
    idle_expires_at BIGINT NOT NULL CHECK (idle_expires_at >= last_rotated_at),
    absolute_expires_at BIGINT NOT NULL CHECK (absolute_expires_at >= idle_expires_at),
    revoked_at BIGINT CHECK (revoked_at IS NULL OR revoked_at >= created_at),
    revoked_reason TEXT CHECK (revoked_reason IS NULL OR length(revoked_reason) BETWEEN 1 AND 128),
    CHECK ((revoked_at IS NULL) = (revoked_reason IS NULL))
);
CREATE INDEX idx_user_auth_session_user_idle ON user_auth_session(user_id,idle_expires_at,id);

CREATE TABLE user_totp (
    user_id BIGINT PRIMARY KEY REFERENCES users(id) ON DELETE RESTRICT,
    secret_ciphertext BYTEA NOT NULL CHECK (octet_length(secret_ciphertext) BETWEEN 1 AND 4096),
    secret_nonce BYTEA NOT NULL CHECK (octet_length(secret_nonce)=24),
    secret_format_version INTEGER NOT NULL CHECK (secret_format_version=1),
    secret_key_fingerprint TEXT NOT NULL CHECK (secret_key_fingerprint ~ '^[0-9a-f]{64}$'),
    last_accepted_step BIGINT NOT NULL CHECK (last_accepted_step >= 0),
    enabled_at BIGINT NOT NULL CHECK (enabled_at >= 0),
    binding_version TEXT NOT NULL CHECK (binding_version IN ('LEGACY_MANAGER_V1','USER_V1'))
);
CREATE FUNCTION guard_user_totp_admin() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS(SELECT 1 FROM users WHERE id=NEW.user_id AND role='admin' AND is_enabled) THEN
        RAISE EXCEPTION 'TOTP requires administrator';
    END IF;
    IF TG_OP='UPDATE' AND NEW.user_id<>OLD.user_id THEN RAISE EXCEPTION 'TOTP owner is immutable'; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_user_totp_admin BEFORE INSERT OR UPDATE OF user_id ON user_totp
FOR EACH ROW EXECUTE FUNCTION guard_user_totp_admin();
INSERT INTO user_totp(user_id,secret_ciphertext,secret_nonce,secret_format_version,
                      secret_key_fingerprint,last_accepted_step,enabled_at,binding_version)
SELECT p.admin_id,m.totp_secret_ciphertext,m.totp_secret_nonce,m.totp_secret_format_version,
       m.totp_secret_key_fingerprint,m.totp_last_accepted_step,m.totp_enabled_at,'LEGACY_MANAGER_V1'
FROM manager_credential m CROSS JOIN user_login_parameters p
WHERE m.totp_secret_ciphertext IS NOT NULL;
CREATE FUNCTION guard_user_totp_no_new_legacy() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.binding_version='LEGACY_MANAGER_V1' THEN
        RAISE EXCEPTION 'legacy TOTP binding is migration-only';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_user_totp_no_new_legacy BEFORE INSERT OR UPDATE OF binding_version ON user_totp
FOR EACH ROW EXECUTE FUNCTION guard_user_totp_no_new_legacy();

CREATE TABLE user_totp_recovery_code (
    user_id BIGINT NOT NULL REFERENCES user_totp(user_id) ON DELETE RESTRICT,
    code_id TEXT NOT NULL CHECK (code_id ~ '^[0-9A-HJKMNP-TV-Z]{4}$'),
    code_verifier TEXT NOT NULL CHECK (length(code_verifier) BETWEEN 20 AND 1024),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    PRIMARY KEY (user_id,code_id)
);
INSERT INTO user_totp_recovery_code(user_id,code_id,code_verifier,created_at)
SELECT p.admin_id,r.code_id,r.code_verifier,r.created_at
FROM manager_totp_recovery_code r CROSS JOIN user_login_parameters p;

DROP TABLE manager_auth_instance;
DROP TABLE manager_totp_recovery_code;
DROP TABLE manager_credential;
ALTER TABLE users ALTER COLUMN credential_epoch DROP DEFAULT;
