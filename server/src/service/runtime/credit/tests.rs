use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use async_trait::async_trait;

use {
    crate::service::app_state::create_test_app_state,
    crate::service::lifecycle::{TaskFailureCategory, TaskId, TaskState, TaskSupervisor},
    crate::service::request_evidence::{RequestRecordPersistedContext, RequestRecordPersistedSink},
    cyder_database::{
        TestDatabase,
        api_key::{CreateApiKeyCreditAccountPayload, CreateApiKeyPayload, RequiredNullable},
        credit_account::{
            CreditAccountRepository, CreditAccountSnapshot, CreditProjectionSnapshot,
        },
    },
    cyder_domain::credit::AccountCurrency,
    cyder_domain::enums::{Action, CreditAccountStatus},
};

use super::{
    CreditAdmissionError, CreditRuntimeAdmissionOutcome, CreditRuntimeFacts,
    CreditRuntimeMutationOutcome, CreditRuntimeReplaceOutcome, CreditRuntimeService,
    CreditRuntimeSnapshotSource, CreditRuntimeStore, CreditRuntimeStoreError,
    MemoryCreditRuntimeStore, RedisCreditRuntimeStore,
    run_supervised_credit_runtime_reconciliation_worker,
};

fn account(id: i64, available_amount_picos: i64) -> CreditAccountSnapshot {
    CreditAccountSnapshot {
        id,
        api_key_id: id + 10_000,
        currency: AccountCurrency::Cny,
        status: CreditAccountStatus::Open,
        revision: 0,
        created_at: 1_000,
        updated_at: 1_000,
        closed_at: None,
        projection: CreditProjectionSnapshot {
            credit_account_id: id,
            revision: 1,
            available_amount_picos,
            consumed_amount_picos: 0,
            unknown_exposure_count: 0,
            last_transaction_id: Some(id + 20_000),
            updated_at: 1_000,
        },
    }
}

