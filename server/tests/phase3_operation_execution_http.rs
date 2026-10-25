#![cfg(unix)]

#[path = "pre1_operation_audit/mod.rs"]
mod fixture;

#[tokio::test]
async fn formal_checks_and_cancellation_keep_real_facts_without_operation_stages() {
    Box::pin(fixture::run(fixture::Scenario::Execution)).await;
}
