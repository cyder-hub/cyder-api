//! Builds a disposable step-17 SQLite source for the real browser cutover smoke.
//! It is intentionally ignored by ordinary test runs and writes only to the
//! explicit path supplied by that smoke's private temporary directory.

use std::{env, fs, path::PathBuf};

use argon2::{Algorithm, Argon2, Params, PasswordHasher, Version, password_hash::SaltString};
use cyder_database::TestDatabase;

#[path = "../../crates/database/tests/fixtures/user_login_baseline/mod.rs"]
mod fixture;

#[tokio::test]
#[ignore = "run only through the isolated real-browser User login smoke"]
async fn write_step17_browser_source() {
    let output = PathBuf::from(
        env::var("CYDER_USER_LOGIN_BROWSER_SOURCE_PATH")
            .expect("the browser smoke must provide its private SQLite output path"),
    );
    assert!(output.is_absolute() && output.starts_with(env::temp_dir()));
    assert!(output.ancestors().any(|p| {
        p.file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("cyder-user-login-routing-"))
    }));
    assert!(
        !output.exists(),
        "fixture must not overwrite an existing database"
    );
    let database =
        TestDatabase::new_sqlite_source16_default("user-login-browser-source.sqlite").await;
    let legacy_totp = env::var_os("CYDER_USER_LOGIN_BROWSER_TOTP").is_some();
    fixture::install_current_upgrade_source(
        &database,
        fixture::Case {
            with_users: true,
            initialized: true,
            totp: if legacy_totp {
                fixture::TotpCase::Enabled
            } else {
                fixture::TotpCase::Disabled
            },
            admin_name_collision: false,
        },
    )
    .await;
    // The frozen migration graph deliberately contains malformed provider
    // ciphertext to verify byte-for-byte retention. A real process rejects
    // it before serving, so this browser fixture retires the unrelated
    // credential through its permitted lifecycle transition.
    database
        .execute_batch("UPDATE provider_credential SET deleted_at=1700000000002,is_enabled=0,secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL,secret_hmac=NULL,updated_at=1700000000002 WHERE deleted_at IS NULL;")
        .await
        .unwrap();
    let fx = cyder_database::fx_rate::FxRateRepository::load_source_state(&database)
        .await
        .unwrap();
    cyder_database::fx_rate::FxRateRepository::configure_automatic_source(
        &database,
        fx.revision,
        false,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    let salt = SaltString::encode_b64(b"cyder-browser-v1").unwrap();
    let params = Params::new(65_536, 3, 4, Some(32)).unwrap();
    let verifier = Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(b"browser migration admin password", &salt)
        .unwrap()
        .to_string();
    database
        .execute_batch(format!(
            "UPDATE manager_credential SET password_verifier='{verifier}' WHERE singleton_id=1"
        ))
        .await
        .unwrap();
    if legacy_totp {
        let recovery = Argon2::new(
            Algorithm::Argon2id,
            Version::V0x13,
            Params::new(65_536, 3, 4, Some(32)).unwrap(),
        )
        .hash_password(b"ABCD23456789ABCDEFGH", &salt)
        .unwrap()
        .to_string();
        database
            .execute_batch(format!(
                "UPDATE manager_totp_recovery_code SET code_id='ABCD',code_verifier='{recovery}' WHERE code_id='AB10'"
            ))
            .await
            .unwrap();
    }
    database
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .await
        .unwrap();
    database.runtime().close_and_drain().await;
    fs::copy(database.database_url(), &output)
        .expect("fixture source should copy to private output");
    for suffix in ["-wal", "-shm"] {
        let source = format!("{}{suffix}", database.database_url());
        if std::path::Path::new(&source).exists() {
            fs::copy(&source, format!("{}{suffix}", output.display()))
                .expect("SQLite sidecar should copy with the source");
        }
    }
    assert!(fs::metadata(output).unwrap().len() > 0);
}
