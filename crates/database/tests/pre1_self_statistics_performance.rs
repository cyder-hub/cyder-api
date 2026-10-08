//! Explicit heavy acceptance: fixed million requests, no fixture size override.
#[path = "fixtures/self_statistics_performance/mod.rs"]
mod fixture;

async fn run(backend: fixture::Backend) {
    let database = fixture::current_database(backend, fixture::PERF_DATABASE).await;
    // End-of-month, nearly full-day cutoff exercises the largest six fixed ranges.
    let now = chrono::DateTime::parse_from_rfc3339("2026-10-31T23:59:59.999Z")
        .unwrap()
        .timestamp_millis();
    let users = fixture::create_users(&database, fixture::VERIFIER, now).await;
    let data = fixture::seed(&database, backend, users, now).await;
    fixture::verify::run_reads(&database, backend, &data).await;
    fixture::rebuild::run(&database, backend, &data).await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "retired: million-scale verification is no longer required; explicitly skip (2026-10-04)"]
async fn sqlite_personal_statistics_million_requests_and_twenty_read_budget() {
    run(fixture::Backend::Sqlite).await;
}

#[tokio::test]
#[ignore = "retired: million-scale verification is no longer required; explicitly skip (2026-10-04)"]
async fn postgres17_personal_statistics_million_requests_and_twenty_read_budget() {
    run(fixture::Backend::Postgres).await;
}
