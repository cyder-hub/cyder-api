#![cfg(unix)]
#[path = "pre1_operation_audit/mod.rs"]
mod fixture;

#[tokio::test]
async fn current_configuration_records_use_authorized_actor_actual_results_and_best_effort_storage()
{
    Box::pin(fixture::run(fixture::Scenario::SelectedConfiguration)).await;
}
