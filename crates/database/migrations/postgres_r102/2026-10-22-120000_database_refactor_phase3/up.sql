-- Source29 to30; the bootstrap owns native locks, snapshots, transaction and registration.

-- PHASE3_CREATE_TARGETS

ALTER TABLE "credit_transaction" DROP CONSTRAINT "fk_phase2_credit_transaction_2";

ALTER TABLE "diagnostic_settings" DROP CONSTRAINT "diagnostic_settings_default_api_key_id_fkey";

ALTER TABLE "operation_audit" DROP CONSTRAINT "operation_audit_first_stage";

ALTER TABLE "operation_audit" DROP CONSTRAINT "operation_audit_parent_operation_id_fkey";

ALTER TABLE "operation_audit_stage" DROP CONSTRAINT "operation_audit_stage_operation_id_fkey";

ALTER TABLE "operations_event_stage" DROP CONSTRAINT "operations_event_stage_event_id_fkey";

ALTER TABLE "operations_notification_admission" DROP CONSTRAINT "operations_notification_admission_event_id_fkey";

ALTER TABLE "operations_notification_attempt" DROP CONSTRAINT "operations_notification_attempt_notification_id_fkey";

ALTER TABLE "operations_notification_outbox" DROP CONSTRAINT "operations_notification_outbox_event_id_fkey";

ALTER TABLE "operations_notification_outbox" DROP CONSTRAINT "operations_notification_outbox_id_fkey";

ALTER TABLE "request_artifact" DROP CONSTRAINT "fk_phase2_request_artifact_0";

ALTER TABLE "request_diagnostic_context" DROP CONSTRAINT "request_diagnostic_context_model_id_model_version_id_fkey";

ALTER TABLE "request_diagnostic_context" DROP CONSTRAINT "request_diagnostic_context_provider_id_provider_credential_fkey";

ALTER TABLE "request_diagnostic_context" DROP CONSTRAINT "request_diagnostic_context_provider_id_provider_version_id_fkey";

ALTER TABLE "request_diagnostic_context" DROP CONSTRAINT "request_diagnostic_context_request_record_id_fkey";

ALTER TABLE "request_record" DROP CONSTRAINT "fk_phase2_request_record_0";

ALTER TABLE "request_record" DROP CONSTRAINT "fk_phase2_request_record_1";

ALTER TABLE "request_record" DROP CONSTRAINT "fk_phase2_request_record_2";

ALTER TABLE "request_record" DROP CONSTRAINT "fk_phase2_request_record_3";

ALTER TABLE "request_record" DROP CONSTRAINT "fk_phase2_request_record_4";

ALTER TABLE "request_record" DROP CONSTRAINT "fk_phase2_request_record_5";

ALTER TABLE "request_record" DROP CONSTRAINT "fk_phase2_request_record_6";

ALTER TABLE "request_record" DROP CONSTRAINT "fk_phase2_request_record_7";

ALTER TABLE "request_record" DROP CONSTRAINT "fk_phase2_request_record_8";

ALTER TABLE "request_record_data" DROP CONSTRAINT "fk_phase2_request_record_data_0";

ALTER TABLE "request_record_tool" DROP CONSTRAINT "fk_phase2_request_record_tool_0";

ALTER TABLE "request_sensitive_content_summary" DROP CONSTRAINT "request_sensitive_content_summary_request_record_id_fkey";

ALTER TABLE "request_transform_issue_projection" DROP CONSTRAINT "request_transform_issue_projection_request_record_id_fkey";

ALTER TABLE "request_transform_segment_projection" DROP CONSTRAINT "request_transform_segment_projection_request_record_id_fkey";

DROP TABLE "diagnostic_settings";

DROP TABLE "operation_audit";

DROP TABLE "operation_audit_stage";

DROP TABLE "operations_event";

DROP TABLE "operations_event_stage";

DROP TABLE "operations_notification_admission";

DROP TABLE "operations_notification_attempt";

DROP TABLE "operations_notification_gate";

DROP TABLE "operations_notification_outbox";

