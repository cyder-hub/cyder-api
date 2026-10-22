//! A frozen 17-step source for the User login migration. The 16-step source
//! and the User foundation SQL are installed explicitly, so adding migration
//! 18 to the production chain cannot silently advance this fixture.

#[path = "../user_foundation_baseline/mod.rs"]
#[allow(dead_code)]
pub mod foundation;
#[path = "../user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod user_transition;

use std::collections::BTreeMap;

use cyder_database::{TestDatabase, runtime::DatabaseBackendKind};
use cyder_domain::credit::AccountCurrency;
use serde_json::Value;

use foundation::accounting::snapshot::rows;

pub const SOURCE_TAIL: &str = "20260926120000";
pub const POSTGRES_DATABASE: &str = "cyder_user_login_test";

#[derive(Clone, Copy, Debug)]
pub enum TotpCase {
    Disabled,
    Enabled,
    Undecryptable,
}

#[derive(Clone, Copy, Debug)]
pub struct Case {
    pub with_users: bool,
    pub initialized: bool,
    pub totp: TotpCase,
    pub admin_name_collision: bool,
}

impl Case {
    pub const fn retained() -> Self {
        Self {
            with_users: true,
            initialized: true,
            totp: TotpCase::Enabled,
            admin_name_collision: false,
        }
    }
}

pub async fn install(database: &TestDatabase, case: Case) -> Option<Value> {
    install_inner(database, case, false).await
}
/// Opt-in valid Provider construction for tests that really upgrade to Current.
pub async fn install_current_upgrade_source(database: &TestDatabase, case: Case) -> Option<Value> {
    install_inner(database, case, true).await
}
async fn install_inner(database: &TestDatabase, case: Case, valid_provider: bool) -> Option<Value> {
    let before = if case.with_users {
        if valid_provider {
            foundation::seed_current_upgrade_source(database).await;
        } else {
            foundation::seed(database).await;
        }
        Some(foundation::snapshot(database))
    } else {
        None
    };
    assert_eq!(foundation::markers(database).len(), 16);
    assert!(user_transition::apply(database, false).unwrap());
    assert_eq!(foundation::markers(database).len(), 17);
    assert_eq!(foundation::markers(database).last().unwrap(), SOURCE_TAIL);
    assert!(!user_transition::apply(database, false).unwrap());
    if let Some(expected) = &before {
        assert_eq!(foundation::snapshot_migrated(database), *expected);
        add_negative_wallet(database).await;
    }
    if case.admin_name_collision {
        create_source17_user(database, true).await;
    }
    if case.initialized {
        database.execute_batch("INSERT INTO manager_credential(singleton_id,password_verifier,credential_epoch,created_at,updated_at) SELECT 1,'fixture-placeholder-verifier','00000000-0000-0000-0000-000000000001',1,1 WHERE NOT EXISTS(SELECT 1 FROM manager_credential)").await.unwrap();
        let mut sql = include_str!("manager_auth.sql").to_owned();
        if database.backend() == DatabaseBackendKind::Postgres {
            sql = sql.replace("X'", "'\\x");
        }
        database.execute_batch(sql).await.unwrap();
        if matches!(case.totp, TotpCase::Disabled) {
            database.execute_batch("UPDATE manager_credential SET totp_secret_ciphertext=NULL,totp_secret_nonce=NULL,totp_secret_format_version=NULL,totp_secret_key_fingerprint=NULL,totp_last_accepted_step=NULL,totp_enabled_at=NULL; DELETE FROM manager_totp_recovery_code;").await.unwrap();
        } else if matches!(case.totp, TotpCase::Undecryptable) {
            let sql = match database.backend() {
                DatabaseBackendKind::Sqlite => {
                    "UPDATE manager_credential SET totp_secret_ciphertext=X'004eaa093b2b8c10c91ea2dfd19746e6e02d1b794bf80d8734de63eb9491790630c54e1a47351504c07f2035a1529af4'"
                }
                DatabaseBackendKind::Postgres => {
                    "UPDATE manager_credential SET totp_secret_ciphertext=decode('004eaa093b2b8c10c91ea2dfd19746e6e02d1b794bf80d8734de63eb9491790630c54e1a47351504c07f2035a1529af4','hex')"
                }
            };
            database.execute_batch(sql).await.unwrap();
        }
    } else {
        database
            .execute_batch("DELETE FROM manager_credential")
            .await
            .unwrap();
    }
    before
}

async fn add_negative_wallet(database: &TestDatabase) {
    let user_id = create_source17_user(database, false).await;
    // This is an explicit frozen17 producer, never a call to the Current wallet.
    let transaction_id = database.runtime().id_generator().generate_id();
    database.execute_batch(format!("INSERT INTO credit_adjustment_receipt(operation_id,credit_account_id,operation,requested_amount_picos,applied_delta_picos,resulting_available_amount_picos,balance_revision,reason,created_at) SELECT '018f4f52-b6a1-7b5d-b5a1-010203040721',id,'DEDUCT',2000000,-2000000,-2000000,1,'frozen negative balance',1700000000001 FROM credit_account WHERE user_id={user_id}; INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,manager_operation_id,created_at) SELECT {transaction_id},id,'MANUAL_DEDUCT',-2000000,'018f4f52-b6a1-7b5d-b5a1-010203040721',1700000000001 FROM credit_account WHERE user_id={user_id}; UPDATE credit_balance_projection SET available_amount_picos=-2000000,revision=1,updated_at=1700000000001 WHERE credit_account_id=(SELECT id FROM credit_account WHERE user_id={user_id});")).await.unwrap();
    assert!(
        user_wallets(database)
            .iter()
            .any(|row| row == "debt_fixture:CNY:-2000000")
    );
}

