use std::{collections::VecDeque, sync::Mutex};

use async_trait::async_trait;
use tokio::sync::Notify;
use uuid::Uuid;

use super::*;
use {
    cyder_database::{TestDatabase, fx_rate::FxRateSnapshot},
    cyder_domain::enums::FxRateDerivation,
    cyder_domain::{
        cost::rate_card::CurrencyCode,
        fx::{FxFactCandidate, FxObservationCandidate, FxRatePair, FxRatio},
    },
};

struct StubProvider {
    responses: Mutex<VecDeque<Result<FxProviderObservation, FxProviderError>>>,
}

struct BlockingProvider {
    started: Arc<Notify>,
    release: Arc<Notify>,
    input: FxProviderObservation,
}

#[async_trait]
impl FxRateProviderAdapter for StubProvider {
    fn provider(&self) -> FxRateProvider {
        FxRateProvider::Ecb
    }

    async fn fetch(
        &self,
        _client: Arc<Client>,
        _fetched_at: i64,
        _server_local_date: NaiveDate,
    ) -> Result<FxProviderObservation, FxProviderError> {
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Err(FxProviderError::Transport))
    }
}

#[async_trait]
impl FxRateProviderAdapter for BlockingProvider {
    fn provider(&self) -> FxRateProvider {
        FxRateProvider::Ecb
    }

    async fn fetch(
        &self,
        _client: Arc<Client>,
        _fetched_at: i64,
        _server_local_date: NaiveDate,
    ) -> Result<FxProviderObservation, FxProviderError> {
        self.started.notify_one();
        self.release.notified().await;
        Ok(self.input.clone())
    }
}

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 8, day).unwrap()
}

fn currency(value: &str) -> CurrencyCode {
    CurrencyCode::parse(value).unwrap()
}

fn pair(base: &str, quote: &str) -> FxRatePair {
    FxRatePair::try_new(currency(base), currency(quote)).unwrap()
}

fn automatic(at: i64, day: u32, marker: char) -> FxProviderObservation {
    let candidate = FxObservationCandidate::automatic(
        FxRateProvider::Ecb,
        date(day),
        date(day),
        at,
        vec![
            FxFactCandidate::try_new(
                pair("USD", "CNY"),
                FxRatio::try_new(7, 1).unwrap(),
                FxRateDerivation::Direct,
                vec![],
            )
            .unwrap(),
        ],
    )
    .unwrap();
    FxProviderObservation::try_new(
        candidate,
        at,
        at,
        marker.to_string().repeat(64),
        Some("f".repeat(64)),
    )
    .unwrap()
}

fn service(
    database: &TestDatabase,
    responses: Vec<Result<FxProviderObservation, FxProviderError>>,
) -> FxRateService {
    FxRateService::with_providers(
        database.runtime(),
        Arc::new(Client::new()),
        vec![Arc::new(StubProvider {
            responses: Mutex::new(responses.into()),
        })],
    )
}

async fn resolve(database: &TestDatabase, at: i64) -> FxRateSnapshot {
    FxRateRepository::resolve(database, currency("USD"), currency("CNY"), at)
        .await
        .unwrap()
}

