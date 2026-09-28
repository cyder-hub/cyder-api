-- Startup validates the source and fills the temporary
-- user_foundation_map with IDs from the process IdGenerator in one transaction.
CREATE TABLE users (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    username TEXT COLLATE "C" NOT NULL UNIQUE
        CHECK (length(username) BETWEEN 1 AND 64 AND username ~ '^[a-z0-9_-]+$'),
    nickname TEXT NOT NULL CHECK (length(btrim(nickname,
        chr(9)||chr(10)||chr(11)||chr(12)||chr(13)||chr(32)||chr(133)||chr(160)||
        chr(5760)||chr(8192)||chr(8193)||chr(8194)||chr(8195)||chr(8196)||
        chr(8197)||chr(8198)||chr(8199)||chr(8200)||chr(8201)||chr(8202)||
        chr(8232)||chr(8233)||chr(8239)||chr(8287)||chr(12288))) > 0),
    is_enabled BOOLEAN NOT NULL,
    rate_limit_rpm INTEGER CHECK (rate_limit_rpm IS NULL OR rate_limit_rpm > 0),
    max_concurrent_requests INTEGER CHECK (max_concurrent_requests IS NULL OR max_concurrent_requests > 0),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at)
);
ALTER TABLE users ADD CONSTRAINT users_id_username_key UNIQUE (id,username);
INSERT INTO users(id,username,nickname,is_enabled,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at)
SELECT m.user_id,k.current_name,k.current_name,(k.deleted_at IS NULL),
       v.rate_limit_rpm,v.max_concurrent_requests,0,k.created_at,k.updated_at
FROM api_key k JOIN api_key_version v ON v.api_key_id=k.id AND v.id=k.current_version_id
JOIN user_foundation_map m ON m.api_key_id=k.id;

ALTER TABLE api_key ADD COLUMN user_id BIGINT;
UPDATE api_key k SET user_id=m.user_id FROM user_foundation_map m WHERE k.id=m.api_key_id;
ALTER TABLE api_key ALTER COLUMN user_id SET NOT NULL;
ALTER TABLE api_key ADD CONSTRAINT api_key_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;
ALTER TABLE api_key ADD CONSTRAINT api_key_id_user_id_key UNIQUE (id,user_id);
CREATE INDEX idx_api_key_user ON api_key(user_id,id);

ALTER TABLE credit_account ADD COLUMN user_id BIGINT;
UPDATE credit_account a SET user_id=m.user_id FROM user_foundation_map m WHERE a.api_key_id=m.api_key_id;
ALTER TABLE credit_account ALTER COLUMN user_id SET NOT NULL;
ALTER TABLE credit_account ADD CONSTRAINT credit_account_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;
ALTER TABLE credit_account ADD CONSTRAINT credit_account_user_id_key UNIQUE (user_id);
ALTER TABLE credit_account ADD CONSTRAINT credit_account_id_user_id_key UNIQUE (id,user_id);
ALTER TABLE credit_account DROP CONSTRAINT credit_account_api_key_id_fkey;
ALTER TABLE credit_account DROP CONSTRAINT credit_account_api_key_id_key;
ALTER TABLE credit_account DROP COLUMN api_key_id;

ALTER TABLE request_record DISABLE TRIGGER trg_accounting_immutable_request_record;
ALTER TABLE request_record ADD COLUMN user_id BIGINT;
ALTER TABLE request_record ADD COLUMN username_snapshot TEXT COLLATE "C";
UPDATE request_record r SET user_id=k.user_id FROM api_key k WHERE r.api_key_id=k.id;
ALTER TABLE request_record ALTER COLUMN user_id SET NOT NULL;
ALTER TABLE request_record ADD CONSTRAINT request_record_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;
ALTER TABLE request_record ADD CONSTRAINT request_record_user_snapshot_fkey
    FOREIGN KEY (user_id,username_snapshot) REFERENCES users(id,username) ON DELETE RESTRICT;
ALTER TABLE request_record ADD CONSTRAINT request_record_user_snapshot_version_check
    CHECK ((evidence_schema_version=20)=(username_snapshot IS NOT NULL));
ALTER TABLE request_record ADD CONSTRAINT request_record_api_key_user_fkey
    FOREIGN KEY (api_key_id,user_id) REFERENCES api_key(id,user_id) ON DELETE RESTRICT;
ALTER TABLE request_record DROP CONSTRAINT request_record_evidence_schema_version_check;
ALTER TABLE request_record ADD CONSTRAINT request_record_evidence_schema_version_check
    CHECK (evidence_schema_version IN (17,18,19,20));
CREATE OR REPLACE FUNCTION guard_cost_fact_evidence_version() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM request_record r WHERE r.record_id=NEW.request_record_id
                   AND ((r.evidence_schema_version=17 AND NEW.schema_version=4) OR
                        (r.evidence_schema_version=18 AND NEW.schema_version=5) OR
                        (r.evidence_schema_version IN (19,20) AND NEW.schema_version=6))) THEN
        RAISE EXCEPTION 'CostFact schema does not match Evidence';
    END IF;
    RETURN NEW;
END $$;
ALTER TABLE request_record ENABLE TRIGGER trg_accounting_immutable_request_record;
CREATE INDEX idx_request_record_user_completed_at
    ON request_record(user_id,(received_at+total_duration_ms),record_id);
CREATE INDEX idx_request_record_user_received_at
    ON request_record(user_id,received_at,record_id);
CREATE INDEX idx_request_record_completed_at_user
    ON request_record((received_at+total_duration_ms),user_id,record_id);

