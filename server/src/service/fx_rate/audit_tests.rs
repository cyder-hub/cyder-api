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
use cyder_database::fx_rate::FxRateRepository as Repository;
use cyder_domain::{
    fx::{FxFactCandidate, FxRatio},
    user::UserOperation,
};
use diesel::{QueryableByName, sql_types::BigInt};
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
    response: Result<FxFactCandidate, FxProviderError>,
}
#[async_trait]
impl FxRateFetcher for BlockingFetcher {
    async fn fetch(&self, _: Arc<Client>, _: i64) -> Result<FxFactCandidate, FxProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.entered.notify_one();
        self.release.acquire().await.unwrap().forget();
        self.response.clone()
    }
}
#[derive(QueryableByName)]
struct Count {
    #[diesel(sql_type = BigInt)]
    value: i64,
}
fn record_count(url: &str) -> i64 {
    cyder_database::test_support::SqliteFixtureConnection::connect(url)
        .unwrap()
        .get_result::<Count>("SELECT COUNT(*) AS value FROM operation_audit")
        .unwrap()
        .value
}
async fn fail_log(db: &cyder_database::TestDatabase) {
    db.execute_batch("CREATE TRIGGER fx_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic operation log failure'); END;").await.unwrap();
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
            Ok(FxFactCandidate::ecb(
                d,
                FxRatio::try_new(1, 1).unwrap(),
                d,
                FxRatio::try_new(8, 1).unwrap(),
            )
            .unwrap())
        },
    })
}
async fn wait_finished(fx: &FxRateService) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let state = fx.state().await.unwrap();
            if state.refresh.last_error_code().is_some()
                || state.refresh.last_success_at().is_some()
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("actual FX refresh result becomes observable")
}

async fn contract(cancel: bool) {
    let db = current_database(if cancel {
        "native-fx-audit-cancel.sqlite"
    } else {
        "native-fx-audit-followup.sqlite"
    })
    .await;
    fail_log(&db).await;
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
                expected_fact_id: service.status().await.unwrap().current_fact_id,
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
    let saved = fx.state().await.unwrap();
    assert!(saved.control.automatic_enabled());
    assert_eq!(saved.control.pair().revision(), expected + 1);
    assert_eq!(saved.control.current().unwrap().id(), fact_id);
    assert!(saved.refresh.last_attempt_at().is_some());
    assert_eq!(record_count(db.database_url()), 0);
    if cancel {
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        provider.release.add_permits(1);
        wait_finished(&fx).await;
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
        2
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
    wait_finished(&fx).await;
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
async fn unavailable_operation_log_does_not_block_fx_fetch_or_change_success() {
    let db = current_database("native-fx-log-independent.sqlite").await;
    fail_log(&db).await;
    let provider = fetcher(false);
    provider.release.add_permits(1);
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
    let result = service
        .configure_automatic_source_audited(
            &actor(UserOperation::PricingManagement),
            ConfigureAutomaticFxSourceCommand {
                expected_revision: off.state.pair().revision(),
                expected_fact_id: off.state.pair().current_fact_id(),
                enabled: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        result.outcome,
        crate::service::admin::fx_rate::FxRefreshResultKind::Succeeded
    );
    let saved = fx.state().await.unwrap();
    assert!(saved.control.automatic_enabled());
    assert_eq!(saved.control.pair().revision(), 2);
    assert_eq!(
        saved.control.current().unwrap().candidate().source(),
        cyder_domain::fx::FxSource::Ecb
    );
    assert!(saved.refresh.last_success_at().is_some());
    assert!(saved.refresh.last_error_code().is_none());
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    assert_eq!(record_count(db.database_url()), 0);
    db.runtime().close_and_drain().await;
}
