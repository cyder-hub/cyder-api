#![cfg(unix)]

#[path = "pre1_operation_audit/mod.rs"]
mod fixture;

#[tokio::test]
async fn current_result_query_permissions_pagination_and_financial_references() {
    Box::pin(fixture::run(fixture::Scenario::Read)).await;
}
