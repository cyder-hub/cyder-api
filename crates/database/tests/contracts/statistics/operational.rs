use super::*;
use cyder_database::{
    query::RequestStat, runtime::DatabaseMeasurement, statistics::StatisticsRepository as Reads,
};
use cyder_domain::enums::{ActualResponseMode, RequestRecordStatus};

async fn empty_current_base_reads_and_invalid_ranges(db: TestDatabase) {
    let before = crate::support::snapshot(&db);
    let runtime = db.runtime();
    let measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(measurement.clone()));
    let overview = Reads::management_facts_overview(&db).await.unwrap();
    assert_eq!(
        (
            overview.provider_count,
            overview.enabled_provider_count,
            overview.model_count,
            overview.enabled_model_count,
            overview.provider_credential_count,
            overview.enabled_provider_credential_count,
            overview.user_count,
            overview.enabled_user_count
        ),
        (0, 0, 0, 0, 0, 0, 0, 0)
    );
    let zero = RequestStat {
        request_count: 0,
        success_count: 0,
        error_count: 0,
        cancelled_count: 0,
    };
    assert_eq!(
        Reads::management_facts_requests(&db, 0, 1).await.unwrap(),
        zero
    );
    assert!(
        Reads::management_facts_providers(&db, 0, 1)
            .await
            .unwrap()
            .is_empty()
    );
    let dashboard = Reads::management_facts_dashboard(&db, 0, 1).await.unwrap();
    assert_eq!(dashboard.overview, overview);
    assert_eq!(dashboard.today, zero);
    assert!(dashboard.provider_runtime.is_empty());
    assert_eq!(
        Reads::management_facts_requests(&db, 1, 1).await.unwrap(),
        zero
    );
    for (from, to) in [(-1, 1), (2, 1)] {
        assert!(
            Reads::management_facts_requests(&db, from, to)
                .await
                .is_err()
        );
        assert!(
            Reads::management_facts_providers(&db, from, to)
                .await
                .is_err()
        );
        assert!(
            Reads::management_facts_dashboard(&db, from, to)
                .await
                .is_err()
        );
    }
    assert_eq!(measurement.snapshot().writes, 0);
    assert_eq!(measurement.snapshot().request_json_read_statements, 0);
    drop(
        cyder_database::startup::StartupDatabaseConnection::establish_for_test(
            db.database_url(),
            std::time::Duration::from_secs(5),
        )
        .unwrap(),
    );
    assert_eq!(crate::support::snapshot(&db), before);
    assert!(runtime.close_and_drain().await.completed);
}

async fn counts_resources_provider_runtime_and_half_open_ranges(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::CostOnly, false).await;
    TerminalStore::persist(&db, fixture::input(9830, AccountingMode::CostOnly, None))
        .await
        .unwrap();
    let value = fixture::input_with_output(9831, AccountingMode::CostOnly, None, 7);
    let mut graph = value.terminal().input().clone();
    graph.record.status = RequestRecordStatus::Error;
    graph.record.actual_response_mode = ActualResponseMode::Streaming;
    graph.data.first_token_after_ms = Some(2);
    TerminalStore::persist(
        &db,
        TerminalRequestInput::new(
            cyder_domain::request_evidence::facts::TerminalRecord::try_new(graph).unwrap(),
            value.rated().clone(),
            value.pricing().cloned().map(Box::new),
            None,
        ),
    )
    .await
    .unwrap();
    let before = crate::support::snapshot(&db);
    let runtime = db.runtime();
    let measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(measurement.clone()));
    let dashboard = Reads::management_facts_dashboard(&db, 100, 101)
        .await
        .unwrap();
    assert_eq!(
        dashboard.today,
        RequestStat {
            request_count: 2,
            success_count: 1,
            error_count: 1,
            cancelled_count: 0
        }
    );
    assert_eq!(
        dashboard.today,
        Reads::management_facts_requests(&db, 100, 101)
            .await
            .unwrap()
    );
    assert_eq!(
        dashboard.provider_runtime,
        Reads::management_facts_providers(&db, 100, 101)
            .await
            .unwrap()
    );
    assert_eq!(
        dashboard.overview,
        Reads::management_facts_overview(&db).await.unwrap()
    );
    assert_eq!(
        (
            dashboard.overview.provider_count,
            dashboard.overview.enabled_provider_count,
            dashboard.overview.model_count,
            dashboard.overview.enabled_model_count,
            dashboard.overview.provider_credential_count,
            dashboard.overview.enabled_provider_credential_count,
            dashboard.overview.user_count,
            dashboard.overview.enabled_user_count
        ),
        (1, 1, 1, 1, 1, 1, 1, 1)
    );
    assert_eq!(dashboard.provider_runtime.len(), 1);
    let provider = &dashboard.provider_runtime[0];
    assert_eq!(
        (
            provider.provider_id,
            provider.request_count,
            provider.success_count,
            provider.error_count,
            provider.cancelled_count,
            provider.last_request_at,
            provider.last_error_at
        ),
        (1, 2, 1, 1, 0, Some(100), Some(100))
    );
    for (from, to) in [(0, 100), (101, 1000), (100, 100)] {
        assert_eq!(
            Reads::management_facts_requests(&db, from, to)
                .await
                .unwrap()
                .request_count,
            0
        );
        assert!(
            Reads::management_facts_providers(&db, from, to)
                .await
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(measurement.snapshot().writes, 0);
    assert_eq!(measurement.snapshot().request_json_read_statements, 0);
    assert_eq!(crate::support::snapshot(&db), before);
    assert!(runtime.close_and_drain().await.completed);
}

both!(
    sqlite_empty_operational_reads_and_range_validation,
    postgres_empty_operational_reads_and_range_validation,
    empty_current_base_reads_and_invalid_ranges
);
both!(
    sqlite_operational_counts_resources_provider_runtime,
    postgres_operational_counts_resources_provider_runtime,
    counts_resources_provider_runtime_and_half_open_ranges
);