DROP TABLE "operations_notification_settings";

DROP TABLE "request_diagnostic_context";

DROP TABLE "request_record";

DROP TABLE "request_record_data";

DROP TABLE "request_transform_issue_projection";

DROP TABLE "request_transform_segment_projection";

DROP TABLE "system_setting";

DROP FUNCTION r109_diagnostic_context_matches_record();

DROP FUNCTION r109_reject_diagnostic_context_mutation();

CREATE OR REPLACE FUNCTION public.phase2_setting_valid(key text, value text)
 RETURNS boolean
 LANGUAGE plpgsql
 IMMUTABLE STRICT
AS $function$
DECLARE node JSONB; amount NUMERIC;
BEGIN
 node:=value::JSONB;
 IF key='fx.automatic_enabled' THEN RETURN jsonb_typeof(node)='boolean'; END IF;
 IF key IN ('user.default_group_id','diagnostic.consumer_key_id') AND jsonb_typeof(node)='null' THEN RETURN TRUE; END IF;
 IF jsonb_typeof(node)<>'number' OR node::TEXT !~ '^-?[0-9]+$' THEN RETURN FALSE; END IF;
 amount:=(node::TEXT)::NUMERIC;
 RETURN CASE key WHEN 'user.max_keys_per_user' THEN amount BETWEEN 1 AND 2147483647
 WHEN 'user.default_group_id' THEN amount BETWEEN 1 AND 9223372036854775807
 WHEN 'diagnostic.consumer_key_id' THEN amount BETWEEN 1 AND 9223372036854775807 ELSE FALSE END;
EXCEPTION WHEN invalid_text_representation OR numeric_value_out_of_range THEN RETURN FALSE;
END
$function$
;

