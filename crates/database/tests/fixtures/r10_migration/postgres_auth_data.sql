BEGIN;

INSERT INTO api_key (id,current_version_id,current_name,description,revision,deleted_at,created_at,updated_at) VALUES
  (10101,20101,'r102-verifier-only','active verifier-only source key',0,NULL,1000,1000),
  (10202,20202,'r102-revealable','active recoverable source key',0,NULL,1000,1000),
  (10303,20303,'r102-disabled','disabled source key',0,NULL,1000,1000),
  (10404,20404,'r102-expired','expired source key',0,NULL,1000,1000),
  (10505,20505,'r102-revoked','source key with revoked credential',0,NULL,1000,1000),
  (10606,20606,'r102-deleted','deleted source key',0,1700000000100,1000,1700000000100);

INSERT INTO api_key_version (id,api_key_id,version_no,name,is_enabled,expires_at,default_action,rate_limit_rpm,max_concurrent_requests,quota_daily_requests,quota_daily_tokens,quota_monthly_tokens,created_at) VALUES
  (20101,10101,1,'r102-verifier-only',TRUE,1900000000000,'DENY',17,3,41,1001,2002,1000),
  (20202,10202,1,'r102-revealable',TRUE,NULL,'DENY',19,4,43,1003,2004,1000),
  (20303,10303,1,'r102-disabled',FALSE,NULL,'ALLOW',NULL,NULL,NULL,NULL,NULL,1000),
  (20404,10404,1,'r102-expired',TRUE,1700000000000,'ALLOW',NULL,NULL,NULL,NULL,NULL,1000),
  (20505,10505,1,'r102-revoked',TRUE,NULL,'ALLOW',NULL,NULL,NULL,NULL,NULL,1000),
  (20606,10606,1,'r102-deleted',TRUE,NULL,'ALLOW',NULL,NULL,NULL,NULL,NULL,1000);

INSERT INTO api_key_credential (id,api_key_id,api_key_hash,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,created_at,revoked_at) VALUES
  (30101,10101,'2d165ef2a9a54d55ce2a0a61226107876b9c5bbed9258c55c7e2b5da98a62f29','r102v','-key',NULL,NULL,NULL,NULL,1000,NULL),
  (30202,10202,'d0949ad1c782c187637162b2e047e42e1637da631192075004e1e08eeab72c21','r102r','-key',decode('42ce94a822e31d87027ba3252ce1743dbc7d4e1b7e5efaa13a3bf5567c3d715a0c2733','hex'),decode('db764be28ec4b444fbe8fca2daa547bf6d450ca6e8c85db7','hex'),1,'630dcd2966c4336691125448bbb25b4ff412a49c732db2c8abc1b8581bd710dd',1000,NULL),
  (30303,10303,'0d761be850867c498b69cf527b909b30ccb584762c8306a24354a79844fcb041','r102d','-key',NULL,NULL,NULL,NULL,1000,NULL),
  (30404,10404,'7efa777167acd922dfe22d843867be2fd3ee1225ddfd01e5f82101f4e130bf10','r102e','-key',NULL,NULL,NULL,NULL,1000,NULL),
  (30505,10505,NULL,'r102x','-key',NULL,NULL,NULL,NULL,1000,1700000000200),
  (30606,10606,'bec0162b7dee51468c1e74540cabe22575edf7ddae4afec3096a8304513e16b1','r102z','-key',NULL,NULL,NULL,NULL,1000,NULL);

INSERT INTO manager_credential (singleton_id,password_verifier,credential_epoch,totp_secret_ciphertext,totp_secret_nonce,totp_secret_format_version,totp_secret_key_fingerprint,totp_last_accepted_step,totp_enabled_at,created_at,updated_at) VALUES
  (1,'$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00','00000000-0000-4000-8000-000000000102',decode('334eaa093b2b8c10c91ea2dfd19746e6e02d1b794bf80d8734de63eb9491790630c54e1a47351504c07f2035a1529af4','hex'),decode('0aad03660244a5a84d9e195bea445df9973e515c5a2e739f','hex'),1,'630dcd2966c4336691125448bbb25b4ff412a49c732db2c8abc1b8581bd710dd',123456,1600000000000,1500000000000,1700000000000);

INSERT INTO manager_auth_instance (id,current_refresh_jti,refresh_generation,session_version,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at,revoked_at,revoked_reason) VALUES
  (40101,'r102-active-session',2,1,'r102-signing-key','00000000-0000-4000-8000-000000000102',1700000000000,1700000001000,1900000000000,1950000000000,NULL,NULL),
  (40102,'r102-revoked-session',1,1,'r102-signing-key','00000000-0000-4000-8000-000000000102',1700000000000,1700000001000,1900000000000,1950000000000,1750000000000,'operator-revoked'),
  (40103,'r102-expired-session',1,1,'r102-signing-key','00000000-0000-4000-8000-000000000102',1600000000000,1600000001000,1700000000000,1750000000000,NULL,NULL);

INSERT INTO manager_totp_recovery_code (code_id,code_verifier,created_at) VALUES
  ('AB10','$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00',1600000000000);

INSERT INTO provider (id,current_version_id,provider_key,current_name,revision,deleted_at,created_at,updated_at,balance_query_config_json) VALUES
  (50101,60101,'r102-unrelated-provider','R10.2 unrelated business sentinel',0,NULL,1000,1000,NULL);
INSERT INTO provider_version (id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES
  (60101,50101,1,'R10.2 unrelated business sentinel',TRUE,'QUEUE',1000,'OPENAI_COMPATIBLE',1,'{"base_url":"https://r102-unrelated.invalid/v1","use_proxy":false}');

COMMIT;
