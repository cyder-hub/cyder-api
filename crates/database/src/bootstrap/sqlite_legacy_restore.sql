INSERT INTO rate_card SELECT * FROM r101_keep_rate_card ORDER BY id;
INSERT INTO rate_card_version SELECT * FROM r101_keep_rate_card_version ORDER BY rate_card_id, version_no;

INSERT INTO api_key SELECT * FROM r101_keep_api_key ORDER BY id;
INSERT INTO api_key_version SELECT * FROM r101_keep_api_key_version ORDER BY api_key_id, version_no;
INSERT INTO api_key_credential SELECT * FROM r101_keep_api_key_credential ORDER BY id;
INSERT INTO api_key_quota_rollup SELECT * FROM r101_keep_api_key_quota_rollup ORDER BY api_key_id, window_kind, window_start;

INSERT INTO credit_account SELECT * FROM r101_keep_credit_account ORDER BY id;
INSERT INTO credit_balance_projection SELECT * FROM r101_keep_credit_balance_projection ORDER BY credit_account_id;
INSERT INTO credit_adjustment_receipt SELECT * FROM r101_keep_credit_adjustment_receipt ORDER BY created_at, operation_id;
INSERT INTO credit_replenishment_plan SELECT * FROM r101_keep_credit_replenishment_plan ORDER BY id;
INSERT INTO credit_replenishment_plan_version SELECT * FROM r101_keep_credit_replenishment_plan_version ORDER BY plan_id, version_no;
INSERT INTO credit_replenishment_cycle SELECT * FROM r101_keep_credit_replenishment_cycle ORDER BY id;
INSERT INTO credit_transaction SELECT * FROM r101_keep_credit_transaction ORDER BY id;

INSERT INTO manager_credential SELECT * FROM r101_keep_manager_credential ORDER BY singleton_id;
INSERT INTO manager_auth_instance SELECT * FROM r101_keep_manager_auth_instance ORDER BY id;
INSERT INTO manager_totp_recovery_code SELECT * FROM r101_keep_manager_totp_recovery_code ORDER BY code_id;

DELETE FROM fx_rate_source_state;
INSERT INTO fx_rate_source_state SELECT * FROM r101_keep_fx_rate_source_state ORDER BY id;
INSERT INTO fx_rate_observation SELECT * FROM r101_keep_fx_rate_observation ORDER BY id;
INSERT INTO fx_rate_fact SELECT * FROM r101_keep_fx_rate_fact ORDER BY id;

CREATE TEMP TABLE r101_foreign_key_guard (
    violations INTEGER NOT NULL CHECK (violations = 0)
);
INSERT INTO r101_foreign_key_guard
SELECT COUNT(*) FROM pragma_foreign_key_check;
DROP TABLE r101_foreign_key_guard;

DELETE FROM __diesel_schema_migrations;
INSERT INTO __diesel_schema_migrations(version) VALUES ('20260916090000');

DROP TABLE r101_keep_credit_transaction;
DROP TABLE r101_keep_credit_replenishment_cycle;
DROP TABLE r101_keep_credit_replenishment_plan_version;
DROP TABLE r101_keep_credit_replenishment_plan;
DROP TABLE r101_keep_credit_adjustment_receipt;
DROP TABLE r101_keep_credit_balance_projection;
DROP TABLE r101_keep_credit_account;
DROP TABLE r101_keep_api_key_quota_rollup;
DROP TABLE r101_keep_api_key_credential;
DROP TABLE r101_keep_api_key_version;
DROP TABLE r101_keep_api_key;
DROP TABLE r101_keep_rate_card_version;
DROP TABLE r101_keep_rate_card;
DROP TABLE r101_keep_manager_totp_recovery_code;
DROP TABLE r101_keep_manager_auth_instance;
DROP TABLE r101_keep_manager_credential;
DROP TABLE r101_keep_fx_rate_fact;
DROP TABLE r101_keep_fx_rate_observation;
DROP TABLE r101_keep_fx_rate_source_state;
