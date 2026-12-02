#![cfg(unix)]
use crate::operation_audit_fixture as fixture;
#[tokio::test]
#[ignore = "exact native contract child; independent CONFIG process"]
async fn identity_financial_and_reveal_records_follow_actual_commands_and_current_authorization_child()
 {
    Box::pin(fixture::run(fixture::Scenario::SelectedIdentityFinancial)).await;
}

#[test]
fn identity_financial_and_reveal_records_follow_actual_commands_and_current_authorization() {
    crate::native_http::run_child(
        "management_audit_identity_contract::identity_financial_and_reveal_records_follow_actual_commands_and_current_authorization_child",
    );
}
