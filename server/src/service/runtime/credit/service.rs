use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use async_trait::async_trait;
use chrono::Utc;
use serde::Serialize;
use thiserror::Error;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::service::lifecycle::{TaskReporter, TaskTickOutcome};
use crate::service::request_evidence::{
    RequestRecordPersistedContext, RequestRecordPersistedSink, RequestRecordPersistedSinkError,
};
use cyder_database::{
    credit_account::{
        CREDIT_RUNTIME_RECONCILIATION_PAGE_LIMIT, CreditAccountRepository, CreditAccountSnapshot,
    },
    runtime::DatabaseRuntime,
    user::{UserAccountSnapshot, UserRepository},
};

use super::{
    memory_store::MemoryCreditRuntimeStore,
    types::{
        CreditRuntimeAdmissionOutcome, CreditRuntimeFacts, CreditRuntimeMutationOutcome,
        CreditRuntimeReplaceOutcome, CreditRuntimeSnapshot, CreditRuntimeStore,
        CreditRuntimeStoreError,
    },
};

pub const CREDIT_RUNTIME_RECONCILIATION_INTERVAL_SECONDS: u64 = 60;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CreditAdmissionError {
    #[error("credit account balance is exhausted")]
    Exhausted(CreditRuntimeSnapshot),
    #[error("credit account is closed")]
    Closed(CreditRuntimeSnapshot),
    #[error("credit account does not exist")]
    AccountNotFound,
    #[error("credit state is unavailable: {0}")]
    StateUnavailable(String),
    #[error("credit state integrity violation: {0}")]
    Integrity(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CreditRuntimeMutationError {
    #[error("credit account has {0} request(s) in flight")]
    InFlight(u32),
    #[error(transparent)]
    Store(#[from] CreditRuntimeStoreError),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CreditRuntimeReconciliationHealth {
    pub running: bool,
    pub last_started_at: Option<i64>,
    pub last_completed_at: Option<i64>,
    pub last_repaired: u16,
    pub last_failed: u16,
    pub last_error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CreditRuntimeReconciliationResult {
    pub scanned: usize,
    pub repaired: u16,
    pub failed: u16,
}

#[async_trait]
pub trait CreditRuntimeSnapshotSource: Send + Sync {
    async fn load_account(&self, account_id: i64) -> Result<Option<CreditRuntimeFacts>, String>;

    async fn list_accounts(
        &self,
        after_account_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<CreditRuntimeFacts>, String>;
}

struct DatabaseCreditRuntimeSnapshotSource {
    database: Arc<DatabaseRuntime>,
}

impl DatabaseCreditRuntimeSnapshotSource {
    async fn verify_projection(
        &self,
        account: UserAccountSnapshot,
    ) -> Result<CreditRuntimeFacts, String> {
        let event =
            CreditAccountRepository::audit_user_projection(&self.database, account.account_id)
                .await
                .map_err(|error| error.to_string())?;
        if event.consistent {
            return CreditRuntimeFacts::from_user_account(&account)
                .map_err(|error| error.to_string());
        }
        crate::warn_event!(
            "credit_runtime.projection_inconsistent",
            credit_account_id = account.account_id,
            transaction_count = event.transaction_count,
            settlement_count = event.settlement_count,
        );
        CreditAccountRepository::rebuild_user_projection(&self.database, account.account_id)
            .await
            .map_err(|error| error.to_string())?;
        let verified =
            CreditAccountRepository::audit_user_projection(&self.database, account.account_id)
                .await
                .map_err(|error| error.to_string())?;
        if !verified.consistent {
            return Err(format!(
                "User Credit Account {} remained inconsistent after projection rebuild",
                account.account_id
            ));
        }
        let fresh = UserRepository::get_by_account_id(&self.database, account.account_id)
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| {
                format!(
                    "User Credit Account {} disappeared after projection rebuild",
                    account.account_id
                )
            })?;
        CreditRuntimeFacts::from_user_account(&fresh).map_err(|error| error.to_string())
    }
}

#[async_trait]
impl CreditRuntimeSnapshotSource for DatabaseCreditRuntimeSnapshotSource {
    async fn load_account(&self, account_id: i64) -> Result<Option<CreditRuntimeFacts>, String> {
        let account = UserRepository::get_by_account_id(&self.database, account_id)
            .await
            .map_err(|error| error.to_string())?;
        match account {
            Some(account) => self.verify_projection(account).await.map(Some),
            None => Ok(None),
        }
    }

    async fn list_accounts(
        &self,
        after_account_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<CreditRuntimeFacts>, String> {
        let accounts =
            UserRepository::list_account_snapshots_after(&self.database, after_account_id, limit)
                .await
                .map_err(|error| error.to_string())?;
        let mut verified = Vec::with_capacity(accounts.len());
        for account in accounts {
            verified.push(self.verify_projection(account).await?);
        }
        Ok(verified)
    }
}

#[derive(Clone)]
pub struct CreditRuntimeService {
    primary: Arc<dyn CreditRuntimeStore>,
    fallback: Arc<MemoryCreditRuntimeStore>,
    source: Arc<dyn CreditRuntimeSnapshotSource>,
    reconciliation_cursor: Arc<Mutex<Option<i64>>>,
    reconciliation_health: Arc<Mutex<CreditRuntimeReconciliationHealth>>,
}

impl CreditRuntimeService {
    pub fn new(database: Arc<DatabaseRuntime>, primary: Arc<dyn CreditRuntimeStore>) -> Self {
        Self::with_source(
            primary,
            Arc::new(DatabaseCreditRuntimeSnapshotSource { database }),
        )
    }

    pub fn with_source(
        primary: Arc<dyn CreditRuntimeStore>,
        source: Arc<dyn CreditRuntimeSnapshotSource>,
    ) -> Self {
        Self {
            primary,
            fallback: Arc::new(MemoryCreditRuntimeStore::default()),
            source,
            reconciliation_cursor: Arc::new(Mutex::new(None)),
            reconciliation_health: Arc::new(Mutex::new(
                CreditRuntimeReconciliationHealth::default(),
            )),
        }
    }

    pub fn primary_backend_name(&self) -> &'static str {
        self.primary.backend_name()
    }

    pub fn reconciliation_health(&self) -> CreditRuntimeReconciliationHealth {
        self.reconciliation_health
            .lock()
            .map(|health| health.clone())
            .unwrap_or_else(|error| CreditRuntimeReconciliationHealth {
                last_error: Some(format!(
                    "credit reconciliation health lock poisoned: {error}"
                )),
                ..CreditRuntimeReconciliationHealth::default()
            })
    }

    pub async fn admit(&self, account_id: i64) -> Result<CreditRuntimeLease, CreditAdmissionError> {
        let now_ms = Utc::now().timestamp_millis();
        let lease_id = Uuid::new_v4().hyphenated().to_string();
        match self.primary.admit(account_id, &lease_id, now_ms).await {
            Ok(CreditRuntimeAdmissionOutcome::Admitted(snapshot)) => {
                let (snapshot, stores) = self
                    .mirror_admission(&snapshot, &lease_id, now_ms, true)
                    .await?;
                return Ok(CreditRuntimeLease::new(snapshot, lease_id, stores));
            }
            Ok(CreditRuntimeAdmissionOutcome::Exhausted(snapshot)) => {
                return Err(CreditAdmissionError::Exhausted(snapshot));
            }
            Ok(CreditRuntimeAdmissionOutcome::Closed(snapshot)) => {
                return Err(CreditAdmissionError::Closed(snapshot));
            }
            Ok(CreditRuntimeAdmissionOutcome::MutationBlocked(_)) => {
                return Err(CreditAdmissionError::StateUnavailable(
                    "credit account identity mutation is in progress".to_string(),
                ));
            }
            Ok(CreditRuntimeAdmissionOutcome::Missing)
            | Ok(CreditRuntimeAdmissionOutcome::Untrusted(_)) => {
                return self
                    .refresh_primary_or_use_fallback(account_id, lease_id, now_ms, None)
                    .await;
            }
            Err(CreditRuntimeStoreError::Integrity(error)) => {
                return self
                    .refresh_primary_or_use_fallback(account_id, lease_id, now_ms, Some(error))
                    .await;
            }
            Err(CreditRuntimeStoreError::Unavailable(primary_error)) => {
                crate::warn_event!(
                    "credit_runtime.primary_unavailable",
                    operation = "admit",
                    backend = self.primary.backend_name(),
                );
                match self.fallback.admit(account_id, &lease_id, now_ms).await {
                    Ok(CreditRuntimeAdmissionOutcome::Admitted(snapshot)) => {
                        return Ok(CreditRuntimeLease::new(
                            snapshot,
                            lease_id,
                            vec![self.fallback.clone()],
                        ));
                    }
                    Ok(CreditRuntimeAdmissionOutcome::Exhausted(snapshot)) => {
                        return Err(CreditAdmissionError::Exhausted(snapshot));
                    }
                    Ok(CreditRuntimeAdmissionOutcome::Closed(snapshot)) => {
                        return Err(CreditAdmissionError::Closed(snapshot));
                    }
                    Ok(CreditRuntimeAdmissionOutcome::MutationBlocked(_)) => {
                        return Err(CreditAdmissionError::StateUnavailable(
                            "credit account identity mutation is in progress".to_string(),
                        ));
                    }
                    Ok(CreditRuntimeAdmissionOutcome::Missing)
                    | Ok(CreditRuntimeAdmissionOutcome::Untrusted(_)) => {
                        return self
                            .seed_and_admit(
                                self.fallback.clone(),
                                account_id,
                                lease_id,
                                now_ms,
                                false,
                            )
                            .await
                            .map_err(|error| match error {
                                CreditAdmissionError::StateUnavailable(database_error) => {
                                    CreditAdmissionError::StateUnavailable(format!(
                                        "primary={primary_error}; database={database_error}"
                                    ))
                                }
                                other => other,
                            });
                    }
                    Err(error) => {
                        return Err(CreditAdmissionError::StateUnavailable(format!(
                            "primary={primary_error}; fallback={error}"
                        )));
                    }
                }
            }
        }
    }

    async fn refresh_primary_or_use_fallback(
        &self,
        account_id: i64,
        lease_id: String,
        now_ms: i64,
        primary_integrity_error: Option<String>,
    ) -> Result<CreditRuntimeLease, CreditAdmissionError> {
        let refresh = self
            .seed_and_admit(
                Arc::clone(&self.primary),
                account_id,
                lease_id.clone(),
                now_ms,
                true,
            )
            .await;
        let refresh_error = match refresh {
            Ok(lease) => return Ok(lease),
            Err(CreditAdmissionError::StateUnavailable(error)) => error,
            Err(CreditAdmissionError::Integrity(error)) => {
                return Err(CreditAdmissionError::Integrity(
                    primary_integrity_error.unwrap_or(error),
                ));
            }
            Err(other) => return Err(other),
        };
        match self.fallback.admit(account_id, &lease_id, now_ms).await {
            Ok(CreditRuntimeAdmissionOutcome::Admitted(snapshot)) => Ok(CreditRuntimeLease::new(
                snapshot,
                lease_id,
                vec![self.fallback.clone()],
            )),
            Ok(CreditRuntimeAdmissionOutcome::Exhausted(snapshot)) => {
                Err(CreditAdmissionError::Exhausted(snapshot))
            }
            Ok(CreditRuntimeAdmissionOutcome::Closed(snapshot)) => {
                Err(CreditAdmissionError::Closed(snapshot))
            }
            Ok(CreditRuntimeAdmissionOutcome::MutationBlocked(_)) => {
                Err(CreditAdmissionError::StateUnavailable(
                    "credit account identity mutation is in progress".to_string(),
                ))
            }
            Ok(CreditRuntimeAdmissionOutcome::Missing)
            | Ok(CreditRuntimeAdmissionOutcome::Untrusted(_)) => {
                Err(CreditAdmissionError::StateUnavailable(refresh_error))
            }
            Err(error) => Err(CreditAdmissionError::StateUnavailable(format!(
                "refresh={refresh_error}; fallback={error}"
            ))),
        }
    }

    async fn seed_and_admit(
        &self,
        store: Arc<dyn CreditRuntimeStore>,
        account_id: i64,
        lease_id: String,
        now_ms: i64,
        mirror_fallback: bool,
    ) -> Result<CreditRuntimeLease, CreditAdmissionError> {
        let account = self
            .source
            .load_account(account_id)
            .await
            .map_err(CreditAdmissionError::StateUnavailable)?
            .ok_or(CreditAdmissionError::AccountNotFound)?;
        let facts = account;
        store
            .replace_if_newer(facts, now_ms)
            .await
            .map_err(map_store_admission_error)?;
        match store.admit(account_id, &lease_id, now_ms).await {
            Ok(CreditRuntimeAdmissionOutcome::Admitted(snapshot)) => {
                let (snapshot, stores) = if mirror_fallback {
                    self.mirror_admission(&snapshot, &lease_id, now_ms, true)
                        .await?
                } else {
                    (snapshot, vec![store])
                };
                Ok(CreditRuntimeLease::new(snapshot, lease_id, stores))
            }
            Ok(CreditRuntimeAdmissionOutcome::Exhausted(snapshot)) => {
                Err(CreditAdmissionError::Exhausted(snapshot))
            }
            Ok(CreditRuntimeAdmissionOutcome::Closed(snapshot)) => {
                Err(CreditAdmissionError::Closed(snapshot))
            }
            Ok(CreditRuntimeAdmissionOutcome::MutationBlocked(_)) => {
                Err(CreditAdmissionError::StateUnavailable(
                    "credit account identity mutation is in progress".to_string(),
                ))
            }
            Ok(CreditRuntimeAdmissionOutcome::Missing)
            | Ok(CreditRuntimeAdmissionOutcome::Untrusted(_)) => {
                Err(CreditAdmissionError::StateUnavailable(
                    "fresh DB credit snapshot was not admissible in runtime store".to_string(),
                ))
            }
            Err(error) => Err(map_store_admission_error(error)),
        }
    }

    async fn mirror_admission(
        &self,
        snapshot: &CreditRuntimeSnapshot,
        lease_id: &str,
        now_ms: i64,
        include_primary: bool,
    ) -> Result<(CreditRuntimeSnapshot, Vec<Arc<dyn CreditRuntimeStore>>), CreditAdmissionError>
    {
        let mut stores = Vec::<Arc<dyn CreditRuntimeStore>>::new();
        if include_primary {
            stores.push(Arc::clone(&self.primary));
        }
        if let Err(error) = self
            .fallback
            .replace_if_newer(snapshot.facts.clone(), snapshot.verified_at)
            .await
        {
            release_all(snapshot.facts.account_id, lease_id, &stores).await;
            return Err(map_store_admission_error(error));
        }
        match self
            .fallback
            .admit(snapshot.facts.account_id, lease_id, now_ms)
            .await
        {
            Ok(CreditRuntimeAdmissionOutcome::Admitted(authoritative)) => {
                stores.push(self.fallback.clone());
                Ok((authoritative, stores))
            }
            Ok(CreditRuntimeAdmissionOutcome::Exhausted(authoritative)) => {
                release_all(snapshot.facts.account_id, lease_id, &stores).await;
                Err(CreditAdmissionError::Exhausted(authoritative))
            }
            Ok(CreditRuntimeAdmissionOutcome::Closed(authoritative)) => {
                release_all(snapshot.facts.account_id, lease_id, &stores).await;
                Err(CreditAdmissionError::Closed(authoritative))
            }
            Ok(CreditRuntimeAdmissionOutcome::MutationBlocked(_)) => {
                release_all(snapshot.facts.account_id, lease_id, &stores).await;
                Err(CreditAdmissionError::StateUnavailable(
                    "credit account identity mutation is in progress".to_string(),
                ))
            }
            Ok(CreditRuntimeAdmissionOutcome::Missing)
            | Ok(CreditRuntimeAdmissionOutcome::Untrusted(_)) => {
                release_all(snapshot.facts.account_id, lease_id, &stores).await;
                Err(CreditAdmissionError::StateUnavailable(
                    "mirrored credit runtime state was not admissible".to_string(),
                ))
            }
            Err(error) => {
                release_all(snapshot.facts.account_id, lease_id, &stores).await;
                Err(map_store_admission_error(error))
            }
        }
    }

    pub async fn publish_snapshot(
        &self,
        account: &CreditAccountSnapshot,
    ) -> Result<CreditRuntimeReplaceOutcome, CreditRuntimeStoreError> {
        self.publish_facts(CreditRuntimeFacts::from_account(account))
            .await
    }

    pub async fn publish_user_snapshot(
        &self,
        account: &UserAccountSnapshot,
    ) -> Result<CreditRuntimeReplaceOutcome, CreditRuntimeStoreError> {
        self.publish_facts(CreditRuntimeFacts::from_user_account(account)?)
            .await
    }

    async fn publish_facts(
        &self,
        facts: CreditRuntimeFacts,
    ) -> Result<CreditRuntimeReplaceOutcome, CreditRuntimeStoreError> {
        let now_ms = Utc::now().timestamp_millis();
        let fallback_result = self.fallback.replace_if_newer(facts.clone(), now_ms).await;
        match self.primary.replace_if_newer(facts, now_ms).await {
            Ok(outcome) => Ok(outcome),
            Err(CreditRuntimeStoreError::Unavailable(_error)) => {
                crate::warn_event!(
                    "credit_runtime.primary_unavailable",
                    operation = "publish_snapshot",
                    backend = self.primary.backend_name(),
                );
                fallback_result
            }
            Err(error) => Err(error),
        }
    }

    pub async fn publish_account(
        &self,
        account_id: i64,
    ) -> Result<CreditRuntimeReplaceOutcome, CreditRuntimeStoreError> {
        let account = self
            .source
            .load_account(account_id)
            .await
            .map_err(CreditRuntimeStoreError::Unavailable)?
            .ok_or_else(|| {
                CreditRuntimeStoreError::Integrity(format!(
                    "credit account {account_id} disappeared before runtime publish"
                ))
            })?;
        self.publish_facts(account).await
    }

    pub async fn in_flight_count(&self, account_id: i64) -> Result<u32, CreditRuntimeStoreError> {
        let now_ms = Utc::now().timestamp_millis();
        let primary = match self.primary.snapshot(account_id, now_ms).await {
            Ok(snapshot) => snapshot,
            Err(CreditRuntimeStoreError::Unavailable(_)) => {
                return Ok(self
                    .fallback
                    .snapshot(account_id, now_ms)
                    .await?
                    .map(|snapshot| snapshot.in_flight_count)
                    .unwrap_or_default());
            }
            Err(error) => return Err(error),
        };
        let fallback = self.fallback.snapshot(account_id, now_ms).await?;
        Ok(primary
            .map(|snapshot| snapshot.in_flight_count)
            .unwrap_or_default()
            .max(
                fallback
                    .map(|snapshot| snapshot.in_flight_count)
                    .unwrap_or_default(),
            ))
    }

    /// Atomically closes request admission for an account only when every
    /// runtime backend proves that it has no live leases. The returned guard
    /// must span the durable identity mutation and runtime publication.
    pub async fn begin_account_mutation(
        &self,
        account_id: i64,
    ) -> Result<CreditRuntimeAccountMutation, CreditRuntimeMutationError> {
        let now_ms = Utc::now().timestamp_millis();
        let account = self
            .source
            .load_account(account_id)
            .await
            .map_err(|error| {
                CreditRuntimeMutationError::Store(CreditRuntimeStoreError::Unavailable(error))
            })?
            .ok_or_else(|| {
                CreditRuntimeMutationError::Store(CreditRuntimeStoreError::Integrity(format!(
                    "credit account {account_id} disappeared before mutation admission"
                )))
            })?;
        let facts = account;
        self.primary.replace_if_newer(facts.clone(), now_ms).await?;
        self.fallback.replace_if_newer(facts, now_ms).await?;

        let mutation_id = Uuid::new_v4().hyphenated().to_string();
        let primary = self
            .primary
            .begin_mutation(account_id, &mutation_id, now_ms)
            .await?;
        match primary {
            CreditRuntimeMutationOutcome::Acquired(_) => {}
            CreditRuntimeMutationOutcome::InFlight(snapshot) => {
                return Err(CreditRuntimeMutationError::InFlight(
                    snapshot.in_flight_count,
                ));
            }
            CreditRuntimeMutationOutcome::Busy(_) => {
                return Err(CreditRuntimeStoreError::Unavailable(
                    "another credit account identity mutation is in progress".to_string(),
                )
                .into());
            }
            CreditRuntimeMutationOutcome::Missing | CreditRuntimeMutationOutcome::Untrusted(_) => {
                return Err(CreditRuntimeStoreError::Integrity(
                    "fresh credit runtime state was not mutation-ready".to_string(),
                )
                .into());
            }
        }

        let fallback = self
            .fallback
            .begin_mutation(account_id, &mutation_id, now_ms)
            .await;
        let fallback = match fallback {
            Ok(outcome) => outcome,
            Err(error) => {
                let _ = self.primary.end_mutation(account_id, &mutation_id).await;
                return Err(error.into());
            }
        };
        match fallback {
            CreditRuntimeMutationOutcome::Acquired(_) => Ok(CreditRuntimeAccountMutation::new(
                account_id,
                mutation_id,
                vec![Arc::clone(&self.primary), self.fallback.clone()],
            )),
            CreditRuntimeMutationOutcome::InFlight(snapshot) => {
                let _ = self.primary.end_mutation(account_id, &mutation_id).await;
                Err(CreditRuntimeMutationError::InFlight(
                    snapshot.in_flight_count,
                ))
            }
            CreditRuntimeMutationOutcome::Busy(_) => {
                let _ = self.primary.end_mutation(account_id, &mutation_id).await;
                Err(CreditRuntimeStoreError::Unavailable(
                    "another fallback credit identity mutation is in progress".to_string(),
                )
                .into())
            }
            CreditRuntimeMutationOutcome::Missing | CreditRuntimeMutationOutcome::Untrusted(_) => {
                let _ = self.primary.end_mutation(account_id, &mutation_id).await;
                Err(CreditRuntimeStoreError::Integrity(
                    "fresh fallback credit runtime state was not mutation-ready".to_string(),
                )
                .into())
            }
        }
    }

    pub async fn snapshot(
        &self,
        account_id: i64,
    ) -> Result<Option<CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        let now_ms = Utc::now().timestamp_millis();
        match self.primary.snapshot(account_id, now_ms).await {
            Ok(snapshot) => Ok(snapshot),
            Err(CreditRuntimeStoreError::Unavailable(_)) => {
                self.fallback.snapshot(account_id, now_ms).await
            }
            Err(error) => Err(error),
        }
    }

    pub async fn reconcile_once(
        &self,
    ) -> Result<CreditRuntimeReconciliationResult, CreditRuntimeStoreError> {
        let started_at = Utc::now().timestamp_millis();
        if let Ok(mut health) = self.reconciliation_health.lock() {
            health.last_started_at = Some(started_at);
        }
        let cursor = self
            .reconciliation_cursor
            .lock()
            .map_err(|error| {
                CreditRuntimeStoreError::Unavailable(format!(
                    "credit reconciliation cursor lock poisoned: {error}"
                ))
            })?
            .to_owned();
        let accounts = match self
            .source
            .list_accounts(cursor, CREDIT_RUNTIME_RECONCILIATION_PAGE_LIMIT)
            .await
        {
            Ok(accounts) => accounts,
            Err(error) => {
                self.finish_reconciliation(0, 1, Some(error.clone()));
                return Err(CreditRuntimeStoreError::Unavailable(error));
            }
        };
        let mut repaired = 0_u16;
        let mut failed = 0_u16;
        let mut last_error = None;
        for account in &accounts {
            match self.publish_facts(account.clone()).await {
                Ok(
                    CreditRuntimeReplaceOutcome::Inserted | CreditRuntimeReplaceOutcome::Replaced,
                ) => {
                    repaired += 1;
                }
                Ok(
                    CreditRuntimeReplaceOutcome::Refreshed
                    | CreditRuntimeReplaceOutcome::StaleIgnored,
                ) => {}
                Err(error) => {
                    failed += 1;
                    last_error = Some(error.to_string());
                }
            }
        }
        let next_cursor = if accounts.len() == CREDIT_RUNTIME_RECONCILIATION_PAGE_LIMIT {
            accounts.last().map(|account| account.account_id)
        } else {
            None
        };
        *self.reconciliation_cursor.lock().map_err(|error| {
            CreditRuntimeStoreError::Unavailable(format!(
                "credit reconciliation cursor lock poisoned: {error}"
            ))
        })? = next_cursor;
        self.finish_reconciliation(repaired, failed, last_error);
        Ok(CreditRuntimeReconciliationResult {
            scanned: accounts.len(),
            repaired,
            failed,
        })
    }

    fn finish_reconciliation(&self, repaired: u16, failed: u16, last_error: Option<String>) {
        if let Ok(mut health) = self.reconciliation_health.lock() {
            health.last_completed_at = Some(Utc::now().timestamp_millis());
            health.last_repaired = repaired;
            health.last_failed = failed;
            health.last_error = last_error;
        }
    }

    fn set_worker_running(&self, running: bool) {
        if let Ok(mut health) = self.reconciliation_health.lock() {
            health.running = running;
        }
    }
}

#[async_trait]
impl RequestRecordPersistedSink for CreditRuntimeService {
    async fn on_request_record_persisted(
        &self,
        context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError> {
        let result = if let Some(account) = context.user_account.as_ref() {
            self.publish_user_snapshot(account).await
        } else if let Some(account) = context.credit_account.as_ref() {
            self.publish_snapshot(account).await
        } else {
            return Ok(());
        };
        result
            .map(|_| ())
            .map_err(|_| RequestRecordPersistedSinkError::StateSyncFailed)
    }
}

fn map_store_admission_error(error: CreditRuntimeStoreError) -> CreditAdmissionError {
    match error {
        CreditRuntimeStoreError::Unavailable(error) => {
            CreditAdmissionError::StateUnavailable(error)
        }
        CreditRuntimeStoreError::Integrity(error) => CreditAdmissionError::Integrity(error),
    }
}

pub struct CreditRuntimeLease {
    snapshot: CreditRuntimeSnapshot,
    lease_id: String,
    stores: Vec<Arc<dyn CreditRuntimeStore>>,
    released: Arc<AtomicBool>,
}

pub struct CreditRuntimeAccountMutation {
    account_id: i64,
    mutation_id: String,
    stores: Vec<Arc<dyn CreditRuntimeStore>>,
    released: Arc<AtomicBool>,
}

impl CreditRuntimeAccountMutation {
    fn new(account_id: i64, mutation_id: String, stores: Vec<Arc<dyn CreditRuntimeStore>>) -> Self {
        Self {
            account_id,
            mutation_id,
            stores,
            released: Arc::new(AtomicBool::new(false)),
        }
    }

    pub async fn release(self) {
        if self.released.swap(true, Ordering::AcqRel) {
            return;
        }
        end_mutation_all(self.account_id, &self.mutation_id, &self.stores).await;
    }
}

impl Drop for CreditRuntimeAccountMutation {
    fn drop(&mut self) {
        if self.released.swap(true, Ordering::AcqRel) {
            return;
        }
        let account_id = self.account_id;
        let mutation_id = self.mutation_id.clone();
        let stores = self.stores.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                end_mutation_all(account_id, &mutation_id, &stores).await;
            });
        }
    }
}

impl CreditRuntimeLease {
    fn new(
        snapshot: CreditRuntimeSnapshot,
        lease_id: String,
        stores: Vec<Arc<dyn CreditRuntimeStore>>,
    ) -> Self {
        Self {
            snapshot,
            lease_id,
            stores,
            released: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn account_id(&self) -> i64 {
        self.snapshot.facts.account_id
    }

    /// Immutable facts observed by the atomic admission that owns this lease.
    pub fn snapshot(&self) -> &CreditRuntimeSnapshot {
        &self.snapshot
    }

    pub async fn release(self) {
        if self.released.swap(true, Ordering::AcqRel) {
            return;
        }
        release_all(self.account_id(), &self.lease_id, &self.stores).await;
    }
}

impl Drop for CreditRuntimeLease {
    fn drop(&mut self) {
        if self.released.swap(true, Ordering::AcqRel) {
            return;
        }
        let account_id = self.account_id();
        let lease_id = self.lease_id.clone();
        let stores = self.stores.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                release_all(account_id, &lease_id, &stores).await;
            });
        }
    }
}