CREATE TABLE request_record (
    "record_id" bigint NOT NULL,
    "request_id" text NOT NULL,
    "client_request_id" text,
    "user_id" bigint NOT NULL,
    "api_key_id" bigint NOT NULL,
    "api_key_credential_id" bigint NOT NULL,
    "logical_model_id" bigint,
    "logical_model_version_id" bigint,
    "model_id" bigint,
    "model_version_id" bigint,
    "provider_id" bigint,
    "provider_version_id" bigint,
    "provider_credential_id" bigint,
    "api_id" text,
    "requested_model_name" text,
    "resolved_patch_suffix" text,
    "upstream_reported_model" text,
    "operation" text NOT NULL,
    "downstream_protocol" text NOT NULL,
    "status" text NOT NULL,
    "visibility" text NOT NULL,
    "error_code" text,
    "upstream_outcome" text NOT NULL,
    "actual_response_mode" text NOT NULL,
    "upstream_http_status" bigint,
    "received_at" bigint NOT NULL,
    "persisted_at" bigint NOT NULL,
    "total_duration_ms" bigint NOT NULL,
    request_source TEXT NOT NULL CHECK (request_source IN ('STANDARD','ADMIN_DIAGNOSTIC')),
    upstream_request_sent_after_ms BIGINT CHECK (upstream_request_sent_after_ms>=0),
    CONSTRAINT "request_record_actual_response_mode_check" CHECK ((actual_response_mode = ANY (ARRAY['NOT_FORMED'::text, 'NON_STREAMING'::text, 'STREAMING'::text]))),
    CONSTRAINT "request_record_api_id_check" CHECK (((api_id IS NULL) OR ((length(api_id) >= 1) AND (length(api_id) <= 64)))),
    CONSTRAINT "request_record_api_key_credential_id_check" CHECK ((api_key_credential_id > 0)),
    CONSTRAINT "request_record_api_key_id_check" CHECK ((api_key_id > 0)),
    CONSTRAINT "request_record_check" CHECK (((logical_model_id IS NULL) = (logical_model_version_id IS NULL))),
    CONSTRAINT "request_record_check1" CHECK (((model_id IS NULL) = (model_version_id IS NULL))),
    CONSTRAINT "request_record_check2" CHECK (((provider_id IS NULL) = (provider_version_id IS NULL))),
    CONSTRAINT "request_record_check3" CHECK ((((model_id IS NULL) AND (provider_credential_id IS NULL) AND (api_id IS NULL)) OR (provider_id IS NOT NULL))),
    CONSTRAINT "request_record_downstream_protocol_check" CHECK ((downstream_protocol = ANY (ARRAY['OPENAI'::text, 'RESPONSES'::text, 'ANTHROPIC'::text, 'GEMINI'::text]))),
    CONSTRAINT "request_record_logical_model_id_check" CHECK ((logical_model_id > 0)),
    CONSTRAINT "request_record_logical_model_version_id_check" CHECK ((logical_model_version_id > 0)),
    CONSTRAINT "request_record_model_id_check" CHECK ((model_id > 0)),
    CONSTRAINT "request_record_model_version_id_check" CHECK ((model_version_id > 0)),
    CONSTRAINT "request_record_operation_check" CHECK ((operation = ANY (ARRAY['CONVERSATION'::text, 'IMAGE_GENERATION'::text, 'IMAGE_EDIT'::text, 'EMBEDDING'::text, 'RERANK'::text, 'COUNT_TOKENS'::text]))),
    CONSTRAINT "request_record_persisted_at_check" CHECK ((persisted_at >= 0)),
    CONSTRAINT "request_record_pkey" PRIMARY KEY (record_id),
    CONSTRAINT "request_record_provider_credential_id_check" CHECK ((provider_credential_id > 0)),
    CONSTRAINT "request_record_provider_id_check" CHECK ((provider_id > 0)),
    CONSTRAINT "request_record_provider_version_id_check" CHECK ((provider_version_id > 0)),
    CONSTRAINT "request_record_received_at_check" CHECK ((received_at >= 0)),
    CONSTRAINT "request_record_record_id_check" CHECK ((record_id > 0)),
    CONSTRAINT "request_record_request_id_check" CHECK (((length(request_id) = 36) AND (request_id = lower(request_id)) AND (substr(request_id, 9, 1) = '-'::text) AND (substr(request_id, 14, 1) = '-'::text) AND (substr(request_id, 19, 1) = '-'::text) AND (substr(request_id, 24, 1) = '-'::text) AND (length(replace(request_id, '-'::text, ''::text)) = 32) AND (replace(request_id, '-'::text, ''::text) !~ '[^0-9a-f]'::text))),
    CONSTRAINT "request_record_status_check" CHECK ((status = ANY (ARRAY['SUCCESS'::text, 'ERROR'::text, 'CANCELLED'::text]))),
    CONSTRAINT "request_record_total_duration_ms_check" CHECK ((total_duration_ms >= 0)),
    CONSTRAINT "request_record_upstream_http_status_check" CHECK ((upstream_http_status >= 0)),
    CONSTRAINT "request_record_upstream_http_status_check1" CHECK (((upstream_http_status IS NULL) OR ((upstream_http_status >= 100) AND (upstream_http_status <= 599)))),
    CONSTRAINT "request_record_upstream_outcome_check" CHECK ((upstream_outcome = ANY (ARRAY['NOT_DISPATCHED'::text, 'SUCCEEDED'::text, 'FAILED'::text, 'INDETERMINATE'::text]))),
    CONSTRAINT "request_record_user_id_check" CHECK ((user_id > 0)),
    CONSTRAINT "request_record_visibility_check" CHECK ((visibility = ANY (ARRAY['not_visible'::text, 'headers_committed'::text, 'body_started'::text, 'unknown'::text])))
);

