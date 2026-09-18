CREATE TEMP TABLE r101_keep_rate_card AS SELECT * FROM rate_card;
CREATE TEMP TABLE r101_keep_rate_card_version AS SELECT * FROM rate_card_version;

CREATE TEMP TABLE r101_keep_api_key AS SELECT * FROM api_key;
CREATE TEMP TABLE r101_keep_api_key_version AS SELECT * FROM api_key_version;
CREATE TEMP TABLE r101_keep_api_key_credential AS SELECT * FROM api_key_credential;
CREATE TEMP TABLE r101_keep_api_key_quota_rollup AS SELECT * FROM api_key_quota_rollup;

CREATE TEMP TABLE r101_keep_credit_account AS SELECT * FROM credit_account;
CREATE TEMP TABLE r101_keep_credit_balance_projection AS SELECT * FROM credit_balance_projection;
CREATE TEMP TABLE r101_keep_credit_adjustment_receipt AS SELECT * FROM credit_adjustment_receipt;
CREATE TEMP TABLE r101_keep_credit_replenishment_plan AS SELECT * FROM credit_replenishment_plan;
CREATE TEMP TABLE r101_keep_credit_replenishment_plan_version AS SELECT * FROM credit_replenishment_plan_version;
CREATE TEMP TABLE r101_keep_credit_replenishment_cycle AS SELECT * FROM credit_replenishment_cycle;
CREATE TEMP TABLE r101_keep_credit_transaction AS
SELECT * FROM credit_transaction WHERE kind <> 'COST_DEBIT';

CREATE TEMP TABLE r101_keep_manager_credential AS SELECT * FROM manager_credential;
CREATE TEMP TABLE r101_keep_manager_auth_instance AS SELECT * FROM manager_auth_instance;
CREATE TEMP TABLE r101_keep_manager_totp_recovery_code AS SELECT * FROM manager_totp_recovery_code;

CREATE TEMP TABLE r101_keep_fx_rate_source_state AS SELECT * FROM fx_rate_source_state;
CREATE TEMP TABLE r101_keep_fx_rate_observation AS SELECT * FROM fx_rate_observation;
CREATE TEMP TABLE r101_keep_fx_rate_fact AS SELECT * FROM fx_rate_fact;
