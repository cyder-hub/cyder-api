//! Explicit historical identity rows for pinned upgrade/read fixtures only.
use cyder_database::TestDatabase;
use sha2::{Digest, Sha256};
const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";
pub struct SourceUser {
    pub user_id: i64,
    pub account_id: i64,
}
pub struct SourceKey {
    pub id: i64,
    pub credential_id: i64,
}
pub async fn user(db: &TestDatabase, name: &str, now: i64) -> SourceUser {
    let runtime = db.runtime();
    let generator = runtime.id_generator();
    let id = generator.generate_id();
    let account = generator.generate_id();
    db.execute_batch(format!("BEGIN;
INSERT INTO users(id,username,nickname,is_enabled,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision,credential_created_at,credential_updated_at) VALUES({id},'{name}','{name}',TRUE,NULL,NULL,0,{now},{now},'user','{VERIFIER}','{epoch}',1,{seconds},{seconds});
INSERT INTO credit_account(id,user_id,currency_code,status,revision,created_at,updated_at) VALUES({account},{id},'USD','OPEN',0,{now},{now});
INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES({account},0,0,0,0,{now});COMMIT;",epoch=uuid::Uuid::new_v4(),seconds=now/1000)).await.unwrap();
    SourceUser {
        user_id: id,
        account_id: account,
    }
}
pub async fn key(db: &TestDatabase, owner: i64, now: i64) -> SourceKey {
    let id = db.runtime().id_generator().generate_id();
    let hash = format!("{:x}", Sha256::digest(b"cyder-pre1-synthetic-key"));
    db.execute_batch(format!("BEGIN;
INSERT INTO api_key(id,user_id,current_version_id,current_name,description,revision,deleted_at,created_at,updated_at) VALUES({id},{owner},{id},'fixture key',NULL,0,NULL,{now},{now});
INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,expires_at,default_action,rate_limit_rpm,max_concurrent_requests,quota_daily_requests,quota_daily_tokens,quota_monthly_tokens,created_at) VALUES({id},{id},1,'fixture key',TRUE,NULL,'DENY',NULL,NULL,NULL,NULL,NULL,{now});
INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at,revoked_at) VALUES({id},{id},'{hash}','cyder-pr','-key',{now},NULL);COMMIT;")).await.unwrap();
    SourceKey {
        id,
        credential_id: id,
    }
}
