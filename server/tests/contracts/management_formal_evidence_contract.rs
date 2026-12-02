#![cfg(unix)]

use crate::operation_audit_fixture as fixture;

#[tokio::test]
#[ignore = "exact native contract child; independent CONFIG process"]
async fn native_formal_http_preserves_source_sides_receipts_and_current_permissions_child() {
    Box::pin(fixture::run(fixture::Scenario::Execution)).await;
}

#[test]
fn native_formal_http_preserves_source_sides_receipts_and_current_permissions() {
    crate::native_http::run_child(
        "management_formal_evidence_contract::native_formal_http_preserves_source_sides_receipts_and_current_permissions_child",
    );
}
