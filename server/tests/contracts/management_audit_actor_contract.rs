#![cfg(unix)]

use crate::operation_audit_fixture as fixture;

#[tokio::test]
#[ignore = "exact native contract child; independent CONFIG process"]
async fn production_actor_binding_permissions_secondary_verification_and_stale_sessions_child() {
    Box::pin(fixture::run(fixture::Scenario::Management)).await;
}

#[test]
fn production_actor_binding_permissions_secondary_verification_and_stale_sessions() {
    crate::native_http::run_child(
        "management_audit_actor_contract::production_actor_binding_permissions_secondary_verification_and_stale_sessions_child",
    );
}