async fn assert_store_contract(store: Arc<dyn CreditRuntimeStore>, synthetic_ttl: bool) {
    let now = 1_744_000_000_000_i64;
    let positive = account(1, 10);
    assert_eq!(
        store
            .replace_if_newer(CreditRuntimeFacts::from_account(&positive), now)
            .await
            .unwrap(),
        CreditRuntimeReplaceOutcome::Inserted
    );
    assert!(matches!(
        store.admit(1, "lease-1", now).await.unwrap(),
        CreditRuntimeAdmissionOutcome::Admitted(_)
    ));
    assert_eq!(
        store
            .snapshot(1, now)
            .await
            .unwrap()
            .unwrap()
            .in_flight_count,
        1
    );
    store.release(1, "lease-1", now).await.unwrap();
    assert_eq!(
        store
            .snapshot(1, now)
            .await
            .unwrap()
            .unwrap()
            .in_flight_count,
        0
    );
    assert!(matches!(
        store.begin_mutation(1, "mutation-1", now).await.unwrap(),
        CreditRuntimeMutationOutcome::Acquired(_)
    ));
    assert!(matches!(
        store.admit(1, "blocked-by-mutation", now).await.unwrap(),
        CreditRuntimeAdmissionOutcome::MutationBlocked(_)
    ));
    assert!(matches!(
        store.begin_mutation(1, "mutation-2", now).await.unwrap(),
        CreditRuntimeMutationOutcome::Busy(_)
    ));
    store.end_mutation(1, "mutation-1").await.unwrap();
    let admitted_after_mutation = store
        .admit(1, "after-mutation", now)
        .await
        .expect("admission should reopen after mutation");
    assert!(matches!(
        admitted_after_mutation,
        CreditRuntimeAdmissionOutcome::Admitted(_)
    ));
    store.release(1, "after-mutation", now).await.unwrap();
    let (mutation, admission) = tokio::join!(
        store.begin_mutation(1, "atomic-mutation", now),
        store.admit(1, "atomic-admission", now),
    );
    match (mutation.unwrap(), admission.unwrap()) {
        (
            CreditRuntimeMutationOutcome::Acquired(_),
            CreditRuntimeAdmissionOutcome::MutationBlocked(_),
        ) => {
            store.end_mutation(1, "atomic-mutation").await.unwrap();
        }
        (CreditRuntimeMutationOutcome::InFlight(_), CreditRuntimeAdmissionOutcome::Admitted(_)) => {
            store.release(1, "atomic-admission", now).await.unwrap();
        }
        outcomes => panic!("mutation and request admission overlapped: {outcomes:?}"),
    }

    for (id, balance) in [(2, 0), (3, -1)] {
        store
            .replace_if_newer(CreditRuntimeFacts::from_account(&account(id, balance)), now)
            .await
            .unwrap();
        assert!(matches!(
            store.admit(id, "blocked", now).await.unwrap(),
            CreditRuntimeAdmissionOutcome::Exhausted(_)
        ));
    }
    let mut closed = account(4, 10);
    closed.status = CreditAccountStatus::Closed;
    closed.revision = 1;
    closed.closed_at = Some(2_000);
    closed.updated_at = 2_000;
    store
        .replace_if_newer(CreditRuntimeFacts::from_account(&closed), now)
        .await
        .unwrap();
    assert!(matches!(
        store.admit(4, "closed", now).await.unwrap(),
        CreditRuntimeAdmissionOutcome::Closed(_)
    ));

    let mut newer = positive.clone();
    newer.projection.revision = 2;
    newer.projection.available_amount_picos = -50;
    newer.projection.consumed_amount_picos = 60;
    assert_eq!(
        store
            .replace_if_newer(CreditRuntimeFacts::from_account(&newer), now + 1)
            .await
            .unwrap(),
        CreditRuntimeReplaceOutcome::Replaced
    );
    assert_eq!(
        store
            .replace_if_newer(CreditRuntimeFacts::from_account(&positive), now + 2)
            .await
            .unwrap(),
        CreditRuntimeReplaceOutcome::StaleIgnored
    );
    assert_eq!(
        store
            .snapshot(1, now + 2)
            .await
            .unwrap()
            .unwrap()
            .facts
            .available_amount_picos,
        -50
    );
    assert_eq!(
        store
            .replace_if_newer(CreditRuntimeFacts::from_account(&newer), now + 3)
            .await
            .unwrap(),
        CreditRuntimeReplaceOutcome::Refreshed
    );
    let mut conflict = newer.clone();
    conflict.projection.available_amount_picos = 999;
    assert!(matches!(
        store
            .replace_if_newer(CreditRuntimeFacts::from_account(&conflict), now + 4)
            .await,
        Err(CreditRuntimeStoreError::Integrity(_))
    ));

    store
        .replace_if_newer(CreditRuntimeFacts::from_account(&account(5, 1)), now + 5)
        .await
        .unwrap();
    let mut admissions = Vec::new();
    for index in 0..16 {
        let store = Arc::clone(&store);
        admissions.push(tokio::spawn(async move {
            store
                .admit(5, &format!("parity-{index}"), now + 5)
                .await
                .unwrap()
        }));
    }
    for admission in admissions {
        assert!(matches!(
            admission.await.unwrap(),
            CreditRuntimeAdmissionOutcome::Admitted(_)
        ));
    }
    assert_eq!(
        store
            .snapshot(5, now + 5)
            .await
            .unwrap()
            .unwrap()
            .in_flight_count,
        16
    );
    for index in 0..16 {
        store
            .release(5, &format!("parity-{index}"), now + 5)
            .await
            .unwrap();
    }

    if synthetic_ttl {
        assert!(store.snapshot(1, now + 600_006).await.unwrap().is_none());
        assert!(
            store
                .list(None, 100, now + 600_006)
                .await
                .unwrap()
                .is_empty()
        );
    }
}

#[tokio::test]
async fn memory_store_satisfies_credit_runtime_contract() {
    assert_store_contract(Arc::new(MemoryCreditRuntimeStore::default()), true).await;
}

#[tokio::test]
async fn memory_store_admission_is_atomic_under_concurrency() {
    let store: Arc<dyn CreditRuntimeStore> = Arc::new(MemoryCreditRuntimeStore::default());
    let now = 1_744_000_000_000_i64;
    store
        .replace_if_newer(CreditRuntimeFacts::from_account(&account(9, 1)), now)
        .await
        .unwrap();
    let mut tasks = Vec::new();
    for index in 0..32 {
        let store = Arc::clone(&store);
        tasks.push(tokio::spawn(async move {
            store
                .admit(9, &format!("lease-{index}"), now)
                .await
                .unwrap()
        }));
    }
    for task in tasks {
        assert!(matches!(
            task.await.unwrap(),
            CreditRuntimeAdmissionOutcome::Admitted(_)
        ));
    }
    assert_eq!(
        store
            .snapshot(9, now)
            .await
            .unwrap()
            .unwrap()
            .in_flight_count,
        32
    );
    for index in 0..32 {
        store
            .release(9, &format!("lease-{index}"), now)
            .await
            .unwrap();
    }
    assert_eq!(
        store
            .snapshot(9, now)
            .await
            .unwrap()
            .unwrap()
            .in_flight_count,
        0
    );
}

