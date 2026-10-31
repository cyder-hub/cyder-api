-- Source30 to31. Bootstrap owns the transaction and bounded V24 conversion.

CREATE TABLE v24_new_request_record_data (
    request_record_id BIGINT NOT NULL CHECK (request_record_id>0),
    record_format_version BIGINT NOT NULL CHECK (record_format_version>=0 AND record_format_version=24),
    first_response_body_after_ms BIGINT CHECK (first_response_body_after_ms IS NULL OR (first_response_body_after_ms>=0)),
    first_token_after_ms BIGINT CHECK (first_token_after_ms IS NULL OR (first_token_after_ms>=0)),
    primary_usage_flags INTEGER NOT NULL DEFAULT 0 CHECK (primary_usage_flags>=0),
    primary_token_lower_bound BIGINT NOT NULL DEFAULT 0 CHECK (primary_token_lower_bound>=0),
    primary_input_tokens BIGINT NOT NULL DEFAULT 0 CHECK (primary_input_tokens>=0),
    primary_output_tokens BIGINT NOT NULL DEFAULT 0 CHECK (primary_output_tokens>=0),
    primary_uncached_input_tokens BIGINT NOT NULL DEFAULT 0 CHECK (primary_uncached_input_tokens>=0),
    primary_cache_read_input_tokens BIGINT NOT NULL DEFAULT 0 CHECK (primary_cache_read_input_tokens>=0),
    primary_cache_write_input_tokens BIGINT NOT NULL DEFAULT 0 CHECK (primary_cache_write_input_tokens>=0),
    primary_input_images BIGINT NOT NULL DEFAULT 0 CHECK (primary_input_images>=0),
    primary_output_images BIGINT NOT NULL DEFAULT 0 CHECK (primary_output_images>=0),
    primary_pricing_currency_code TEXT CHECK (primary_pricing_currency_code IS NULL OR (primary_pricing_currency_code IN ('USD','CNY'))),
    wallet_currency_code TEXT CHECK (wallet_currency_code IS NULL OR (wallet_currency_code IN ('USD','CNY'))),
    primary_amount_picos BIGINT NOT NULL DEFAULT 0 CHECK (primary_amount_picos>=0),
    primary_wallet_amount_picos BIGINT NOT NULL DEFAULT 0 CHECK (primary_wallet_amount_picos>=0),
    primary_usd_amount_picos BIGINT NOT NULL DEFAULT 0 CHECK (primary_usd_amount_picos>=0),
    primary_pricing_status TEXT NOT NULL CHECK (primary_pricing_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    primary_cost_status TEXT NOT NULL CHECK (primary_cost_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    primary_wallet_settlement_status TEXT NOT NULL CHECK (primary_wallet_settlement_status IN ('NOT_REQUIRED','SETTLED','PARTIALLY_SETTLED','UNSETTLED')),
    accounting_flags INTEGER NOT NULL DEFAULT 0 CHECK (accounting_flags>=0),
    pricing_flags INTEGER NOT NULL DEFAULT 0 CHECK (pricing_flags>=0),
    request_transform_status TEXT NOT NULL CHECK (request_transform_status IN ('NOT_EXECUTED','PASSTHROUGH','CONVERTED','LOSSY','REJECTED','ERROR','UNKNOWN')),
    response_transform_status TEXT NOT NULL CHECK (response_transform_status IN ('NOT_EXECUTED','PASSTHROUGH','CONVERTED','LOSSY','REJECTED','ERROR','UNKNOWN')),
    detail_json TEXT NOT NULL CHECK (octet_length(detail_json) BETWEEN 2 AND 33554432 AND CASE WHEN phase1_json_valid(detail_json) THEN phase1_json_type(detail_json)='object' ELSE FALSE END),
    billing_json TEXT NOT NULL CHECK (octet_length(billing_json) BETWEEN 2 AND 33554432 AND CASE WHEN phase1_json_valid(billing_json) THEN phase1_json_type(billing_json)='object' ELSE FALSE END),
    diagnostic_json TEXT CHECK (diagnostic_json IS NULL OR (octet_length(diagnostic_json) BETWEEN 2 AND 33554432 AND CASE WHEN phase1_json_valid(diagnostic_json) THEN phase1_json_type(diagnostic_json)='object' ELSE FALSE END)),
    PRIMARY KEY (request_record_id),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    CHECK (accounting_flags BETWEEN 0 AND 7),
    CHECK (pricing_flags BETWEEN 0 AND 7),
    CHECK (((accounting_flags & 4)<>0)=(primary_wallet_amount_picos>0)),
    CHECK ((accounting_flags & 4)=0 OR (accounting_flags & 2)<>0),
    CHECK ((primary_amount_picos=0 AND primary_usd_amount_picos=0) OR primary_pricing_currency_code IS NOT NULL),
    CHECK ((primary_usage_flags & ~524287)=0),
    CHECK ((primary_usage_flags & 3)<>0 OR (primary_usage_flags & 131068)=0),
    CHECK ((primary_usage_flags & 65536)=0 OR ((primary_usage_flags & 3) IN (2,3) AND (primary_usage_flags & 16)<>0)),
    CHECK ((primary_usage_flags & 32768)=0 OR ((primary_usage_flags & 16392)=16392 AND (primary_usage_flags & 64)<>0 AND primary_cache_read_input_tokens<=primary_input_tokens)),
    CHECK ((primary_usage_flags & 4)<>0 OR primary_token_lower_bound=0),
    CHECK ((primary_usage_flags & 8)<>0 OR primary_input_tokens=0),
    CHECK ((primary_usage_flags & 16)<>0 OR primary_output_tokens=0),
    CHECK ((primary_usage_flags & 32)<>0 OR primary_uncached_input_tokens=0),
    CHECK ((primary_usage_flags & 64)<>0 OR primary_cache_read_input_tokens=0),
    CHECK ((primary_usage_flags & 128)<>0 OR primary_cache_write_input_tokens=0),
    CHECK ((primary_usage_flags & 256)<>0 OR primary_input_images=0),
    CHECK ((primary_usage_flags & 512)<>0 OR primary_output_images=0),
    CHECK (primary_wallet_amount_picos=0 OR wallet_currency_code IS NOT NULL)
);

CREATE TABLE v24_new_request_record_tool (
    request_record_id BIGINT NOT NULL CHECK (request_record_id>0),
    tool_ordinal INTEGER NOT NULL CHECK (tool_ordinal>=0 AND tool_ordinal<=2147483647),
    tool_kind TEXT NOT NULL CHECK (tool_kind IN ('IMAGE_MODEL','ADVISOR_MODEL','SEARCH')),
    model_version_id BIGINT CHECK (model_version_id IS NULL OR (model_version_id>0)),
    upstream_reported_model TEXT,
    call_count BIGINT NOT NULL DEFAULT 0 CHECK (call_count>=0),
    usage_flags INTEGER NOT NULL DEFAULT 0 CHECK (usage_flags>=0),
    token_lower_bound BIGINT NOT NULL DEFAULT 0 CHECK (token_lower_bound>=0),
    input_tokens BIGINT NOT NULL DEFAULT 0 CHECK (input_tokens>=0),
    output_tokens BIGINT NOT NULL DEFAULT 0 CHECK (output_tokens>=0),
    uncached_input_tokens BIGINT NOT NULL DEFAULT 0 CHECK (uncached_input_tokens>=0),
    cache_read_input_tokens BIGINT NOT NULL DEFAULT 0 CHECK (cache_read_input_tokens>=0),
    cache_write_input_tokens BIGINT NOT NULL DEFAULT 0 CHECK (cache_write_input_tokens>=0),
    input_images BIGINT NOT NULL DEFAULT 0 CHECK (input_images>=0),
    output_images BIGINT NOT NULL DEFAULT 0 CHECK (output_images>=0),
    pricing_currency_code TEXT CHECK (pricing_currency_code IS NULL OR (pricing_currency_code IN ('USD','CNY'))),
    amount_picos BIGINT NOT NULL DEFAULT 0 CHECK (amount_picos>=0),
    wallet_amount_picos BIGINT NOT NULL DEFAULT 0 CHECK (wallet_amount_picos>=0),
    usd_amount_picos BIGINT NOT NULL DEFAULT 0 CHECK (usd_amount_picos>=0),
    pricing_status TEXT NOT NULL CHECK (pricing_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    cost_status TEXT NOT NULL CHECK (cost_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    wallet_settlement_status TEXT NOT NULL CHECK (wallet_settlement_status IN ('NOT_REQUIRED','SETTLED','PARTIALLY_SETTLED','UNSETTLED')),
    accounting_flags INTEGER NOT NULL DEFAULT 0 CHECK (accounting_flags>=0),
    pricing_flags INTEGER NOT NULL DEFAULT 0 CHECK (pricing_flags>=0),
    detail_json TEXT NOT NULL CHECK (octet_length(detail_json) BETWEEN 2 AND 33554432 AND CASE WHEN phase1_json_valid(detail_json) THEN phase1_json_type(detail_json)='object' ELSE FALSE END),
    billing_json TEXT NOT NULL CHECK (octet_length(billing_json) BETWEEN 2 AND 33554432 AND CASE WHEN phase1_json_valid(billing_json) THEN phase1_json_type(billing_json)='object' ELSE FALSE END),
    PRIMARY KEY (request_record_id,tool_ordinal),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    CHECK (accounting_flags BETWEEN 0 AND 7),
    CHECK (pricing_flags BETWEEN 0 AND 7),
    CHECK (((accounting_flags & 4)<>0)=(wallet_amount_picos>0)),
    CHECK ((accounting_flags & 4)=0 OR (accounting_flags & 2)<>0),
    CHECK ((amount_picos=0 AND usd_amount_picos=0) OR pricing_currency_code IS NOT NULL),
    CHECK ((usage_flags & ~655359)=0),
    CHECK ((usage_flags & 3)<>0 OR (usage_flags & 131068)=0),
    CHECK ((usage_flags & 65536)=0 OR ((usage_flags & 3) IN (2,3) AND (usage_flags & 16)<>0)),
    CHECK ((usage_flags & 32768)=0 OR ((usage_flags & 16392)=16392 AND (usage_flags & 64)<>0 AND cache_read_input_tokens<=input_tokens)),
    CHECK ((usage_flags & 4)<>0 OR token_lower_bound=0),
    CHECK ((usage_flags & 8)<>0 OR input_tokens=0),
    CHECK ((usage_flags & 16)<>0 OR output_tokens=0),
    CHECK ((usage_flags & 32)<>0 OR uncached_input_tokens=0),
    CHECK ((usage_flags & 64)<>0 OR cache_read_input_tokens=0),
    CHECK ((usage_flags & 128)<>0 OR cache_write_input_tokens=0),
    CHECK ((usage_flags & 256)<>0 OR input_images=0),
    CHECK ((usage_flags & 512)<>0 OR output_images=0),
    FOREIGN KEY (model_version_id) REFERENCES model_version(id) ON DELETE RESTRICT,
    CHECK (tool_kind='SEARCH' OR model_version_id IS NOT NULL),
    CHECK ((usage_flags & 524288)<>0 OR call_count=0)
);

-- V24_COPY_CONVERTED

-- V24_REPLACE_TABLES

ALTER TABLE request_record DROP CONSTRAINT fk_phase2_request_record_8;
DROP TABLE request_record_tool;
DROP TABLE request_record_data;
ALTER TABLE v24_new_request_record_data RENAME TO request_record_data;
ALTER TABLE v24_new_request_record_tool RENAME TO request_record_tool;
ALTER TABLE request_record ADD CONSTRAINT fk_phase2_request_record_8 FOREIGN KEY(record_id) REFERENCES request_record_data(request_record_id) ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED;

-- V24_RESTORE_CONSTRAINTS

CREATE INDEX idx_v24_request_record_data_pricing_issue ON request_record_data(request_record_id) WHERE (pricing_flags & 3)<>0;
CREATE TRIGGER trg_v24_request_record_data_immutable BEFORE DELETE OR UPDATE ON request_record_data FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation();
CREATE INDEX idx_v24_request_record_tool_pricing_issue ON request_record_tool(request_record_id) WHERE (pricing_flags & 3)<>0;
CREATE TRIGGER trg_v24_request_record_tool_immutable BEFORE DELETE OR UPDATE ON request_record_tool FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation();
CREATE INDEX idx_v24_request_record_tool_model ON request_record_tool(model_version_id,request_record_id,tool_ordinal);
CREATE INDEX request_record_data_request_transform ON request_record_data(request_transform_status,request_record_id);
CREATE INDEX request_record_data_response_transform ON request_record_data(response_transform_status,request_record_id);
DROP FUNCTION phase2_tool_provider();
DROP FUNCTION phase3_require_new_request_format();
CREATE FUNCTION v24_tool_owner() RETURNS TRIGGER LANGUAGE plpgsql AS $v24$ BEGIN IF (NEW.model_version_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM request_record r JOIN model_version v ON v.id=NEW.model_version_id AND v.provider_id=r.provider_id WHERE r.record_id=NEW.request_record_id)) OR (NEW.wallet_amount_picos>0 AND NOT EXISTS(SELECT 1 FROM request_record_data d WHERE d.request_record_id=NEW.request_record_id AND d.wallet_currency_code IS NOT NULL)) THEN RAISE EXCEPTION 'V24 tool owner mismatch'; END IF; RETURN NEW; END $v24$;
CREATE TRIGGER trg_v24_tool_owner BEFORE INSERT ON request_record_tool FOR EACH ROW EXECUTE FUNCTION v24_tool_owner();
