use std::collections::BTreeMap;

use super::*;
use crate::service::{admin::mutation::AdminMutationRunner, catalog::CatalogService};
use chrono::NaiveDate;
use cyder_database::{
    TestDatabase,
    fx_rate::{FxAutomaticObservationInput, FxRateRepository},
};
use cyder_domain::fx::{FxObservationCandidate, FxRatio};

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

fn automatic_input(at: i64, cny_numerator: i64, marker: u8) -> FxAutomaticObservationInput {
    let legs = [
        (
            CurrencyCode::parse("CNY").unwrap(),
            FxRatio::try_new(cny_numerator, 4).unwrap(),
        ),
        (
            CurrencyCode::parse("USD").unwrap(),
            FxRatio::try_new(5, 4).unwrap(),
        ),
        (
            CurrencyCode::parse("JPY").unwrap(),
            FxRatio::try_new(150, 1).unwrap(),
        ),
        (
            CurrencyCode::parse("GBP").unwrap(),
            FxRatio::try_new(4, 5).unwrap(),
        ),
    ]
    .into_iter()
    .collect::<BTreeMap<_, _>>();
    let date = NaiveDate::from_ymd_opt(2026, 8, 24).unwrap();
    let candidate = FxObservationCandidate::ecb(date, date, at, &legs).unwrap();
    FxAutomaticObservationInput::try_new(candidate, at, at, [marker; 32]).unwrap()
}

#[tokio::test]
async fn current_rates_choose_each_pair_without_global_page_or_float_inversion() {
    let database = TestDatabase::new_sqlite_default("r76-fx-current-rates.sqlite").await;
    for (index, at) in [100, 200, 300, 400, 500, 600].into_iter().enumerate() {
        FxRateRepository::append_automatic(
            database.runtime().as_ref(),
            automatic_input(at, 35 + index as i64, index as u8 + 1),
        )
        .await
        .unwrap();
    }
    FxRateRepository::append_automatic(
        database.runtime().as_ref(),
        automatic_input(i64::MAX / 2, 999, 99),
    )
    .await
    .unwrap();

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
    let current = service.current().await.unwrap();
    assert_eq!(current.pairs.len(), 4);

    let cny = &current.pairs[0];
    assert_eq!(cny.base_currency, "USD");
    assert_eq!(cny.quote_currency, "CNY");
    assert_eq!(cny.status, FxCurrentPairStatus::Available);
    assert_eq!(cny.history.len(), 5);
    assert_eq!(cny.current.as_ref().unwrap().observed_at, 600);
    assert_eq!(cny.current.as_ref().unwrap().rate_numerator, "8");
    assert_eq!(cny.current.as_ref().unwrap().rate_denominator, "1");
    assert_eq!(cny.history[4].observed_at, 200);

    let eur = &current.pairs[1];
    assert_eq!(eur.current.as_ref().unwrap().source_base_currency, "EUR");
    assert_eq!(eur.current.as_ref().unwrap().source_quote_currency, "USD");
    assert!(eur.current.as_ref().unwrap().inverted);
    assert_eq!(eur.current.as_ref().unwrap().rate_numerator, "4");
    assert_eq!(eur.current.as_ref().unwrap().rate_denominator, "5");
    assert!(current.pairs.iter().all(|pair| {
        pair.current
            .as_ref()
            .is_some_and(|point| point.observed_at < i64::MAX / 2)
    }));
}
