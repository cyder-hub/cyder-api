-- Source29 to30. Bootstrap owns the transaction, file-backed snapshots, FK mode and registration.

-- PHASE3_CREATE_TARGETS

CREATE TABLE phase3_new_request_record (
    record_id INTEGER NOT NULL,
    request_id TEXT NOT NULL,
    client_request_id TEXT,
    user_id INTEGER NOT NULL,
    api_key_id INTEGER NOT NULL,
    api_key_credential_id INTEGER NOT NULL,
    logical_model_id INTEGER,
    logical_model_version_id INTEGER,
    model_id INTEGER,
    model_version_id INTEGER,
    provider_id INTEGER,
    provider_version_id INTEGER,
    provider_credential_id INTEGER,
    api_id TEXT,
    requested_model_name TEXT,
    resolved_patch_suffix TEXT,
    upstream_reported_model TEXT,
    operation TEXT NOT NULL,
    downstream_protocol TEXT NOT NULL,
    status TEXT NOT NULL,
    visibility TEXT NOT NULL,
    error_code TEXT,
    upstream_outcome TEXT NOT NULL,
    actual_response_mode TEXT NOT NULL,
    upstream_http_status INTEGER,
    received_at INTEGER NOT NULL,
    persisted_at INTEGER NOT NULL,
    total_duration_ms INTEGER NOT NULL,
    request_source TEXT NOT NULL CHECK (request_source IN ('STANDARD','ADMIN_DIAGNOSTIC')),
    upstream_request_sent_after_ms INTEGER CHECK (upstream_request_sent_after_ms IS NULL OR (typeof(upstream_request_sent_after_ms)='integer' AND upstream_request_sent_after_ms>=0)),
    CHECK (typeof(record_id)='integer' AND record_id>0),
    CHECK (typeof(user_id)='integer' AND user_id>0),
    CHECK (typeof(api_key_id)='integer' AND api_key_id>0),
    CHECK (typeof(api_key_credential_id)='integer' AND api_key_credential_id>0),
    CHECK (logical_model_id IS NULL OR (typeof(logical_model_id)='integer' AND logical_model_id>0)),
    CHECK (logical_model_version_id IS NULL OR (typeof(logical_model_version_id)='integer' AND logical_model_version_id>0)),
    CHECK (model_id IS NULL OR (typeof(model_id)='integer' AND model_id>0)),
    CHECK (model_version_id IS NULL OR (typeof(model_version_id)='integer' AND model_version_id>0)),
    CHECK (provider_id IS NULL OR (typeof(provider_id)='integer' AND provider_id>0)),
    CHECK (provider_version_id IS NULL OR (typeof(provider_version_id)='integer' AND provider_version_id>0)),
    CHECK (provider_credential_id IS NULL OR (typeof(provider_credential_id)='integer' AND provider_credential_id>0)),
    CHECK (upstream_http_status IS NULL OR (typeof(upstream_http_status)='integer' AND upstream_http_status>=0)),
    CHECK (typeof(received_at)='integer' AND received_at>=0),
    CHECK (typeof(persisted_at)='integer' AND persisted_at>=0),
    CHECK (typeof(total_duration_ms)='integer' AND total_duration_ms>=0),
    PRIMARY KEY (record_id),
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT,
    FOREIGN KEY (api_key_id,user_id) REFERENCES api_key(id,user_id) ON DELETE RESTRICT,
    FOREIGN KEY (api_key_id,api_key_credential_id) REFERENCES api_key_credential(api_key_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (logical_model_id,logical_model_version_id) REFERENCES logical_model_version(logical_model_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (model_id,model_version_id) REFERENCES model_version(model_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (model_version_id,provider_id) REFERENCES model_version(id,provider_id) ON DELETE RESTRICT,
    FOREIGN KEY (provider_id,provider_version_id) REFERENCES provider_version(provider_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (provider_id,provider_credential_id) REFERENCES provider_credential(provider_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (record_id) REFERENCES request_record_data(request_record_id) ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED,
    CHECK (operation IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS')),
    CHECK (downstream_protocol IN ('OPENAI','RESPONSES','ANTHROPIC','GEMINI')),
    CHECK (status IN ('SUCCESS','ERROR','CANCELLED')),
    CHECK (visibility IN ('not_visible','headers_committed','body_started','unknown')),
    CHECK (upstream_outcome IN ('NOT_DISPATCHED','SUCCEEDED','FAILED','INDETERMINATE')),
    CHECK (actual_response_mode IN ('NOT_FORMED','NON_STREAMING','STREAMING')),
    CHECK (length(request_id)=36 AND request_id=lower(request_id) AND substr(request_id,9,1)='-' AND substr(request_id,14,1)='-' AND substr(request_id,19,1)='-' AND substr(request_id,24,1)='-' AND length(replace(request_id,'-',''))=32 AND replace(request_id,'-','') NOT GLOB '*[^0-9a-f]*'),
    CHECK ((logical_model_id IS NULL)=(logical_model_version_id IS NULL)),
    CHECK ((model_id IS NULL)=(model_version_id IS NULL)),
    CHECK ((provider_id IS NULL)=(provider_version_id IS NULL)),
    CHECK ((model_id IS NULL AND provider_credential_id IS NULL AND api_id IS NULL) OR provider_id IS NOT NULL),
    CHECK (upstream_http_status IS NULL OR upstream_http_status BETWEEN 100 AND 599),
    CHECK (api_id IS NULL OR length(api_id) BETWEEN 1 AND 64)
);

CREATE TABLE phase3_new_request_record_data (
    request_record_id INTEGER NOT NULL,
    record_format_version INTEGER NOT NULL,
    first_response_body_after_ms INTEGER,
    first_token_after_ms INTEGER,
    usage_status TEXT,
    known_token_lower_bound INTEGER,
    known_input_tokens INTEGER,
    known_cache_read_input_tokens INTEGER,
    known_output_tokens INTEGER,
    known_input_images INTEGER,
    known_output_images INTEGER,
    primary_output_tokens INTEGER,
    pricing_currency_code TEXT,
    wallet_currency_code TEXT,
    pricing_amount_picos INTEGER,
    cost_amount_picos INTEGER,
    wallet_amount_picos INTEGER NOT NULL,
    pricing_usd_amount_picos INTEGER,
    cost_usd_amount_picos INTEGER,
    wallet_usd_amount_picos INTEGER,
    pricing_status TEXT NOT NULL,
    cost_status TEXT NOT NULL,
    wallet_settlement_status TEXT NOT NULL,
    has_pricing_adjustment BOOLEAN NOT NULL,
    primary_pricing_issue_flags INTEGER NOT NULL,
    detail_json TEXT NOT NULL,
    billing_json TEXT NOT NULL,
    request_transform_status TEXT NOT NULL CHECK (request_transform_status IN ('NOT_EXECUTED','PASSTHROUGH','CONVERTED','LOSSY','REJECTED','ERROR','UNKNOWN')),
    response_transform_status TEXT NOT NULL CHECK (response_transform_status IN ('NOT_EXECUTED','PASSTHROUGH','CONVERTED','LOSSY','REJECTED','ERROR','UNKNOWN')),
    diagnostic_json TEXT CHECK (diagnostic_json IS NULL OR (length(CAST(diagnostic_json AS BLOB)) BETWEEN 2 AND 33554432 AND CASE WHEN json_valid(diagnostic_json) THEN json_type(diagnostic_json)='object' ELSE 0 END)),
    CHECK (record_format_version<>22 OR (request_transform_status='UNKNOWN' AND response_transform_status='UNKNOWN' AND diagnostic_json IS NULL)),
    CHECK (typeof(request_record_id)='integer' AND request_record_id>0),
    CHECK (typeof(record_format_version)='integer' AND record_format_version>=0),
    CHECK (first_response_body_after_ms IS NULL OR (typeof(first_response_body_after_ms)='integer' AND first_response_body_after_ms>=0)),
    CHECK (first_token_after_ms IS NULL OR (typeof(first_token_after_ms)='integer' AND first_token_after_ms>=0)),
    CHECK (known_token_lower_bound IS NULL OR (typeof(known_token_lower_bound)='integer' AND known_token_lower_bound>=0)),
    CHECK (known_input_tokens IS NULL OR (typeof(known_input_tokens)='integer' AND known_input_tokens>=0)),
    CHECK (known_cache_read_input_tokens IS NULL OR (typeof(known_cache_read_input_tokens)='integer' AND known_cache_read_input_tokens>=0)),
    CHECK (known_output_tokens IS NULL OR (typeof(known_output_tokens)='integer' AND known_output_tokens>=0)),
    CHECK (known_input_images IS NULL OR (typeof(known_input_images)='integer' AND known_input_images>=0)),
    CHECK (known_output_images IS NULL OR (typeof(known_output_images)='integer' AND known_output_images>=0)),
    CHECK (primary_output_tokens IS NULL OR (typeof(primary_output_tokens)='integer' AND primary_output_tokens>=0)),
    CHECK (pricing_amount_picos IS NULL OR (typeof(pricing_amount_picos)='integer' AND pricing_amount_picos>=0)),
    CHECK (cost_amount_picos IS NULL OR (typeof(cost_amount_picos)='integer' AND cost_amount_picos>=0)),
    CHECK (typeof(wallet_amount_picos)='integer' AND wallet_amount_picos>=0),
    CHECK (pricing_usd_amount_picos IS NULL OR (typeof(pricing_usd_amount_picos)='integer' AND pricing_usd_amount_picos>=0)),
    CHECK (cost_usd_amount_picos IS NULL OR (typeof(cost_usd_amount_picos)='integer' AND cost_usd_amount_picos>=0)),
    CHECK (wallet_usd_amount_picos IS NULL OR (typeof(wallet_usd_amount_picos)='integer' AND wallet_usd_amount_picos>=0)),
    CHECK (typeof(has_pricing_adjustment)='integer' AND has_pricing_adjustment IN (0,1)),
    CHECK (typeof(primary_pricing_issue_flags)='integer' AND primary_pricing_issue_flags>=0),
    PRIMARY KEY (request_record_id),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    CHECK (usage_status IN ('FINAL_COMPLETE','FINAL_PARTIAL','NON_FINAL')),
    CHECK (pricing_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    CHECK (cost_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    CHECK (wallet_settlement_status IN ('NOT_REQUIRED','SETTLED','PARTIALLY_SETTLED','UNSETTLED')),
    CHECK (record_format_version IN (22,23)),
    CHECK (primary_pricing_issue_flags BETWEEN 0 AND 3),
    CHECK (pricing_currency_code IN ('USD','CNY')),
    CHECK (wallet_currency_code IN ('USD','CNY')),
    CHECK (length(CAST(detail_json AS BLOB)) BETWEEN 2 AND 33554432 AND CASE WHEN json_valid(detail_json) THEN json_type(detail_json)='object' ELSE 0 END),
    CHECK (length(CAST(billing_json AS BLOB)) BETWEEN 2 AND 33554432 AND CASE WHEN json_valid(billing_json) THEN json_type(billing_json)='object' ELSE 0 END),
    CHECK ((pricing_status IN ('RATED','PARTIALLY_RATED') AND pricing_amount_picos IS NOT NULL) OR (pricing_status='NOT_BILLABLE' AND pricing_amount_picos IS NOT NULL AND pricing_amount_picos=0) OR (pricing_status IN ('UNRATED','RATING_FAILED') AND pricing_amount_picos IS NULL)),
    CHECK ((cost_status IN ('RATED','PARTIALLY_RATED') AND cost_amount_picos IS NOT NULL) OR (cost_status='NOT_BILLABLE' AND cost_amount_picos IS NOT NULL AND cost_amount_picos=0) OR (cost_status IN ('UNRATED','RATING_FAILED') AND cost_amount_picos IS NULL))
);

CREATE TABLE phase3_new_system_setting (setting_key TEXT PRIMARY KEY NOT NULL CHECK (setting_key IN ('user.max_keys_per_user','user.default_group_id','fx.automatic_enabled','diagnostic.consumer_key_id')),
 value_json TEXT NOT NULL CHECK (length(value_json) <= 128 AND json_valid(value_json)),schema_version INTEGER NOT NULL CHECK (schema_version=1),
 revision INTEGER NOT NULL CHECK (revision >= 0),updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
 CHECK (CASE WHEN json_valid(value_json) THEN ((setting_key='fx.automatic_enabled' AND json_type(value_json) IN ('true','false')) OR (setting_key='user.max_keys_per_user' AND json_type(value_json)='integer' AND json_extract(value_json,'$') BETWEEN 1 AND 2147483647) OR (setting_key IN ('user.default_group_id','diagnostic.consumer_key_id') AND (json_type(value_json)='null' OR (json_type(value_json)='integer' AND json_extract(value_json,'$') BETWEEN 1 AND 9223372036854775807)))) ELSE 0 END),
 CHECK (schema_version IS NULL OR typeof(schema_version)='integer'),
 CHECK (revision IS NULL OR typeof(revision)='integer'),
 CHECK (updated_at IS NULL OR typeof(updated_at)='integer')
);

-- PHASE3_COPY_RETAINED

INSERT INTO phase3_new_request_record("record_id","request_id","client_request_id","user_id","api_key_id","api_key_credential_id","logical_model_id","logical_model_version_id","model_id","model_version_id","provider_id","provider_version_id","provider_credential_id","api_id","requested_model_name","resolved_patch_suffix","upstream_reported_model","operation","downstream_protocol","status","visibility","error_code","upstream_outcome","actual_response_mode","upstream_http_status","received_at","persisted_at","total_duration_ms","request_source","upstream_request_sent_after_ms") SELECT "record_id","request_id","client_request_id","user_id","api_key_id","api_key_credential_id","logical_model_id","logical_model_version_id","model_id","model_version_id","provider_id","provider_version_id","provider_credential_id","api_id","requested_model_name","resolved_patch_suffix","upstream_reported_model","operation","downstream_protocol","status","visibility","error_code","upstream_outcome","actual_response_mode","upstream_http_status","received_at","persisted_at","total_duration_ms","request_source","upstream_request_sent_after_ms" FROM phase3_keep_request_record;

INSERT INTO phase3_new_request_record_data("request_record_id","record_format_version","first_response_body_after_ms","first_token_after_ms","usage_status","known_token_lower_bound","known_input_tokens","known_cache_read_input_tokens","known_output_tokens","known_input_images","known_output_images","primary_output_tokens","pricing_currency_code","wallet_currency_code","pricing_amount_picos","cost_amount_picos","wallet_amount_picos","pricing_usd_amount_picos","cost_usd_amount_picos","wallet_usd_amount_picos","pricing_status","cost_status","wallet_settlement_status","has_pricing_adjustment","primary_pricing_issue_flags","detail_json","billing_json","request_transform_status","response_transform_status","diagnostic_json") SELECT "request_record_id","record_format_version","first_response_body_after_ms","first_token_after_ms","usage_status","known_token_lower_bound","known_input_tokens","known_cache_read_input_tokens","known_output_tokens","known_input_images","known_output_images","primary_output_tokens","pricing_currency_code","wallet_currency_code","pricing_amount_picos","cost_amount_picos","wallet_amount_picos","pricing_usd_amount_picos","cost_usd_amount_picos","wallet_usd_amount_picos","pricing_status","cost_status","wallet_settlement_status","has_pricing_adjustment","primary_pricing_issue_flags","detail_json","billing_json","request_transform_status","response_transform_status","diagnostic_json" FROM phase3_keep_request_record_data;

INSERT INTO phase3_new_system_setting("setting_key","value_json","schema_version","revision","updated_at") SELECT "setting_key","value_json","schema_version","revision","updated_at" FROM phase3_keep_system_setting;

-- PHASE3_REPLACE_TABLES

DROP TABLE "diagnostic_settings";

DROP TABLE "operation_audit_stage";

DROP TABLE "operations_event";

DROP TABLE "operations_event_stage";

DROP TABLE "operations_notification_admission";

DROP TABLE "operations_notification_attempt";

DROP TABLE "operations_notification_gate";

DROP TABLE "operations_notification_outbox";

DROP TABLE "operations_notification_settings";

DROP TABLE "request_diagnostic_context";

DROP TABLE "request_transform_issue_projection";

DROP TABLE "request_transform_segment_projection";

DROP TABLE operation_audit;

CREATE TABLE operation_audit (
    id BIGINT PRIMARY KEY NOT NULL CHECK (typeof(id)='integer' AND id>0),
    occurred_at INTEGER NOT NULL CHECK (typeof(occurred_at)='integer' AND occurred_at>=0),
    actor_user_id INTEGER NOT NULL CHECK (typeof(actor_user_id)='integer' AND actor_user_id>0),
    operation_kind TEXT NOT NULL CHECK (operation_kind IN ('PROVIDER_CREATE','PROVIDER_UPDATE','PROVIDER_DELETE','PROVIDER_BOOTSTRAP','PROVIDER_CREDENTIAL_CREATE','PROVIDER_CREDENTIAL_UPDATE','PROVIDER_CREDENTIAL_DELETE','PROVIDER_CREDENTIAL_REVEAL','MODEL_CREATE','MODEL_UPDATE','MODEL_DELETE','MODEL_BILLING_UPDATE','MODEL_IMPORT','MODEL_BATCH_UPDATE','LOGICAL_MODEL_CREATE','LOGICAL_MODEL_UPDATE','LOGICAL_MODEL_DELETE','REQUEST_PATCH_CREATE','REQUEST_PATCH_REPLACE','REQUEST_PATCH_DELETE','RATE_CARD_CREATE','RATE_CARD_VERSION_CREATE','RATE_CARD_VERSION_CANCEL','PRICING_SCHEDULE_CREATE','PRICING_SCHEDULE_UPDATE','PRICING_SCHEDULE_VERSION_CREATE','PRICING_SCHEDULE_VERSION_CANCEL','PRICING_ADJUSTMENT_CREATE','PRICING_ADJUSTMENT_STOP','PRICING_ADJUSTMENT_DELETE','FX_MANUAL_RECORD','FX_SOURCE_CONFIGURE','USER_CREATE','USER_UPDATE','USER_PASSWORD_RESET','USER_ROLE_CHANGE','USER_TOTP_CLEAR','USER_GROUP_CREATE','USER_GROUP_UPDATE','USER_GROUP_DELETE','USER_GROUP_MEMBERS_REPLACE','DEFAULT_GROUP_SET','USER_KEY_CREATE','USER_KEY_UPDATE','USER_KEY_ROTATE','USER_KEY_SECRET_REPLACE','USER_KEY_REVOKE','USER_KEY_REVEAL','KEY_POLICY_UPDATE','USER_WALLET_ADJUST','USER_PLAN_REPLACE','USER_PLAN_ENABLE','USER_PLAN_DISABLE','DIAGNOSTIC_SETTINGS_UPDATE')),
    result TEXT NOT NULL CHECK (result IN ('SUCCESS','PARTIAL','FAILED','UNKNOWN')),
    target_kind TEXT NOT NULL CHECK (target_kind IN ('PROVIDER','PROVIDER_CREDENTIAL','PHYSICAL_MODEL','LOGICAL_MODEL','REQUEST_PATCH','RATE_CARD','PRICING_SCHEDULE','PRICING_ADJUSTMENT','FX','USER','USER_KEY','USER_WALLET','USER_PLAN','USER_GROUP','GROUP_POLICY','KEY_POLICY','DIAGNOSTIC_SETTINGS','MODEL_BATCH')),
    target_id INTEGER CHECK (target_id IS NULL OR (typeof(target_id)='integer' AND target_id>0)),
    detail_json TEXT NOT NULL CHECK (CASE WHEN json_valid(detail_json) THEN COALESCE(json_type(detail_json)='object' AND json_type(detail_json,'$.schema_version')='integer' AND json_extract(detail_json,'$.schema_version')=1,0) ELSE 0 END)
);

DROP TABLE request_record_data;

ALTER TABLE phase3_new_request_record_data RENAME TO request_record_data;

DROP TABLE request_record;

ALTER TABLE phase3_new_request_record RENAME TO request_record;

DROP TABLE system_setting;

ALTER TABLE phase3_new_system_setting RENAME TO system_setting;

-- PHASE3_RESTORE_CONSTRAINTS

CREATE UNIQUE INDEX idx_phase2_request_record_0 ON request_record(request_id);

CREATE INDEX idx_phase2_request_record_1 ON request_record(received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_2 ON request_record(user_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_3 ON request_record(api_key_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_4 ON request_record(provider_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_5 ON request_record(model_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_6 ON request_record(logical_model_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_7 ON request_record((received_at+total_duration_ms),record_id);

CREATE INDEX idx_phase2_request_record_data_0 ON request_record_data(request_record_id) WHERE primary_pricing_issue_flags<>0;

CREATE TRIGGER trg_phase2_request_record_data_immutable_delete BEFORE DELETE ON request_record_data BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE TRIGGER trg_phase2_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE TRIGGER trg_phase2_request_record_immutable_delete BEFORE DELETE ON request_record BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE TRIGGER trg_phase2_request_record_immutable_update BEFORE UPDATE ON request_record BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE INDEX request_record_source_time ON request_record(request_source,received_at DESC,record_id DESC);

CREATE INDEX request_record_data_request_transform ON request_record_data(request_transform_status,request_record_id);

CREATE INDEX request_record_data_response_transform ON request_record_data(response_transform_status,request_record_id);

CREATE TRIGGER request_record_data_new_format BEFORE INSERT ON request_record_data WHEN NEW.record_format_version<>23 BEGIN SELECT RAISE(ABORT,'new request evidence must use format23'); END;

CREATE INDEX operation_audit_time ON operation_audit(occurred_at DESC,id DESC);

CREATE INDEX operation_audit_actor_time ON operation_audit(actor_user_id,occurred_at DESC,id DESC);

CREATE INDEX operation_audit_kind_time ON operation_audit(operation_kind,occurred_at DESC,id DESC);

CREATE INDEX operation_audit_result_time ON operation_audit(result,occurred_at DESC,id DESC);

CREATE INDEX operation_audit_target_time ON operation_audit(target_kind,target_id,occurred_at DESC,id DESC);

CREATE TRIGGER operation_audit_no_update BEFORE UPDATE ON operation_audit BEGIN SELECT RAISE(ABORT,'operation record is append-only'); END;

CREATE TRIGGER operation_audit_no_delete BEFORE DELETE ON operation_audit BEGIN SELECT RAISE(ABORT,'operation record is append-only'); END;
