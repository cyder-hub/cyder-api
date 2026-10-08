//! Explicit 100,000-request operations capacity acceptance, with native writers.
//! Million-scale verification was retired by the user's 2026-10-04 instruction.
#[path = "fixtures/operations_statistics_performance/mod.rs"]
mod fixture;
async fn run(backend: fixture::Backend, scale: fixture::Scale) {
    let database = fixture::current_database(backend, fixture::PERF_DATABASE).await;
    let data = fixture::seed(&database, backend, scale).await;
    fixture::resource_summary(&database, backend, &data, "source_seeded");
    let runtime = fixture::rebuild::run(&database, backend, &data).await;
    fixture::resource_summary(&database, backend, &data, "full_rebuild_complete");
    fixture::verify::run(&database, &runtime, backend, &data).await;
    runtime.close_and_drain().await;
}
#[tokio::test]
#[ignore = "explicit fixed 100,000 operations source requests"]
async fn sqlite_operations_hundred_thousand() {
    run(fixture::Backend::Sqlite, fixture::Scale::HundredThousand).await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 operations capacity database"]
async fn postgres17_operations_hundred_thousand() {
    run(fixture::Backend::Postgres, fixture::Scale::HundredThousand).await;
}
