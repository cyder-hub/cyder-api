//! Finite current-schema fixture shared by fact query and service tests.

#[path = "../../../../crates/database/tests/fixtures/user_foundation_baseline/mod.rs"]
#[allow(dead_code)]
pub(super) mod baseline;
#[path = "../../../../crates/database/tests/fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod transition;

use super::*;
use cyder_database::{TestDatabase, startup::StartupDatabaseConnection};
use cyder_domain::credit::AccountCurrency;

pub(in crate::service) async fn current_test_database(name: &str) -> TestDatabase {
    let database = TestDatabase::new_sqlite_default(name).await;
    let sources = baseline::seed(&database).await;
    transition::v19::seed(&database, &sources).await;
    database.execute_batch("UPDATE manager_credential SET password_verifier='$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00'").await.unwrap();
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
    database
}
