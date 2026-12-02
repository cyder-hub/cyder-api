//! Finite native facts created through the atomic request store.
use cyder_database::TestDatabase;
pub(in crate::service) async fn current_test_database(name: &str) -> TestDatabase {
    let database = TestDatabase::new_sqlite_default(name).await;
    crate::current_statistics_fixture::seed(&database).await;
    database
}