CREATE TABLE request_record_data (
    "request_record_id" bigint NOT NULL,
    "record_format_version" bigint NOT NULL,
    "first_response_body_after_ms" bigint,
    "first_token_after_ms" bigint,
    "usage_status" text,
    "known_token_lower_bound" bigint,
    "known_input_tokens" bigint,
    "known_cache_read_input_tokens" bigint,
    "known_output_tokens" bigint,
    "known_input_images" bigint,
    "known_output_images" bigint,
    "primary_output_tokens" bigint,
    "pricing_currency_code" text,
    "wallet_currency_code" text,
    "pricing_amount_picos" bigint,
    "cost_amount_picos" bigint,
    "wallet_amount_picos" bigint NOT NULL,
    "pricing_usd_amount_picos" bigint,
    "cost_usd_amount_picos" bigint,
    "wallet_usd_amount_picos" bigint,
    "pricing_status" text NOT NULL,
    "cost_status" text NOT NULL,
    "wallet_settlement_status" text NOT NULL,
    "has_pricing_adjustment" boolean NOT NULL,
    "primary_pricing_issue_flags" bigint NOT NULL,
    "detail_json" text NOT NULL,
    "billing_json" text NOT NULL,
    request_transform_status TEXT NOT NULL CHECK (request_transform_status IN ('NOT_EXECUTED','PASSTHROUGH','CONVERTED','LOSSY','REJECTED','ERROR','UNKNOWN')),
    response_transform_status TEXT NOT NULL CHECK (response_transform_status IN ('NOT_EXECUTED','PASSTHROUGH','CONVERTED','LOSSY','REJECTED','ERROR','UNKNOWN')),
    diagnostic_json TEXT CHECK (diagnostic_json IS NULL OR (octet_length(diagnostic_json) BETWEEN 2 AND 33554432 AND CASE WHEN phase1_json_valid(diagnostic_json) THEN phase1_json_type(diagnostic_json)='object' ELSE FALSE END)),
    CONSTRAINT "request_record_data_billing_json_check" CHECK ((((octet_length(billing_json) >= 2) AND (octet_length(billing_json) <= 33554432)) AND
CASE
    WHEN phase1_json_valid(billing_json) THEN (phase1_json_type(billing_json) = 'object'::text)
    ELSE false
END)),
    CONSTRAINT "request_record_data_check" CHECK ((((pricing_status = ANY (ARRAY['RATED'::text, 'PARTIALLY_RATED'::text])) AND (pricing_amount_picos IS NOT NULL)) OR ((pricing_status = 'NOT_BILLABLE'::text) AND (pricing_amount_picos IS NOT NULL) AND (pricing_amount_picos = 0)) OR ((pricing_status = ANY (ARRAY['UNRATED'::text, 'RATING_FAILED'::text])) AND (pricing_amount_picos IS NULL)))),
    CONSTRAINT "request_record_data_check1" CHECK ((((cost_status = ANY (ARRAY['RATED'::text, 'PARTIALLY_RATED'::text])) AND (cost_amount_picos IS NOT NULL)) OR ((cost_status = 'NOT_BILLABLE'::text) AND (cost_amount_picos IS NOT NULL) AND (cost_amount_picos = 0)) OR ((cost_status = ANY (ARRAY['UNRATED'::text, 'RATING_FAILED'::text])) AND (cost_amount_picos IS NULL)))),
    CONSTRAINT "request_record_data_cost_amount_picos_check" CHECK ((cost_amount_picos >= 0)),
    CONSTRAINT "request_record_data_cost_status_check" CHECK ((cost_status = ANY (ARRAY['RATED'::text, 'PARTIALLY_RATED'::text, 'UNRATED'::text, 'RATING_FAILED'::text, 'NOT_BILLABLE'::text]))),
    CONSTRAINT "request_record_data_cost_usd_amount_picos_check" CHECK ((cost_usd_amount_picos >= 0)),
    CONSTRAINT "request_record_data_detail_json_check" CHECK ((((octet_length(detail_json) >= 2) AND (octet_length(detail_json) <= 33554432)) AND
CASE
    WHEN phase1_json_valid(detail_json) THEN (phase1_json_type(detail_json) = 'object'::text)
    ELSE false
END)),
    CONSTRAINT "request_record_data_first_response_body_after_ms_check" CHECK ((first_response_body_after_ms >= 0)),
    CONSTRAINT "request_record_data_first_token_after_ms_check" CHECK ((first_token_after_ms >= 0)),
    CONSTRAINT "request_record_data_known_cache_read_input_tokens_check" CHECK ((known_cache_read_input_tokens >= 0)),
    CONSTRAINT "request_record_data_known_input_images_check" CHECK ((known_input_images >= 0)),
    CONSTRAINT "request_record_data_known_input_tokens_check" CHECK ((known_input_tokens >= 0)),
    CONSTRAINT "request_record_data_known_output_images_check" CHECK ((known_output_images >= 0)),
    CONSTRAINT "request_record_data_known_output_tokens_check" CHECK ((known_output_tokens >= 0)),
    CONSTRAINT "request_record_data_known_token_lower_bound_check" CHECK ((known_token_lower_bound >= 0)),
    CONSTRAINT "request_record_data_pkey" PRIMARY KEY (request_record_id),
    CONSTRAINT "request_record_data_pricing_amount_picos_check" CHECK ((pricing_amount_picos >= 0)),
    CONSTRAINT "request_record_data_pricing_currency_code_check" CHECK ((pricing_currency_code = ANY (ARRAY['USD'::text, 'CNY'::text]))),
    CONSTRAINT "request_record_data_pricing_status_check" CHECK ((pricing_status = ANY (ARRAY['RATED'::text, 'PARTIALLY_RATED'::text, 'UNRATED'::text, 'RATING_FAILED'::text, 'NOT_BILLABLE'::text]))),
    CONSTRAINT "request_record_data_pricing_usd_amount_picos_check" CHECK ((pricing_usd_amount_picos >= 0)),
    CONSTRAINT "request_record_data_primary_output_tokens_check" CHECK ((primary_output_tokens >= 0)),
    CONSTRAINT "request_record_data_primary_pricing_issue_flags_check" CHECK ((primary_pricing_issue_flags >= 0)),
    CONSTRAINT "request_record_data_primary_pricing_issue_flags_check1" CHECK (((primary_pricing_issue_flags >= 0) AND (primary_pricing_issue_flags <= 3))),
    CONSTRAINT "request_record_data_record_format_version_check" CHECK ((record_format_version >= 0)),
    CONSTRAINT "request_record_data_record_format_version_check1" CHECK (record_format_version IN (22,23)),
    CONSTRAINT "request_record_data_request_record_id_check" CHECK ((request_record_id > 0)),
    CONSTRAINT "request_record_data_usage_status_check" CHECK ((usage_status = ANY (ARRAY['FINAL_COMPLETE'::text, 'FINAL_PARTIAL'::text, 'NON_FINAL'::text]))),
    CONSTRAINT "request_record_data_wallet_amount_picos_check" CHECK ((wallet_amount_picos >= 0)),
    CONSTRAINT "request_record_data_wallet_currency_code_check" CHECK ((wallet_currency_code = ANY (ARRAY['USD'::text, 'CNY'::text]))),
    CONSTRAINT "request_record_data_wallet_settlement_status_check" CHECK ((wallet_settlement_status = ANY (ARRAY['NOT_REQUIRED'::text, 'SETTLED'::text, 'PARTIALLY_SETTLED'::text, 'UNSETTLED'::text]))),
    CONSTRAINT "request_record_data_wallet_usd_amount_picos_check" CHECK ((wallet_usd_amount_picos >= 0)),
    CHECK (record_format_version<>22 OR (request_transform_status='UNKNOWN' AND response_transform_status='UNKNOWN' AND diagnostic_json IS NULL))
);

