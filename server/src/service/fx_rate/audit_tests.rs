use super::{FxRateFetcher, FxRateService, provider::FxProviderError};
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
};
use async_trait::async_trait;
use chrono::{NaiveDate, Utc};
use cyder_database::fx_rate::v2::FxRateRepositoryV2 as Repository;
use cyder_domain::{
    fx::{FxRatio, v2::FxFactCandidateV2},
    user::UserOperation,
};
use diesel::{QueryableByName, sql_types::Text};
use reqwest::Client;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::sync::{Notify, Semaphore};

struct BlockingFetcher {
    entered: Notify,
    release: Semaphore,
    calls: AtomicUsize,
    response: Result<FxFactCandidateV2, FxProviderError>,
}
#[async_trait]
impl FxRateFetcher for BlockingFetcher {
    async fn fetch(&self, _: Arc<Client>, _: i64) -> Result<FxFactCandidateV2, FxProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.entered.notify_one();
        self.release.acquire().await.unwrap().forget();
        self.response.clone()
    }
}
#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    phase: String,
}
fn phases(url: &str, kind: &str) -> Vec<String> {
    let mut c = cyder_database::test_support::SqliteFixtureConnection::connect(url).unwrap();
    c.load_with_text::<Row>("SELECT s.phase FROM operation_audit a JOIN operation_audit_stage s ON s.operation_id=a.id WHERE a.operation_kind=? AND json_extract(a.root_payload,'$.summary.kind')!='ATTEMPT' ORDER BY a.id,s.sequence",kind).unwrap().into_iter().map(|r|r.phase).collect()
}
fn fetcher(fail: bool) -> Arc<BlockingFetcher> {
    let d = NaiveDate::from_ymd_opt(2026, 10, 21).unwrap();
    Arc::new(BlockingFetcher {
        entered: Notify::new(),
        release: Semaphore::new(0),
        calls: AtomicUsize::new(0),
        response: if fail {
            Err(FxProviderError::Transport)
        } else {
            Ok(FxFactCandidateV2::ecb(
                d,
                FxRatio::try_new(1, 1).unwrap(),
                d,
                FxRatio::try_new(8, 1).unwrap(),
            )
            .unwrap())
        },
    })
}
async fn wait_finished(url: &str) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if phases(url, "FX_REFRESH").len() == 2 {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("durable FX execution completion receipt")
}

