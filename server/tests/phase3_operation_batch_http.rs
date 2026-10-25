#![cfg(unix)]
#[path = "pre1_operation_audit/mod.rs"]
mod fixture;
#[tokio::test]
async fn selected_batch_and_import_record_one_actual_result_without_child_rows_or_business_coupling()
 {
    Box::pin(fixture::run(fixture::Scenario::SelectedBatch)).await;
}