CREATE OR REPLACE FUNCTION guard_accounting_credit_settlement_graph() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM cost_fact f
    JOIN request_record r ON r.record_id=f.request_record_id
    JOIN credit_account a ON a.id=NEW.credit_account_id AND a.user_id=r.user_id
    WHERE f.request_record_id=NEW.request_record_id AND r.api_key_id=NEW.api_key_id
      AND a.currency_code=NEW.account_currency_code
      AND ((NEW.schema_version=2 AND f.schema_version IN (4,5)) OR
           (NEW.schema_version=3 AND f.schema_version=6
            AND EXISTS (SELECT 1 FROM cost_component c WHERE c.request_record_id=f.request_record_id
                        AND c.billing_mode IN ('WALLET_ONLY','WALLET_AND_COST'))))) THEN
        RAISE EXCEPTION 'accounting component or schema mismatch';
    END IF;
    RETURN NEW;
END $$;

CREATE FUNCTION guard_user_identity_immutable() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.id <> OLD.id OR NEW.username <> OLD.username THEN
        RAISE EXCEPTION 'User identity is immutable';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_user_identity_immutable BEFORE UPDATE OF id,username ON users
FOR EACH ROW EXECUTE FUNCTION guard_user_identity_immutable();
CREATE FUNCTION guard_user_key_owner_immutable() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.user_id <> OLD.user_id THEN RAISE EXCEPTION 'API Key User owner is immutable'; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_user_key_owner_immutable BEFORE UPDATE OF user_id ON api_key
FOR EACH ROW EXECUTE FUNCTION guard_user_key_owner_immutable();
CREATE FUNCTION guard_user_account_owner_immutable() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.user_id <> OLD.user_id THEN RAISE EXCEPTION 'Credit Account User owner is immutable'; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_user_account_owner_immutable BEFORE UPDATE OF user_id ON credit_account
FOR EACH ROW EXECUTE FUNCTION guard_user_account_owner_immutable();
CREATE FUNCTION guard_user_request_owner_immutable() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.user_id <> OLD.user_id THEN RAISE EXCEPTION 'Request User owner is immutable'; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_user_request_owner_immutable BEFORE UPDATE OF user_id ON request_record
FOR EACH ROW EXECUTE FUNCTION guard_user_request_owner_immutable();

CREATE OR REPLACE FUNCTION guard_accounting_immutable_request_record() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.evidence_schema_version IN (19,20) THEN
        RAISE EXCEPTION 'accounting evidence is immutable';
    END IF;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $$;

DROP TABLE api_key_quota_rollup;

ALTER TABLE credit_replenishment_cycle
    ADD COLUMN execution_reason TEXT NOT NULL DEFAULT 'SCHEDULED'
        CHECK (execution_reason IN ('SCHEDULED','USER_ENABLED','PLAN_ENABLED')),
    ADD COLUMN executed_at BIGINT;
UPDATE credit_replenishment_cycle SET executed_at=created_at;
ALTER TABLE credit_replenishment_cycle ALTER COLUMN executed_at SET NOT NULL;
ALTER TABLE credit_replenishment_cycle ADD CONSTRAINT chk_user_replenishment_executed_at
    CHECK (executed_at >= scheduled_at AND executed_at=created_at);
CREATE OR REPLACE FUNCTION enforce_credit_replenishment_cycle_contract() RETURNS trigger AS $$
DECLARE
    selected_version_id BIGINT;
    selected_interval TEXT;
    selected_mode TEXT;
    selected_amount NUMERIC;
    selected_cap NUMERIC;
    expected_grant NUMERIC;
BEGIN
    SELECT v.id,v.interval_kind,v.mode,v.amount_picos::NUMERIC,v.cap_amount_picos::NUMERIC
      INTO selected_version_id,selected_interval,selected_mode,selected_amount,selected_cap
    FROM credit_replenishment_plan_version v
    WHERE v.plan_id=NEW.plan_id
      AND v.effective_from <= CASE WHEN NEW.execution_reason='SCHEDULED'
                                  THEN NEW.scheduled_at ELSE NEW.executed_at END
    ORDER BY v.effective_from DESC,v.version_no DESC LIMIT 1;
    IF selected_version_id IS NULL OR selected_version_id<>NEW.plan_version_id
       OR split_part(NEW.local_cycle_key,':',1)<>selected_interval THEN
        RAISE EXCEPTION 'User replenishment cycle version mismatch';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM credit_replenishment_plan p
        JOIN credit_account a ON a.id=p.credit_account_id
        JOIN users u ON u.id=a.user_id
        WHERE p.id=NEW.plan_id AND p.credit_account_id=NEW.credit_account_id
          AND p.enabled AND a.status='OPEN' AND u.is_enabled
          AND (NEW.execution_reason<>'SCHEDULED' OR p.next_scheduled_at=NEW.scheduled_at)) THEN
        RAISE EXCEPTION 'User replenishment cycle is not eligible';
    END IF;
    expected_grant := CASE WHEN selected_mode='FIXED_GRANT'
        THEN LEAST(selected_amount,GREATEST(selected_cap-NEW.balance_before_picos::NUMERIC,0))
        ELSE GREATEST(selected_amount-NEW.balance_before_picos::NUMERIC,0) END;
    IF NEW.granted_amount_picos::NUMERIC<>expected_grant
       OR (NEW.execution_reason<>'SCHEDULED' AND selected_mode<>'TOP_UP_TO')
       OR (selected_mode='TOP_UP_TO' AND NEW.granted_amount_picos=0) THEN
        RAISE EXCEPTION 'User replenishment cycle amount or reason mismatch';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;
CREATE FUNCTION guard_user_replenishment_cycle_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'User replenishment cycle is immutable';
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER trg_user_replenishment_cycle_immutable
BEFORE UPDATE OR DELETE ON credit_replenishment_cycle
FOR EACH ROW EXECUTE FUNCTION guard_user_replenishment_cycle_immutable();