CREATE TABLE system_setting (
    "setting_key" text NOT NULL,
    "value_json" text NOT NULL,
    "schema_version" integer NOT NULL,
    "revision" bigint NOT NULL,
    "updated_at" bigint NOT NULL,
    CONSTRAINT "system_setting_check" CHECK (phase2_setting_valid(setting_key, value_json)),
    CONSTRAINT "system_setting_pkey" PRIMARY KEY (setting_key),
    CONSTRAINT "system_setting_revision_check" CHECK ((revision >= 0)),
    CONSTRAINT "system_setting_schema_version_check" CHECK ((schema_version = 1)),
    CONSTRAINT "system_setting_setting_key_check" CHECK (setting_key IN ('user.max_keys_per_user','user.default_group_id','fx.automatic_enabled','diagnostic.consumer_key_id')),
    CONSTRAINT "system_setting_updated_at_check" CHECK ((updated_at >= 0)),
    CONSTRAINT "system_setting_value_json_check" CHECK (((octet_length(value_json) <= 128) AND phase1_json_valid(value_json)))
);

CREATE TABLE operation_audit (
    id BIGINT PRIMARY KEY NOT NULL CHECK (id>0),
    occurred_at BIGINT NOT NULL CHECK (occurred_at>=0),
    actor_user_id BIGINT NOT NULL CHECK (actor_user_id>0),
    operation_kind TEXT NOT NULL CHECK (operation_kind IN ('PROVIDER_CREATE','PROVIDER_UPDATE','PROVIDER_DELETE','PROVIDER_BOOTSTRAP','PROVIDER_CREDENTIAL_CREATE','PROVIDER_CREDENTIAL_UPDATE','PROVIDER_CREDENTIAL_DELETE','PROVIDER_CREDENTIAL_REVEAL','MODEL_CREATE','MODEL_UPDATE','MODEL_DELETE','MODEL_BILLING_UPDATE','MODEL_IMPORT','MODEL_BATCH_UPDATE','LOGICAL_MODEL_CREATE','LOGICAL_MODEL_UPDATE','LOGICAL_MODEL_DELETE','REQUEST_PATCH_CREATE','REQUEST_PATCH_REPLACE','REQUEST_PATCH_DELETE','RATE_CARD_CREATE','RATE_CARD_VERSION_CREATE','RATE_CARD_VERSION_CANCEL','PRICING_SCHEDULE_CREATE','PRICING_SCHEDULE_UPDATE','PRICING_SCHEDULE_VERSION_CREATE','PRICING_SCHEDULE_VERSION_CANCEL','PRICING_ADJUSTMENT_CREATE','PRICING_ADJUSTMENT_STOP','PRICING_ADJUSTMENT_DELETE','FX_MANUAL_RECORD','FX_SOURCE_CONFIGURE','USER_CREATE','USER_UPDATE','USER_PASSWORD_RESET','USER_ROLE_CHANGE','USER_TOTP_CLEAR','USER_GROUP_CREATE','USER_GROUP_UPDATE','USER_GROUP_DELETE','USER_GROUP_MEMBERS_REPLACE','DEFAULT_GROUP_SET','USER_KEY_CREATE','USER_KEY_UPDATE','USER_KEY_ROTATE','USER_KEY_SECRET_REPLACE','USER_KEY_REVOKE','USER_KEY_REVEAL','KEY_POLICY_UPDATE','USER_WALLET_ADJUST','USER_PLAN_REPLACE','USER_PLAN_ENABLE','USER_PLAN_DISABLE','DIAGNOSTIC_SETTINGS_UPDATE')),
    result TEXT NOT NULL CHECK (result IN ('SUCCESS','PARTIAL','FAILED','UNKNOWN')),
    target_kind TEXT NOT NULL CHECK (target_kind IN ('PROVIDER','PROVIDER_CREDENTIAL','PHYSICAL_MODEL','LOGICAL_MODEL','REQUEST_PATCH','RATE_CARD','PRICING_SCHEDULE','PRICING_ADJUSTMENT','FX','USER','USER_KEY','USER_WALLET','USER_PLAN','USER_GROUP','GROUP_POLICY','KEY_POLICY','DIAGNOSTIC_SETTINGS','MODEL_BATCH')),
    target_id BIGINT CHECK (target_id>0),
    detail_json TEXT NOT NULL CHECK (CASE WHEN phase1_json_valid(detail_json) THEN COALESCE(phase1_json_type(detail_json)='object' AND json_typeof(detail_json::json->'schema_version')='number' AND (detail_json::json->>'schema_version')='1',FALSE) ELSE FALSE END)
);

