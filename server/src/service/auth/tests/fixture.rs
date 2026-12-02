//! Native identity seed for the current service contract; no installation transitions.
use super::*;
use cyder_database::user::{UserWalletAdjustmentInput, UserWalletRepository};
use cyder_database::user_auth::{CreateAuthenticatedUserInput, UserAuthRepository};
use cyder_domain::credit::{CreditAdjustmentOperation, ManagerAmountMicros};

#[derive(Clone, Copy)]
pub enum TotpSeed {
    Disabled,
    Enabled,
    Unavailable,
}
pub struct Seed {
    pub with_users: bool,
    pub initialized: bool,
    pub totp: TotpSeed,
}
impl Default for Seed {
    fn default() -> Self {
        Self {
            with_users: true,
            initialized: true,
            totp: TotpSeed::Enabled,
        }
    }
}
pub async fn install(db: &TestDatabase, seed: Seed) {
    const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$bmF0aXZlLXRlc3Qtc2FsdA$ETyl98CcwkAYt4F1haz4yUN5NUBFwgb56FGx4dpdKmQ";
    if seed.with_users {
        let user = UserAuthRepository::create_user(
            db,
            CreateAuthenticatedUserInput {
                username: "debt_fixture".into(),
                nickname: "Debt fixture".into(),
                currency: AccountCurrency::Cny,
                opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
                password_verifier: VERIFIER.into(),
                credential_epoch: Uuid::new_v4().to_string(),
                now_ms: NOW * 1000,
            },
        )
        .await
        .unwrap();
        UserWalletRepository::adjust(
            db,
            UserWalletAdjustmentInput {
                user_id: user.user_id,
                operation_id: Uuid::new_v4(),
                operation: CreditAdjustmentOperation::Deduct,
                amount: ManagerAmountMicros::try_new(2).unwrap(),
                reason: "Native negative wallet seed".into(),
                created_at: NOW * 1000,
            },
        )
        .await
        .unwrap();
    }
    if !seed.initialized {
        return;
    }
    let user_id = db.runtime().id_generator().generate_id();
    db.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({user_id},'admin','Admin',TRUE,0,{0},{0},'admin','{VERIFIER}','{1}',1); INSERT INTO user_admission_policy(user_id,revision,created_at,updated_at) VALUES({user_id},1,{0},{0}); INSERT INTO credit_account(user_id,currency_code,available_amount_picos,consumed_amount_picos,revision,updated_at) VALUES({user_id},'USD',0,0,0,{0})",NOW*1000,Uuid::new_v4())).await.unwrap();
    if matches!(seed.totp, TotpSeed::Disabled) {
        return;
    }
    let secret = test_encryption()
        .encrypt_current(
            crate::service::secret_encryption::SecretDomain::UserTotp(user_id),
            &crate::service::secret_encryption::SensitiveSecret::new(
                "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP".into(),
            ),
        )
        .unwrap();
    let mut bytes = secret.ciphertext().to_vec();
    if matches!(seed.totp, TotpSeed::Unavailable) {
        bytes[0] ^= 1;
    }
    let blob = |bytes: &[u8]| {
        let hex = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        if db.backend() == cyder_database::runtime::DatabaseBackendKind::Postgres {
            format!("decode('{hex}','hex')")
        } else {
            format!("X'{hex}'")
        }
    };
    db.execute_batch(format!("INSERT INTO user_totp(user_id,secret_ciphertext,secret_nonce,secret_key_fingerprint,last_accepted_step,enabled_at) VALUES({user_id},{},{},'{}',0,{})",blob(&bytes),blob(secret.nonce()),secret.key_fingerprint().as_str(),NOW*1000)).await.unwrap();
}
