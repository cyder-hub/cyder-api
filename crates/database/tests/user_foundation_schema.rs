//! Independently compile the current Diesel declarations and query the schema
//! created by the registered migration chain. The source-only declarations
//! remain in the database crate for historical fixture tests.

use std::time::Duration;

use cyder_database::{TestDatabase, startup::StartupDatabaseConnection};
use cyder_domain::id::IdGenerator;
use diesel::{Connection, PgConnection, QueryDsl, RunQueryDsl, SqliteConnection};

#[path = "../src/schema/postgres.rs"]
mod postgres;
#[path = "../src/schema/sqlite.rs"]
mod sqlite;

#[test]
fn sqlite_current_diesel_schema_queries_registered_user_tables() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("current-user-schema.sqlite");
    let url = path.to_str().unwrap();
    StartupDatabaseConnection::establish_with_id_generator(
        url,
        Duration::from_secs(5),
        &IdGenerator::new(0),
    )
    .unwrap();
    let mut db = SqliteConnection::establish(url).unwrap();
    assert!(
        sqlite::users::table
            .select((
                sqlite::users::id,
                sqlite::users::role,
                sqlite::users::credential_epoch,
                sqlite::users::credential_revision,
            ))
            .load::<(i64, String, String, i64)>(&mut db)
            .unwrap()
            .is_empty()
    );
    assert!(
        sqlite::user_auth_session::table
            .select(sqlite::user_auth_session::id)
            .load::<i64>(&mut db)
            .unwrap()
            .is_empty()
    );
    assert!(
        sqlite::user_totp::table
            .select(sqlite::user_totp::user_id)
            .load::<i64>(&mut db)
            .unwrap()
            .is_empty()
    );
    assert!(
        sqlite::user_totp_recovery_code::table
            .select(sqlite::user_totp_recovery_code::code_id)
            .load::<String>(&mut db)
            .unwrap()
            .is_empty()
    );
    assert!(
        sqlite::api_key::table
            .select((sqlite::api_key::id, sqlite::api_key::user_id))
            .load::<(i64, i64)>(&mut db)
            .unwrap()
            .is_empty()
    );
    assert!(
        sqlite::credit_account::table
            .select((
                sqlite::credit_account::user_id,
                sqlite::credit_account::currency_code
            ))
            .load::<(i64, String)>(&mut db)
            .unwrap()
            .is_empty()
    );
    assert!(
        sqlite::request_record::table
            .select((
                sqlite::request_record::user_id,
                sqlite::request_record::requested_model_name,
            ))
            .load::<(i64, Option<String>)>(&mut db)
            .unwrap()
            .is_empty()
    );
    assert!(
        sqlite::credit_replenishment_cycle::table
            .select((
                sqlite::credit_replenishment_cycle::execution_reason,
                sqlite::credit_replenishment_cycle::executed_at,
            ))
            .load::<(String, i64)>(&mut db)
            .unwrap()
            .is_empty()
    );
}

#[test]
#[ignore = "requires the dedicated PostgreSQL17 User login test database"]
fn postgres_current_diesel_schema_queries_registered_user_tables() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_user_login_test", "postgres");
    StartupDatabaseConnection::establish_with_id_generator(
        &url,
        Duration::from_secs(5),
        &IdGenerator::new(0),
    )
    .unwrap();
    let mut db = PgConnection::establish(&url).unwrap();
    assert!(
        postgres::users::table
            .select((
                postgres::users::id,
                postgres::users::role,
                postgres::users::credential_epoch,
                postgres::users::credential_revision,
            ))
            .load::<(i64, String, String, i64)>(&mut db)
            .unwrap()
            .is_empty()
    );
    assert!(
        postgres::user_auth_session::table
            .select(postgres::user_auth_session::id)
            .load::<i64>(&mut db)
            .unwrap()
            .is_empty()
    );
    assert!(
        postgres::user_totp::table
            .select(postgres::user_totp::user_id)
            .load::<i64>(&mut db)
            .unwrap()
            .is_empty()
    );
    assert!(
        postgres::user_totp_recovery_code::table
            .select(postgres::user_totp_recovery_code::code_id)
            .load::<String>(&mut db)
            .unwrap()
            .is_empty()
    );
    assert!(
        postgres::api_key::table
            .select((postgres::api_key::id, postgres::api_key::user_id))
            .load::<(i64, i64)>(&mut db)
            .unwrap()
            .is_empty()
    );
    assert!(
        postgres::credit_account::table
            .select((
                postgres::credit_account::user_id,
                postgres::credit_account::currency_code,
            ))
            .load::<(i64, String)>(&mut db)
            .unwrap()
            .is_empty()
    );
    assert!(
        postgres::request_record::table
            .select((
                postgres::request_record::user_id,
                postgres::request_record::requested_model_name,
            ))
            .load::<(i64, Option<String>)>(&mut db)
            .unwrap()
            .is_empty()
    );
    assert!(
        postgres::credit_replenishment_cycle::table
            .select((
                postgres::credit_replenishment_cycle::execution_reason,
                postgres::credit_replenishment_cycle::executed_at,
            ))
            .load::<(String, i64)>(&mut db)
            .unwrap()
            .is_empty()
    );
}
