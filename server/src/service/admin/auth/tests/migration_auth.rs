use std::time::Duration;

use cyder_database::{DatabaseIoConfig, TestDatabase, startup::StartupDatabaseConnection};
use cyder_domain::enums::ProxyErrorCode;

use super::*;

#[path = "../../../../../../crates/database/tests/fixtures/user_login_baseline/mod.rs"]
mod user_login_baseline;

#[tokio::test]
async fn seventeen_step_login_source_keeps_manager_password_and_totp_usable() {
    let database =
        TestDatabase::new_sqlite_source16_default("manager-17-step-login-source.sqlite").await;
    user_login_baseline::install(&database, user_login_baseline::Case::retained()).await;
    let manager = ManagerAuthService::new(database.runtime(), test_secret_encryption()).await;
    let source = test_source(78);
    let challenge = match manager
        .login_password(source, "r103 synthetic manager password")
        .await
        .expect("the frozen password verifier must authenticate")
    {
        LoginPasswordResult::TotpRequired(challenge) => challenge,
        LoginPasswordResult::Authenticated(_) => panic!("frozen TOTP must remain enabled"),
    };
    let tokens = manager
        .login_totp(
            source,
            challenge.challenge,
            &code_for(
                "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
                chrono::Utc::now().timestamp(),
            ),
        )
        .await
        .expect("the frozen encrypted TOTP secret must decrypt and verify");
    assert!(decode_access_token(&tokens.access_token).is_ok());
    database.runtime().close_and_drain().await;
}

const SQLITE_R101_BASELINE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../crates/database/migrations/sqlite_r102/2026-09-16-090000_r101_channel_baseline/up.sql"
));
const SQLITE_R103_POLICY: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../crates/database/migrations/sqlite_r102/2026-09-18-090000_r103_channel_policy/up.sql"
));
const SQLITE_R102_IMAGE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../crates/database/migrations/sqlite_r102/2026-09-19-090000_r102_image_capability/up.sql"
));
const SQLITE_RATE_CARD_ROOT: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../crates/database/migrations/sqlite_r102/2026-09-20-090000_rate_card_root_binding/up.sql"
));
const SQLITE_R106_R108_CHANNELS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../crates/database/migrations/sqlite_r102/2026-09-20-100000_r106_r108_channels/up.sql"
));
const SQLITE_AUTH_DATA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../crates/database/tests/fixtures/r10_migration/sqlite_auth_data.sql"
));
const AUTH_CASES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../crates/database/tests/fixtures/r10_migration/auth_cases.json"
));
const PRE_R106_R108_MARKER: &str = "CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP);INSERT INTO __diesel_schema_migrations(version) VALUES('20260916090000'),('20260918090000'),('20260919090000'),('20260920090000');";
const PRE_R104_R107_MARKER: &str = "CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP);INSERT INTO __diesel_schema_migrations(version) VALUES('20260916090000'),('20260918090000'),('20260919090000'),('20260920090000'),('20260920100000');";