async fn release_all(account_id: i64, lease_id: &str, stores: &[Arc<dyn CreditRuntimeStore>]) {
    let now_ms = Utc::now().timestamp_millis();
    for store in stores {
        if let Err(_error) = store.release(account_id, lease_id, now_ms).await {
            crate::warn_event!(
                "credit_runtime.lease_release_failed",
                backend = store.backend_name(),
                credit_account_id = account_id,
            );
        }
    }
}

async fn end_mutation_all(
    account_id: i64,
    mutation_id: &str,
    stores: &[Arc<dyn CreditRuntimeStore>],
) {
    for store in stores {
        if let Err(_error) = store.end_mutation(account_id, mutation_id).await {
            crate::warn_event!(
                "credit_runtime.mutation_release_failed",
                backend = store.backend_name(),
                credit_account_id = account_id,
            );
        }
    }
}

pub async fn run_credit_runtime_reconciliation_worker(
    service: Arc<CreditRuntimeService>,
    cancellation: CancellationToken,
) {
    run_credit_runtime_reconciliation_worker_inner(service, cancellation, None).await;
}

pub(crate) async fn run_supervised_credit_runtime_reconciliation_worker(
    service: Arc<CreditRuntimeService>,
    cancellation: CancellationToken,
    reporter: TaskReporter,
) {
    run_credit_runtime_reconciliation_worker_inner(service, cancellation, Some(reporter)).await;
}

