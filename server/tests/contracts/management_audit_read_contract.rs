#![cfg(unix)]

use crate::operation_audit_fixture as fixture;

#[tokio::test]
#[ignore = "exact native contract child; independent CONFIG process"]
async fn current_result_query_permissions_pagination_and_financial_references_child() {
    Box::pin(fixture::run(fixture::Scenario::Read)).await;
}

#[test]
fn current_result_query_permissions_pagination_and_financial_references() {
    crate::native_http::run_child(
        "management_audit_read_contract::current_result_query_permissions_pagination_and_financial_references_child",
    );
}
