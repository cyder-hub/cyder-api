//! Current-schema focused read fixture. User/adjustment/plan writers are real;
//! request billing rows below are explicit immutable posted-fact fixtures,
//! never a replacement for terminal-writer or proxy integration verification.

use cyder_database::{
    TestDatabase,
    api_key::ApiKeyIssuance,
    runtime::DatabaseBackendKind,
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
        CreateAuthenticatedUserInput { username: name.into(), nickname: name.into(), currency, opening_balance: ManagerAmountMicros::try_new(opening).unwrap(), password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(), credential_epoch: uuid::Uuid::new_v4().to_string(), now_ms: now, now_sec: now/1000 }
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
    let mut sql = catalog().to_owned();
    sql.push_str("BEGIN;");
    for (record, amount) in [(1001, 1), (1002, 0)] {
        let received = at - 86_400_000;
        sql.push_str(&format!("INSERT INTO request_record(record_id,request_id,user_id,username_snapshot,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
          VALUES({record},'00000000-0000-0000-0000-{record:012}',{user},'credit_owner',{key},{version},{credential},'CONVERSATION','OPENAI','retained-credit-model','PHYSICAL','BASE','SUCCESS','DOWNSTREAM_DELIVERY','body_started',{received},{at},86400000,20,X'01',X'{record:08x}');
          INSERT INTO request_record_detail(request_record_id,downstream_route_id,upstream_outcome,actual_response_mode) VALUES({record},'openai.chat','SUCCEEDED','NON_STREAMING');
          INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality)
          VALUES({record},0,'PRIMARY','CONVERSATION',1,2,20,21,'retained-credit-model','SECRET_UPSTREAM',30,31,'OPENAI_CHAT','FINAL');
          INSERT INTO cost_fact(request_record_id,schema_version,status,pricing_at,input_fingerprint,canonical_sha256,created_at) VALUES({record},6,'RATED',{received},X'01',X'02',{at});
          INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos,rate_card_id,rate_card_version_id,price_profile)
          VALUES({record},0,'RATED','WALLET_ONLY','CONVERSATION','USD',{amount},{amount},100,101,'STANDARD');
          INSERT INTO credit_settlement(request_record_id,schema_version,api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,created_at)
          VALUES({record},3,{key},{account},'SETTLED','USD',{amount},FALSE,{at});
          INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,account_currency_code,converted_amount_picos)
          VALUES({record},0,'USD',{amount},'USD',{amount});", user=owner.user_id,key=key.id,version=key.current_version_id,credential=key.credential_id,account=owner.account_id));
        if amount != 0 {
            sql.push_str(&format!("INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,request_record_id,created_at) VALUES(9001,{},'COST_DEBIT',-1,{record},{at}); UPDATE credit_balance_projection SET available_amount_picos=available_amount_picos-1,consumed_amount_picos=consumed_amount_picos+1,revision=revision+1,updated_at={at} WHERE credit_account_id={};", owner.account_id,owner.account_id));
        }
    }
    sql.push_str("COMMIT;");
    if database.backend() == DatabaseBackendKind::Postgres {
        sql = sql.replace("zeroblob(32)", "decode(repeat('00',32),'hex')");
        for hex in ["01", "02", "000003e9", "000003ea"] {
            sql = sql.replace(&format!("X'{hex}'"), &format!("decode('{hex}','hex')"));
        }
    }
    database.execute_batch(sql).await.unwrap();
    UserKeyRepository::revoke(&runtime, key.id, 0, at + 1)
        .await
        .unwrap();
}

fn catalog() -> &'static str {
    // Identical graph shape to the current user_console_reads posted-fact fixture.
    include_str!("self_credit_catalog.sql")
}