/// R10.4/R10.7 increment: the sixth migration must keep every migrated Manager
/// credential, TOTP enrollment, session and API-key governance row usable
/// through the real application authentication chain.
#[tokio::test]
async fn r104_r107_migrated_manager_and_api_keys_complete_application_authentication() {
    let temp_dir = tempfile::tempdir().expect("migration auth temp directory should create");
    let db_url = temp_dir
        .path()
        .join("r104-r107-application-auth.sqlite")
        .to_string_lossy()
        .into_owned();
    TestDatabase::install_unmigrated_sqlite_fixture(
        &db_url,
        &[
            SQLITE_R101_BASELINE,
            SQLITE_R103_POLICY,
            SQLITE_R102_IMAGE,
            SQLITE_RATE_CARD_ROOT,
            SQLITE_R106_R108_CHANNELS,
            PRE_R104_R107_MARKER,
            SQLITE_AUTH_DATA,
        ],
    );

    drop(
        StartupDatabaseConnection::establish_source_for_test(&db_url, Duration::from_secs(5))
            .expect("R10.4-R10.7 migration should preserve the authentication fixture"),
    );
    let database =
        TestDatabase::from_existing_sqlite(temp_dir, db_url, 5, DatabaseIoConfig::default()).await;
    let cases: serde_json::Value =
        serde_json::from_str(AUTH_CASES).expect("authentication cases should parse");
    assert_eq!(
        cases["encryption_key_hex"].as_str(),
        Some(TEST_SECRET_ENCRYPTION_KEY)
    );

    // The retired Manager auth service uses seconds; the frozen channel
    // artifact stores millisecond-shaped Manager timestamps. Make this
    // synthetic authentication fixture internally consistent before mutation.
    database.execute_batch("UPDATE manager_credential SET created_at=created_at/1000,updated_at=updated_at/1000,totp_enabled_at=totp_enabled_at/1000").await.unwrap();
    let manager = ManagerAuthService::new(database.runtime(), test_secret_encryption()).await;
    let source = test_source(78);
    let challenge = match manager
        .login_password(
            source,
            cases["manager"]["password"]
                .as_str()
                .expect("fixture Manager password should exist"),
        )
        .await
        .expect("migrated Manager password should authenticate")
    {
        LoginPasswordResult::TotpRequired(challenge) => challenge,
        LoginPasswordResult::Authenticated(_) => {
            panic!("frozen Manager fixture should retain required TOTP")
        }
    };
    let tokens = manager
        .login_totp(
            source,
            challenge.challenge,
            &code_for(
                cases["manager"]["totp_secret"]
                    .as_str()
                    .expect("fixture Manager TOTP secret should exist"),
                chrono::Utc::now().timestamp(),
            ),
        )
        .await
        .expect("migrated Manager TOTP should authenticate");

    // The migrated session registry must back the newly issued access token,
    // including its original session version and credential epoch.
    let access =
        decode_access_token(&tokens.access_token).expect("migrated access token should decode");
    assert_eq!(
        manager.validate_session(
            access.login_instance_id,
            access.manager_id,
            &access.manager_subject,
            access.historical_session_version.unwrap(),
            &access.access_jti,
        ),
        Ok(())
    );
    assert_eq!(
        manager.session_count(),
        Ok(1),
        "only the freshly issued session is live; the migrated sessions carry the retired signing key id"
    );

    // This early channel source predates wallets. Complete its real Source16
    // wallet ownership before the registered User/phase1 upgrade, preserving
    // each original Key/credential identity and lifecycle.
    database.execute_batch("INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at,closed_at) SELECT id+100000,id,'USD',CASE WHEN deleted_at IS NULL THEN 'OPEN' ELSE 'CLOSED' END,0,created_at,updated_at,deleted_at FROM api_key; INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) SELECT id,0,0,0,0,updated_at FROM credit_account;").await.unwrap();
    let app_state = crate::service::app_state::create_test_app_state_with_secret_encryption_key(
        database.clone(),
        TEST_SECRET_ENCRYPTION_KEY,
    )
    .await;
    let refusal_code = |result: Result<_, crate::proxy::ProxyError>| match result {
        Ok(_) => panic!("an inactive migrated key must not authenticate"),
        Err(error) => error.code(),
    };
    let mut transferred = 0;
    let mut refused = 0;
    for api_key_case in cases["api_keys"]
        .as_array()
        .expect("fixture API-key cases should be an array")
    {
        let secret = api_key_case["secret"]
            .as_str()
            .expect("fixture API-key secret should exist");
        let result = crate::proxy::check_system_api_key(
            &app_state,
            secret,
            crate::proxy::ApiKeyPosition::AuthorizationHeader,
        )
        .await;
        match api_key_case["expected"]
            .as_str()
            .expect("fixture API-key expectation should exist")
        {
            "TRANSFER" => {
                let authenticated =
                    result.expect("migrated active API key should authenticate through the proxy");
                assert_eq!(
                    authenticated.api_key.id,
                    api_key_case["id"]
                        .as_i64()
                        .expect("fixture API-key id should exist")
                );
                transferred += 1;
            }
            "SKIP_DISABLED" => {
                assert_eq!(
                    refusal_code(result),
                    ProxyErrorCode::ApiKeyDisabledError,
                    "a disabled migrated key must stay refused"
                );
                refused += 1;
            }
            "SKIP_EXPIRED" => {
                assert_eq!(
                    refusal_code(result),
                    ProxyErrorCode::ApiKeyExpiredError,
                    "an expired migrated key must stay refused"
                );
                refused += 1;
            }
            // Revoked credentials and deleted keys stay invalid rather than
            // being resurrected by the channel increment.
            "SKIP_REVOKED_CREDENTIAL" | "SKIP_DELETED" => {
                assert_eq!(
                    refusal_code(result),
                    ProxyErrorCode::AuthenticationError,
                    "an inactive migrated key must stay refused"
                );
                refused += 1;
            }
            other => panic!("unexpected fixture API-key expectation {other}"),
        }
    }
    assert_eq!((transferred, refused), (2, 4));
}