#[derive(Clone)]
struct FakeSource {
    accounts: Arc<Vec<CreditAccountSnapshot>>,
    unavailable: Arc<AtomicBool>,
}

#[async_trait]
impl CreditRuntimeSnapshotSource for FakeSource {
    async fn load_account(&self, account_id: i64) -> Result<Option<CreditAccountSnapshot>, String> {
        if self.unavailable.load(Ordering::Acquire) {
            return Err("database unavailable".to_string());
        }
        Ok(self
            .accounts
            .iter()
            .find(|account| account.id == account_id)
            .cloned())
    }

    async fn list_accounts(
        &self,
        after_account_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<CreditAccountSnapshot>, String> {
        if self.unavailable.load(Ordering::Acquire) {
            return Err("database unavailable".to_string());
        }
        Ok(self
            .accounts
            .iter()
            .filter(|account| account.id > after_account_id.unwrap_or(0))
            .take(limit)
            .cloned()
            .collect())
    }
}

#[tokio::test(start_paused = true)]
async fn supervised_reconciliation_reports_failure_recovery_and_clears_running_on_stop() {
    let unavailable = Arc::new(AtomicBool::new(true));
    let service = Arc::new(CreditRuntimeService::with_source(
        Arc::new(MemoryCreditRuntimeStore::default()),
        Arc::new(FakeSource {
            accounts: Arc::new(Vec::new()),
            unavailable: Arc::clone(&unavailable),
        }),
    ));
    let supervisor = TaskSupervisor::new();
    let reporter = supervisor
        .register(
            TaskId::CreditRuntimeReconciliation,
            TaskId::CreditRuntimeReconciliation.policy(),
            true,
        )
        .unwrap();
    assert!(reporter.entered_run_body());
    let cancellation = tokio_util::sync::CancellationToken::new();
    let worker = tokio::spawn(run_supervised_credit_runtime_reconciliation_worker(
        Arc::clone(&service),
        cancellation.clone(),
        reporter,
    ));

    loop {
        let snapshot = supervisor.snapshot().tasks[TaskId::CreditRuntimeReconciliation.index()];
        if snapshot.state == TaskState::Degraded {
            assert_eq!(
                snapshot.failure_counts.get(TaskFailureCategory::TickFailed),
                1
            );
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(service.reconciliation_health().running);

    unavailable.store(false, Ordering::Release);
    tokio::time::advance(Duration::from_secs(
        super::CREDIT_RUNTIME_RECONCILIATION_INTERVAL_SECONDS,
    ))
    .await;
    loop {
        let snapshot = supervisor.snapshot().tasks[TaskId::CreditRuntimeReconciliation.index()];
        if snapshot.state == TaskState::Running && snapshot.last_success_at.is_some() {
            assert!(snapshot.last_failure_at.is_some());
            break;
        }
        tokio::task::yield_now().await;
    }

    cancellation.cancel();
    worker.await.unwrap();
    assert!(!service.reconciliation_health().running);
}

#[derive(Clone)]
struct UnavailableStore;

#[async_trait]
impl CreditRuntimeStore for UnavailableStore {
    fn backend_name(&self) -> &'static str {
        "unavailable"
    }

    async fn replace_if_newer(
        &self,
        _facts: CreditRuntimeFacts,
        _verified_at: i64,
    ) -> Result<CreditRuntimeReplaceOutcome, CreditRuntimeStoreError> {
        Err(CreditRuntimeStoreError::Unavailable("offline".to_string()))
    }

    async fn admit(
        &self,
        _account_id: i64,
        _lease_id: &str,
        _now_ms: i64,
    ) -> Result<CreditRuntimeAdmissionOutcome, CreditRuntimeStoreError> {
        Err(CreditRuntimeStoreError::Unavailable("offline".to_string()))
    }

    async fn release(
        &self,
        _account_id: i64,
        _lease_id: &str,
        _now_ms: i64,
    ) -> Result<(), CreditRuntimeStoreError> {
        Err(CreditRuntimeStoreError::Unavailable("offline".to_string()))
    }

    async fn begin_mutation(
        &self,
        _account_id: i64,
        _mutation_id: &str,
        _now_ms: i64,
    ) -> Result<CreditRuntimeMutationOutcome, CreditRuntimeStoreError> {
        Err(CreditRuntimeStoreError::Unavailable("offline".to_string()))
    }

    async fn end_mutation(
        &self,
        _account_id: i64,
        _mutation_id: &str,
    ) -> Result<(), CreditRuntimeStoreError> {
        Err(CreditRuntimeStoreError::Unavailable("offline".to_string()))
    }

    async fn snapshot(
        &self,
        _account_id: i64,
        _now_ms: i64,
    ) -> Result<Option<super::CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        Err(CreditRuntimeStoreError::Unavailable("offline".to_string()))
    }

    async fn list(
        &self,
        _after_account_id: Option<i64>,
        _limit: usize,
        _now_ms: i64,
    ) -> Result<Vec<super::CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        Err(CreditRuntimeStoreError::Unavailable("offline".to_string()))
    }
}

