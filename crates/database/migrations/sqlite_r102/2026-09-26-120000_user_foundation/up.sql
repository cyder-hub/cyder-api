-- Startup validates the exact sixteen-step source, every
-- Key root and its account, and fills temp.user_foundation_map inside one
-- transaction with IDs from the process IdGenerator before executing this SQL.
DROP TRIGGER trg_accounting_credit_settlement_graph;

CREATE TABLE users (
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
    UNIQUE (id,username)
);
INSERT INTO users(id,username,nickname,is_enabled,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at)
SELECT m.user_id,k.current_name,k.current_name,
       CASE WHEN k.deleted_at IS NULL THEN 1 ELSE 0 END,
       v.rate_limit_rpm,v.max_concurrent_requests,0,k.created_at,k.updated_at
FROM api_key k JOIN api_key_version v ON v.api_key_id=k.id AND v.id=k.current_version_id
JOIN user_foundation_map m ON m.api_key_id=k.id;

CREATE TABLE api_key_next (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    user_id INTEGER NOT NULL CHECK (user_id > 0),
    current_version_id INTEGER NOT NULL,
    current_name TEXT NOT NULL CHECK (length(current_name) BETWEEN 1 AND 120),
    description TEXT,
    revision INTEGER NOT NULL CHECK (revision >= 0),
    deleted_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (id,current_version_id),
    UNIQUE (id,user_id),
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT,
    FOREIGN KEY (id,current_version_id) REFERENCES api_key_version(api_key_id,id)
        DEFERRABLE INITIALLY DEFERRED
);
INSERT INTO api_key_next(id,user_id,current_version_id,current_name,description,revision,deleted_at,created_at,updated_at)
SELECT k.id,m.user_id,k.current_version_id,k.current_name,k.description,k.revision,k.deleted_at,k.created_at,k.updated_at
FROM api_key k JOIN user_foundation_map m ON m.api_key_id=k.id;
DROP TABLE api_key;
ALTER TABLE api_key_next RENAME TO api_key;
CREATE UNIQUE INDEX uq_api_key_live_name ON api_key(current_name) WHERE deleted_at IS NULL;
CREATE INDEX idx_api_key_user ON api_key(user_id,id);
CREATE TRIGGER trg_user_key_owner_immutable BEFORE UPDATE OF user_id ON api_key
WHEN NEW.user_id <> OLD.user_id
BEGIN SELECT RAISE(ABORT,'API Key User owner is immutable'); END;

CREATE TABLE credit_account_next (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    user_id INTEGER NOT NULL UNIQUE CHECK (user_id > 0),
    currency_code TEXT NOT NULL CHECK (length(currency_code)=3),
    status TEXT NOT NULL CHECK (status IN ('OPEN','CLOSED')),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    closed_at INTEGER,
    UNIQUE (id,user_id),
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT
);
INSERT INTO credit_account_next(id,user_id,currency_code,status,revision,created_at,updated_at,closed_at)
SELECT a.id,m.user_id,a.currency_code,a.status,a.revision,a.created_at,a.updated_at,a.closed_at
FROM credit_account a JOIN user_foundation_map m ON m.api_key_id=a.api_key_id;
DROP TABLE credit_account;
ALTER TABLE credit_account_next RENAME TO credit_account;
CREATE TRIGGER trg_user_account_owner_immutable BEFORE UPDATE OF user_id ON credit_account
WHEN NEW.user_id <> OLD.user_id
BEGIN SELECT RAISE(ABORT,'Credit Account User owner is immutable'); END;

