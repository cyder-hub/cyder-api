use std::time::Duration;

use cyder_database::{DatabaseIoConfig, TestDatabase, startup::StartupDatabaseConnection};

use super::*;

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
const SQLITE_AUTH_DATA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../crates/database/tests/fixtures/r10_migration/sqlite_auth_data.sql"
));
const AUTH_CASES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../crates/database/tests/fixtures/r10_migration/auth_cases.json"
));
const PRE_R106_R108_MARKER: &str = "CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP);INSERT INTO __diesel_schema_migrations(version) VALUES('20260916090000'),('20260918090000'),('20260919090000'),('20260920090000');";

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
        StartupDatabaseConnection::establish(&db_url, Duration::from_secs(5))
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
