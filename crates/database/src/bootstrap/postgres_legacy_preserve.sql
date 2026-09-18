CREATE TEMP TABLE r101_keep_rate_card ON COMMIT DROP AS SELECT * FROM rate_card;
CREATE TEMP TABLE r101_keep_rate_card_version ON COMMIT DROP AS SELECT * FROM rate_card_version;

CREATE TEMP TABLE r101_keep_api_key ON COMMIT DROP AS SELECT * FROM api_key;
CREATE TEMP TABLE r101_keep_api_key_version ON COMMIT DROP AS SELECT * FROM api_key_version;
CREATE TEMP TABLE r101_keep_api_key_credential ON COMMIT DROP AS SELECT * FROM api_key_credential;
CREATE TEMP TABLE r101_keep_api_key_quota_rollup ON COMMIT DROP AS SELECT * FROM api_key_quota_rollup;

CREATE TEMP TABLE r101_keep_credit_account ON COMMIT DROP AS SELECT * FROM credit_account;
CREATE TEMP TABLE r101_keep_credit_balance_projection ON COMMIT DROP AS SELECT * FROM credit_balance_projection;
CREATE TEMP TABLE r101_keep_credit_adjustment_receipt ON COMMIT DROP AS SELECT * FROM credit_adjustment_receipt;
CREATE TEMP TABLE r101_keep_credit_replenishment_plan ON COMMIT DROP AS SELECT * FROM credit_replenishment_plan;
CREATE TEMP TABLE r101_keep_credit_replenishment_plan_version ON COMMIT DROP AS SELECT * FROM credit_replenishment_plan_version;
CREATE TEMP TABLE r101_keep_credit_replenishment_cycle ON COMMIT DROP AS SELECT * FROM credit_replenishment_cycle;
CREATE TEMP TABLE r101_keep_credit_transaction ON COMMIT DROP AS
SELECT * FROM credit_transaction WHERE kind <> 'COST_DEBIT';

CREATE TEMP TABLE r101_keep_manager_credential ON COMMIT DROP AS SELECT * FROM manager_credential;
CREATE TEMP TABLE r101_keep_manager_auth_instance ON COMMIT DROP AS SELECT * FROM manager_auth_instance;
CREATE TEMP TABLE r101_keep_manager_totp_recovery_code ON COMMIT DROP AS SELECT * FROM manager_totp_recovery_code;

CREATE TEMP TABLE r101_keep_fx_rate_source_state ON COMMIT DROP AS SELECT * FROM fx_rate_source_state;
CREATE TEMP TABLE r101_keep_fx_rate_observation ON COMMIT DROP AS SELECT * FROM fx_rate_observation;
CREATE TEMP TABLE r101_keep_fx_rate_fact ON COMMIT DROP AS SELECT * FROM fx_rate_fact;
