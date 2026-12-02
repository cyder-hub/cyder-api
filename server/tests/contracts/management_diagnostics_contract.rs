#![cfg(unix)]

use crate::operation_audit_fixture as fixture;

#[tokio::test]
#[ignore = "exact native contract child; independent CONFIG process"]
async fn formal_checks_and_cancellation_keep_real_facts_without_operation_stages_child() {
    Box::pin(fixture::run(fixture::Scenario::Execution)).await;
}

#[test]
fn formal_checks_and_cancellation_keep_real_facts_without_operation_stages() {
    crate::native_http::run_child(
        "management_diagnostics_contract::formal_checks_and_cancellation_keep_real_facts_without_operation_stages_child",
    );
}