#[derive(Clone)]
struct ToggleReplaceStore {
    inner: Arc<MemoryCreditRuntimeStore>,
    fail_replace: Arc<AtomicBool>,
    replace_failure: CreditRuntimeStoreError,
}

#[async_trait]
impl CreditRuntimeStore for ToggleReplaceStore {
    fn backend_name(&self) -> &'static str {
        "toggle-replace"
    }

    async fn replace_if_newer(
        &self,
        facts: CreditRuntimeFacts,
        verified_at: i64,
    ) -> Result<CreditRuntimeReplaceOutcome, CreditRuntimeStoreError> {
        if self.fail_replace.load(Ordering::Acquire) {
            return Err(self.replace_failure.clone());
        }
        self.inner.replace_if_newer(facts, verified_at).await
    }

    async fn admit(
        &self,
        account_id: i64,
        lease_id: &str,
        now_ms: i64,
    ) -> Result<CreditRuntimeAdmissionOutcome, CreditRuntimeStoreError> {
        self.inner.admit(account_id, lease_id, now_ms).await
    }

    async fn release(
        &self,
        account_id: i64,
        lease_id: &str,
        now_ms: i64,
    ) -> Result<(), CreditRuntimeStoreError> {
        self.inner.release(account_id, lease_id, now_ms).await
    }

    async fn begin_mutation(
        &self,
        account_id: i64,
        mutation_id: &str,
        now_ms: i64,
    ) -> Result<CreditRuntimeMutationOutcome, CreditRuntimeStoreError> {
        self.inner
            .begin_mutation(account_id, mutation_id, now_ms)
            .await
    }

    async fn end_mutation(
        &self,
        account_id: i64,
        mutation_id: &str,
    ) -> Result<(), CreditRuntimeStoreError> {
        self.inner.end_mutation(account_id, mutation_id).await
    }

    async fn snapshot(
        &self,
        account_id: i64,
        now_ms: i64,
    ) -> Result<Option<super::CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        self.inner.snapshot(account_id, now_ms).await
    }

    async fn list(
        &self,
        after_account_id: Option<i64>,
        limit: usize,
        now_ms: i64,
    ) -> Result<Vec<super::CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        self.inner.list(after_account_id, limit, now_ms).await
    }
}

#[tokio::test]
async fn service_fallback_and_trusted_cache_fail_closed_contract() {
    let unavailable = Arc::new(AtomicBool::new(false));
    let source = Arc::new(FakeSource {
        accounts: Arc::new(vec![account(20, 10)]),
        unavailable: Arc::clone(&unavailable),
    });
    let service = CreditRuntimeService::with_source(Arc::new(UnavailableStore), source);
    let lease = service
        .admit(20)
        .await
        .expect("Redis outage with DB available must use memory fallback");
    lease.release().await;
    unavailable.store(true, Ordering::Release);
    let trusted = service
        .admit(20)
        .await
        .expect("trusted fallback snapshot must survive DB outage");
    trusted.release().await;

    let empty_service = CreditRuntimeService::with_source(
        Arc::new(UnavailableStore),
        Arc::new(FakeSource {
            accounts: Arc::new(Vec::new()),
            unavailable,
        }),
    );
    assert!(matches!(
        empty_service.admit(20).await,
        Err(CreditAdmissionError::StateUnavailable(_))
    ));
}

#[tokio::test]
async fn trusted_primary_snapshot_admits_while_database_is_unavailable() {
    let primary: Arc<dyn CreditRuntimeStore> = Arc::new(MemoryCreditRuntimeStore::default());
    let now = chrono::Utc::now().timestamp_millis();
    primary
        .replace_if_newer(CreditRuntimeFacts::from_account(&account(21, 10)), now)
        .await
        .unwrap();
    let service = CreditRuntimeService::with_source(
        primary,
        Arc::new(FakeSource {
            accounts: Arc::new(vec![account(21, 10)]),
            unavailable: Arc::new(AtomicBool::new(true)),
        }),
    );
    let lease = service
        .admit(21)
        .await
        .expect("trusted primary cache must admit during DB outage");
    lease.release().await;
}

