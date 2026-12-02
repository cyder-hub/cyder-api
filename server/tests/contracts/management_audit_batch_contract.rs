#![cfg(unix)]
use crate::operation_audit_fixture as fixture;
#[tokio::test]
#[ignore = "exact native contract child; independent CONFIG process"]
async fn selected_batch_and_import_record_one_actual_result_without_child_rows_or_business_coupling_child()
 {
    Box::pin(fixture::run(fixture::Scenario::SelectedBatch)).await;
}

#[test]
fn selected_batch_and_import_record_one_actual_result_without_child_rows_or_business_coupling() {
    crate::native_http::run_child(
        "management_audit_batch_contract::selected_batch_and_import_record_one_actual_result_without_child_rows_or_business_coupling_child",
    );
}