-- PHASE3_COPY_RETAINED

INSERT INTO request_record("record_id","request_id","client_request_id","user_id","api_key_id","api_key_credential_id","logical_model_id","logical_model_version_id","model_id","model_version_id","provider_id","provider_version_id","provider_credential_id","api_id","requested_model_name","resolved_patch_suffix","upstream_reported_model","operation","downstream_protocol","status","visibility","error_code","upstream_outcome","actual_response_mode","upstream_http_status","received_at","persisted_at","total_duration_ms","request_source","upstream_request_sent_after_ms") SELECT "record_id","request_id","client_request_id","user_id","api_key_id","api_key_credential_id","logical_model_id","logical_model_version_id","model_id","model_version_id","provider_id","provider_version_id","provider_credential_id","api_id","requested_model_name","resolved_patch_suffix","upstream_reported_model","operation","downstream_protocol","status","visibility","error_code","upstream_outcome","actual_response_mode","upstream_http_status","received_at","persisted_at","total_duration_ms","request_source","upstream_request_sent_after_ms" FROM phase3_keep_request_record;

INSERT INTO request_record_data("request_record_id","record_format_version","first_response_body_after_ms","first_token_after_ms","usage_status","known_token_lower_bound","known_input_tokens","known_cache_read_input_tokens","known_output_tokens","known_input_images","known_output_images","primary_output_tokens","pricing_currency_code","wallet_currency_code","pricing_amount_picos","cost_amount_picos","wallet_amount_picos","pricing_usd_amount_picos","cost_usd_amount_picos","wallet_usd_amount_picos","pricing_status","cost_status","wallet_settlement_status","has_pricing_adjustment","primary_pricing_issue_flags","detail_json","billing_json","request_transform_status","response_transform_status","diagnostic_json") SELECT "request_record_id","record_format_version","first_response_body_after_ms","first_token_after_ms","usage_status","known_token_lower_bound","known_input_tokens","known_cache_read_input_tokens","known_output_tokens","known_input_images","known_output_images","primary_output_tokens","pricing_currency_code","wallet_currency_code","pricing_amount_picos","cost_amount_picos","wallet_amount_picos","pricing_usd_amount_picos","cost_usd_amount_picos","wallet_usd_amount_picos","pricing_status","cost_status","wallet_settlement_status","has_pricing_adjustment","primary_pricing_issue_flags","detail_json","billing_json","request_transform_status","response_transform_status","diagnostic_json" FROM phase3_keep_request_record_data;