#[tokio::test]
async fn persisted_credit_snapshot_replaces_projection_without_releasing_in_flight() {
    let before = account(23, 100);
    let service = CreditRuntimeService::with_source(
        Arc::new(MemoryCreditRuntimeStore::default()),
        Arc::new(FakeSource {
            accounts: Arc::new(vec![before.clone()]),
            unavailable: Arc::new(AtomicBool::new(false)),
        }),
    );
    let lease = service.admit(before.id).await.unwrap();
    let mut committed = before.clone();
    committed.projection.revision += 1;
    committed.projection.available_amount_picos = 25;
    committed.projection.consumed_amount_picos = 75;
    committed.projection.last_transaction_id = Some(30_023);
    committed.projection.updated_at += 1;

    service
        .on_request_record_persisted(RequestRecordPersistedContext {
            request_record_id: 1,
            request_id: "credit-post-commit".to_string(),
            api_key_id: committed.api_key_id,
            completed_at: 2_000,
            credit_account: Some(committed.clone()),
            final_error_stage: None,
            response_visibility: cyder_domain::enums::ResponseVisibility::HeadersCommitted,
        })
        .await
        .unwrap();
    let published = service.snapshot(before.id).await.unwrap().unwrap();
    assert_eq!(
        published.facts.revision.projection,
        committed.projection.revision
    );
    assert_eq!(published.facts.available_amount_picos, 25);
    assert_eq!(
        published.in_flight_count, 1,
        "post-commit publication must preserve the live lease until the writer releases it",
    );
    lease.release().await;
    assert_eq!(
        service
            .snapshot(before.id)
            .await
            .unwrap()
            .unwrap()
            .in_flight_count,
        0,
    );
}

#[tokio::test]
async fn post_commit_publish_failure_converges_without_releasing_or_mutating_credit_facts() {
    let before = account(24, 100);
    let mut committed = before.clone();
    committed.projection.revision += 1;
    committed.projection.available_amount_picos = -25;
    committed.projection.consumed_amount_picos = 125;
    committed.projection.unknown_exposure_count = 2;
    committed.projection.last_transaction_id = Some(30_024);
    committed.projection.updated_at += 1;

    let inner = Arc::new(MemoryCreditRuntimeStore::default());
    let now = chrono::Utc::now().timestamp_millis();
    inner
        .replace_if_newer(CreditRuntimeFacts::from_account(&before), now)
        .await
        .unwrap();
    let fail_replace = Arc::new(AtomicBool::new(false));
    let primary = Arc::new(ToggleReplaceStore {
        inner: Arc::clone(&inner),
        fail_replace: Arc::clone(&fail_replace),
        replace_failure: CreditRuntimeStoreError::Integrity(
            "scripted post-commit replace failure".to_string(),
        ),
    });
    let service = CreditRuntimeService::with_source(
        primary,
        Arc::new(FakeSource {
            accounts: Arc::new(vec![committed.clone()]),
            unavailable: Arc::new(AtomicBool::new(false)),
        }),
    );
    let lease = service.admit(before.id).await.unwrap();
    assert_eq!(service.in_flight_count(before.id).await.unwrap(), 1);

    fail_replace.store(true, Ordering::Release);
    assert!(
        service
            .on_request_record_persisted(RequestRecordPersistedContext {
                request_record_id: 1,
                request_id: "credit-post-commit-failure".to_string(),
                api_key_id: committed.api_key_id,
                completed_at: 2_000,
                credit_account: Some(committed.clone()),
                final_error_stage: None,
                response_visibility: cyder_domain::enums::ResponseVisibility::HeadersCommitted,
            })
            .await
            .is_err(),
        "post-commit primary integrity failure must remain observable",
    );
    let stale = service.snapshot(before.id).await.unwrap().unwrap();
    assert_eq!(stale.facts.revision.projection, before.projection.revision);
    assert_eq!(stale.in_flight_count, 1);

    lease.release().await;
    assert_eq!(service.in_flight_count(before.id).await.unwrap(), 0);
    fail_replace.store(false, Ordering::Release);
    let reconciliation = service.reconcile_once().await.unwrap();
    assert_eq!(reconciliation.scanned, 1);
    assert_eq!(reconciliation.repaired, 1);
    assert_eq!(reconciliation.failed, 0);

    let restored = service.snapshot(before.id).await.unwrap().unwrap();
    assert_eq!(
        restored.facts.revision.projection,
        committed.projection.revision
    );
    assert_eq!(restored.facts.available_amount_picos, -25);
    assert_eq!(restored.facts.consumed_amount_picos, 125);
    assert_eq!(restored.facts.unknown_exposure_count, 2);
    assert_eq!(restored.in_flight_count, 0);
}

