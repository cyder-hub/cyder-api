//! Current-schema focused read fixture. User/adjustment/plan writers are real;
//! request billing rows below are explicit immutable posted-fact fixtures,
//! never a replacement for terminal-writer or proxy integration verification.

use cyder_database::{
    TestDatabase,
    api_key::ApiKeyIssuance,
    startup::StartupDatabaseConnection,
    user::{CreateUserKeyInput, UserKeyRepository},
    user_auth::{CreateAuthenticatedUserInput, CreatedAuthenticatedUser},
};
use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};

pub fn start(database: &TestDatabase) {
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            std::time::Duration::from_secs(5),
            database.runtime().id_generator(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    database.refresh_statistics_schema_boundary();
}

pub async fn users(
    database: &TestDatabase,
    now: i64,
) -> (CreatedAuthenticatedUser, CreatedAuthenticatedUser) {
    let create = |name: &str, currency, opening| {
        CreateAuthenticatedUserInput { username: name.into(), nickname: name.into(), currency, opening_balance: ManagerAmountMicros::try_new(opening).unwrap(), password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(), credential_epoch: uuid::Uuid::new_v4().to_string(), now_ms: now }
    };
    let a = cyder_database::user_auth::UserAuthRepository::create_user(
        &database.runtime(),
        create("credit_owner", AccountCurrency::Usd, 100),
    )
    .await
    .unwrap();
    let b = cyder_database::user_auth::UserAuthRepository::create_user(
        &database.runtime(),
        create("credit_other", AccountCurrency::Cny, 0),
    )
    .await
    .unwrap();
    (a, b)
}

pub async fn debits(
    database: &TestDatabase,
    owner: &CreatedAuthenticatedUser,
    _other: &CreatedAuthenticatedUser,
    at: i64,
) {
    let runtime = database.runtime();
    let key_id = runtime.id_generator().generate_id();
    let key = UserKeyRepository::issue(
        &runtime,
        CreateUserKeyInput {
            user_id: owner.user_id,
            name: "historical-credit-key".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: at - 86_400_000,
        },
        &ApiKeyIssuance::new(key_id, &format!("cyder-credit-test-{key_id}"), None),
    )
    .await
    .unwrap();
    // Explicit summary/ledger reader fixtures; request_evidence_v24_terminal verifies complete V24 documents and terminal atomicity.
    let mut sql = String::from("BEGIN;");
    for (record, amount) in [(1001, 1), (1002, 0)] {
        let received = at - 86_400_000;
        let flags = if amount > 0 { 6 } else { 2 };
        sql.push_str(&format!("INSERT INTO request_record(record_id,request_id,user_id,api_key_id,api_key_credential_id,operation,downstream_protocol,status,visibility,upstream_outcome,actual_response_mode,received_at,persisted_at,total_duration_ms,request_source,upstream_request_sent_after_ms) VALUES({record},'00000000-0000-0000-0000-{record:012}',{user},{key},{credential},'CONVERSATION','OPENAI','SUCCESS','body_started','SUCCEEDED','NON_STREAMING',{received},{at},86400000,'STANDARD',0); INSERT INTO request_record_data(request_record_id,record_format_version,wallet_currency_code,primary_wallet_amount_picos,primary_pricing_status,primary_cost_status,primary_wallet_settlement_status,accounting_flags,pricing_flags,detail_json,billing_json,request_transform_status,response_transform_status,diagnostic_json) VALUES({record},24,'USD',{amount},'UNRATED','UNRATED','SETTLED',{flags},0,'{{}}','{{}}','UNKNOWN','UNKNOWN',NULL);",user=owner.user_id,key=key.id,credential=key.credential_id));
        if amount != 0 {
            sql.push_str(&format!("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,request_record_id,created_at) VALUES(9001,{user},'COST_DEBIT',-1,{record},{at}); UPDATE credit_account SET available_amount_picos=available_amount_picos-1,consumed_amount_picos=consumed_amount_picos+1,revision=revision+1,updated_at={at} WHERE user_id={user};",user=owner.user_id));
        }
    }
    sql.push_str("COMMIT;");
    database.execute_batch(sql).await.unwrap();
    UserKeyRepository::revoke(&runtime, key.id, 0, at + 1)
        .await
        .unwrap();
}