async fn run_credit_runtime_reconciliation_worker_inner(
    service: Arc<CreditRuntimeService>,
    cancellation: CancellationToken,
    reporter: Option<TaskReporter>,
) {
    service.set_worker_running(true);
    let _running = CreditRuntimeWorkerRunningGuard(Arc::clone(&service));
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(
        CREDIT_RUNTIME_RECONCILIATION_INTERVAL_SECONDS,
    ));
    loop {
        tokio::select! {
            biased;
            () = cancellation.cancelled() => break,
            _ = interval.tick() => {}
        }
        match service.reconcile_once().await {
            Ok(result) => {
                if let Some(reporter) = &reporter {
                    reporter.report_tick_outcome(if result.failed == 0 {
                        TaskTickOutcome::Succeeded
                    } else {
                        TaskTickOutcome::Failed
                    });
                }
                if result.repaired > 0 || result.failed > 0 {
                    crate::debug_event!(
                        "credit_runtime.reconciliation_completed",
                        scanned = result.scanned,
                        repaired = result.repaired,
                        failed = result.failed,
                    );
                }
            }
            Err(_error) => {
                if let Some(reporter) = &reporter {
                    reporter.report_tick_outcome(TaskTickOutcome::Failed);
                }
                crate::warn_event!("credit_runtime.reconciliation_failed",);
            }
        }
    }
}

struct CreditRuntimeWorkerRunningGuard(Arc<CreditRuntimeService>);

impl Drop for CreditRuntimeWorkerRunningGuard {
    fn drop(&mut self) {
        self.0.set_worker_running(false);
    }
}
