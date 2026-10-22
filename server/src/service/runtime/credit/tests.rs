use super::*;
use crate::service::lifecycle::{TaskFailureCategory, TaskId, TaskState, TaskSupervisor};
use crate::service::request_evidence::{RequestRecordPersistedContext, RequestRecordPersistedSink};
use async_trait::async_trait;
use cyder_database::{
    TestDatabase, credit_account::v2::WalletRepositoryV2 as Wallets, user::UserAccountSnapshot,
};
use cyder_domain::{
    credit::{
        AccountCurrency, ManagerAmountMicros,
        v2::{CreditWalletV2, WalletAmountsV2},
    },
    enums::CreditAccountStatus,
    user::{UserAdmissionPolicy, UserAdmissionPolicyState, UserRole, UserRoot, UserRootState},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
async fn candidate_user_account(file: &str, opening_micros: i64) -> (TestDatabase, CreditWalletV2) {
    let database = TestDatabase::new_sqlite_default(file).await;
    let amount = ManagerAmountMicros::try_new(opening_micros)
        .unwrap()
        .to_picos()
        .unwrap();
    database.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(11,'runtime_owner','Runtime Owner',TRUE,0,1700000000000,1700000000000,'user',NULL,'00000000-0000-4000-8000-000000000001',0); INSERT INTO credit_account VALUES(11,'CNY',{amount},0,0,0,1700000000000);")).await.unwrap();
    if amount > 0 {
        database.execute_batch(format!("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES(12,11,'OPENING_GRANT',{amount},1700000000000)")).await.unwrap();
    }
    let wallet = Wallets::get(&database, 11).await.unwrap();
    (database, wallet)
}
fn account(user_id: i64, available_amount_picos: i64) -> CreditRuntimeFacts {
    CreditRuntimeFacts {
        user_id,
        currency: AccountCurrency::Cny,
        revision: 1,
        available_amount_picos,
        consumed_amount_picos: 0,
        unknown_exposure_count: 0,
        updated_at: 1000,
    }
}
fn wallet(facts: &CreditRuntimeFacts) -> CreditWalletV2 {
    CreditWalletV2::try_new(
        facts.user_id,
        facts.currency,
        WalletAmountsV2::try_new(
            facts.available_amount_picos,
            facts.consumed_amount_picos,
            facts.unknown_exposure_count,
        )
        .unwrap(),
        facts.revision,
        facts.updated_at,
    )
    .unwrap()
}
fn user_snapshot(facts: &CreditRuntimeFacts) -> UserAccountSnapshot {
    let user = UserRoot::from_state(UserRootState {
        id: facts.user_id,
        username: format!("runtime_{}", facts.user_id),
        nickname: "Runtime".into(),
        role: UserRole::User,
        is_enabled: true,
        revision: 0,
        created_at: 1000,
        updated_at: 1000,
    })
    .unwrap();
    let admission_policy = UserAdmissionPolicy::from_state(UserAdmissionPolicyState {
        user_id: facts.user_id,
        rate_limit_rpm: None,
        max_concurrent_requests: None,
        revision: 0,
        created_at: 1000,
        updated_at: 1000,
    })
    .unwrap();
    UserAccountSnapshot {
        user,
        admission_policy,
        account_id: facts.user_id,
        currency: facts.currency,
        account_status: CreditAccountStatus::Open,
        account_revision: 0,
        account_updated_at: facts.updated_at,
        available_amount_picos: facts.available_amount_picos,
        consumed_amount_picos: facts.consumed_amount_picos,
        unknown_exposure_count: facts.unknown_exposure_count,
        balance_revision: facts.revision,
        balance_updated_at: facts.updated_at,
    }
}
#[tokio::test]
async fn memory_store_satisfies_credit_runtime_contract() {
    super::store_tests::contract(Arc::new(MemoryCreditRuntimeStore::default())).await;
}

#[tokio::test]
async fn memory_store_admission_is_atomic_under_concurrency() {
    let store: Arc<dyn CreditRuntimeStore> = Arc::new(MemoryCreditRuntimeStore::default());
    let now = 1_744_000_000_000_i64;
    store
        .replace_if_newer((account(9, 1)).clone(), now)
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
    accounts: Arc<Vec<CreditRuntimeFacts>>,
    unavailable: Arc<AtomicBool>,
}

#[async_trait]
impl CreditRuntimeSnapshotSource for FakeSource {
    async fn load_user(&self, user_id: i64) -> Result<Option<CreditRuntimeFacts>, String> {
        if self.unavailable.load(Ordering::Acquire) {
            return Err("database unavailable".to_string());
        }
        Ok(self
            .accounts
            .iter()
            .find(|account| account.user_id == user_id)
            .cloned())
    }

    async fn list_users(
        &self,
        after_user_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<CreditRuntimeFacts>, String> {
        if self.unavailable.load(Ordering::Acquire) {
            return Err("database unavailable".to_string());
        }
        Ok(self
            .accounts
            .iter()
            .filter(|account| account.user_id > after_user_id.unwrap_or(0))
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
        _user_id: i64,
        _lease_id: &str,
        _now_ms: i64,
    ) -> Result<CreditRuntimeAdmissionOutcome, CreditRuntimeStoreError> {
        Err(CreditRuntimeStoreError::Unavailable("offline".to_string()))
    }

    async fn release(
        &self,
        _user_id: i64,
        _lease_id: &str,
        _now_ms: i64,
    ) -> Result<(), CreditRuntimeStoreError> {
        Err(CreditRuntimeStoreError::Unavailable("offline".to_string()))
    }

    async fn begin_mutation(
        &self,
        _user_id: i64,
        _mutation_id: &str,
        _now_ms: i64,
    ) -> Result<CreditRuntimeMutationOutcome, CreditRuntimeStoreError> {
        Err(CreditRuntimeStoreError::Unavailable("offline".to_string()))
    }

    async fn end_mutation(
        &self,
        _user_id: i64,
        _mutation_id: &str,
    ) -> Result<(), CreditRuntimeStoreError> {
        Err(CreditRuntimeStoreError::Unavailable("offline".to_string()))
    }

    async fn snapshot(
        &self,
        _user_id: i64,
        _now_ms: i64,
    ) -> Result<Option<super::CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        Err(CreditRuntimeStoreError::Unavailable("offline".to_string()))
    }

    async fn list(
        &self,
        _after_user_id: Option<i64>,
        _limit: usize,
        _now_ms: i64,
    ) -> Result<Vec<super::CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        Err(CreditRuntimeStoreError::Unavailable("offline".to_string()))
    }
}

#[derive(Clone)]
struct ToggleReplaceStore {
    inner: Arc<dyn CreditRuntimeStore>,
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
        user_id: i64,
        lease_id: &str,
        now_ms: i64,
    ) -> Result<CreditRuntimeAdmissionOutcome, CreditRuntimeStoreError> {
        self.inner.admit(user_id, lease_id, now_ms).await
    }

    async fn release(
        &self,
        user_id: i64,
        lease_id: &str,
        now_ms: i64,
    ) -> Result<(), CreditRuntimeStoreError> {
        self.inner.release(user_id, lease_id, now_ms).await
    }

    async fn begin_mutation(
        &self,
        user_id: i64,
        mutation_id: &str,
        now_ms: i64,
    ) -> Result<CreditRuntimeMutationOutcome, CreditRuntimeStoreError> {
        self.inner
            .begin_mutation(user_id, mutation_id, now_ms)
            .await
    }

    async fn end_mutation(
        &self,
        user_id: i64,
        mutation_id: &str,
    ) -> Result<(), CreditRuntimeStoreError> {
        self.inner.end_mutation(user_id, mutation_id).await
    }

    async fn snapshot(
        &self,
        user_id: i64,
        now_ms: i64,
    ) -> Result<Option<super::CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        self.inner.snapshot(user_id, now_ms).await
    }

    async fn list(
        &self,
        after_user_id: Option<i64>,
        limit: usize,
        now_ms: i64,
    ) -> Result<Vec<super::CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        self.inner.list(after_user_id, limit, now_ms).await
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
        .replace_if_newer((account(21, 10)).clone(), now)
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
    let lease = service.admit(before.user_id).await.unwrap();
    let mut committed = before.clone();
    committed.revision += 1;
    committed.available_amount_picos = 25;
    committed.consumed_amount_picos = 75;
    committed.updated_at += 1;

    service
        .on_request_record_persisted(RequestRecordPersistedContext {
            request_record_id: 1,
            request_id: "credit-post-commit".to_string(),
            api_key_id: 10_000 + committed.user_id,
            completed_at: 2_000,
            credit_account: None,
            user_account: Some(user_snapshot(&committed)),
            native_wallet: None,
            final_error_stage: None,
            response_visibility: cyder_domain::enums::ResponseVisibility::HeadersCommitted,
        })
        .await
        .unwrap();
    let published = service.snapshot(before.user_id).await.unwrap().unwrap();
    assert_eq!(published.facts.revision, committed.revision);
    assert_eq!(published.facts.available_amount_picos, 25);
    assert_eq!(
        published.in_flight_count, 1,
        "post-commit publication must preserve the live lease until the writer releases it",
    );
    lease.release().await;
    assert_eq!(
        service
            .snapshot(before.user_id)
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
    committed.revision += 1;
    committed.available_amount_picos = -25;
    committed.consumed_amount_picos = 125;
    committed.unknown_exposure_count = 2;
    committed.updated_at += 1;

    let inner = Arc::new(MemoryCreditRuntimeStore::default());
    let now = chrono::Utc::now().timestamp_millis();
    inner.replace_if_newer((before).clone(), now).await.unwrap();
    let fail_replace = Arc::new(AtomicBool::new(false));
    let primary = Arc::new(ToggleReplaceStore {
        inner: inner.clone(),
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
    let lease = service.admit(before.user_id).await.unwrap();
    assert_eq!(service.in_flight_count(before.user_id).await.unwrap(), 1);

    fail_replace.store(true, Ordering::Release);
    assert!(
        service
            .on_request_record_persisted(RequestRecordPersistedContext {
                request_record_id: 1,
                request_id: "credit-post-commit-failure".to_string(),
                api_key_id: 10_000 + committed.user_id,
                completed_at: 2_000,
                credit_account: None,
                user_account: Some(user_snapshot(&committed)),
                native_wallet: None,
                final_error_stage: None,
                response_visibility: cyder_domain::enums::ResponseVisibility::HeadersCommitted,
            })
            .await
            .is_err(),
        "post-commit primary integrity failure must remain observable",
    );
    let stale = service.snapshot(before.user_id).await.unwrap().unwrap();
    assert_eq!(stale.facts.revision, before.revision);
    assert_eq!(stale.in_flight_count, 1);

    lease.release().await;
    assert_eq!(service.in_flight_count(before.user_id).await.unwrap(), 0);
    fail_replace.store(false, Ordering::Release);
    let reconciliation = service.reconcile_once().await.unwrap();
    assert_eq!(reconciliation.scanned, 1);
    assert_eq!(reconciliation.repaired, 1);
    assert_eq!(reconciliation.failed, 0);

    let restored = service.snapshot(before.user_id).await.unwrap().unwrap();
    assert_eq!(restored.facts.revision, committed.revision);
    assert_eq!(restored.facts.available_amount_picos, -25);
    assert_eq!(restored.facts.consumed_amount_picos, 125);
    assert_eq!(restored.facts.unknown_exposure_count, 2);
    assert_eq!(restored.in_flight_count, 0);
}

#[tokio::test]
async fn recovered_primary_cannot_admit_an_older_positive_balance_than_fallback() {
    let before = account(25, 100);
    let mut committed = before.clone();
    committed.revision += 1;
    committed.available_amount_picos = -25;
    committed.consumed_amount_picos = 125;
    committed.updated_at += 1;

    let inner = Arc::new(MemoryCreditRuntimeStore::default());
    let now = chrono::Utc::now().timestamp_millis();
    inner.replace_if_newer((before).clone(), now).await.unwrap();
    let fail_replace = Arc::new(AtomicBool::new(false));
    let primary = Arc::new(ToggleReplaceStore {
        inner: inner.clone(),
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

    let warmup = service.admit(before.user_id).await.unwrap();
    warmup.release().await;
    fail_replace.store(true, Ordering::Release);
    service
        .publish_wallet(&wallet(&committed))
        .await
        .expect("fallback publication must preserve the committed negative balance");

    fail_replace.store(false, Ordering::Release);
    let blocked = service.admit(before.user_id).await;
    assert!(matches!(
        blocked,
        Err(CreditAdmissionError::Exhausted(snapshot))
            if snapshot.facts.revision == committed.revision
                && snapshot.facts.available_amount_picos == -25
    ));
    assert_eq!(
        service.in_flight_count(before.user_id).await.unwrap(),
        0,
        "the rejected provisional primary lease must be released",
    );
    let stale_primary = inner
        .snapshot(before.user_id, now + 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stale_primary.facts.revision, before.revision);
    assert_eq!(stale_primary.facts.available_amount_picos, 100);
}

#[tokio::test]
async fn real_database_seeds_a_cache_miss_and_reconciliation_reads_authoritative_page() {
    let (database, account) = candidate_user_account("r102-credit-runtime-db-seed.sqlite", 1).await;
    let isolated = CreditRuntimeService::new(
        database.runtime(),
        Arc::new(MemoryCreditRuntimeStore::default()),
    );
    assert!(
        isolated
            .snapshot(account.user_id())
            .await
            .unwrap()
            .is_none()
    );
    let lease = isolated
        .admit(account.user_id())
        .await
        .expect("DB facts must seed a runtime cache miss");
    lease.release().await;
    let result = isolated.reconcile_once().await.unwrap();
    assert_eq!(result.scanned, 1);
    assert_eq!(result.failed, 0);
}

#[tokio::test]
async fn real_database_reconciliation_rebuilds_projection_before_runtime_publish() {
    let (database, expected) = candidate_user_account("runtime-native-rebuild.sqlite", 7).await;
    let user = expected.user_id();
    database.execute_batch(format!("UPDATE credit_account SET revision=99,available_amount_picos=-13,consumed_amount_picos=41,unknown_exposure_count=5,updated_at=updated_at+1 WHERE user_id={user}")).await.unwrap();
    let corrupt = Wallets::audit(&database, user, chrono::Utc::now().timestamp_millis())
        .await
        .unwrap();
    assert!(corrupt.changed);
    assert_eq!(corrupt.transaction_count, 1);
    assert_eq!(corrupt.request_count, 0);
    let isolated = CreditRuntimeService::new(
        database.runtime(),
        Arc::new(MemoryCreditRuntimeStore::default()),
    );
    let result = isolated.reconcile_once().await.unwrap();
    assert_eq!(result.scanned, 1);
    assert_eq!(result.repaired, 1);
    assert_eq!(result.failed, 0);
    let repaired = Wallets::get(&database, user).await.unwrap();
    assert_eq!(repaired.amounts(), expected.amounts());
    assert_eq!(
        repaired.revision(),
        100,
        "repair increments current99; never replaces revision with ledger count"
    );
    let runtime = isolated.snapshot(user).await.unwrap().unwrap();
    assert_eq!(runtime.facts, CreditRuntimeFacts::from_wallet(&repaired));
    assert_eq!(runtime.in_flight_count, 0);
}

#[tokio::test]
async fn real_redis_connection_outage_uses_database_seeded_memory_fallback() {
    let (database, account) =
        candidate_user_account("r102-credit-runtime-redis-outage.sqlite", 1).await;
    let manager = bb8_redis::RedisConnectionManager::new("redis://127.0.0.1:1").unwrap();
    let unavailable_pool = bb8::Pool::builder()
        .connection_timeout(Duration::from_millis(20))
        .build_unchecked(manager);
    let service = CreditRuntimeService::new(
        database.runtime(),
        Arc::new(RedisCreditRuntimeStore::new(
            unavailable_pool,
            "cyder:test:outage:",
        )),
    );
    let lease = service
        .admit(account.user_id())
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
    accounts[0].available_amount_picos = -17;
    accounts[0].consumed_amount_picos = 91;
    accounts[0].unknown_exposure_count = 3;
    accounts[0].revision = 7;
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
    assert_eq!(snapshot.facts.revision, 7);
    assert_eq!(snapshot.in_flight_count, 0);
}

#[tokio::test]
#[ignore = "requires explicit dedicated phase2 Redis7"]
async fn redis_store_satisfies_same_contract_when_test_redis_is_available() {
    let (pool, prefix) = super::store_tests::redis().await;
    let (database, expected) = candidate_user_account("runtime-redis-restart.sqlite", 1).await;
    let primary = Arc::new(RedisCreditRuntimeStore::new(pool.clone(), prefix.clone()));
    let first = CreditRuntimeService::new(database.runtime(), primary.clone());
    let lease = first.admit(expected.user_id()).await.unwrap();
    assert_eq!(first.in_flight_count(expected.user_id()).await.unwrap(), 1);
    lease.release().await;
    drop(first);
    // An expired owned state needs DB reseeding; no other prefix is touched.
    let mut connection = pool.get().await.unwrap();
    let _: usize = bb8_redis::redis::cmd("DEL")
        .arg(format!(
            "{prefix}credit_balance:v3:{}:state",
            expected.user_id()
        ))
        .query_async(&mut *connection)
        .await
        .unwrap();
    drop(connection);
    let restarted = CreditRuntimeService::new(database.runtime(), primary);
    assert!(
        restarted
            .snapshot(expected.user_id())
            .await
            .unwrap()
            .is_none()
    );
    let lease = restarted.admit(expected.user_id()).await.unwrap();
    assert_eq!(
        lease.snapshot().facts,
        CreditRuntimeFacts::from_wallet(&expected)
    );
    lease.release().await;
    assert_eq!(
        restarted.in_flight_count(expected.user_id()).await.unwrap(),
        0
    );
    assert_eq!(
        Wallets::get(&database, expected.user_id()).await.unwrap(),
        expected
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires explicit dedicated phase2 Redis7"]
async fn redis_post_commit_outage_repairs_cache_without_repeating_wallet_adjustment() {
    let (pool, prefix) = super::store_tests::redis().await;
    let (database, before) = candidate_user_account("runtime-real-post-commit.sqlite", 1).await;
    let user = before.user_id();
    let inner = Arc::new(RedisCreditRuntimeStore::new(pool, prefix));
    let unavailable = Arc::new(AtomicBool::new(false));
    let primary = Arc::new(ToggleReplaceStore {
        inner: inner.clone(),
        fail_replace: unavailable.clone(),
        replace_failure: CreditRuntimeStoreError::Unavailable(
            "scripted post-commit Redis publication failure".into(),
        ),
    });
    let service = CreditRuntimeService::new(database.runtime(), primary);
    let warm = service.admit(user).await.unwrap();
    warm.release().await;
    let operation = uuid::Uuid::new_v4();
    let request = cyder_database::credit_account::v2::WalletAdjustmentInputV2 {
        user_id: user,
        operation_id: operation,
        operation: cyder_domain::credit::CreditAdjustmentOperation::Deduct,
        amount: ManagerAmountMicros::try_new(2).unwrap(),
        reason: "native post-commit fixture".into(),
        created_at: 1_700_000_000_001,
    };
    Wallets::adjust(&database, request.clone()).await.unwrap();
    let committed = Wallets::get(&database, user).await.unwrap();
    assert_eq!(committed.amounts().available(), -1_000_000);
    unavailable.store(true, Ordering::Release);
    service.publish_wallet(&committed).await.unwrap();
    assert_eq!(
        inner
            .snapshot(user, chrono::Utc::now().timestamp_millis())
            .await
            .unwrap()
            .unwrap()
            .facts
            .revision,
        before.revision()
    );
    unavailable.store(false, Ordering::Release);
    assert!(matches!(
        service.admit(user).await,
        Err(CreditAdmissionError::Exhausted(_))
    ));
    assert_eq!(service.in_flight_count(user).await.unwrap(), 0);
    service.reconcile_once().await.unwrap();
    let actual = service.snapshot(user).await.unwrap().unwrap();
    assert_eq!(actual.facts, CreditRuntimeFacts::from_wallet(&committed));
    assert_eq!(Wallets::get(&database, user).await.unwrap(), committed);
    let replay = Wallets::adjust(&database, request).await.unwrap();
    assert!(!replay.created);
    let audit = Wallets::audit(&database, user, chrono::Utc::now().timestamp_millis())
        .await
        .unwrap();
    assert!(!audit.changed);
    assert_eq!(audit.transaction_count, 2);
    assert_eq!(audit.request_count, 0);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn obsolete_account_metadata_cannot_reorder_or_close_a_user_wallet() {
    let initial = account(77, 1);
    let mut dto = user_snapshot(&initial);
    dto.account_id = i64::MAX;
    dto.account_revision = i64::MAX;
    dto.account_status = CreditAccountStatus::Closed;
    dto.account_updated_at = 5000;
    assert_eq!(
        CreditRuntimeFacts::from_user_account(&dto).unwrap(),
        initial
    );
    let source = Arc::new(FakeSource {
        accounts: Arc::new(vec![initial.clone()]),
        unavailable: Arc::new(AtomicBool::new(false)),
    });
    let service =
        CreditRuntimeService::with_source(Arc::new(MemoryCreditRuntimeStore::default()), source);
    service.publish_wallet(&wallet(&initial)).await.unwrap();
    service.publish_user_snapshot(&dto).await.unwrap();
    let lease = service.admit(initial.user_id).await.unwrap();
    assert_eq!(lease.user_id(), 77);
    assert_eq!(lease.snapshot().facts, initial);
    lease.release().await;
}