INSERT INTO system_setting("setting_key","value_json","schema_version","revision","updated_at") SELECT "setting_key","value_json","schema_version","revision","updated_at" FROM phase3_keep_system_setting;

-- PHASE3_REPLACE_TABLES

-- PHASE3_RESTORE_CONSTRAINTS

ALTER TABLE "credit_transaction" ADD CONSTRAINT "fk_phase2_credit_transaction_2" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE RESTRICT;

ALTER TABLE "request_artifact" ADD CONSTRAINT "fk_phase2_request_artifact_0" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "request_record" ADD CONSTRAINT "fk_phase2_request_record_0" FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE "request_record" ADD CONSTRAINT "fk_phase2_request_record_1" FOREIGN KEY (api_key_id, user_id) REFERENCES api_key(id, user_id) ON DELETE RESTRICT;

ALTER TABLE "request_record" ADD CONSTRAINT "fk_phase2_request_record_2" FOREIGN KEY (api_key_id, api_key_credential_id) REFERENCES api_key_credential(api_key_id, id) ON DELETE RESTRICT;

ALTER TABLE "request_record" ADD CONSTRAINT "fk_phase2_request_record_3" FOREIGN KEY (logical_model_id, logical_model_version_id) REFERENCES logical_model_version(logical_model_id, id) ON DELETE RESTRICT;

ALTER TABLE "request_record" ADD CONSTRAINT "fk_phase2_request_record_4" FOREIGN KEY (model_id, model_version_id) REFERENCES model_version(model_id, id) ON DELETE RESTRICT;

