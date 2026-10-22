#[path = "fixtures/sensitive_content/mod.rs"]
mod fixture;

use cyder_database::TestDatabase;

#[tokio::test]
async fn sqlite_sensitive_content_cas_envelope_and_startup_rotation_are_atomic() {
    let database = TestDatabase::new_sqlite_source16_default("sensitive-repository.sqlite").await;
    fixture::repository::assert_repository(&database).await;
    database.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_sensitive_content_summary_is_immutable_validated_and_transactional() {
    let database = TestDatabase::new_sqlite_source16_default("sensitive-summary.sqlite").await;
    fixture::repository::assert_summary(&database).await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_sensitive_content_v20_summary_failure_rolls_back_and_presence_is_idempotent() {
    let database = TestDatabase::new_sqlite_source16_default("sensitive-v20-summary.sqlite").await;
    fixture::terminal::assert_terminal(&database, true).await;
    database.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_sensitive_content_v20_absence_conflicts_with_a_later_summary() {
    let database =
        TestDatabase::new_sqlite_source16_default("sensitive-v20-no-summary.sqlite").await;
    fixture::terminal::assert_terminal(&database, false).await;
    database.runtime().close_and_drain().await;
}
