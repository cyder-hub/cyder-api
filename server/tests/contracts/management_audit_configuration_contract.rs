#![cfg(unix)]
use crate::operation_audit_fixture as fixture;

#[tokio::test]
#[ignore = "exact native contract child; independent CONFIG process"]
async fn current_configuration_records_use_authorized_actor_actual_results_and_best_effort_storage_child()
 {
    Box::pin(fixture::run(fixture::Scenario::SelectedConfiguration)).await;
}

#[test]
fn current_configuration_records_use_authorized_actor_actual_results_and_best_effort_storage() {
    crate::native_http::run_child(
        "management_audit_configuration_contract::current_configuration_records_use_authorized_actor_actual_results_and_best_effort_storage_child",
    );
}
