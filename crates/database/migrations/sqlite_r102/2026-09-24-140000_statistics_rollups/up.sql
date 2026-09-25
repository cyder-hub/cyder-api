-- Additive read models; source evidence and existing metrics remain authoritative.
CREATE TABLE statistics_request_minute (
 bucket_start_ms BIGINT NOT NULL, scope_type TEXT NOT NULL CHECK(scope_type IN ('GLOBAL','PROVIDER','MODEL')), scope_id BIGINT NOT NULL, api_key_id BIGINT NOT NULL,
 protocol TEXT NOT NULL, operation TEXT NOT NULL, policy_signature BIGINT NOT NULL CHECK(policy_signature BETWEEN 0 AND 63),
 request_count BIGINT NOT NULL CHECK(request_count>=0 AND typeof(request_count)='integer'), success_count BIGINT NOT NULL CHECK(success_count>=0 AND typeof(success_count)='integer'), error_count BIGINT NOT NULL CHECK(error_count>=0 AND typeof(error_count)='integer'), cancelled_count BIGINT NOT NULL CHECK(cancelled_count>=0 AND typeof(cancelled_count)='integer'),
 duration_sum_ms BIGINT NOT NULL CHECK(duration_sum_ms>=0 AND typeof(duration_sum_ms)='integer'), duration_count BIGINT NOT NULL CHECK(duration_count>=0 AND typeof(duration_count)='integer'), ttft_sum_ms BIGINT NOT NULL CHECK(ttft_sum_ms>=0 AND typeof(ttft_sum_ms)='integer'), ttft_count BIGINT NOT NULL CHECK(ttft_count>=0 AND typeof(ttft_count)='integer'),
 scope_label TEXT NOT NULL, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL,
 PRIMARY KEY(bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy_signature)
);
CREATE INDEX idx_statistics_request_minute_scope_time ON statistics_request_minute(scope_type,scope_id,bucket_start_ms);
CREATE INDEX idx_statistics_request_minute_scope_key_time ON statistics_request_minute(scope_type,scope_id,api_key_id,bucket_start_ms);
CREATE TABLE statistics_usage_minute (
 bucket_start_ms BIGINT NOT NULL, scope_type TEXT NOT NULL CHECK(scope_type IN ('GLOBAL','PROVIDER','MODEL')), scope_id BIGINT NOT NULL, api_key_id BIGINT NOT NULL,
 protocol TEXT NOT NULL, operation TEXT NOT NULL, policy TEXT NOT NULL,
 uncached_sum BIGINT NOT NULL CHECK(uncached_sum>=0 AND typeof(uncached_sum)='integer'), uncached_known_count BIGINT NOT NULL CHECK(uncached_known_count>=0 AND typeof(uncached_known_count)='integer'), uncached_unknown_count BIGINT NOT NULL CHECK(uncached_unknown_count>=0 AND typeof(uncached_unknown_count)='integer'),
 cache_write_sum BIGINT NOT NULL CHECK(cache_write_sum>=0 AND typeof(cache_write_sum)='integer'), cache_write_known_count BIGINT NOT NULL CHECK(cache_write_known_count>=0 AND typeof(cache_write_known_count)='integer'), cache_write_unknown_count BIGINT NOT NULL CHECK(cache_write_unknown_count>=0 AND typeof(cache_write_unknown_count)='integer'),
 cache_read_sum BIGINT NOT NULL CHECK(cache_read_sum>=0 AND typeof(cache_read_sum)='integer'), cache_read_known_count BIGINT NOT NULL CHECK(cache_read_known_count>=0 AND typeof(cache_read_known_count)='integer'), cache_read_unknown_count BIGINT NOT NULL CHECK(cache_read_unknown_count>=0 AND typeof(cache_read_unknown_count)='integer'),
 output_sum BIGINT NOT NULL CHECK(output_sum>=0 AND typeof(output_sum)='integer'), output_known_count BIGINT NOT NULL CHECK(output_known_count>=0 AND typeof(output_known_count)='integer'), output_unknown_count BIGINT NOT NULL CHECK(output_unknown_count>=0 AND typeof(output_unknown_count)='integer'),
 cache_ratio_read_sum BIGINT NOT NULL CHECK(cache_ratio_read_sum>=0 AND typeof(cache_ratio_read_sum)='integer'), cache_ratio_input_sum BIGINT NOT NULL CHECK(cache_ratio_input_sum>=0 AND typeof(cache_ratio_input_sum)='integer'), cache_ratio_valid_count BIGINT NOT NULL CHECK(cache_ratio_valid_count>=0 AND typeof(cache_ratio_valid_count)='integer'),
 created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL,
 PRIMARY KEY(bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy)
);
CREATE INDEX idx_statistics_usage_minute_scope_time ON statistics_usage_minute(scope_type,scope_id,bucket_start_ms);
CREATE INDEX idx_statistics_usage_minute_scope_key_time ON statistics_usage_minute(scope_type,scope_id,api_key_id,bucket_start_ms);
CREATE TABLE statistics_money_minute (
 bucket_start_ms BIGINT NOT NULL, scope_type TEXT NOT NULL CHECK(scope_type IN ('GLOBAL','PROVIDER','MODEL')), scope_id BIGINT NOT NULL, api_key_id BIGINT NOT NULL,
 protocol TEXT NOT NULL, operation TEXT NOT NULL, policy TEXT NOT NULL, amount_kind TEXT NOT NULL CHECK(amount_kind IN ('VALUATION','WALLET_DEBIT')),
 source_currency_code TEXT NOT NULL, source_known_picos BIGINT NOT NULL CHECK(typeof(source_known_picos)='integer'), usd_known_picos BIGINT NOT NULL CHECK(typeof(usd_known_picos)='integer'),
 source_known_count BIGINT NOT NULL CHECK(source_known_count>=0 AND typeof(source_known_count)='integer'), usd_known_count BIGINT NOT NULL CHECK(usd_known_count>=0 AND typeof(usd_known_count)='integer'), unknown_amount_count BIGINT NOT NULL CHECK(unknown_amount_count>=0 AND typeof(unknown_amount_count)='integer'), missing_fx_count BIGINT NOT NULL CHECK(missing_fx_count>=0 AND typeof(missing_fx_count)='integer'),
 unclassified_count BIGINT NOT NULL CHECK(unclassified_count>=0 AND typeof(unclassified_count)='integer'), pending_projection_count BIGINT NOT NULL CHECK(pending_projection_count>=0 AND typeof(pending_projection_count)='integer'),
 created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL,
 PRIMARY KEY(bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy,amount_kind,source_currency_code)
);
CREATE INDEX idx_statistics_money_minute_scope_time ON statistics_money_minute(scope_type,scope_id,bucket_start_ms);
CREATE INDEX idx_statistics_money_minute_scope_key_time ON statistics_money_minute(scope_type,scope_id,api_key_id,bucket_start_ms);
CREATE TABLE statistics_request_day (
 bucket_start_ms BIGINT NOT NULL, scope_type TEXT NOT NULL CHECK(scope_type IN ('GLOBAL','PROVIDER','MODEL')), scope_id BIGINT NOT NULL, api_key_id BIGINT NOT NULL,
 protocol TEXT NOT NULL, operation TEXT NOT NULL, policy_signature BIGINT NOT NULL CHECK(policy_signature BETWEEN 0 AND 63),
 request_count BIGINT NOT NULL CHECK(request_count>=0 AND typeof(request_count)='integer'), success_count BIGINT NOT NULL CHECK(success_count>=0 AND typeof(success_count)='integer'), error_count BIGINT NOT NULL CHECK(error_count>=0 AND typeof(error_count)='integer'), cancelled_count BIGINT NOT NULL CHECK(cancelled_count>=0 AND typeof(cancelled_count)='integer'),
 duration_sum_ms BIGINT NOT NULL CHECK(duration_sum_ms>=0 AND typeof(duration_sum_ms)='integer'), duration_count BIGINT NOT NULL CHECK(duration_count>=0 AND typeof(duration_count)='integer'), ttft_sum_ms BIGINT NOT NULL CHECK(ttft_sum_ms>=0 AND typeof(ttft_sum_ms)='integer'), ttft_count BIGINT NOT NULL CHECK(ttft_count>=0 AND typeof(ttft_count)='integer'),
 scope_label TEXT NOT NULL, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL,
 PRIMARY KEY(bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy_signature)
);
CREATE INDEX idx_statistics_request_day_scope_time ON statistics_request_day(scope_type,scope_id,bucket_start_ms);
CREATE INDEX idx_statistics_request_day_scope_key_time ON statistics_request_day(scope_type,scope_id,api_key_id,bucket_start_ms);
CREATE TABLE statistics_usage_day (
 bucket_start_ms BIGINT NOT NULL, scope_type TEXT NOT NULL CHECK(scope_type IN ('GLOBAL','PROVIDER','MODEL')), scope_id BIGINT NOT NULL, api_key_id BIGINT NOT NULL,
 protocol TEXT NOT NULL, operation TEXT NOT NULL, policy TEXT NOT NULL,
 uncached_sum BIGINT NOT NULL CHECK(uncached_sum>=0 AND typeof(uncached_sum)='integer'), uncached_known_count BIGINT NOT NULL CHECK(uncached_known_count>=0 AND typeof(uncached_known_count)='integer'), uncached_unknown_count BIGINT NOT NULL CHECK(uncached_unknown_count>=0 AND typeof(uncached_unknown_count)='integer'),
 cache_write_sum BIGINT NOT NULL CHECK(cache_write_sum>=0 AND typeof(cache_write_sum)='integer'), cache_write_known_count BIGINT NOT NULL CHECK(cache_write_known_count>=0 AND typeof(cache_write_known_count)='integer'), cache_write_unknown_count BIGINT NOT NULL CHECK(cache_write_unknown_count>=0 AND typeof(cache_write_unknown_count)='integer'),
 cache_read_sum BIGINT NOT NULL CHECK(cache_read_sum>=0 AND typeof(cache_read_sum)='integer'), cache_read_known_count BIGINT NOT NULL CHECK(cache_read_known_count>=0 AND typeof(cache_read_known_count)='integer'), cache_read_unknown_count BIGINT NOT NULL CHECK(cache_read_unknown_count>=0 AND typeof(cache_read_unknown_count)='integer'),
 output_sum BIGINT NOT NULL CHECK(output_sum>=0 AND typeof(output_sum)='integer'), output_known_count BIGINT NOT NULL CHECK(output_known_count>=0 AND typeof(output_known_count)='integer'), output_unknown_count BIGINT NOT NULL CHECK(output_unknown_count>=0 AND typeof(output_unknown_count)='integer'),
 cache_ratio_read_sum BIGINT NOT NULL CHECK(cache_ratio_read_sum>=0 AND typeof(cache_ratio_read_sum)='integer'), cache_ratio_input_sum BIGINT NOT NULL CHECK(cache_ratio_input_sum>=0 AND typeof(cache_ratio_input_sum)='integer'), cache_ratio_valid_count BIGINT NOT NULL CHECK(cache_ratio_valid_count>=0 AND typeof(cache_ratio_valid_count)='integer'),
 created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL,
 PRIMARY KEY(bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy)
);
CREATE INDEX idx_statistics_usage_day_scope_time ON statistics_usage_day(scope_type,scope_id,bucket_start_ms);
CREATE INDEX idx_statistics_usage_day_scope_key_time ON statistics_usage_day(scope_type,scope_id,api_key_id,bucket_start_ms);
CREATE TABLE statistics_money_day (
 bucket_start_ms BIGINT NOT NULL, scope_type TEXT NOT NULL CHECK(scope_type IN ('GLOBAL','PROVIDER','MODEL')), scope_id BIGINT NOT NULL, api_key_id BIGINT NOT NULL,
 protocol TEXT NOT NULL, operation TEXT NOT NULL, policy TEXT NOT NULL, amount_kind TEXT NOT NULL CHECK(amount_kind IN ('VALUATION','WALLET_DEBIT')),
 source_currency_code TEXT NOT NULL, source_known_picos BIGINT NOT NULL CHECK(typeof(source_known_picos)='integer'), usd_known_picos BIGINT NOT NULL CHECK(typeof(usd_known_picos)='integer'),
 source_known_count BIGINT NOT NULL CHECK(source_known_count>=0 AND typeof(source_known_count)='integer'), usd_known_count BIGINT NOT NULL CHECK(usd_known_count>=0 AND typeof(usd_known_count)='integer'), unknown_amount_count BIGINT NOT NULL CHECK(unknown_amount_count>=0 AND typeof(unknown_amount_count)='integer'), missing_fx_count BIGINT NOT NULL CHECK(missing_fx_count>=0 AND typeof(missing_fx_count)='integer'),
 unclassified_count BIGINT NOT NULL CHECK(unclassified_count>=0 AND typeof(unclassified_count)='integer'), pending_projection_count BIGINT NOT NULL CHECK(pending_projection_count>=0 AND typeof(pending_projection_count)='integer'),
 created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL,
 PRIMARY KEY(bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy,amount_kind,source_currency_code)
);
CREATE INDEX idx_statistics_money_day_scope_time ON statistics_money_day(scope_type,scope_id,bucket_start_ms);
CREATE INDEX idx_statistics_money_day_scope_key_time ON statistics_money_day(scope_type,scope_id,api_key_id,bucket_start_ms);
CREATE TABLE statistics_lifetime (
 id BIGINT PRIMARY KEY CHECK(id=1), request_count BIGINT NOT NULL CHECK(request_count>=0 AND typeof(request_count)='integer'), success_count BIGINT NOT NULL CHECK(success_count>=0 AND typeof(success_count)='integer'), error_count BIGINT NOT NULL CHECK(error_count>=0 AND typeof(error_count)='integer'), cancelled_count BIGINT NOT NULL CHECK(cancelled_count>=0 AND typeof(cancelled_count)='integer'),
 uncached_input_sum BIGINT NOT NULL CHECK(uncached_input_sum>=0 AND typeof(uncached_input_sum)='integer'), cache_write_input_sum BIGINT NOT NULL CHECK(cache_write_input_sum>=0 AND typeof(cache_write_input_sum)='integer'), cache_read_input_sum BIGINT NOT NULL CHECK(cache_read_input_sum>=0 AND typeof(cache_read_input_sum)='integer'), output_sum BIGINT NOT NULL CHECK(output_sum>=0 AND typeof(output_sum)='integer'),
 cache_ratio_read_sum BIGINT NOT NULL CHECK(cache_ratio_read_sum>=0 AND typeof(cache_ratio_read_sum)='integer'), cache_ratio_input_sum BIGINT NOT NULL CHECK(cache_ratio_input_sum>=0 AND typeof(cache_ratio_input_sum)='integer'), cache_ratio_valid_count BIGINT NOT NULL CHECK(cache_ratio_valid_count>=0 AND typeof(cache_ratio_valid_count)='integer'), updated_at BIGINT NOT NULL
);
INSERT INTO statistics_lifetime VALUES(1,0,0,0,0,0,0,0,0,0,0,0,0);
CREATE TABLE statistics_ingest_state (
 request_record_id BIGINT NOT NULL, family TEXT NOT NULL CHECK(family IN ('REQUEST','USAGE','MONEY')), amount_kind TEXT NOT NULL, schema_epoch BIGINT NOT NULL CHECK(schema_epoch>0),
 source_fingerprint BLOB NOT NULL, status TEXT NOT NULL CHECK(status IN ('INGESTED','PENDING','AWAITING_USD')), ingested_at BIGINT NOT NULL,
 PRIMARY KEY(request_record_id,family,amount_kind,schema_epoch), FOREIGN KEY(request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);
CREATE INDEX idx_statistics_ingest_state_pending ON statistics_ingest_state(status,family,amount_kind,request_record_id);
CREATE INDEX idx_statistics_ingest_state_pending_age ON statistics_ingest_state(status,ingested_at,request_record_id);
CREATE TABLE statistics_rebuild_state (
 id BIGINT PRIMARY KEY CHECK(id=1), schema_epoch BIGINT NOT NULL CHECK(schema_epoch>0), status TEXT NOT NULL CHECK(status IN ('IDLE','RUNNING','COMPLETED','INTERRUPTED','FAILED')),
 upper_received_at BIGINT, upper_request_record_id BIGINT, cursor_received_at BIGINT, cursor_request_record_id BIGINT, last_success_at BIGINT, updated_at BIGINT NOT NULL
);
INSERT INTO statistics_rebuild_state VALUES(1,1,'IDLE',NULL,NULL,NULL,NULL,NULL,0);
CREATE INDEX idx_request_record_api_key_completed_at
ON request_record(api_key_id,(received_at+total_duration_ms));
CREATE INDEX idx_request_record_completed_at_api_key
ON request_record((received_at+total_duration_ms),api_key_id);
