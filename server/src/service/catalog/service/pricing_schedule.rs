//! Single-instance publication fence for reusable pricing schedule timelines.
//!
//! The database owns immutable versions. This runtime state prevents an old
//! in-flight cache fill from becoming trusted after a commit, and fails closed
//! while a publication cannot be synchronized.

use std::sync::{Arc, atomic::Ordering};

use cyder_database::{
    error::PersistenceError,
    pricing_schedule::{PricingSchedulePersistenceError, PricingScheduleRepository},
};
use cyder_domain::cost::pricing_schedule::v2::PricingScheduleAggregateV2;
use thiserror::Error;

use super::CatalogService;

#[derive(Clone)]
pub(super) enum ScheduleCacheState {
    Empty,
    Ready(Arc<PricingScheduleAggregateV2>),
    Mutating,
    Stale,
}

#[derive(Clone)]
pub(super) struct ScheduleCacheEntry {
    pub(super) generation: u64,
    pub(super) state: ScheduleCacheState,
}

#[derive(Debug, Error)]
pub enum PricingScheduleCatalogError {
    #[error("pricing schedule {schedule_id} is not trusted for pricing")]
    Untrusted { schedule_id: i64 },
    #[error("pricing schedule {schedule_id} could not be loaded: {reason}")]
    Load { schedule_id: i64, reason: String },
    #[error("pricing schedule {schedule_id} publication could not be synchronized: {reason}")]
    CommittedSync { schedule_id: i64, reason: String },
}

pub(crate) struct PricingScheduleMutationFence {
    schedule_id: i64,
    generation: u64,
    previous: ScheduleCacheState,
    _write_guard: tokio::sync::OwnedMutexGuard<()>,
    _publication_guard: PricingWriteFence,
}

pub(crate) struct PricingWriteFence {
    generation: Arc<std::sync::atomic::AtomicU64>,
    _guard: tokio::sync::OwnedRwLockWriteGuard<()>,
}

pub(crate) struct AccountingWriteFence {
    generation: Arc<std::sync::atomic::AtomicU64>,
    _pricing: PricingWriteFence,
    _guard: tokio::sync::OwnedRwLockWriteGuard<()>,
}

impl Drop for AccountingWriteFence {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

impl Drop for PricingWriteFence {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
pub(super) struct ScheduleLoadGate {
    pub(super) reached: tokio::sync::Notify,
    pub(super) resume: tokio::sync::Notify,
}

impl CatalogService {
    pub(crate) fn accounting_generation(&self) -> u64 {
        self.accounting_generation.load(Ordering::Acquire)
    }

    pub(crate) async fn begin_accounting_write(&self) -> AccountingWriteFence {
        let guard = Arc::clone(&self.accounting_publication_gate)
            .write_owned()
            .await;
        let pricing = self.begin_pricing_write().await;
        self.accounting_generation.fetch_add(1, Ordering::AcqRel);
        AccountingWriteFence {
            generation: Arc::clone(&self.accounting_generation),
            _pricing: pricing,
            _guard: guard,
        }
    }

    pub(crate) async fn lock_accounting_dispatch(&self) -> tokio::sync::OwnedRwLockReadGuard<()> {
        Arc::clone(&self.accounting_publication_gate)
            .read_owned()
            .await
    }

    pub fn pricing_generation(&self) -> u64 {
        self.pricing_generation.load(Ordering::Acquire)
    }

    /// A write publishes its generation before changing the database. A
    /// cancelled or ambiguous write therefore expires every older snapshot.
    pub(crate) async fn begin_pricing_write(&self) -> PricingWriteFence {
        let guard = Arc::clone(&self.pricing_publication_gate)
            .write_owned()
            .await;
        self.pricing_generation.fetch_add(1, Ordering::AcqRel);
        PricingWriteFence {
            generation: Arc::clone(&self.pricing_generation),
            _guard: guard,
        }
    }

    pub(crate) async fn lock_pricing_dispatch(&self) -> tokio::sync::OwnedRwLockReadGuard<()> {
        Arc::clone(&self.pricing_publication_gate)
            .read_owned()
            .await
    }

    pub(crate) async fn lock_pricing_schedule_reference(
        &self,
        schedule_id: i64,
    ) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut locks = self.pricing_schedule_write_locks.lock().await;
            Arc::clone(
                locks
                    .entry(schedule_id)
                    .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
            )
        };
        lock.lock_owned().await
    }

