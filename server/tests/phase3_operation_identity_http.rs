#![cfg(unix)]
#[path = "pre1_operation_audit/mod.rs"]
mod fixture;
#[tokio::test]
async fn identity_financial_and_reveal_records_follow_actual_commands_and_current_authorization() {
    Box::pin(fixture::run(fixture::Scenario::SelectedIdentityFinancial)).await;
}
