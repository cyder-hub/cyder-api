BEGIN;
UPDATE manager_credential SET
  password_verifier='$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00',
  credential_epoch='00000000-0000-4000-8000-000000000102',
  totp_secret_ciphertext=X'334eaa093b2b8c10c91ea2dfd19746e6e02d1b794bf80d8734de63eb9491790630c54e1a47351504c07f2035a1529af4',
  totp_secret_nonce=X'0aad03660244a5a84d9e195bea445df9973e515c5a2e739f',
  totp_secret_format_version=1,
  totp_secret_key_fingerprint='630dcd2966c4336691125448bbb25b4ff412a49c732db2c8abc1b8581bd710dd',
  totp_last_accepted_step=123456,
  totp_enabled_at=1600000000,
  created_at=1500000000,
  updated_at=1700000000;
INSERT INTO manager_auth_instance(id,current_refresh_jti,refresh_generation,session_version,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at,revoked_at,revoked_reason) VALUES
  (40101,'frozen-active-session',2,1,'retired-manager-key','00000000-0000-4000-8000-000000000102',1700000000,1700000100,1900000000,1950000000,NULL,NULL),
  (40102,'frozen-revoked-session',1,1,'retired-manager-key','00000000-0000-4000-8000-000000000102',1700000000,1700000100,1900000000,1950000000,1750000000,'operator-revoked');
INSERT INTO manager_totp_recovery_code(code_id,code_verifier,created_at) VALUES
  ('AB10','$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00',1600000000),
  ('CD20','$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00',1600000000);
DELETE FROM manager_totp_recovery_code WHERE code_id='CD20';
COMMIT;