/// Frozen source17 fixture setup must not call a current-schema constructor.
async fn create_source17_user(database: &TestDatabase, admin_collision: bool) -> i64 {
    let markers = foundation::markers(database);
    assert_eq!(markers.len(), 17);
    assert_eq!(markers.last().unwrap(), SOURCE_TAIL);
    let runtime = database.runtime();
    let user_id = runtime.id_generator().generate_id();
    let account_id = runtime.id_generator().generate_id();
    let (username, nickname, currency) = if admin_collision {
        ("admin", "Reserved name collision", "USD")
    } else {
        ("debt_fixture", "Debt fixture", "CNY")
    };
    database.execute_batch(format!(
        "INSERT INTO users(id,username,nickname,is_enabled,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at) VALUES({user_id},'{username}','{nickname}',TRUE,NULL,NULL,0,1700000000000,1700000000000); INSERT INTO credit_account(id,user_id,currency_code,status,revision,created_at,updated_at) VALUES({account_id},{user_id},'{currency}','OPEN',0,1700000000000,1700000000000); INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES({account_id},0,0,0,0,1700000000000);"
    )).await.unwrap();
    user_id
}

pub fn user_wallets(database: &TestDatabase) -> Vec<String> {
    rows(
        database,
        "SELECT u.username || ':' || a.currency_code || ':' || CAST(b.available_amount_picos AS TEXT) AS value FROM users u JOIN credit_account a ON a.user_id=u.id JOIN credit_balance_projection b ON b.credit_account_id=a.id ORDER BY u.username",
    )
}

pub fn auth_snapshot(database: &TestDatabase) -> BTreeMap<String, Vec<String>> {
    let hex = |column: &str| match database.backend() {
        DatabaseBackendKind::Sqlite => format!("lower(hex({column}))"),
        DatabaseBackendKind::Postgres => format!("encode({column},'hex')"),
    };
    [
        ("credential", format!("SELECT password_verifier || ':' || credential_epoch || ':' || CASE WHEN totp_secret_ciphertext IS NULL THEN '~' ELSE {} END || ':' || COALESCE(CAST(totp_last_accepted_step AS TEXT),'~') || ':' || CAST(created_at AS TEXT) || ':' || CAST(updated_at AS TEXT) AS value FROM manager_credential", hex("totp_secret_ciphertext"))),
        ("sessions", "SELECT CAST(id AS TEXT) || ':' || current_refresh_jti || ':' || CAST(refresh_generation AS TEXT) || ':' || credential_epoch || ':' || COALESCE(revoked_reason,'active') AS value FROM manager_auth_instance ORDER BY id".into()),
        ("recovery", "SELECT code_id || ':' || code_verifier AS value FROM manager_totp_recovery_code ORDER BY code_id".into()),
    ]
    .into_iter()
    .map(|(name, sql)| (name.to_owned(), rows(database, &sql)))
    .collect()
}

/// Every original column is captured, including bytea/BLOB evidence and
/// authentication material. A later migration may compare the original
/// column projection without requiring its new schema to equal this schema.
pub fn source_graph(database: &TestDatabase) -> BTreeMap<String, (Vec<String>, Vec<String>)> {
    let tables_sql = match database.backend() {
        DatabaseBackendKind::Sqlite => {
            "SELECT name AS value FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name<>'__diesel_schema_migrations' ORDER BY name"
        }
        DatabaseBackendKind::Postgres => {
            "SELECT table_name AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_type='BASE TABLE' AND table_name<>'__diesel_schema_migrations' ORDER BY table_name"
        }
    };
    rows(database, tables_sql)
        .into_iter()
        .map(|table| {
            assert!(table.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'));
            let columns_sql = match database.backend() {
                DatabaseBackendKind::Sqlite => format!("SELECT name AS value FROM pragma_table_info('{table}') ORDER BY cid"),
                DatabaseBackendKind::Postgres => format!("SELECT column_name AS value FROM information_schema.columns WHERE table_schema=current_schema() AND table_name='{table}' ORDER BY ordinal_position"),
            };
            let columns = rows(database, &columns_sql);
            assert!(!columns.is_empty(), "{table}");
            let encoded = columns.iter().map(|column| {
                assert!(column.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'));
                let quoted = match database.backend() {
                    DatabaseBackendKind::Sqlite => format!("quote(\"{column}\")"),
                    DatabaseBackendKind::Postgres => format!("quote_nullable(\"{column}\"::text)"),
                };
                format!("length({quoted}) || ':' || {quoted}")
            }).collect::<Vec<_>>();
            let mut values = rows(database, &format!("SELECT {} AS value FROM \"{table}\"", encoded.join(" || ")));
            values.sort();
            (table, (columns, values))
        })
        .collect()
}