ALTER TABLE "request_record" ADD CONSTRAINT "fk_phase2_request_record_5" FOREIGN KEY (model_version_id, provider_id) REFERENCES model_version(id, provider_id) ON DELETE RESTRICT;

ALTER TABLE "request_record" ADD CONSTRAINT "fk_phase2_request_record_6" FOREIGN KEY (provider_id, provider_version_id) REFERENCES provider_version(provider_id, id) ON DELETE RESTRICT;

ALTER TABLE "request_record" ADD CONSTRAINT "fk_phase2_request_record_7" FOREIGN KEY (provider_id, provider_credential_id) REFERENCES provider_credential(provider_id, id) ON DELETE RESTRICT;

ALTER TABLE "request_record" ADD CONSTRAINT "fk_phase2_request_record_8" FOREIGN KEY (record_id) REFERENCES request_record_data(request_record_id) ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE "request_record_data" ADD CONSTRAINT "fk_phase2_request_record_data_0" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "request_record_tool" ADD CONSTRAINT "fk_phase2_request_record_tool_0" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "request_sensitive_content_summary" ADD CONSTRAINT "request_sensitive_content_summary_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

CREATE UNIQUE INDEX idx_phase2_request_record_0 ON public.request_record USING btree (request_id);

CREATE INDEX idx_phase2_request_record_1 ON public.request_record USING btree (received_at DESC, record_id DESC);

CREATE INDEX idx_phase2_request_record_2 ON public.request_record USING btree (user_id, received_at DESC, record_id DESC);

CREATE INDEX idx_phase2_request_record_3 ON public.request_record USING btree (api_key_id, received_at DESC, record_id DESC);

CREATE INDEX idx_phase2_request_record_4 ON public.request_record USING btree (provider_id, received_at DESC, record_id DESC);

CREATE INDEX idx_phase2_request_record_5 ON public.request_record USING btree (model_id, received_at DESC, record_id DESC);

CREATE INDEX idx_phase2_request_record_6 ON public.request_record USING btree (logical_model_id, received_at DESC, record_id DESC);

CREATE INDEX idx_phase2_request_record_7 ON public.request_record USING btree (((received_at + total_duration_ms)), record_id);

CREATE INDEX idx_phase2_request_record_data_0 ON public.request_record_data USING btree (request_record_id) WHERE (primary_pricing_issue_flags <> 0);

CREATE TRIGGER operation_audit_immutable BEFORE DELETE OR UPDATE ON public.operation_audit FOR EACH ROW EXECUTE FUNCTION reject_operation_audit_mutation();

CREATE TRIGGER trg_phase2_request_record_immutable BEFORE DELETE OR UPDATE ON public.request_record FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation();

CREATE TRIGGER trg_phase2_request_record_data_immutable BEFORE DELETE OR UPDATE ON public.request_record_data FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation();

CREATE INDEX request_record_source_time ON request_record(request_source,received_at DESC,record_id DESC);

CREATE INDEX request_record_data_request_transform ON request_record_data(request_transform_status,request_record_id);

CREATE INDEX request_record_data_response_transform ON request_record_data(response_transform_status,request_record_id);

CREATE FUNCTION phase3_require_new_request_format() RETURNS TRIGGER LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'new request evidence must use format23'; END $$;

CREATE TRIGGER request_record_data_new_format BEFORE INSERT ON request_record_data FOR EACH ROW WHEN (NEW.record_format_version<>23) EXECUTE FUNCTION phase3_require_new_request_format();

CREATE INDEX operation_audit_time ON operation_audit(occurred_at DESC,id DESC);

CREATE INDEX operation_audit_actor_time ON operation_audit(actor_user_id,occurred_at DESC,id DESC);

CREATE INDEX operation_audit_kind_time ON operation_audit(operation_kind,occurred_at DESC,id DESC);

CREATE INDEX operation_audit_result_time ON operation_audit(result,occurred_at DESC,id DESC);

CREATE INDEX operation_audit_target_time ON operation_audit(target_kind,target_id,occurred_at DESC,id DESC);
