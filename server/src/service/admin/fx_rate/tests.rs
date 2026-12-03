use super::*;
use crate::service::catalog::CatalogService;
use chrono::{NaiveDate, Utc};
use cyder_database::TestDatabase;
use cyder_domain::{
    fx::{FxRefreshErrorCode, FxRefreshStatus},
    system_setting::{SystemSetting, SystemSettingValue},
};

fn state(
    enabled: bool,
    source: Option<FxSource>,
    success: Option<i64>,
    error: bool,
) -> FxRateState {
    let setting =
        SystemSetting::initialize(SystemSettingValue::FxAutomaticEnabled(enabled), 0).unwrap();
    let candidate = source.map(|s| match s {
        FxSource::Preset => FxFactCandidate::preset(),
        FxSource::Manual => FxFactCandidate::manual(FxRatio::try_new(7, 1).unwrap(), None).unwrap(),
        FxSource::Ecb => {
            let d = NaiveDate::from_ymd_opt(2026, 10, 20).unwrap();
            FxFactCandidate::ecb(
                d,
                FxRatio::try_new(1, 1).unwrap(),
                d,
                FxRatio::try_new(7, 1).unwrap(),
            )
            .unwrap()
        }
    });
    let control = FxControlState::try_new(
        setting,
        candidate.map(|c| FxRateFact::try_new(1, c, 0).unwrap()),
    )
    .unwrap();
    let mut refresh = FxRefreshStatus::default();
    if let Some(at) = success {
        refresh.begin(at).unwrap();
        refresh.succeeded(at).unwrap();
    }
    if error {
        let at = success.unwrap_or(0) + 1;
        refresh.begin(at).unwrap();
        refresh
            .failed(at, FxRefreshErrorCode::FetchTimeout)
            .unwrap();
    }
    FxRateState { control, refresh }
}
#[test]
fn health_projector_covers_all_closed_states_and_exact_stale_boundary() {
    for (state, now, want) in [
        (state(true, None, None, false), 1, FxSourceHealth::Missing),
        (
            state(true, None, None, true),
            1,
            FxSourceHealth::FetchFailed,
        ),
        (
            state(false, Some(FxSource::Ecb), None, false),
            1,
            FxSourceHealth::Disabled,
        ),
        (
            state(false, Some(FxSource::Manual), None, false),
            1,
            FxSourceHealth::ManualOverride,
        ),
        (
            state(true, Some(FxSource::Ecb), None, false),
            1,
            FxSourceHealth::NotRefreshed,
        ),
        (
            state(true, Some(FxSource::Ecb), Some(1), false),
            1 + FX_STALE_AFTER_MS,
            FxSourceHealth::Healthy,
        ),
        (
            state(true, Some(FxSource::Ecb), Some(1), false),
            2 + FX_STALE_AFTER_MS,
            FxSourceHealth::Stale,
        ),
        (
            state(true, Some(FxSource::Ecb), Some(1), true),
            2,
            FxSourceHealth::FetchFailed,
        ),
    ] {
        let projected = project_status(&state, now);
        assert_eq!(projected.health, want);
        assert_eq!(projected.revision, state.control.pair().revision());
        assert_eq!(
            projected.current_fact_id,
            state.control.pair().current_fact_id()
        );
    }
    let persisted = project_status(&state(true, Some(FxSource::Preset), None, false), 1234);
    assert_eq!(persisted.health, FxSourceHealth::NotRefreshed);
    assert!(
        persisted.last_attempt_at.is_none()
            && persisted.last_success_at.is_none()
            && persisted.stale_age_ms.is_none()
    );
}
async fn service(db: &TestDatabase) -> (FxRateAdminService, Arc<AdminMutationRunner>) {
    let runner = Arc::new(AdminMutationRunner::new(Arc::new(
        CatalogService::new(db.runtime(), true).await,
    )));
    let fx = Arc::new(FxRateService::new(
        db.runtime(),
        Arc::new(reqwest::Client::new()),
    ));
    fx.state().await.unwrap();
    (FxRateAdminService::new(runner.clone(), fx), runner)
}
#[tokio::test]
async fn manual_change_and_noop_emit_only_actual_change_events_without_private_inputs() {
    let db = TestDatabase::new_sqlite_default("native-fx-admin-manual.sqlite").await;
    let (service, runner) = service(&db).await;
    let command = RecordManualFxRateCommand {
        expected_revision: 0,
        expected_fact_id: service.status().await.unwrap().current_fact_id,
        rate_picos: 7_250_000_000_000,
        reason: Some("private operator evidence".into()),
    };
    let result = service.record_manual(command.clone()).await.unwrap();
    assert!(result.created && result.changed);
    assert_eq!(result.status.health, FxSourceHealth::ManualOverride);
    assert!(!result.status.automatic_enabled);
    assert_eq!(result.status.revision, 1);
    assert_eq!(
        (
            result.fact.rate_numerator.as_str(),
            result.fact.rate_denominator.as_str()
        ),
        ("29", "4")
    );
    let events = runner.drain_mutation_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_name(), "manager.fx_rate_manual_recorded");
    assert_eq!(
        events[0]
            .fields()
            .iter()
            .map(|f| f.key())
            .collect::<Vec<_>>(),
        ["base_currency", "quote_currency", "fact_id", "revision"]
    );
    assert!(
        events[0]
            .fields()
            .iter()
            .all(|f| !f.value().contains("private operator evidence")
                && !f.value().contains("7250000000000"))
    );
    let retry = service.record_manual(command).await.unwrap();
    assert!(!retry.created && !retry.changed);
    assert_eq!(retry.fact, result.fact);
    assert!(runner.drain_mutation_events().is_empty());
    db.runtime().close_and_drain().await;
}
#[test]
fn fx_rate_mutation_event_keys_are_operation_specific_and_exhaustive() {
    assert_eq!(
        [
            FxRateMutationEventKind::ManualRecorded,
            FxRateMutationEventKind::AutomaticSourceEnabled,
            FxRateMutationEventKind::AutomaticSourceDisabled,
            FxRateMutationEventKind::RefreshCompleted
        ]
        .map(FxRateMutationEventKind::event_name),
        [
            "manager.fx_rate_manual_recorded",
            "manager.fx_rate_automatic_source_enabled",
            "manager.fx_rate_automatic_source_disabled",
            "manager.fx_rate_refresh_completed"
        ]
    )
}
#[tokio::test]
async fn current_rates_return_one_published_fact_and_exact_inverse_but_reject_a_future_latest_fact()
{
    let db = TestDatabase::new_sqlite_default("native-fx-admin-current.sqlite").await;
    let at = Utc::now().timestamp_millis() - 1000;
    let date = NaiveDate::from_ymd_opt(2026, 10, 20).unwrap();
    let mut last = None;
    for index in 0..6 {
        let state = Repository::control(&db).await.unwrap();
        let c = FxFactCandidate::ecb(
            date,
            FxRatio::try_new(5, 4).unwrap(),
            date,
            FxRatio::try_new(35 + index, 4).unwrap(),
        )
        .unwrap();
        let r = Repository::publish_automatic(&db, state.begin_automatic().unwrap(), c, at + index)
            .await
            .unwrap();
        last = r.state.current().cloned();
    }
    let (service, _) = service(&db).await;
    let result = service.current().await.unwrap();
    let current = result.current.unwrap();
    assert_eq!(current.id, last.unwrap().id());
    assert_eq!(
        (
            current.rate_numerator.as_str(),
            current.rate_denominator.as_str()
        ),
        ("8", "1")
    );
    let inverse = result.inverse.unwrap();
    assert_eq!(
        (
            inverse.rate_numerator.as_str(),
            inverse.rate_denominator.as_str()
        ),
        ("1", "8")
    );
    let json = serde_json::to_value(service.current().await.unwrap()).unwrap();
    assert!(json.get("pairs").is_none());
    assert!(json["current"].get("observation_id").is_none());
    assert!(json["current"].get("derivation").is_none());
    let state = Repository::control(&db).await.unwrap();
    Repository::publish_automatic(
        &db,
        state.begin_automatic().unwrap(),
        FxFactCandidate::ecb(
            date,
            FxRatio::try_new(1, 1).unwrap(),
            date,
            FxRatio::try_new(999, 1).unwrap(),
        )
        .unwrap(),
        Utc::now().timestamp_millis() + 60_000,
    )
    .await
    .unwrap();
    let (future_service, _) = self::service(&db).await;
    assert!(matches!(
        future_service.current().await,
        Err(FxRateAdminError::Unavailable)
    ));
    assert!(
        future_service
            .status()
            .await
            .unwrap()
            .current_fact_id
            .is_some()
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn configuration_noop_preserves_verified_actor_permission_checks() {
    use crate::service::admin::model::audit_tests::actor;
    use cyder_domain::user::UserOperation;
    let db = TestDatabase::new_sqlite_default("native-fx-actor-permission.sqlite").await;
    let (service, runner) = service(&db).await;
    for enabled in [true, false] {
        let result = service
            .configure_automatic_source_audited(
                &actor(UserOperation::ProviderManagement),
                ConfigureAutomaticFxSourceCommand {
                    expected_revision: 0,
                    expected_fact_id: None,
                    enabled,
                },
            )
            .await;
        assert!(
            matches!(result, Err(FxRateAdminError::PermissionDenied)),
            "both no-op and mutation require PricingManagement"
        );
    }
    assert!(matches!(
        service
            .refresh_audited(&actor(UserOperation::ProviderManagement))
            .await,
        Err(FxRateAdminError::PermissionDenied)
    ));
    assert!(matches!(
        service
            .record_manual_audited(
                &actor(UserOperation::ProviderManagement),
                RecordManualFxRateCommand {
                    expected_revision: 0,
                    expected_fact_id: None,
                    rate_picos: 7_000_000_000_000,
                    reason: None,
                }
            )
            .await,
        Err(FxRateAdminError::PermissionDenied)
    ));
    let state = service.status().await.unwrap();
    assert!(state.automatic_enabled);
    assert_eq!(state.revision, 0);
    assert!(state.current_fact_id.is_some());
    assert!(runner.drain_mutation_events().is_empty());
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn complete_toggle_target_returns_actual_pair_without_overflowing_stale_expected_revision() {
    use crate::service::admin::model::audit_tests::actor;
    use cyder_domain::user::UserOperation;
    let db = TestDatabase::new_sqlite_default("native-fx-noop-max-revision.sqlite").await;
    let (service, runner) = service(&db).await;
    let principal = actor(UserOperation::PricingManagement);
    let preset = service.status().await.unwrap().current_fact_id;
    let outcome = service
        .configure_automatic_source_audited(
            &principal,
            ConfigureAutomaticFxSourceCommand {
                expected_revision: i64::MAX,
                expected_fact_id: Some(i64::MAX),
                enabled: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(outcome.outcome, FxRefreshResultKind::Unchanged);
    assert_eq!(outcome.status.revision, 0);
    assert_eq!(outcome.status.current_fact_id, preset);
    assert!(
        outcome.status.last_attempt_at.is_none(),
        "complete targets do not fetch"
    );
    let changed = service
        .configure_automatic_source_audited(
            &principal,
            ConfigureAutomaticFxSourceCommand {
                expected_revision: i64::MAX,
                expected_fact_id: Some(i64::MAX),
                enabled: false,
            },
        )
        .await;
    assert!(matches!(
        changed,
        Err(FxRateAdminError::SourceStateConflict)
    ));
    assert_eq!(service.status().await.unwrap(), outcome.status);
    assert!(runner.drain_mutation_events().is_empty());
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn selected_fx_records_actual_manual_fact_and_config_without_automatic_refresh_records() {
    use crate::service::admin::model::audit_tests::actor;
    use cyder_domain::operation_audit::records::RecordDetail;
    use diesel::{QueryableByName, sql_types::Text};
    #[derive(QueryableByName)]
    struct Row {
        #[diesel(sql_type=Text)]
        value: String,
    }
    fn records(db: &TestDatabase) -> Vec<serde_json::Value> {
        cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url()).unwrap().load::<Row>("SELECT json_object('kind',operation_kind,'result',result,'detail',json(detail_json)) AS value FROM operation_audit ORDER BY id").unwrap().into_iter().map(|row| {let value:serde_json::Value=serde_json::from_str(&row.value).unwrap();RecordDetail::decode(value["detail"].to_string().as_bytes()).unwrap();value}).collect()
    }
    struct ControlledFetcher;
    #[async_trait::async_trait]
    impl crate::service::fx_rate::FxRateFetcher for ControlledFetcher {
        async fn fetch(
            &self,
            _client: Arc<reqwest::Client>,
            _at: i64,
        ) -> Result<FxFactCandidate, crate::service::fx_rate::FxProviderError> {
            Err(crate::service::fx_rate::FxProviderError::Timeout)
        }
    }
    let db = TestDatabase::new_sqlite_default("selected-fx-records.sqlite").await;
    let (mut service, _) = service(&db).await;
    service.fx_rate = Arc::new(FxRateService::with_fetcher(
        db.runtime(),
        Arc::new(reqwest::Client::new()),
        Arc::new(ControlledFetcher),
        Arc::new(|| chrono::Utc::now().timestamp_millis()),
    ));
    let actor = actor(UserOperation::PricingManagement);
    let command = RecordManualFxRateCommand {
        expected_revision: 0,
        expected_fact_id: service.status().await.unwrap().current_fact_id,
        rate_picos: 7_250_000_000_000,
        reason: Some("private FX financial reason".into()),
    };
    let first = service
        .record_manual_audited(&actor, command)
        .await
        .unwrap();
    let rows = records(&db);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "FX_MANUAL_RECORD");
    assert_eq!(
        rows[0]["detail"]["content"]["changes"]["financial"][0]["fact_id"],
        first.fact.id.to_string()
    );
    service
        .record_manual_audited(
            &actor,
            RecordManualFxRateCommand {
                expected_revision: first.status.revision,
                expected_fact_id: Some(first.fact.id),
                rate_picos: 7_250_000_000_000,
                reason: Some("private FX financial reason".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(records(&db).len(), 1);
    let on = service
        .configure_automatic_source_audited(
            &actor,
            ConfigureAutomaticFxSourceCommand {
                expected_revision: first.status.revision,
                expected_fact_id: Some(first.fact.id),
                enabled: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(on.outcome, FxRefreshResultKind::Failed);
    let rows = records(&db);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["kind"], "FX_SOURCE_CONFIGURE");
    assert_eq!(
        rows[1]["detail"]["content"]["changes"]["fields"][0],
        serde_json::json!({"field":"FX_AUTOMATIC_ENABLED","change":{"before":false,"after":true}})
    );
    service.fx_rate.refresh().await.unwrap();
    assert_eq!(records(&db).len(), 2);
    let status = service.status().await.unwrap();
    service
        .configure_automatic_source_audited(
            &actor,
            ConfigureAutomaticFxSourceCommand {
                expected_revision: 0,
                expected_fact_id: None,
                enabled: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(records(&db).len(), 2);
    assert!(
        service
            .configure_automatic_source_audited(
                &actor,
                ConfigureAutomaticFxSourceCommand {
                    expected_revision: 0,
                    expected_fact_id: None,
                    enabled: false
                }
            )
            .await
            .is_err()
    );
    assert_eq!(records(&db)[2]["detail"]["content"]["reason"], "CONFLICT");
    db.execute_batch("CREATE TRIGGER fx_record_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic record failure'); END;").await.unwrap();
    service
        .configure_automatic_source_audited(
            &actor,
            ConfigureAutomaticFxSourceCommand {
                expected_revision: status.revision,
                expected_fact_id: status.current_fact_id,
                enabled: false,
            },
        )
        .await
        .unwrap();
    assert!(!service.status().await.unwrap().automatic_enabled);
    assert_eq!(records(&db).len(), 3);
    assert!(
        !serde_json::to_string(&records(&db))
            .unwrap()
            .contains("private FX financial reason")
    );
    db.runtime().close_and_drain().await;
}
