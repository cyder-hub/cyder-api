#![cfg(unix)]

use crate::operation_audit_fixture as fixture;

#[tokio::test]
#[ignore = "exact native contract child; independent CONFIG process"]
async fn saved_artifact_and_explicit_secret_release_ignore_operation_log_failure_child() {
    Box::pin(fixture::run(fixture::Scenario::Sensitive)).await;
}

#[test]
fn saved_artifact_and_explicit_secret_release_ignore_operation_log_failure() {
    crate::native_http::run_child(
        "management_saved_artifact_contract::saved_artifact_and_explicit_secret_release_ignore_operation_log_failure_child",
    );
}