#[tokio::test]
async fn source_state_preserves_last_fact_across_failure_and_manual_override() {
    let database = TestDatabase::new_sqlite_default("r76-fx-source-state.sqlite").await;
    let service = service(
        &database,
        vec![
            Ok(automatic(100, 24, 'a')),
            Err(FxProviderError::Transport),
            Err(FxProviderError::Timeout),
            Ok(automatic(500, 25, 'b')),
        ],
    );
    let initial = service.source_state().await.unwrap();
    assert!(initial.automatic_enabled);
    assert!(!initial.manual_override);
    assert_eq!(initial.revision, 0);

    let first = service.refresh(100, date(24)).await.unwrap();
    let FxAutomaticRefreshOutcome::Succeeded { result } = first else {
        panic!("first automatic refresh should succeed");
    };
    assert!(result.created);
    assert_eq!(result.source_state.last_success_at, Some(100));
    assert_eq!(
        resolve(&database, 100).await.ratio,
        FxRatio::try_new(7, 1).unwrap()
    );

    let failed = service.refresh(200, date(24)).await.unwrap();
    let FxAutomaticRefreshOutcome::Failed {
        error_code,
        source_state,
    } = failed
    else {
        panic!("second automatic refresh should fail safely");
    };
    assert_eq!(error_code, "FETCH_TRANSPORT");
    assert_eq!(source_state.last_success_at, Some(100));
    assert_eq!(source_state.last_attempt_at, Some(200));
    assert_eq!(
        resolve(&database, 200).await.ratio,
        FxRatio::try_new(7, 1).unwrap()
    );

    let manual_input = FxManualObservationInput::try_new(
        Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040509").unwrap(),
        pair("USD", "CNY"),
        FxRatio::try_new(8, 1).unwrap(),
        "operator correction",
        300,
        date(24),
    )
    .unwrap();
    let manual = service.record_manual(manual_input.clone()).await.unwrap();
    assert!(!manual.source_state.automatic_enabled);
    assert!(manual.source_state.manual_override);
    assert_eq!(
        resolve(&database, 300).await.ratio,
        FxRatio::try_new(8, 1).unwrap()
    );
    let manual_replay = service.record_manual(manual_input).await.unwrap();
    assert!(!manual_replay.created);
    assert_eq!(manual_replay.observation.id, manual.observation.id);
    assert_eq!(
        manual_replay.source_state.revision,
        manual.source_state.revision
    );
    assert!(matches!(
        service.refresh(310, date(24)).await.unwrap(),
        FxAutomaticRefreshOutcome::Disabled { .. }
    ));

    let reenabled = service
        .configure_automatic_source(
            manual.source_state.revision,
            true,
            FxRateProvider::Ecb,
            400,
            date(25),
        )
        .await
        .unwrap();
    assert!(reenabled.configured_state.manual_override);
    let Some(FxAutomaticRefreshOutcome::Failed { source_state, .. }) = reenabled.refresh else {
        panic!("failed re-enable fetch should be observable");
    };
    assert!(source_state.automatic_enabled);
    assert!(source_state.manual_override);
    assert_eq!(
        resolve(&database, 400).await.ratio,
        FxRatio::try_new(8, 1).unwrap()
    );

    let recovered = service.refresh(500, date(25)).await.unwrap();
    let FxAutomaticRefreshOutcome::Succeeded { result } = recovered else {
        panic!("later automatic refresh should recover");
    };
    assert!(result.source_state.automatic_enabled);
    assert!(!result.source_state.manual_override);
    assert_eq!(result.source_state.last_success_at, Some(500));

    let disabled = service
        .configure_automatic_source(
            result.source_state.revision,
            false,
            FxRateProvider::Ecb,
            600,
            date(25),
        )
        .await
        .unwrap();
    assert!(!disabled.configured_state.automatic_enabled);
    assert!(disabled.refresh.is_none());
    assert!(matches!(
        service
            .configure_automatic_source(
                result.source_state.revision,
                true,
                FxRateProvider::Ecb,
                700,
                date(25),
            )
            .await,
        Err(FxRateServiceError::Repository(
            FxRateRepositoryError::SourceRevisionConflict { .. }
        ))
    ));
}

#[tokio::test]
async fn same_value_replay_refreshes_success_without_duplicate_fact() {
    let database = TestDatabase::new_sqlite_default("r76-fx-source-replay.sqlite").await;
    let service = service(
        &database,
        vec![Ok(automatic(100, 24, 'a')), Ok(automatic(200, 24, 'a'))],
    );
    let first = service.refresh(100, date(24)).await.unwrap();
    let second = service.refresh(200, date(24)).await.unwrap();
    let FxAutomaticRefreshOutcome::Succeeded { result: first } = first else {
        unreachable!()
    };
    let FxAutomaticRefreshOutcome::Succeeded { result: second } = second else {
        unreachable!()
    };
    assert!(first.created);
    assert!(!second.created);
    assert_eq!(first.observation.id, second.observation.id);
    assert_eq!(second.source_state.last_success_at, Some(200));
}

#[tokio::test]
async fn refresh_single_flight_rejects_a_second_provider_fetch() {
    let database = TestDatabase::new_sqlite_default("r76-fx-single-flight.sqlite").await;
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let service = FxRateService::with_providers(
        database.runtime(),
        Arc::new(Client::new()),
        vec![Arc::new(BlockingProvider {
            started: Arc::clone(&started),
            release: Arc::clone(&release),
            input: automatic(100, 24, 'f'),
        })],
    );
    let first_service = service.clone();
    let first = tokio::spawn(async move { first_service.refresh(100, date(24)).await });
    started.notified().await;
    assert!(matches!(
        service.refresh(101, date(24)).await,
        Err(FxRateServiceError::RefreshInProgress)
    ));
    release.notify_one();
    assert!(matches!(
        first.await.unwrap().unwrap(),
        FxAutomaticRefreshOutcome::Succeeded { .. }
    ));
}