#[tokio::test]
async fn recovered_primary_cannot_admit_an_older_positive_balance_than_fallback() {
    let before = account(25, 100);
    let mut committed = before.clone();
    committed.projection.revision += 1;
    committed.projection.available_amount_picos = -25;
    committed.projection.consumed_amount_picos = 125;
    committed.projection.last_transaction_id = Some(30_025);
    committed.projection.updated_at += 1;

    let inner = Arc::new(MemoryCreditRuntimeStore::default());
    let now = chrono::Utc::now().timestamp_millis();
    inner
        .replace_if_newer(CreditRuntimeFacts::from_account(&before), now)
        .await
        .unwrap();
    let fail_replace = Arc::new(AtomicBool::new(false));
    let primary = Arc::new(ToggleReplaceStore {
        inner: Arc::clone(&inner),
        fail_replace: Arc::clone(&fail_replace),
        replace_failure: CreditRuntimeStoreError::Unavailable("scripted Redis outage".to_string()),
    });
    let service = CreditRuntimeService::with_source(
        primary,
        Arc::new(FakeSource {
            accounts: Arc::new(vec![committed.clone()]),
            unavailable: Arc::new(AtomicBool::new(false)),
        }),
    );

    let warmup = service.admit(before.id).await.unwrap();
    warmup.release().await;
    fail_replace.store(true, Ordering::Release);
    service
        .publish_snapshot(&committed)
        .await
        .expect("fallback publication must preserve the committed negative balance");

    fail_replace.store(false, Ordering::Release);
    let blocked = service.admit(before.id).await;
    assert!(matches!(
        blocked,
        Err(CreditAdmissionError::Exhausted(snapshot))
            if snapshot.facts.revision.projection == committed.projection.revision
                && snapshot.facts.available_amount_picos == -25
    ));
    assert_eq!(
        service.in_flight_count(before.id).await.unwrap(),
        0,
        "the rejected provisional primary lease must be released",
    );
    let stale_primary = inner.snapshot(before.id, now + 1).await.unwrap().unwrap();
    assert_eq!(
        stale_primary.facts.revision.projection,
        before.projection.revision
    );
    assert_eq!(stale_primary.facts.available_amount_picos, 100);
}

