#![cfg(unix)]

#[path = "pre1_operation_audit/mod.rs"]
mod fixture;

#[tokio::test]
async fn saved_artifact_and_explicit_secret_release_ignore_operation_log_failure() {
    Box::pin(fixture::run(fixture::Scenario::Sensitive)).await;
}
