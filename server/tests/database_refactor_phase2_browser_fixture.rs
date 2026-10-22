//! Private browser sources; no product command or operator database access.
#![cfg(unix)]

use argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{PasswordHasher, SaltString},
};
use cyder_database::{
    TestDatabase,
    test_support::source28,
    user_auth::{NewUserSession, UserSessionRepository},
};
use diesel::{
    Connection, RunQueryDsl, SqliteConnection, connection::SimpleConnection, sql_types::Text,
};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

#[allow(dead_code)]
#[path = "../src/service/auth/tokens.rs"]
mod tokens;

fn verifier(password: &str) -> String {
    Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(65_536, 3, 4, Some(32)).unwrap(),
    )
    .hash_password(
        password.as_bytes(),
        &SaltString::encode_b64(b"selfconsole-salt").unwrap(),
    )
    .unwrap()
    .to_string()
}

#[tokio::test]
#[ignore = "explicit disposable browser output, including authentic Source28 sessions for cutover"]
async fn write_phase2_browser_source() {
    let output = PathBuf::from(std::env::var("CYDER_PHASE2_BROWSER_SOURCE_PATH").unwrap());
    assert!(output.is_absolute() && output.starts_with(std::env::temp_dir()) && !output.exists());
    assert!(output.ancestors().any(|p| {
        p.file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("cyder-pre1-joint-console-"))
    }));
    let cutover = std::env::var("CYDER_PHASE2_BROWSER_CUTOVER").as_deref() == Ok("1");
    let now_ms = chrono::Utc::now().timestamp_millis();
    let database = if cutover {
        TestDatabase::new_sqlite_phase1_for_test("browser-cutover28.sqlite", now_ms).await
    } else {
        TestDatabase::new_sqlite_default("browser-current29.sqlite").await
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    if cutover {
        use cyder_database::fx_rate::FxRateRepository;
        let state = FxRateRepository::load_source_state(&database)
            .await
            .unwrap();
        FxRateRepository::configure_automatic_source(&database, state.revision, false, now_ms)
            .await
            .unwrap();
        let password = "Synthetic browser cutover password 123";
        let hash = verifier(password);
        let mut c = SqliteConnection::establish(database.database_url()).unwrap();
        c.batch_execute(&format!(
            "INSERT INTO users(id,username,nickname,role,is_enabled,revision,password_verifier,credential_epoch,credential_revision,created_at,updated_at) SELECT 34001,'admin','admin','admin',TRUE,0,'{hash}','00000000-0000-4000-8000-000000034001',1,{now_ms},{now_ms} WHERE NOT EXISTS(SELECT 1 FROM users WHERE role='admin');
             UPDATE users SET password_verifier='{hash}',credential_epoch='00000000-0000-4000-8000-000000034001',credential_revision=1,is_enabled=TRUE WHERE role='admin';
             INSERT INTO users(id,username,nickname,role,is_enabled,revision,password_verifier,credential_epoch,credential_revision,created_at,updated_at) VALUES(34002,'cutover_manager','cutover_manager','manager',TRUE,0,'{hash}','00000000-0000-4000-8000-000000034002',1,{now_ms},{now_ms}),(34003,'cutover_user','cutover_user','user',TRUE,0,'{hash}','00000000-0000-4000-8000-000000034003',1,{now_ms},{now_ms});
             INSERT INTO user_admission_policy(user_id,revision,created_at,updated_at) SELECT id,0,{now_ms},{now_ms} FROM users WHERE NOT EXISTS(SELECT 1 FROM user_admission_policy p WHERE p.user_id=users.id);
             INSERT INTO credit_account(id,user_id,currency_code,status,revision,created_at,updated_at) SELECT id+100000,id,'USD','OPEN',0,{now_ms},{now_ms} FROM users WHERE NOT EXISTS(SELECT 1 FROM credit_account a WHERE a.user_id=users.id);
             INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) SELECT id,1,250000000,0,0,{now_ms} FROM credit_account WHERE NOT EXISTS(SELECT 1 FROM credit_balance_projection b WHERE b.credit_account_id=credit_account.id);"
        )).unwrap();
        drop(c);
        let jwt_root = std::env::var("CYDER_PHASE2_BROWSER_JWT_ROOT").unwrap();
        assert!(jwt_root.len() >= 32);
        let codec = tokens::UserJwtCodec::new(jwt_root.as_bytes());
        let mut sessions = Vec::new();
        for (name, role) in [
            ("admin", "admin"),
            ("cutover_manager", "manager"),
            ("cutover_user", "user"),
        ] {
            let row = source28::rows(
                &database,
                &format!(
                    "SELECT json_array(id,credential_epoch) AS value FROM users WHERE username='{name}'"
                ),
            );
            let row: Value = serde_json::from_str(&row[0]).unwrap();
            let id = row[0].as_i64().unwrap();
            let epoch = row[1].as_str().unwrap();
            let session = UserSessionRepository::create(
                &database.runtime(),
                id,
                epoch.into(),
                now_ms,
                NewUserSession {
                    refresh_jti: uuid::Uuid::new_v4().to_string(),
                    signing_key_id: codec.key_id().into(),
                    idle_expires_at: now_ms + 86400000,
                    absolute_expires_at: now_ms + 172800000,
                },
            )
            .await
            .unwrap()
            .unwrap();
            assert!(
                UserSessionRepository::validate_context(
                    &database.runtime(),
                    id,
                    session.id,
                    epoch,
                    codec.key_id(),
                    now_ms
                )
                .await
                .unwrap()
                .is_some()
            );
            sessions.push(json!({"username":name,"role":role,"password":password,"user_id":id,"mediator":codec.issue_mediator(id,session.id,epoch,now_ms/1000,now_ms/1000+172800).unwrap(),"access":codec.issue_access(id,session.id,epoch,now_ms/1000).unwrap()}));
        }
        source28::assert_boundary(&database);
        let metadata = output.with_extension("cutover.json");
        fs::write(&metadata, serde_json::to_vec(&sessions).unwrap()).unwrap();
        fs::set_permissions(metadata, fs::Permissions::from_mode(0o600)).unwrap();
    } else {
        use cyder_database::fx_rate::v2::FxRateRepositoryV2 as Fx;
        let state = Fx::control(&database).await.unwrap();
        Fx::toggle(&database, state.pair(), false, now_ms)
            .await
            .unwrap();
        assert!(Fx::effective_at(&database, now_ms).await.unwrap().is_none());
    }
    assert!(database.runtime().close_and_drain().await.completed);
    let mut c = SqliteConnection::establish(database.database_url()).unwrap();
    diesel::sql_query("VACUUM INTO $1")
        .bind::<Text, _>(output.to_str().unwrap())
        .execute(&mut c)
        .unwrap();
    fs::set_permissions(output, fs::Permissions::from_mode(0o600)).unwrap();
}