#[tokio::test]
async fn r106_r108_migrated_manager_and_api_keys_complete_application_authentication() {
    let temp_dir = tempfile::tempdir().expect("migration auth temp directory should create");
    let db_url = temp_dir
        .path()
        .join("r106-r108-application-auth.sqlite")
        .to_string_lossy()
        .into_owned();
    TestDatabase::install_unmigrated_sqlite_fixture(
        &db_url,
        &[
            SQLITE_R101_BASELINE,
            SQLITE_R103_POLICY,
            SQLITE_R102_IMAGE,
            SQLITE_RATE_CARD_ROOT,
            PRE_R106_R108_MARKER,
            SQLITE_AUTH_DATA,
        ],
    );

    drop(
        StartupDatabaseConnection::establish_source_for_test(&db_url, Duration::from_secs(5))
            .expect("R10.6-R10.8 migration should preserve the authentication fixture"),
    );
    let database =
        TestDatabase::from_existing_sqlite(temp_dir, db_url, 5, DatabaseIoConfig::default()).await;
    let cases: serde_json::Value =
        serde_json::from_str(AUTH_CASES).expect("authentication cases should parse");
    assert_eq!(
        cases["encryption_key_hex"].as_str(),
        Some(TEST_SECRET_ENCRYPTION_KEY)
    );

    // The retired Manager auth service uses seconds; the frozen channel
    // artifact stores millisecond-shaped Manager timestamps. Make this
    // synthetic authentication fixture internally consistent before mutation.
    database.execute_batch("UPDATE manager_credential SET created_at=created_at/1000,updated_at=updated_at/1000,totp_enabled_at=totp_enabled_at/1000").await.unwrap();
    let manager = ManagerAuthService::new(database.runtime(), test_secret_encryption()).await;
    let source = test_source(77);
    let challenge = match manager
        .login_password(
            source,
            cases["manager"]["password"]
                .as_str()
                .expect("fixture Manager password should exist"),
        )
        .await
        .expect("migrated Manager password should authenticate")
    {
        LoginPasswordResult::TotpRequired(challenge) => challenge,
        LoginPasswordResult::Authenticated(_) => {
            panic!("frozen Manager fixture should retain required TOTP")
        }
    };
    manager
        .login_totp(
            source,
            challenge.challenge,
            &code_for(
                cases["manager"]["totp_secret"]
                    .as_str()
                    .expect("fixture Manager TOTP secret should exist"),
                chrono::Utc::now().timestamp(),
            ),
        )
        .await
        .expect("migrated Manager TOTP should authenticate");

    // This early channel source predates wallets. Complete its real Source16
    // wallet ownership before the registered User/phase1 upgrade, preserving
    // each original Key/credential identity and lifecycle.
    database.execute_batch("INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at,closed_at) SELECT id+100000,id,'USD',CASE WHEN deleted_at IS NULL THEN 'OPEN' ELSE 'CLOSED' END,0,created_at,updated_at,deleted_at FROM api_key; INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) SELECT id,0,0,0,0,updated_at FROM credit_account;").await.unwrap();
    let app_state = crate::service::app_state::create_test_app_state_with_secret_encryption_key(
        database.clone(),
        TEST_SECRET_ENCRYPTION_KEY,
    )
    .await;
    for api_key_case in cases["api_keys"]
        .as_array()
        .expect("fixture API-key cases should be an array")
        .iter()
        .filter(|case| case["expected"] == "TRANSFER")
    {
        let expected_id = api_key_case["id"]
            .as_i64()
            .expect("fixture API-key id should exist");
        let authenticated = crate::proxy::check_system_api_key(
            &app_state,
            api_key_case["secret"]
                .as_str()
                .expect("fixture API-key secret should exist"),
            crate::proxy::ApiKeyPosition::AuthorizationHeader,
        )
        .await
        .expect("migrated active API key should authenticate through the proxy catalog");
        assert_eq!(authenticated.api_key.id, expected_id);
    }
}
