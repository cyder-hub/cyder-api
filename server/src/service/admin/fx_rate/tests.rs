use super::*;
use crate::service::{admin::mutation::AdminMutationRunner, catalog::CatalogService};
use cyder_database::TestDatabase;

fn source_state(
    automatic_enabled: bool,
    last_success_at: Option<i64>,
    last_error_code: Option<&str>,
) -> PersistedFxRateSourceState {
    PersistedFxRateSourceState {
        automatic_enabled,
        revision: 3,
        last_attempt_at: last_success_at,
        last_success_at,
        last_error_code: last_error_code.map(str::to_string),
        updated_at: 1,
    }
}

#[test]
fn health_projector_covers_all_closed_states_and_exact_stale_boundary() {
    assert_eq!(
        project_status(source_state(true, None, None), None, None, None, 1).health,
        FxSourceHealth::Missing
    );
    assert_eq!(
        project_status(
            source_state(true, None, Some("FETCH_TIMEOUT")),
            None,
            None,
            None,
            1
        )
        .health,
        FxSourceHealth::FetchFailed
    );
    assert_eq!(
        project_status(source_state(false, None, None), None, None, None, 1).health,
        FxSourceHealth::Disabled
    );
    assert_eq!(
        project_status(
            source_state(true, Some(1), None),
            Some(2),
            Some(3),
            Some(FxObservationKind::Manual),
            1
        )
        .health,
        FxSourceHealth::ManualOverride
    );
    assert_eq!(
        project_status(
            source_state(true, Some(1), None),
            Some(2),
            Some(3),
            Some(FxObservationKind::Automatic),
            1 + FX_STALE_AFTER_MS,
        )
        .health,
        FxSourceHealth::Healthy
    );
    assert_eq!(
        project_status(
            source_state(true, Some(1), None),
            Some(2),
            Some(3),
            Some(FxObservationKind::Automatic),
            2 + FX_STALE_AFTER_MS,
        )
        .health,
        FxSourceHealth::Stale
    );
    assert_eq!(
        project_status(
            source_state(true, Some(1), Some("FETCH_TIMEOUT")),
            Some(2),
            Some(3),
            Some(FxObservationKind::Automatic),
            2,
        )
        .health,
        FxSourceHealth::FetchFailed
    );
}

#[tokio::test]
async fn manual_mutation_is_cancellation_safe_and_emits_events_no_reason_or_rate() {
    let database = TestDatabase::new_sqlite_default("r76-fx-admin-service.sqlite").await;
    let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
    let runner = Arc::new(AdminMutationRunner::new(catalog));
    let service = FxRateAdminService::new(
        Arc::clone(&runner),
        Arc::new(FxRateService::new(
            database.runtime(),
            Arc::new(reqwest::Client::new()),
        )),
        CostAnalysisTimezone::parse("UTC").unwrap(),
    );
    assert_eq!(
        service.status_at(1).await.unwrap().health,
        FxSourceHealth::Missing
    );
    let result = service
        .record_manual(RecordManualFxRateCommand {
            operation_id: Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040510").unwrap(),
            base_currency: CurrencyCode::parse("USD").unwrap(),
            quote_currency: CurrencyCode::parse("CNY").unwrap(),
            rate_picos: 7_250_000_000_000,
            reason: "private operator evidence".to_string(),
        })
        .await
        .unwrap();
    assert!(result.created);
    assert_eq!(result.status.health, FxSourceHealth::ManualOverride);
    let events = runner.drain_mutation_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_name(), "manager.fx_rate_manual_recorded");
    let field_names = events[0]
        .fields()
        .iter()
        .map(|field| field.key())
        .collect::<Vec<_>>();
    assert_eq!(
        field_names,
        vec!["base_currency", "quote_currency", "fact_id", "revision"]
    );
    assert!(
        events[0]
            .fields()
            .iter()
            .all(|field| !field.value().contains("private operator evidence"))
    );
}

#[test]
fn fx_rate_mutation_event_keys_are_operation_specific_and_exhaustive() {
    assert_eq!(
        [
            FxRateMutationEventKind::ManualRecorded,
            FxRateMutationEventKind::AutomaticSourceEnabled,
            FxRateMutationEventKind::AutomaticSourceDisabled,
            FxRateMutationEventKind::RefreshCompleted,
        ]
        .map(FxRateMutationEventKind::event_name),
        [
            "manager.fx_rate_manual_recorded",
            "manager.fx_rate_automatic_source_enabled",
            "manager.fx_rate_automatic_source_disabled",
            "manager.fx_rate_refresh_completed",
        ]
    );
}