CREATE TABLE request_record_next (
    record_id INTEGER PRIMARY KEY CHECK (record_id > 0), request_id TEXT NOT NULL UNIQUE,
    client_request_id TEXT, user_id INTEGER NOT NULL CHECK (user_id > 0),
    username_snapshot TEXT,
    api_key_id INTEGER NOT NULL, api_key_version_id INTEGER NOT NULL,
    api_key_credential_id INTEGER NOT NULL,
    logical_model_id INTEGER, logical_model_version_id INTEGER,
    operation TEXT NOT NULL CHECK (operation IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS')),
    downstream_protocol TEXT NOT NULL CHECK (downstream_protocol IN ('OPENAI','RESPONSES','ANTHROPIC','GEMINI')),
    requested_model_name TEXT NOT NULL,
    requested_model_namespace TEXT NOT NULL CHECK (requested_model_namespace IN ('PHYSICAL','LOGICAL')),
    requested_model_variant TEXT NOT NULL CHECK (requested_model_variant IN ('BASE','SUFFIX')),
    status TEXT NOT NULL CHECK (status IN ('SUCCESS','ERROR','CANCELLED')),
    terminal_stage TEXT NOT NULL CHECK (terminal_stage IN ('PRE_DISPATCH','UPSTREAM','DOWNSTREAM_DELIVERY')),
    visibility TEXT NOT NULL CHECK (visibility IN ('not_visible','headers_committed','body_started','unknown')),
    error_code TEXT, received_at INTEGER NOT NULL, persisted_at INTEGER NOT NULL,
    total_duration_ms INTEGER NOT NULL,
    upstream_request_sent_after_ms INTEGER, first_response_body_after_ms INTEGER,
    first_token_after_ms INTEGER,
    evidence_schema_version INTEGER NOT NULL CHECK (evidence_schema_version IN (17,18,19,20)),
    evidence_content_sha256 BLOB NOT NULL, canonical_request_sha256 BLOB NOT NULL UNIQUE,
    CHECK ((evidence_schema_version=20 AND username_snapshot IS NOT NULL)
        OR (evidence_schema_version<>20 AND username_snapshot IS NULL)),
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT,
    FOREIGN KEY (user_id,username_snapshot) REFERENCES users(id,username) ON DELETE RESTRICT,
    FOREIGN KEY (api_key_id,user_id) REFERENCES api_key(id,user_id) ON DELETE RESTRICT,
    FOREIGN KEY (api_key_id,api_key_version_id) REFERENCES api_key_version(api_key_id,id),
    FOREIGN KEY (api_key_id,api_key_credential_id) REFERENCES api_key_credential(api_key_id,id),
    FOREIGN KEY (logical_model_id,logical_model_version_id)
        REFERENCES logical_model_version(logical_model_id,id)
);
INSERT INTO request_record_next(
    record_id,request_id,client_request_id,user_id,api_key_id,api_key_version_id,
    api_key_credential_id,logical_model_id,logical_model_version_id,operation,
    downstream_protocol,requested_model_name,requested_model_namespace,
    requested_model_variant,status,terminal_stage,visibility,error_code,received_at,
    persisted_at,total_duration_ms,upstream_request_sent_after_ms,
    first_response_body_after_ms,first_token_after_ms,evidence_schema_version,
    evidence_content_sha256,canonical_request_sha256)
SELECT r.record_id,r.request_id,r.client_request_id,m.user_id,r.api_key_id,
    r.api_key_version_id,r.api_key_credential_id,r.logical_model_id,
    r.logical_model_version_id,r.operation,r.downstream_protocol,r.requested_model_name,
    r.requested_model_namespace,r.requested_model_variant,r.status,r.terminal_stage,
    r.visibility,r.error_code,r.received_at,r.persisted_at,r.total_duration_ms,
    r.upstream_request_sent_after_ms,r.first_response_body_after_ms,
    r.first_token_after_ms,r.evidence_schema_version,r.evidence_content_sha256,
    r.canonical_request_sha256
FROM request_record r JOIN user_foundation_map m ON m.api_key_id=r.api_key_id;
DROP TABLE request_record;
ALTER TABLE request_record_next RENAME TO request_record;
CREATE INDEX idx_request_record_api_key ON request_record(api_key_id,received_at DESC,record_id DESC);
CREATE INDEX idx_request_record_received ON request_record(received_at DESC,record_id DESC);
CREATE INDEX idx_request_record_api_key_completed_at
ON request_record(api_key_id,(received_at+total_duration_ms));
CREATE INDEX idx_request_record_completed_at_api_key
ON request_record((received_at+total_duration_ms),api_key_id);
CREATE INDEX idx_request_record_user_completed_at
ON request_record(user_id,(received_at+total_duration_ms),record_id);
CREATE INDEX idx_request_record_user_received_at
ON request_record(user_id,received_at,record_id);
CREATE INDEX idx_request_record_completed_at_user
ON request_record((received_at+total_duration_ms),user_id,record_id);
DROP TRIGGER trg_cost_fact_matches_evidence;
CREATE TRIGGER trg_cost_fact_matches_evidence BEFORE INSERT ON cost_fact
WHEN NOT EXISTS (SELECT 1 FROM request_record r WHERE r.record_id=NEW.request_record_id
                 AND ((r.evidence_schema_version=17 AND NEW.schema_version=4) OR
                      (r.evidence_schema_version=18 AND NEW.schema_version=5) OR
                      (r.evidence_schema_version IN (19,20) AND NEW.schema_version=6)))
BEGIN SELECT RAISE(ABORT,'CostFact schema does not match Evidence'); END;
CREATE TRIGGER trg_user_request_owner_immutable BEFORE UPDATE OF user_id ON request_record
WHEN NEW.user_id <> OLD.user_id
BEGIN SELECT RAISE(ABORT,'Request User owner is immutable'); END;
CREATE TRIGGER trg_accounting_immutable_request_record_update BEFORE UPDATE ON request_record
WHEN OLD.evidence_schema_version IN (19,20)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;
CREATE TRIGGER trg_accounting_immutable_request_record_delete BEFORE DELETE ON request_record
WHEN OLD.evidence_schema_version IN (19,20)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_credit_settlement_graph BEFORE INSERT ON credit_settlement
WHEN NOT EXISTS (SELECT 1 FROM cost_fact f
    JOIN request_record r ON r.record_id=f.request_record_id
    JOIN credit_account a ON a.id=NEW.credit_account_id AND a.user_id=r.user_id
    WHERE f.request_record_id=NEW.request_record_id AND r.api_key_id=NEW.api_key_id
      AND a.currency_code=NEW.account_currency_code
      AND ((NEW.schema_version=2 AND f.schema_version IN (4,5)) OR
           (NEW.schema_version=3 AND f.schema_version=6
            AND EXISTS (SELECT 1 FROM cost_component c WHERE c.request_record_id=f.request_record_id
                        AND c.billing_mode IN ('WALLET_ONLY','WALLET_AND_COST')))))
BEGIN SELECT RAISE(ABORT,'accounting component or schema mismatch'); END;

CREATE TRIGGER trg_user_identity_immutable BEFORE UPDATE OF id,username ON users
WHEN NEW.id <> OLD.id OR NEW.username <> OLD.username
BEGIN SELECT RAISE(ABORT,'User identity is immutable'); END;

DROP TABLE api_key_quota_rollup;

ALTER TABLE credit_replenishment_cycle ADD COLUMN execution_reason TEXT NOT NULL DEFAULT 'SCHEDULED'
    CHECK (execution_reason IN ('SCHEDULED','USER_ENABLED','PLAN_ENABLED'));
ALTER TABLE credit_replenishment_cycle ADD COLUMN executed_at INTEGER NOT NULL DEFAULT 0
    CHECK (typeof(executed_at) = 'integer' AND executed_at >= 0);
UPDATE credit_replenishment_cycle SET executed_at=created_at;
DROP TRIGGER IF EXISTS trg_credit_replenishment_cycle_contract;
CREATE TRIGGER trg_credit_replenishment_cycle_contract BEFORE INSERT ON credit_replenishment_cycle
WHEN NEW.executed_at < NEW.scheduled_at
    OR NEW.created_at <> NEW.executed_at
    OR NEW.plan_version_id IS NOT (
        SELECT v.id FROM credit_replenishment_plan_version v
        WHERE v.plan_id=NEW.plan_id
          AND v.effective_from <= CASE WHEN NEW.execution_reason='SCHEDULED'
                                      THEN NEW.scheduled_at ELSE NEW.executed_at END
        ORDER BY v.effective_from DESC,v.version_no DESC LIMIT 1)
    OR substr(NEW.local_cycle_key,1,instr(NEW.local_cycle_key,':')-1) IS NOT (
        SELECT interval_kind FROM credit_replenishment_plan_version WHERE id=NEW.plan_version_id)
    OR NOT EXISTS (
        SELECT 1 FROM credit_replenishment_plan p
        JOIN credit_account a ON a.id=p.credit_account_id
        JOIN users u ON u.id=a.user_id
        WHERE p.id=NEW.plan_id AND p.credit_account_id=NEW.credit_account_id
          AND p.enabled=1 AND a.status='OPEN' AND u.is_enabled=1
          AND (NEW.execution_reason<>'SCHEDULED' OR p.next_scheduled_at=NEW.scheduled_at))
    OR NEW.granted_amount_picos <> (
        SELECT CASE WHEN v.mode='FIXED_GRANT' THEN CASE
            WHEN NEW.balance_before_picos >= v.cap_amount_picos THEN 0
            WHEN NEW.balance_before_picos <= v.cap_amount_picos-v.amount_picos THEN v.amount_picos
            ELSE v.cap_amount_picos-NEW.balance_before_picos END
        ELSE CASE WHEN NEW.balance_before_picos >= v.amount_picos THEN 0
            ELSE v.amount_picos-NEW.balance_before_picos END END
        FROM credit_replenishment_plan_version v WHERE v.id=NEW.plan_version_id)
    OR (NEW.execution_reason<>'SCHEDULED' AND
        (SELECT mode FROM credit_replenishment_plan_version WHERE id=NEW.plan_version_id)<>'TOP_UP_TO')
    OR (NEW.granted_amount_picos=0 AND
        (SELECT mode FROM credit_replenishment_plan_version WHERE id=NEW.plan_version_id)='TOP_UP_TO')
BEGIN SELECT RAISE(ABORT,'User replenishment cycle owner, version, reason or amount mismatch'); END;
CREATE TRIGGER trg_user_replenishment_cycle_immutable_update BEFORE UPDATE ON credit_replenishment_cycle
BEGIN SELECT RAISE(ABORT,'User replenishment cycle is immutable'); END;
CREATE TRIGGER trg_user_replenishment_cycle_immutable_delete BEFORE DELETE ON credit_replenishment_cycle
BEGIN SELECT RAISE(ABORT,'User replenishment cycle is immutable'); END;