    pub async fn get_pricing_schedule_timeline(
        &self,
        schedule_id: i64,
        now: i64,
    ) -> Result<(Arc<PricingScheduleAggregateV2>, u64), PricingScheduleCatalogError> {
        let snapshot = {
            let states = self.pricing_schedule_runtime.lock().await;
            match states.get(&schedule_id) {
                Some(ScheduleCacheEntry {
                    generation,
                    state: ScheduleCacheState::Ready(value),
                }) => {
                    return Ok((Arc::clone(value), *generation));
                }
                Some(ScheduleCacheEntry {
                    state: ScheduleCacheState::Mutating | ScheduleCacheState::Stale,
                    ..
                }) => {
                    return Err(PricingScheduleCatalogError::Untrusted { schedule_id });
                }
                Some(entry) => entry.generation,
                None => 0,
            }
        };
        let loaded = PricingScheduleRepository::get(&self.database, schedule_id, now)
            .await
            .map_err(|error| PricingScheduleCatalogError::Load {
                schedule_id,
                reason: error.to_string(),
            })?;
        #[cfg(test)]
        let gate = { self.pricing_schedule_load_gate.lock().await.clone() };
        #[cfg(test)]
        if let Some(gate) = gate {
            gate.reached.notify_one();
            gate.resume.notified().await;
        }
        let value = Arc::new(loaded);
        let mut states = self.pricing_schedule_runtime.lock().await;
        match states.get(&schedule_id) {
            Some(entry) if entry.generation != snapshot => {
                Err(PricingScheduleCatalogError::Untrusted { schedule_id })
            }
            Some(ScheduleCacheEntry {
                state: ScheduleCacheState::Mutating | ScheduleCacheState::Stale,
                ..
            }) => Err(PricingScheduleCatalogError::Untrusted { schedule_id }),
            Some(ScheduleCacheEntry {
                generation,
                state: ScheduleCacheState::Ready(existing),
            }) => Ok((Arc::clone(existing), *generation)),
            _ => {
                states.insert(
                    schedule_id,
                    ScheduleCacheEntry {
                        generation: snapshot,
                        state: ScheduleCacheState::Ready(Arc::clone(&value)),
                    },
                );
                Ok((value, snapshot))
            }
        }
    }

    pub(crate) async fn begin_pricing_schedule_mutation(
        &self,
        schedule_id: i64,
    ) -> PricingScheduleMutationFence {
        let publication_guard = self.begin_pricing_write().await;
        let write_guard = self.lock_pricing_schedule_reference(schedule_id).await;
        let mut states = self.pricing_schedule_runtime.lock().await;
        let previous = states
            .get(&schedule_id)
            .map_or(ScheduleCacheState::Empty, |entry| entry.state.clone());
        let generation = states
            .get(&schedule_id)
            .map_or(1, |entry| entry.generation.saturating_add(1));
        states.insert(
            schedule_id,
            ScheduleCacheEntry {
                generation,
                state: ScheduleCacheState::Mutating,
            },
        );
        PricingScheduleMutationFence {
            schedule_id,
            generation,
            previous,
            _write_guard: write_guard,
            _publication_guard: publication_guard,
        }
    }