#[tokio::test]
async fn real_database_seeds_a_cache_miss_and_reconciliation_reads_authoritative_page() {
    let database = TestDatabase::new_sqlite_default("r76-credit-runtime-db-seed.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let created = app_state
        .admin()
        .api_key
        .create_api_key(CreateApiKeyPayload {
            name: "runtime-db-seed".to_string(),
            description: None,
            default_action: Some(Action::Allow),
            is_enabled: Some(true),
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            acl_rules: None,
            credit_account: CreateApiKeyCreditAccountPayload {
                currency_code: AccountCurrency::Cny,
                opening_balance_micros: 1,
                replenishment_plan: RequiredNullable(None),
            },
        })
        .await
        .unwrap();
    let isolated = CreditRuntimeService::new(
        Arc::clone(&app_state.database()),
        Arc::new(MemoryCreditRuntimeStore::default()),
    );
    assert!(
        isolated
            .snapshot(created.detail.credit_account.id)
            .await
            .unwrap()
            .is_none()
    );
    let lease = isolated
        .admit(created.detail.credit_account.id)
        .await
        .expect("DB facts must seed a runtime cache miss");
    lease.release().await;
    let result = isolated.reconcile_once().await.unwrap();
    assert_eq!(result.scanned, 1);
    assert_eq!(result.failed, 0);
}

#[tokio::test]
async fn real_database_reconciliation_rebuilds_projection_before_runtime_publish() {
    let database =
        TestDatabase::new_sqlite_default("r76-credit-runtime-projection-rebuild.sqlite").await;
    let app_state = create_test_app_state(database.clone()).await;
    let created = app_state
        .admin()
        .api_key
        .create_api_key(CreateApiKeyPayload {
            name: "runtime-projection-rebuild".to_string(),
            description: None,
            default_action: Some(Action::Allow),
            is_enabled: Some(true),
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            acl_rules: None,
            credit_account: CreateApiKeyCreditAccountPayload {
                currency_code: AccountCurrency::Cny,
                opening_balance_micros: 7,
                replenishment_plan: RequiredNullable(None),
            },
        })
        .await
        .unwrap();
    let expected = CreditAccountRepository::load(&database, created.detail.credit_account.id)
        .await
        .unwrap()
        .unwrap();
    database
        .execute_unbounded_fixture_batch(format!(
            "UPDATE credit_balance_projection
             SET revision = 99,
                 available_amount_picos = -13,
                 consumed_amount_picos = 41,
                 unknown_exposure_count = 5,
                 last_transaction_id = NULL,
                 updated_at = updated_at + 1
             WHERE credit_account_id = {}",
            expected.id
        ))
        .await;
    let corrupt = CreditAccountRepository::audit_projection(&database, expected.id)
        .await
        .unwrap();
    assert!(!corrupt.consistent);
    assert_eq!(corrupt.transaction_count, 1);
    assert_eq!(corrupt.settlement_count, 0);

    let isolated = CreditRuntimeService::new(
        database.runtime(),
        Arc::new(MemoryCreditRuntimeStore::default()),
    );
    let result = isolated.reconcile_once().await.unwrap();
    assert_eq!(result.scanned, 1);
    assert_eq!(result.repaired, 1);
    assert_eq!(result.failed, 0);

    let repaired = CreditAccountRepository::audit_projection(&database, expected.id)
        .await
        .unwrap();
    assert!(repaired.consistent);
    assert_eq!(repaired.transaction_count, 1);
    assert_eq!(repaired.settlement_count, 0);
    assert_eq!(repaired.stored, expected.projection);
    let runtime = isolated.snapshot(expected.id).await.unwrap().unwrap();
    assert_eq!(
        runtime.facts.revision.projection,
        expected.projection.revision
    );
    assert_eq!(
        runtime.facts.available_amount_picos,
        expected.projection.available_amount_picos
    );
    assert_eq!(runtime.facts.consumed_amount_picos, 0);
    assert_eq!(runtime.facts.unknown_exposure_count, 0);
    assert_eq!(runtime.in_flight_count, 0);
}

#[tokio::test]
async fn real_redis_connection_outage_uses_database_seeded_memory_fallback() {
    let database = TestDatabase::new_sqlite_default("r76-credit-runtime-redis-outage.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let created = app_state
        .admin()
        .api_key
        .create_api_key(CreateApiKeyPayload {
            name: "runtime-redis-outage".to_string(),
            description: None,
            default_action: Some(Action::Allow),
            is_enabled: Some(true),
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            acl_rules: None,
            credit_account: CreateApiKeyCreditAccountPayload {
                currency_code: AccountCurrency::Cny,
                opening_balance_micros: 1,
                replenishment_plan: RequiredNullable(None),
            },
        })
        .await
        .unwrap();
    let manager = bb8_redis::RedisConnectionManager::new("redis://127.0.0.1:1").unwrap();
    let unavailable_pool = bb8::Pool::builder()
        .connection_timeout(Duration::from_millis(20))
        .build_unchecked(manager);
    let service = CreditRuntimeService::new(
        Arc::clone(&app_state.database()),
        Arc::new(RedisCreditRuntimeStore::new(
            unavailable_pool,
            "cyder:test:outage:",
        )),
    );
    let lease = service
        .admit(created.detail.credit_account.id)
        .await
        .expect("Redis outage with DB available must admit through fallback");
    lease.release().await;
}

#[tokio::test]
async fn dropped_lease_releases_in_flight_as_cancellation_fallback() {
    let source = Arc::new(FakeSource {
        accounts: Arc::new(vec![account(22, 10)]),
        unavailable: Arc::new(AtomicBool::new(false)),
    });
    let service =
        CreditRuntimeService::with_source(Arc::new(MemoryCreditRuntimeStore::default()), source);
    let lease = service.admit(22).await.unwrap();
    assert_eq!(
        service.snapshot(22).await.unwrap().unwrap().in_flight_count,
        1
    );
    drop(lease);
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if service
                .snapshot(22)
                .await
                .unwrap()
                .is_some_and(|snapshot| snapshot.in_flight_count == 0)
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("Drop fallback must release the runtime lease");
}

#[tokio::test]
async fn reconciliation_pages_exactly_five_hundred_and_restart_drops_in_flight() {
    let mut accounts = (1..=501).map(|id| account(id, 10)).collect::<Vec<_>>();
    accounts[0].projection.available_amount_picos = -17;
    accounts[0].projection.consumed_amount_picos = 91;
    accounts[0].projection.unknown_exposure_count = 3;
    accounts[0].projection.revision = 7;
    accounts[0].projection.last_transaction_id = Some(42_001);
    let accounts = Arc::new(accounts);
    let source = Arc::new(FakeSource {
        accounts,
        unavailable: Arc::new(AtomicBool::new(false)),
    });
    let primary: Arc<dyn CreditRuntimeStore> = Arc::new(MemoryCreditRuntimeStore::default());
    let service = CreditRuntimeService::with_source(Arc::clone(&primary), source.clone());
    let first = service.reconcile_once().await.unwrap();
    assert_eq!(first.scanned, 500);
    assert_eq!(first.repaired, 500);
    let second = service.reconcile_once().await.unwrap();
    assert_eq!(second.scanned, 1);
    assert_eq!(second.repaired, 1);

    let now = chrono::Utc::now().timestamp_millis();
    assert!(matches!(
        primary.admit(2, "restart-lease", now).await.unwrap(),
        CreditRuntimeAdmissionOutcome::Admitted(_)
    ));
    assert_eq!(
        primary
            .snapshot(2, now)
            .await
            .unwrap()
            .unwrap()
            .in_flight_count,
        1
    );
    let restarted: Arc<dyn CreditRuntimeStore> = Arc::new(MemoryCreditRuntimeStore::default());
    assert!(restarted.snapshot(1, now).await.unwrap().is_none());
    let restarted_service = CreditRuntimeService::with_source(Arc::clone(&restarted), source);
    let restored = restarted_service.reconcile_once().await.unwrap();
    assert_eq!(restored.scanned, 500);
    assert_eq!(restored.repaired, 500);
    let snapshot = restarted.snapshot(1, now).await.unwrap().unwrap();
    assert_eq!(snapshot.facts.available_amount_picos, -17);
    assert_eq!(snapshot.facts.consumed_amount_picos, 91);
    assert_eq!(snapshot.facts.unknown_exposure_count, 3);
    assert_eq!(snapshot.facts.revision.projection, 7);
    assert_eq!(snapshot.in_flight_count, 0);
}

#[tokio::test]
async fn redis_store_satisfies_same_contract_when_test_redis_is_available() {
    let Ok(url) = std::env::var("CYDER_TEST_REDIS_URL") else {
        return;
    };
    let manager = bb8_redis::RedisConnectionManager::new(url).unwrap();
    let pool = bb8::Pool::builder()
        .max_size(2)
        .build(manager)
        .await
        .unwrap();
    let prefix = format!("cyder:test:{}:", uuid::Uuid::new_v4());
    let store = Arc::new(RedisCreditRuntimeStore::new(pool.clone(), prefix.clone()));
    assert!(store.namespace_prefix().contains("credit_balance:v1"));
    assert!(!store.namespace_prefix().contains("api_key:v4"));
    assert_store_contract(store, false).await;
    let mut connection = pool.get().await.unwrap();
    let ttl: i64 = bb8_redis::redis::cmd("TTL")
        .arg(format!("{prefix}credit_balance:v1:1:state"))
        .query_async(&mut *connection)
        .await
        .unwrap();
    assert!((599..=600).contains(&ttl));

    let mut persisted = account(601, -33);
    persisted.projection.revision = 8;
    persisted.projection.consumed_amount_picos = 144;
    persisted.projection.unknown_exposure_count = 4;
    persisted.projection.last_transaction_id = Some(42_601);
    let restart_prefix = format!("cyder:test:restart:{}:", uuid::Uuid::new_v4());
    let restarted_store: Arc<dyn CreditRuntimeStore> =
        Arc::new(RedisCreditRuntimeStore::new(pool.clone(), restart_prefix));
    let now = chrono::Utc::now().timestamp_millis();
    assert!(restarted_store.snapshot(601, now).await.unwrap().is_none());
    let restarted = CreditRuntimeService::with_source(
        Arc::clone(&restarted_store),
        Arc::new(FakeSource {
            accounts: Arc::new(vec![persisted]),
            unavailable: Arc::new(AtomicBool::new(false)),
        }),
    );
    let restored = restarted.reconcile_once().await.unwrap();
    assert_eq!(restored.scanned, 1);
    assert_eq!(restored.repaired, 1);
    let snapshot = restarted_store.snapshot(601, now).await.unwrap().unwrap();
    assert_eq!(snapshot.facts.available_amount_picos, -33);
    assert_eq!(snapshot.facts.consumed_amount_picos, 144);
    assert_eq!(snapshot.facts.unknown_exposure_count, 4);
    assert_eq!(snapshot.facts.revision.projection, 8);
    assert_eq!(snapshot.in_flight_count, 0);

    let _: () = bb8_redis::redis::cmd("DEL")
        .arg(format!("{prefix}credit_balance:v1:accounts"))
        .query_async(&mut *connection)
        .await
        .unwrap();
}
