use super::*;
use crate::service::{
    admin::{
        fx_rate::{
            ConfigureAutomaticFxSourceCommand, FxRateAdminError, FxRateAdminService,
            RecordManualFxRateCommand,
        },
        model::audit_tests::{actor, current_database},
        mutation::AdminMutationRunner,
    },
    catalog::CatalogService,
    cost_analysis::CostAnalysisTimezone,
};
use async_trait::async_trait;
use cyder_domain::{cost::rate_card::CurrencyCode, user::UserOperation};
use diesel::{QueryableByName, sql_types::Text};
use tokio::sync::Notify;

struct BlockingFailure {
    reached: Notify,
    release: Notify,
    calls: std::sync::atomic::AtomicUsize,
}
#[async_trait]
impl FxRateProviderAdapter for BlockingFailure {
    fn provider(&self) -> FxRateProvider {
        FxRateProvider::Ecb
    }
    async fn fetch(
        &self,
        _: Arc<Client>,
        _: i64,
        _: NaiveDate,
    ) -> Result<FxProviderObservation, FxProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.reached.notify_one();
        self.release.notified().await;
        Err(FxProviderError::Transport)
    }
}
#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type = Text)]
    phase: String,
}
fn phases(url: &str) -> Vec<String> {
    phases_for(url, "FX_SOURCE_CONFIGURE")
}
fn phases_for(url: &str, kind: &str) -> Vec<String> {
    let mut conn = cyder_database::test_support::SqliteFixtureConnection::connect(url).unwrap();
    conn.load_with_text::<Row>("SELECT s.phase FROM operation_audit a JOIN operation_audit_stage s ON s.operation_id=a.id WHERE a.operation_kind=? AND json_extract(a.root_payload,'$.summary.kind')!='ATTEMPT' ORDER BY a.id,s.sequence", kind).unwrap().into_iter().map(|row| row.phase).collect()
}
async fn contract(cancel: bool) {
    let db = current_database(if cancel {
        "fx-audit-cancel.sqlite"
    } else {
        "fx-audit-followup.sqlite"
    })
    .await;
    let provider = Arc::new(BlockingFailure {
        reached: Notify::new(),
        release: Notify::new(),
        calls: std::sync::atomic::AtomicUsize::new(0),
    });
    let fx = Arc::new(FxRateService::with_providers(
        db.runtime(),
        Arc::new(Client::new()),
        vec![provider.clone()],
    ));
    let runner = Arc::new(AdminMutationRunner::new(Arc::new(
        CatalogService::new(db.runtime(), true).await,
    )));
    let service = Arc::new(FxRateAdminService::new(
        runner,
        fx,
        CostAnalysisTimezone::parse("UTC").unwrap(),
    ));
    let current_actor = actor(UserOperation::PricingManagement);
    let manual = service
        .record_manual_audited(
            &current_actor,
            RecordManualFxRateCommand {
                operation_id: uuid::Uuid::new_v4(),
                base_currency: CurrencyCode::parse("USD").unwrap(),
                quote_currency: CurrencyCode::parse("CNY").unwrap(),
                rate_picos: 7_000_000_000_000,
                reason: "private manual reason".into(),
            },
        )
        .await
        .unwrap();
    // This local fixture fails only the subsequent automatic error persistence.
    if !cancel {
        db.execute_batch("CREATE TRIGGER fx_followup_fault BEFORE UPDATE ON fx_rate_source_state WHEN NEW.last_error_code IS NOT NULL BEGIN SELECT RAISE(ABORT,'controlled automatic persistence failure'); END;").await.unwrap();
    }
    let task_service = Arc::clone(&service);
    let expected = manual.status.source_state.revision;
    let task = tokio::spawn(async move {
        task_service
            .configure_automatic_source_audited(
                &current_actor,
                ConfigureAutomaticFxSourceCommand {
                    expected_revision: expected,
                    enabled: true,
                },
            )
            .await
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        provider.reached.notified(),
    )
    .await
    .unwrap();
    assert_eq!(
        phases(db.database_url()),
        ["COMMITTED", "RUNTIME_SYNCHRONIZED"]
    );
    assert_eq!(phases_for(db.database_url(), "FX_REFRESH"), ["STARTED"]);
    if cancel {
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        provider.release.notify_one();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if FxRateRepository::load_source_state(&db.runtime())
                    .await
                    .unwrap()
                    .last_error_code
                    .is_some()
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    } else {
        provider.release.notify_one();
        assert!(
            matches!(task.await.unwrap(), Err(FxRateAdminError::CommittedSourceUnavailable { revision }) if revision == expected + 1)
        );
    }
    let state = FxRateRepository::load_source_state(&db.runtime())
        .await
        .unwrap();
    assert!(state.automatic_enabled);
    assert_eq!(state.revision, expected + if cancel { 2 } else { 1 });
    assert_eq!(
        phases(db.database_url()),
        ["COMMITTED", "RUNTIME_SYNCHRONIZED"]
    );
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if phases_for(db.database_url(), "FX_REFRESH").len() == 2 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        phases_for(db.database_url(), "FX_REFRESH"),
        ["STARTED", if cancel { "FAILED" } else { "UNKNOWN" }]
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    if !cancel {
        db.execute_batch("DROP TRIGGER fx_followup_fault;")
            .await
            .unwrap();
    }
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn committed_fx_source_remains_saved_when_the_network_followup_cannot_persist() {
    contract(false).await;
}
#[tokio::test]
async fn cancelled_fx_configuration_finishes_its_owned_followup_and_preserves_saved_settings() {
    contract(true).await;
}

#[tokio::test]
async fn unavailable_followup_start_keeps_configuration_saved_and_never_calls_fx_provider() {
    let db = current_database("fx-followup-admission.sqlite").await;
    let provider = Arc::new(BlockingFailure {
        reached: Notify::new(),
        release: Notify::new(),
        calls: std::sync::atomic::AtomicUsize::new(0),
    });
    let fx = Arc::new(FxRateService::with_providers(
        db.runtime(),
        Arc::new(Client::new()),
        vec![provider.clone()],
    ));
    let runner = Arc::new(AdminMutationRunner::new(Arc::new(
        CatalogService::new(db.runtime(), true).await,
    )));
    let service = FxRateAdminService::new(runner, fx, CostAnalysisTimezone::parse("UTC").unwrap());
    let actor = actor(UserOperation::PricingManagement);
    let current = FxRateRepository::load_source_state(&db.runtime())
        .await
        .unwrap();
    // Config COMMITTED and synchronization remain available; only external
    // admission fails after that known commit.
    db.execute_batch("CREATE TRIGGER fx_admission_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.phase='STARTED' BEGIN SELECT RAISE(ABORT,'controlled FX admission failure'); END;").await.unwrap();
    let result = service
        .configure_automatic_source_audited(
            &actor,
            ConfigureAutomaticFxSourceCommand {
                expected_revision: current.revision,
                enabled: true,
            },
        )
        .await;
    assert!(matches!(
        result,
        Err(FxRateAdminError::CommittedSourceUnavailable { .. })
    ));
    let saved = FxRateRepository::load_source_state(&db.runtime())
        .await
        .unwrap();
    assert!(saved.automatic_enabled);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert!(phases_for(db.database_url(), "FX_REFRESH").is_empty());
    if !current.automatic_enabled {
        assert_eq!(
            phases(db.database_url()),
            ["COMMITTED", "RUNTIME_SYNCHRONIZED"]
        );
    }
    db.execute_batch("DROP TRIGGER fx_admission_fault;")
        .await
        .unwrap();
    db.runtime().close_and_drain().await;
}
