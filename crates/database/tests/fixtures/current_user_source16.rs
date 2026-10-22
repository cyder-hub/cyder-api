//! Minimal valid Source16 for current User governance tests. This deliberately
//! creates no pricing/request history. Those frozen financial graphs remain in
//! home_usage_accounting and their own historical migration tests.
use cyder_database::{TestDatabase, runtime::DatabaseBackendKind};

pub async fn seed(db: &TestDatabase) {
    let versions = super::markers(db);
    assert_eq!(versions.len(), 16);
    let config = r#"{"use_proxy":false}"#;
    cyder_domain::channel::ChannelConfig::from_json(
        cyder_domain::channel::ChannelType::Openai,
        1,
        config,
    )
    .unwrap();
    let sql = r#"
BEGIN;
INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
VALUES(1,2,'user-fixture','User fixture Provider',0,1,1);
INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
VALUES(2,1,1,'User fixture Provider',TRUE,'QUEUE',1,'OPENAI',1,'{"use_proxy":false}');
INSERT INTO provider_credential(id,provider_id,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form)
VALUES(3,1,'upstream','0003',X'010203',X'040506',1,'fixture-key','fixture-hmac',TRUE,1,1,'API_KEY');
INSERT INTO manager_credential(singleton_id,password_verifier,credential_epoch,created_at,updated_at)
VALUES(1,'$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00','00000000-0000-4000-8000-000000000102',1,1);
INSERT INTO api_key(id,current_version_id,current_name,revision,deleted_at,created_at,updated_at)
VALUES(50,51,'alice',0,NULL,1,1),(60,61,'zhaoyi',1,20,1,20),(90,91,'chen',0,NULL,1,1);
INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,rate_limit_rpm,max_concurrent_requests,quota_daily_requests,created_at)
VALUES(51,50,1,'alice',TRUE,'DENY',NULL,NULL,NULL,1),(61,60,1,'zhaoyi',FALSE,'DENY',2,1,10,1),(91,90,1,'chen',TRUE,'ALLOW',120,3,100,1);
INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at,revoked_at)
VALUES(52,50,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','cyde','a052',1,NULL),(62,60,NULL,'cyde','a062',1,20),(92,90,'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb','cyde','b092',1,NULL);
INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at,closed_at)
VALUES(70,50,'USD','OPEN',0,1,1,NULL),(80,60,'CNY','CLOSED',1,1,20,20),(91,90,'USD','OPEN',0,1,1,NULL);
INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at)
VALUES(70,1,1000000,0,0,1),(80,0,0,0,0,20),(91,1,3000000,0,0,1);
INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,created_at)
VALUES(71,70,'OPENING_GRANT',1000000,1),(93,91,'OPENING_GRANT',3000000,1);
COMMIT;
"#;
    let sql = match db.backend() {
        DatabaseBackendKind::Sqlite => sql.to_owned(),
        DatabaseBackendKind::Postgres => sql.replace("X'", "'\\x"),
    };
    db.execute_batch(sql).await.unwrap();
}
