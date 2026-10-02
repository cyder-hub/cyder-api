-- Step 21. Preserve all identities, verifiers, envelopes and sessions.
ALTER TABLE users DROP CONSTRAINT users_role_check;
ALTER TABLE users ADD CONSTRAINT users_role_check
    CHECK (role IN ('admin','manager','user') AND (role <> 'admin' OR is_enabled));
CREATE OR REPLACE FUNCTION guard_user_login_role() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.role<>OLD.role AND (
        OLD.role='admin' OR NEW.role='admin'
        OR NEW.revision<>OLD.revision+1 OR NEW.credential_revision<>OLD.credential_revision+1
        OR NEW.credential_epoch=OLD.credential_epoch
        OR NEW.updated_at<OLD.updated_at OR NEW.credential_updated_at<OLD.credential_updated_at
        OR NEW.password_verifier IS DISTINCT FROM OLD.password_verifier
        OR NEW.credential_created_at IS DISTINCT FROM OLD.credential_created_at
        OR NEW.nickname IS DISTINCT FROM OLD.nickname OR NEW.is_enabled IS DISTINCT FROM OLD.is_enabled
        OR NEW.rate_limit_rpm IS DISTINCT FROM OLD.rate_limit_rpm
        OR NEW.max_concurrent_requests IS DISTINCT FROM OLD.max_concurrent_requests) THEN
        RAISE EXCEPTION 'role change requires both revisions and a new credential epoch';
    END IF;
    IF OLD.role='admin' AND NOT NEW.is_enabled THEN RAISE EXCEPTION 'admin cannot be disabled'; END IF;
    IF OLD.role IN ('user','manager') AND OLD.is_enabled AND NOT NEW.is_enabled
        AND NEW.credential_epoch=OLD.credential_epoch THEN
        RAISE EXCEPTION 'disabling User requires a new credential epoch';
    END IF;
    RETURN NEW;
END $$;
CREATE FUNCTION guard_admin_no_delete() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.role='admin' THEN RAISE EXCEPTION 'admin cannot be deleted'; END IF;
    RETURN OLD;
END $$;
CREATE TRIGGER trg_admin_no_delete BEFORE DELETE ON users
FOR EACH ROW EXECUTE FUNCTION guard_admin_no_delete();
CREATE OR REPLACE FUNCTION guard_user_totp_admin() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS(SELECT 1 FROM users WHERE id=NEW.user_id AND is_enabled) THEN
        RAISE EXCEPTION 'TOTP requires enabled User';
    END IF;
    IF TG_OP='UPDATE' AND NEW.user_id<>OLD.user_id THEN RAISE EXCEPTION 'TOTP owner is immutable'; END IF;
    RETURN NEW;
END $$;