async fn contract(cancel: bool) {
    let db = current_database(if cancel {
        "phase2-fx-audit-cancel.sqlite"
    } else {
        "phase2-fx-audit-followup.sqlite"
    })
    .await;
    let provider = fetcher(cancel);
    let fx = Arc::new(FxRateService::with_fetcher(
        db.runtime(),
        Arc::new(Client::new()),
        provider.clone(),
        Arc::new(|| Utc::now().timestamp_millis()),
    ));
    let runner = Arc::new(AdminMutationRunner::new(Arc::new(
        CatalogService::new(db.runtime(), true).await,
    )));
    let service = Arc::new(FxRateAdminService::new(runner, fx.clone()));
    let principal = actor(UserOperation::PricingManagement);
    let manual = service
        .record_manual_audited(
            &principal,
            RecordManualFxRateCommand {
                expected_revision: 0,
                expected_fact_id: None,
                rate_picos: 7_000_000_000_000,
                reason: Some("private operator reason".into()),
            },
        )
        .await
        .unwrap();
    if !cancel {
        db.execute_batch("CREATE TRIGGER fx_followup_fault BEFORE INSERT ON fx_rate_fact WHEN NEW.source='ECB' BEGIN SELECT RAISE(ABORT,'controlled automatic fact persistence failure'); END;").await.unwrap();
    }
    let expected = manual.status.revision;
    let fact_id = manual.fact.id;
    let task_service = service.clone();
    let task = tokio::spawn(async move {
        task_service
            .configure_automatic_source_audited(
                &principal,
                ConfigureAutomaticFxSourceCommand {
                    expected_revision: expected,
                    expected_fact_id: Some(fact_id),
                    enabled: true,
                },
            )
            .await
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        provider.entered.notified(),
    )
    .await
    .unwrap();
    assert_eq!(
        phases(db.database_url(), "FX_SOURCE_CONFIGURE"),
        ["COMMITTED", "RUNTIME_SYNCHRONIZED"]
    );
    assert_eq!(phases(db.database_url(), "FX_REFRESH"), ["STARTED"]);
    if cancel {
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        provider.release.add_permits(1);
        wait_finished(db.database_url()).await;
    } else {
        provider.release.add_permits(1);
        assert!(
            matches!(task.await.unwrap(),Err(FxRateAdminError::CommittedSourceUnavailable{pair}) if pair.revision()==expected+1 && pair.current_fact_id()==Some(fact_id))
        );
    }
    let state = fx.state().await.unwrap();
    assert!(state.control.automatic_enabled());
    assert_eq!(
        state.control.pair().revision(),
        expected + 1,
        "fetch status cannot advance the setting revision"
    );
    assert_eq!(state.control.current().unwrap().id(), fact_id);
    assert_eq!(
        Repository::list(&db, None, 200).await.unwrap().items.len(),
        1
    );
    assert_eq!(
        state.refresh.last_error_code().unwrap().as_str(),
        if cancel {
            "FETCH_TRANSPORT"
        } else {
            "PERSISTENCE"
        }
    );
    assert!(state.refresh.last_success_at().is_none());
    wait_finished(db.database_url()).await;
    assert_eq!(
        phases(db.database_url(), "FX_REFRESH"),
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
    contract(false).await
}
#[tokio::test]
async fn cancelled_fx_configuration_finishes_its_owned_followup_and_preserves_saved_settings() {
    contract(true).await
}

#[tokio::test]
async fn unavailable_followup_start_keeps_configuration_saved_and_never_calls_fx_provider() {
    let db = current_database("phase2-fx-followup-admission.sqlite").await;
    let provider = fetcher(false);
    let fx = Arc::new(FxRateService::with_fetcher(
        db.runtime(),
        Arc::new(Client::new()),
        provider.clone(),
        Arc::new(|| Utc::now().timestamp_millis()),
    ));
    let state = fx.state().await.unwrap();
    let off = fx.toggle(state.control.pair(), false).await.unwrap();
    let runner = Arc::new(AdminMutationRunner::new(Arc::new(
        CatalogService::new(db.runtime(), true).await,
    )));
    let service = FxRateAdminService::new(runner, fx.clone());
    db.execute_batch("CREATE TRIGGER fx_admission_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.phase='STARTED' BEGIN SELECT RAISE(ABORT,'controlled FX admission failure'); END;").await.unwrap();
    let result = service
        .configure_automatic_source_audited(
            &actor(UserOperation::PricingManagement),
            ConfigureAutomaticFxSourceCommand {
                expected_revision: off.state.pair().revision(),
                expected_fact_id: None,
                enabled: true,
            },
        )
        .await;
    assert!(
        matches!(result,Err(FxRateAdminError::CommittedSourceUnavailable{pair}) if pair.revision()==2 && pair.current_fact_id().is_none())
    );
    let saved = fx.state().await.unwrap();
    assert!(saved.control.automatic_enabled());
    assert_eq!(saved.control.pair().revision(), 2);
    assert!(saved.control.current().is_none());
    assert_eq!(saved.refresh, Default::default());
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert!(phases(db.database_url(), "FX_REFRESH").is_empty());
    assert_eq!(
        phases(db.database_url(), "FX_SOURCE_CONFIGURE"),
        ["COMMITTED", "RUNTIME_SYNCHRONIZED"]
    );
    db.execute_batch("DROP TRIGGER fx_admission_fault;")
        .await
        .unwrap();
    db.runtime().close_and_drain().await;
}
