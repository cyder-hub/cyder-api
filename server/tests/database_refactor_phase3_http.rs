#![cfg(unix)]

#[path = "pre1_operation_audit/mod.rs"]
mod fixture;

#[tokio::test]
async fn phase3_native_formal_http_preserves_source_sides_receipts_and_current_permissions() {
    Box::pin(fixture::run(fixture::Scenario::Execution)).await;
}