    pub(crate) async fn finish_pricing_schedule_mutation_uncommitted(
        &self,
        fence: PricingScheduleMutationFence,
    ) {
        let mut states = self.pricing_schedule_runtime.lock().await;
        states.insert(
            fence.schedule_id,
            ScheduleCacheEntry {
                generation: fence.generation,
                state: fence.previous,
            },
        );
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn fail_pricing_schedule_sync_once_for_test(&self) {
        self.pricing_schedule_sync_failure_once
            .store(true, Ordering::SeqCst);
    }

    pub(crate) async fn finish_pricing_schedule_mutation_committed(
        &self,
        fence: PricingScheduleMutationFence,
        now: i64,
    ) -> Result<u64, PricingScheduleCatalogError> {
        let schedule_id = fence.schedule_id;
        let loaded = PricingScheduleRepository::get(&self.database, schedule_id, now).await;
        #[cfg(feature = "test-support")]
        let loaded = if self
            .pricing_schedule_sync_failure_once
            .swap(false, Ordering::SeqCst)
        {
            Err(PricingSchedulePersistenceError::Persistence(
                PersistenceError::DatabaseFatal(Some(
                    "synthetic schedule publication read failure".into(),
                )),
            ))
        } else {
            loaded
        };

        let mut states = self.pricing_schedule_runtime.lock().await;
        let entry = states
            .get_mut(&schedule_id)
            .expect("schedule mutation state must exist");
        if entry.generation != fence.generation
            || !matches!(entry.state, ScheduleCacheState::Mutating)
        {
            entry.state = ScheduleCacheState::Stale;
            return Err(PricingScheduleCatalogError::CommittedSync {
                schedule_id,
                reason: "publication generation changed unexpectedly".into(),
            });
        }
        let loaded = match loaded {
            Ok(value) => value,
            Err(error) => {
                entry.state = ScheduleCacheState::Stale;
                return Err(PricingScheduleCatalogError::CommittedSync {
                    schedule_id,
                    reason: error.to_string(),
                });
            }
        };
        entry.generation = entry.generation.saturating_add(1);
        entry.state = ScheduleCacheState::Ready(Arc::new(loaded));
        Ok(entry.generation)
    }

    pub(crate) async fn recover_pricing_schedule_after_error(
        &self,
        fence: PricingScheduleMutationFence,
        now: i64,
        error: &PricingSchedulePersistenceError,
    ) {
        // These errors reject the transaction before commit. In particular, a
        // cold cache must remain loadable after a harmless revision conflict.
        // Persistence failures can have an ambiguous commit outcome and still
        // require the conservative recovery below.
        if matches!(
            error,
            PricingSchedulePersistenceError::RevisionConflict
                | PricingSchedulePersistenceError::Inconsistent
                | PricingSchedulePersistenceError::Referenced
        ) {
            self.finish_pricing_schedule_mutation_uncommitted(fence)
                .await;
            return;
        }
        let loaded = PricingScheduleRepository::get(&self.database, fence.schedule_id, now).await;
        let restored = match (&fence.previous, loaded) {
            (ScheduleCacheState::Ready(previous), Ok(current)) if **previous == current => {
                ScheduleCacheState::Ready(Arc::clone(previous))
            }
            (
                ScheduleCacheState::Empty,
                Err(PricingSchedulePersistenceError::Persistence(PersistenceError::DatabaseFatal(
                    Some(message),
                ))),
            ) if message == "Record not found" => ScheduleCacheState::Empty,
            _ => ScheduleCacheState::Stale,
        };
        let mut states = self.pricing_schedule_runtime.lock().await;
        states.insert(
            fence.schedule_id,
            ScheduleCacheEntry {
                generation: fence.generation,
                state: restored,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cyder_database::{TestDatabase, pricing_schedule::PricingScheduleRepository};
    use cyder_domain::cost::pricing_schedule::v2::{
        PricingScheduleAggregateV2, PricingScheduleRootV2, PricingScheduleVersionPlanV2,
        PricingScheduleVersionV2,
    };
    use cyder_domain::cost::pricing_schedule::{
        BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PricingSchedulePayloadV1,
        ValidatedPricingScheduleV1,
    };

    use super::{CatalogService, PricingScheduleCatalogError, ScheduleLoadGate};

    fn payload() -> ValidatedPricingScheduleV1 {
        ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
            timezone: "UTC".into(),
            rules: vec![BaseRuleV1 {
                rule_key: "all".into(),
                name: "All".into(),
                day_kind: BaseDayKindV1::EveryDay,
                intervals: vec![MinuteIntervalV1 {
                    start_minute: 0,
                    end_minute: 1440,
                }],
            }],
            include_dates: vec![],
            exclude_dates: vec![],
        })
        .unwrap()
    }

    async fn seeded() -> (TestDatabase, Arc<CatalogService>) {
        let db = TestDatabase::new_sqlite_phase1_for_test(
            "pricing-schedule-fence.sqlite",
            1_700_000_000_000,
        )
        .await;
        let value = payload();
        PricingScheduleRepository::insert_with_initial_version(
            &db.runtime(),
            PricingScheduleAggregateV2 {
                root: PricingScheduleRootV2 {
                    id: 100,
                    name: "Schedule".into(),
                    description: None,
                    revision: 0,
                    created_at: 1,
                    updated_at: 1,
                    archived_at: None,
                },
                versions: vec![PricingScheduleVersionV2 {
                    id: 101,
                    schedule_id: 100,
                    effective_from: 20,
                    created_at: 1,
                    cancelled_at: None,
                    cancellation_reason: None,
                    schema_version: 1,
                    canonical_payload: value.canonical().into(),
                    payload_digest: value.digest(),
                }],
            },
            10,
        )
        .await
        .unwrap();
        let catalog = Arc::new(CatalogService::new(db.runtime(), true).await);
        (db, catalog)
    }

    #[tokio::test]
    async fn old_fill_cannot_restore_prepublication_timeline() {
        let (db, catalog) = seeded().await;
        let gate = Arc::new(ScheduleLoadGate {
            reached: tokio::sync::Notify::new(),
            resume: tokio::sync::Notify::new(),
        });
        *catalog.pricing_schedule_load_gate.lock().await = Some(Arc::clone(&gate));
        let reader = {
            let catalog = Arc::clone(&catalog);
            tokio::spawn(async move { catalog.get_pricing_schedule_timeline(100, 21).await })
        };
        gate.reached.notified().await;
        let fence = catalog.begin_pricing_schedule_mutation(100).await;
        assert!(matches!(
            catalog.get_pricing_schedule_timeline(100, 21).await,
            Err(PricingScheduleCatalogError::Untrusted { .. })
        ));
        let schedule = PricingScheduleRepository::get(&db.runtime(), 100, 21)
            .await
            .unwrap();
        let plan = schedule.plan_version(0, 102, 30, payload(), 21).unwrap();
        PricingScheduleRepository::commit_version(&db.runtime(), 100, plan, 21)
            .await
            .unwrap();
        assert_eq!(
            catalog
                .finish_pricing_schedule_mutation_committed(fence, 21)
                .await
                .unwrap(),
            2
        );
        *catalog.pricing_schedule_load_gate.lock().await = None;
        gate.resume.notify_one();
        assert!(matches!(
            reader.await.unwrap(),
            Err(PricingScheduleCatalogError::Untrusted { .. })
        ));
        let (current, generation) = catalog
            .get_pricing_schedule_timeline(100, 21)
            .await
            .unwrap();
        assert_eq!(generation, 2);
        assert_eq!(current.versions.len(), 2);
        assert_eq!(catalog.pricing_generation(), 2);
        db.runtime().close_and_drain().await;
    }

    #[tokio::test]
    async fn cold_schedule_remains_available_after_rejected_metadata_update() {
        let (db, catalog) = seeded().await;
        let original = PricingScheduleRepository::get(&db.runtime(), 100, 21)
            .await
            .unwrap();
        let fence = catalog.begin_pricing_schedule_mutation(100).await;
        let mut root = original.root.clone();
        root.name = "Rejected rename".into();
        root.revision = 2;
        root.updated_at = 21;
        let error = PricingScheduleRepository::update_root(&db.runtime(), root, 1, 21)
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            cyder_database::pricing_schedule::PricingSchedulePersistenceError::RevisionConflict
        ));
        catalog
            .recover_pricing_schedule_after_error(fence, 21, &error)
            .await;
        let (restored, generation) = catalog
            .get_pricing_schedule_timeline(100, 21)
            .await
            .unwrap();
        assert_eq!(*restored, original);
        assert_eq!(restored.effective_version(21).unwrap().id, 101);
        assert_eq!(generation, 1);
        assert_eq!(catalog.pricing_generation(), 2);
        db.runtime().close_and_drain().await;
    }

