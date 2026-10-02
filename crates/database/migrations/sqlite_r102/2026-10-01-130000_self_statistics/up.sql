-- Rebuildable personal/manager projections upgrade atomically to statistics epoch 2.
-- Source evidence, canonical bytes, cost/USD facts, settlements and the ledger are untouched.
CREATE TABLE statistics_self_minute (
 bucket_start_ms BIGINT NOT NULL CHECK(bucket_start_ms>=0) CHECK(typeof(bucket_start_ms)='integer'),
 user_id BIGINT NOT NULL CHECK(user_id>0) CHECK(typeof(user_id)='integer'),
 api_key_id BIGINT NOT NULL CHECK(api_key_id>0) CHECK(typeof(api_key_id)='integer'),
 primary_model_id BIGINT NOT NULL CHECK(primary_model_id>=0) CHECK(typeof(primary_model_id)='integer'),
 logical_model_id BIGINT NOT NULL CHECK(logical_model_id>=0) CHECK(typeof(logical_model_id)='integer'),
 call_kind TEXT NOT NULL CHECK(call_kind IN ('LOGICAL','PHYSICAL_DIRECT','UNKNOWN')),
 operation TEXT NOT NULL CHECK(operation IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS')),
 request_count BIGINT NOT NULL DEFAULT 0 CHECK(request_count>=0) CHECK(typeof(request_count)='integer'),
 success_count BIGINT NOT NULL DEFAULT 0 CHECK(success_count>=0) CHECK(typeof(success_count)='integer'),
 error_count BIGINT NOT NULL DEFAULT 0 CHECK(error_count>=0) CHECK(typeof(error_count)='integer'),
 cancelled_count BIGINT NOT NULL DEFAULT 0 CHECK(cancelled_count>=0) CHECK(typeof(cancelled_count)='integer'),
 uncached_sum BIGINT NOT NULL DEFAULT 0 CHECK(uncached_sum>=0) CHECK(typeof(uncached_sum)='integer'),
 uncached_known_count BIGINT NOT NULL DEFAULT 0 CHECK(uncached_known_count>=0) CHECK(typeof(uncached_known_count)='integer'),
 uncached_unknown_count BIGINT NOT NULL DEFAULT 0 CHECK(uncached_unknown_count>=0) CHECK(typeof(uncached_unknown_count)='integer'),
 cache_write_sum BIGINT NOT NULL DEFAULT 0 CHECK(cache_write_sum>=0) CHECK(typeof(cache_write_sum)='integer'),
 cache_write_known_count BIGINT NOT NULL DEFAULT 0 CHECK(cache_write_known_count>=0) CHECK(typeof(cache_write_known_count)='integer'),
 cache_write_unknown_count BIGINT NOT NULL DEFAULT 0 CHECK(cache_write_unknown_count>=0) CHECK(typeof(cache_write_unknown_count)='integer'),
 cache_read_sum BIGINT NOT NULL DEFAULT 0 CHECK(cache_read_sum>=0) CHECK(typeof(cache_read_sum)='integer'),
 cache_read_known_count BIGINT NOT NULL DEFAULT 0 CHECK(cache_read_known_count>=0) CHECK(typeof(cache_read_known_count)='integer'),
 cache_read_unknown_count BIGINT NOT NULL DEFAULT 0 CHECK(cache_read_unknown_count>=0) CHECK(typeof(cache_read_unknown_count)='integer'),
 output_sum BIGINT NOT NULL DEFAULT 0 CHECK(output_sum>=0) CHECK(typeof(output_sum)='integer'),
 output_known_count BIGINT NOT NULL DEFAULT 0 CHECK(output_known_count>=0) CHECK(typeof(output_known_count)='integer'),
 output_unknown_count BIGINT NOT NULL DEFAULT 0 CHECK(output_unknown_count>=0) CHECK(typeof(output_unknown_count)='integer'),
 cache_ratio_read_sum BIGINT NOT NULL DEFAULT 0 CHECK(cache_ratio_read_sum>=0) CHECK(typeof(cache_ratio_read_sum)='integer'),
 cache_ratio_input_sum BIGINT NOT NULL DEFAULT 0 CHECK(cache_ratio_input_sum>=0) CHECK(typeof(cache_ratio_input_sum)='integer'),
 cache_ratio_valid_count BIGINT NOT NULL DEFAULT 0 CHECK(cache_ratio_valid_count>=0) CHECK(typeof(cache_ratio_valid_count)='integer'),
 wallet_debit_picos BIGINT NOT NULL DEFAULT 0 CHECK(wallet_debit_picos>=0) CHECK(typeof(wallet_debit_picos)='integer'),
 wallet_known_count BIGINT NOT NULL DEFAULT 0 CHECK(wallet_known_count>=0) CHECK(typeof(wallet_known_count)='integer'),
 wallet_unknown_count BIGINT NOT NULL DEFAULT 0 CHECK(wallet_unknown_count>=0) CHECK(typeof(wallet_unknown_count)='integer'),
 wallet_partial_count BIGINT NOT NULL DEFAULT 0 CHECK(wallet_partial_count>=0) CHECK(typeof(wallet_partial_count)='integer'),
 wallet_currency TEXT NOT NULL DEFAULT '' CHECK(wallet_currency IN ('','CNY','USD')),
 primary_label TEXT NOT NULL DEFAULT '',
 logical_label TEXT NOT NULL DEFAULT '',
 key_label TEXT NOT NULL DEFAULT '',
 label_received_at BIGINT NOT NULL CHECK(label_received_at>=0) CHECK(typeof(label_received_at)='integer'),
 label_request_record_id BIGINT NOT NULL CHECK(label_request_record_id>0) CHECK(typeof(label_request_record_id)='integer'),
 created_at BIGINT NOT NULL CHECK(created_at>=0) CHECK(typeof(created_at)='integer'),
 updated_at BIGINT NOT NULL CHECK(updated_at>=0) CHECK(typeof(updated_at)='integer'),
 CHECK(request_count=success_count+error_count+cancelled_count),
 CHECK(wallet_partial_count<=wallet_known_count),
 CHECK((call_kind='LOGICAL' AND logical_model_id>0) OR (call_kind='PHYSICAL_DIRECT' AND logical_model_id=0 AND primary_model_id>0) OR (call_kind='UNKNOWN' AND logical_model_id=0 AND primary_model_id=0)),
 PRIMARY KEY(bucket_start_ms,user_id,api_key_id,primary_model_id,logical_model_id,call_kind,operation)
);
CREATE INDEX idx_statistics_self_minute_user_time ON statistics_self_minute(user_id,bucket_start_ms);
CREATE INDEX idx_statistics_self_minute_user_key_time ON statistics_self_minute(user_id,api_key_id,bucket_start_ms);
CREATE INDEX idx_statistics_self_minute_user_physical_time ON statistics_self_minute(user_id,primary_model_id,bucket_start_ms);
CREATE INDEX idx_statistics_self_minute_user_logical_time ON statistics_self_minute(user_id,logical_model_id,bucket_start_ms);
CREATE INDEX idx_statistics_self_minute_user_operation_time ON statistics_self_minute(user_id,operation,bucket_start_ms);
CREATE TABLE statistics_self_day (
 bucket_start_ms BIGINT NOT NULL CHECK(bucket_start_ms>=0) CHECK(typeof(bucket_start_ms)='integer'),
 user_id BIGINT NOT NULL CHECK(user_id>0) CHECK(typeof(user_id)='integer'),
 api_key_id BIGINT NOT NULL CHECK(api_key_id>0) CHECK(typeof(api_key_id)='integer'),
 primary_model_id BIGINT NOT NULL CHECK(primary_model_id>=0) CHECK(typeof(primary_model_id)='integer'),
 logical_model_id BIGINT NOT NULL CHECK(logical_model_id>=0) CHECK(typeof(logical_model_id)='integer'),
 call_kind TEXT NOT NULL CHECK(call_kind IN ('LOGICAL','PHYSICAL_DIRECT','UNKNOWN')),
 operation TEXT NOT NULL CHECK(operation IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS')),
 request_count BIGINT NOT NULL DEFAULT 0 CHECK(request_count>=0) CHECK(typeof(request_count)='integer'),
 success_count BIGINT NOT NULL DEFAULT 0 CHECK(success_count>=0) CHECK(typeof(success_count)='integer'),
 error_count BIGINT NOT NULL DEFAULT 0 CHECK(error_count>=0) CHECK(typeof(error_count)='integer'),
 cancelled_count BIGINT NOT NULL DEFAULT 0 CHECK(cancelled_count>=0) CHECK(typeof(cancelled_count)='integer'),
 uncached_sum BIGINT NOT NULL DEFAULT 0 CHECK(uncached_sum>=0) CHECK(typeof(uncached_sum)='integer'),
 uncached_known_count BIGINT NOT NULL DEFAULT 0 CHECK(uncached_known_count>=0) CHECK(typeof(uncached_known_count)='integer'),
 uncached_unknown_count BIGINT NOT NULL DEFAULT 0 CHECK(uncached_unknown_count>=0) CHECK(typeof(uncached_unknown_count)='integer'),
 cache_write_sum BIGINT NOT NULL DEFAULT 0 CHECK(cache_write_sum>=0) CHECK(typeof(cache_write_sum)='integer'),
 cache_write_known_count BIGINT NOT NULL DEFAULT 0 CHECK(cache_write_known_count>=0) CHECK(typeof(cache_write_known_count)='integer'),
 cache_write_unknown_count BIGINT NOT NULL DEFAULT 0 CHECK(cache_write_unknown_count>=0) CHECK(typeof(cache_write_unknown_count)='integer'),
 cache_read_sum BIGINT NOT NULL DEFAULT 0 CHECK(cache_read_sum>=0) CHECK(typeof(cache_read_sum)='integer'),
 cache_read_known_count BIGINT NOT NULL DEFAULT 0 CHECK(cache_read_known_count>=0) CHECK(typeof(cache_read_known_count)='integer'),
 cache_read_unknown_count BIGINT NOT NULL DEFAULT 0 CHECK(cache_read_unknown_count>=0) CHECK(typeof(cache_read_unknown_count)='integer'),
 output_sum BIGINT NOT NULL DEFAULT 0 CHECK(output_sum>=0) CHECK(typeof(output_sum)='integer'),
 output_known_count BIGINT NOT NULL DEFAULT 0 CHECK(output_known_count>=0) CHECK(typeof(output_known_count)='integer'),
 output_unknown_count BIGINT NOT NULL DEFAULT 0 CHECK(output_unknown_count>=0) CHECK(typeof(output_unknown_count)='integer'),
 cache_ratio_read_sum BIGINT NOT NULL DEFAULT 0 CHECK(cache_ratio_read_sum>=0) CHECK(typeof(cache_ratio_read_sum)='integer'),
 cache_ratio_input_sum BIGINT NOT NULL DEFAULT 0 CHECK(cache_ratio_input_sum>=0) CHECK(typeof(cache_ratio_input_sum)='integer'),
 cache_ratio_valid_count BIGINT NOT NULL DEFAULT 0 CHECK(cache_ratio_valid_count>=0) CHECK(typeof(cache_ratio_valid_count)='integer'),
 wallet_debit_picos BIGINT NOT NULL DEFAULT 0 CHECK(wallet_debit_picos>=0) CHECK(typeof(wallet_debit_picos)='integer'),
 wallet_known_count BIGINT NOT NULL DEFAULT 0 CHECK(wallet_known_count>=0) CHECK(typeof(wallet_known_count)='integer'),
 wallet_unknown_count BIGINT NOT NULL DEFAULT 0 CHECK(wallet_unknown_count>=0) CHECK(typeof(wallet_unknown_count)='integer'),
 wallet_partial_count BIGINT NOT NULL DEFAULT 0 CHECK(wallet_partial_count>=0) CHECK(typeof(wallet_partial_count)='integer'),
 wallet_currency TEXT NOT NULL DEFAULT '' CHECK(wallet_currency IN ('','CNY','USD')),
 primary_label TEXT NOT NULL DEFAULT '',
 logical_label TEXT NOT NULL DEFAULT '',
 key_label TEXT NOT NULL DEFAULT '',
 label_received_at BIGINT NOT NULL CHECK(label_received_at>=0) CHECK(typeof(label_received_at)='integer'),
 label_request_record_id BIGINT NOT NULL CHECK(label_request_record_id>0) CHECK(typeof(label_request_record_id)='integer'),
 created_at BIGINT NOT NULL CHECK(created_at>=0) CHECK(typeof(created_at)='integer'),
 updated_at BIGINT NOT NULL CHECK(updated_at>=0) CHECK(typeof(updated_at)='integer'),
 CHECK(request_count=success_count+error_count+cancelled_count),
 CHECK(wallet_partial_count<=wallet_known_count),
 CHECK((call_kind='LOGICAL' AND logical_model_id>0) OR (call_kind='PHYSICAL_DIRECT' AND logical_model_id=0 AND primary_model_id>0) OR (call_kind='UNKNOWN' AND logical_model_id=0 AND primary_model_id=0)),
 PRIMARY KEY(bucket_start_ms,user_id,api_key_id,primary_model_id,logical_model_id,call_kind,operation)
);
CREATE INDEX idx_statistics_self_day_user_time ON statistics_self_day(user_id,bucket_start_ms);
CREATE INDEX idx_statistics_self_day_user_key_time ON statistics_self_day(user_id,api_key_id,bucket_start_ms);
CREATE INDEX idx_statistics_self_day_user_physical_time ON statistics_self_day(user_id,primary_model_id,bucket_start_ms);
CREATE INDEX idx_statistics_self_day_user_logical_time ON statistics_self_day(user_id,logical_model_id,bucket_start_ms);
CREATE INDEX idx_statistics_self_day_user_operation_time ON statistics_self_day(user_id,operation,bucket_start_ms);
DELETE FROM statistics_request_minute;
DELETE FROM statistics_request_day;
DELETE FROM statistics_usage_minute;
DELETE FROM statistics_usage_day;
DELETE FROM statistics_money_minute;
DELETE FROM statistics_money_day;
DELETE FROM statistics_self_minute;
DELETE FROM statistics_self_day;
DELETE FROM statistics_ingest_state;
UPDATE statistics_lifetime SET request_count=0,success_count=0,error_count=0,cancelled_count=0,uncached_input_sum=0,cache_write_input_sum=0,cache_read_input_sum=0,output_sum=0,cache_ratio_read_sum=0,cache_ratio_input_sum=0,cache_ratio_valid_count=0,updated_at=0 WHERE id=1;
UPDATE statistics_rebuild_state SET schema_epoch=2,status='IDLE',upper_received_at=NULL,upper_request_record_id=NULL,cursor_received_at=NULL,cursor_request_record_id=NULL,last_success_at=NULL,updated_at=0 WHERE id=1;
