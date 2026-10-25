#![cfg(unix)]

#[path = "pre1_operation_audit/mod.rs"]
mod fixture;

#[tokio::test]
async fn production_actor_binding_permissions_secondary_verification_and_stale_sessions() {
    Box::pin(fixture::run(fixture::Scenario::Management)).await;
}