    #[tokio::test]
    async fn cold_schedule_stays_untrusted_after_ambiguous_persistence_failure() {
        let (db, catalog) = seeded().await;
        let fence = catalog.begin_pricing_schedule_mutation(100).await;
        let error = cyder_database::pricing_schedule::PricingSchedulePersistenceError::Persistence(
            cyder_database::error::PersistenceError::DatabaseFatal(Some(
                "unknown commit outcome".into(),
            )),
        );
        catalog
            .recover_pricing_schedule_after_error(fence, 21, &error)
            .await;
        assert!(matches!(
            catalog.get_pricing_schedule_timeline(100, 21).await,
            Err(PricingScheduleCatalogError::Untrusted { .. })
        ));
        db.runtime().close_and_drain().await;
    }

    #[tokio::test]
    async fn failed_commit_restores_trusted_snapshot_and_sync_failure_closes_it() {
        let (db, catalog) = seeded().await;
        let (original, original_generation) = catalog
            .get_pricing_schedule_timeline(100, 21)
            .await
            .unwrap();
        let fence = catalog.begin_pricing_schedule_mutation(100).await;
        let valid_plan = original.plan_version(0, 102, 30, payload(), 21).unwrap();
        let PricingScheduleVersionPlanV2::Create { version, .. } = valid_plan.clone();
        let stale_plan = PricingScheduleVersionPlanV2::Create {
            expected_revision: 1,
            new_revision: 2,
            version,
        };
        let result =
            PricingScheduleRepository::commit_version(&db.runtime(), 100, stale_plan, 21).await;
        let error = result.unwrap_err();
        catalog
            .recover_pricing_schedule_after_error(fence, 21, &error)
            .await;
        let (restored, restored_generation) = catalog
            .get_pricing_schedule_timeline(100, 21)
            .await
            .unwrap();
        assert_eq!(*restored, *original);
        assert_eq!(restored_generation, original_generation + 1);
        assert_eq!(catalog.pricing_generation(), 2);
        let fence = catalog.begin_pricing_schedule_mutation(100).await;
        PricingScheduleRepository::commit_version(&db.runtime(), 100, valid_plan, 21)
            .await
            .unwrap();
        db.runtime().close_and_drain().await;
        assert!(matches!(
            catalog
                .finish_pricing_schedule_mutation_committed(fence, 21)
                .await,
            Err(PricingScheduleCatalogError::CommittedSync { .. })
        ));
        assert!(matches!(
            catalog.get_pricing_schedule_timeline(100, 21).await,
            Err(PricingScheduleCatalogError::Untrusted { .. })
        ));
    }
}
