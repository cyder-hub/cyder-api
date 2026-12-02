//! One process-owned USD/CNY publication boundary; CNY is the closed quote index.
use cyder_domain::fx::{FxControlState, FxRateFact};
use std::{future::Future, sync::Mutex};
use tokio::{
    sync::{RwLock, oneshot},
    task::JoinHandle,
    time::Instant,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FxSnapshotError {
    #[error("FX state is unavailable")]
    Unavailable,
    #[error("no current USD/CNY fact exists")]
    Missing,
    #[error("current FX fact is newer than the process clock")]
    ClockRollback,
}
#[derive(Clone, Copy, Debug, thiserror::Error)]
pub(super) enum FxOperationError {
    #[error("FX control is shutting down")]
    Closed,
    #[error("FX owned operation did not return")]
    Interrupted,
}
struct Operations {
    accepting: bool,
    publication_allowed: bool,
    tasks: Vec<JoinHandle<()>>,
}
pub(super) struct FxCoordination {
    pub(super) published: RwLock<Option<FxControlState>>,
    operations: Mutex<Operations>,
}
impl Default for FxCoordination {
    fn default() -> Self {
        Self {
            published: RwLock::new(None),
            operations: Mutex::new(Operations {
                accepting: true,
                publication_allowed: true,
                tasks: Vec::new(),
            }),
        }
    }
}
impl FxCoordination {
    pub(super) async fn owned<T: Send + 'static>(
        &self,
        future: impl Future<Output = T> + Send + 'static,
    ) -> Result<T, FxOperationError> {
        let (send, receive) = oneshot::channel();
        {
            let mut operations = self
                .operations
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if !operations.accepting {
                return Err(FxOperationError::Closed);
            }
            operations.tasks.retain(|task| !task.is_finished());
            operations.tasks.push(tokio::spawn(async move {
                let _ = send.send(future.await);
            }));
        }
        receive.await.map_err(|_| FxOperationError::Interrupted)
    }
    pub(super) fn publish(
        &self,
        slot: &mut Option<FxControlState>,
        state: Option<FxControlState>,
    ) -> Result<(), FxOperationError> {
        let operations = self
            .operations
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if !operations.publication_allowed {
            return Err(FxOperationError::Closed);
        }
        *slot = state;
        Ok(())
    }
    pub(super) async fn freeze(
        &self,
        clock: impl FnOnce() -> i64,
    ) -> Result<(i64, FxRateFact), FxSnapshotError> {
        let published = self.published.read().await;
        let at = clock();
        let control = published.as_ref().ok_or(FxSnapshotError::Unavailable)?;
        let fact = control.current().ok_or(FxSnapshotError::Missing)?;
        if at < fact.effective_at() {
            return Err(FxSnapshotError::ClockRollback);
        }
        Ok((at, fact.clone()))
    }
    pub(super) fn stop_writes(&self) {
        self.operations
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .accepting = false;
    }
    pub(super) async fn close_and_drain_until(&self, deadline: Instant) -> bool {
        let tasks = {
            let mut operations = self
                .operations
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            operations.accepting = false;
            std::mem::take(&mut operations.tasks)
        };
        let mut tasks = tasks.into_iter();
        while let Some(mut task) = tasks.next() {
            if tokio::time::timeout_at(deadline, &mut task).await.is_err() {
                let mut operations = self
                    .operations
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                // This synchronous fence precedes DB drain, even when a DB job outlives its waiter.
                operations.publication_allowed = false;
                task.abort();
                operations.tasks.push(task);
                for task in tasks {
                    task.abort();
                    operations.tasks.push(task);
                }
                return false;
            }
        }
        self.operations
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .publication_allowed = false;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::fx::{FxFactCandidate, FxRatio};
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };
    fn control(at: i64) -> FxControlState {
        let state = FxControlState::new_installation(1).unwrap();
        FxControlState::try_new(
            state.setting(),
            Some(
                FxRateFact::try_new(
                    10,
                    FxFactCandidate::manual(FxRatio::try_new(7, 1).unwrap(), None).unwrap(),
                    at,
                )
                .unwrap(),
            ),
        )
        .unwrap()
    }
    #[tokio::test]
    async fn absent_untrusted_and_future_facts_are_distinct_and_clock_recovery_reuses_the_same_fact()
     {
        let owner = FxCoordination::default();
        assert_eq!(owner.freeze(|| 1).await, Err(FxSnapshotError::Unavailable));
        *owner.published.write().await = Some(FxControlState::new_installation(1).unwrap());
        assert_eq!(owner.freeze(|| 1).await, Err(FxSnapshotError::Missing));
        *owner.published.write().await = Some(control(20));
        assert_eq!(
            owner.freeze(|| 19).await,
            Err(FxSnapshotError::ClockRollback)
        );
        let frozen = owner.freeze(|| 20).await.unwrap();
        assert_eq!(frozen.0, 20);
        assert_eq!(frozen.1.id(), 10);
        assert_eq!(owner.freeze(|| 21).await.unwrap().1, frozen.1);
    }
    #[tokio::test]
    async fn freeze_samples_the_clock_after_publication_lock_and_obeys_the_lookup_timeout() {
        use std::sync::atomic::AtomicI64;
        let owner = Arc::new(FxCoordination::default());
        let mut writer = owner.published.write().await;
        let sampled = Arc::new(AtomicBool::new(false));
        let clock = Arc::new(AtomicI64::new(20));
        assert!(
            tokio::time::timeout(Duration::from_millis(1), owner.freeze(|| 20))
                .await
                .is_err()
        );
        let request = tokio::spawn({
            let owner = owner.clone();
            let sampled = sampled.clone();
            let clock = clock.clone();
            async move {
                owner
                    .freeze(|| {
                        sampled.store(true, Ordering::SeqCst);
                        clock.load(Ordering::SeqCst)
                    })
                    .await
            }
        });
        tokio::task::yield_now().await;
        assert!(!sampled.load(Ordering::SeqCst));
        clock.store(30, Ordering::SeqCst);
        *writer = Some(control(20));
        drop(writer);
        let (at, fact) = request.await.unwrap().unwrap();
        assert_eq!(at, 30);
        assert_eq!(fact.effective_at(), 20);
    }
    #[tokio::test]
    async fn cancelled_caller_does_not_drop_owned_publication_and_shutdown_waits_for_it() {
        let owner = Arc::new(FxCoordination::default());
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let waiter = tokio::spawn({
            let owner = owner.clone();
            let entered = entered.clone();
            let release = release.clone();
            async move {
                let publish = owner.clone();
                owner
                    .owned(async move {
                        entered.notify_one();
                        release.notified().await;
                        publish
                            .publish(&mut *publish.published.write().await, Some(control(20)))
                            .unwrap();
                    })
                    .await
                    .unwrap();
            }
        });
        entered.notified().await;
        waiter.abort();
        assert!(waiter.await.unwrap_err().is_cancelled());
        let drain = tokio::spawn({
            let owner = owner.clone();
            async move {
                owner
                    .close_and_drain_until(Instant::now() + Duration::from_secs(2))
                    .await
            }
        });
        assert!(!drain.is_finished());
        release.notify_one();
        assert!(drain.await.unwrap());
        assert_eq!(owner.freeze(|| 21).await.unwrap().1.id(), 10);
        assert!(matches!(
            owner.owned(async {}).await,
            Err(FxOperationError::Closed)
        ));
    }
    #[tokio::test]
    async fn expired_drain_aborts_owned_work_and_closes_the_publication_fence_before_db_drain() {
        let owner = Arc::new(FxCoordination::default());
        let entered = Arc::new(tokio::sync::Notify::new());
        let finished = Arc::new(AtomicBool::new(false));
        let waiter = tokio::spawn({
            let owner = owner.clone();
            let entered = entered.clone();
            let finished = finished.clone();
            async move {
                owner
                    .owned(async move {
                        entered.notify_one();
                        std::future::pending::<()>().await;
                        finished.store(true, Ordering::SeqCst);
                    })
                    .await
            }
        });
        entered.notified().await;
        assert!(!owner.close_and_drain_until(Instant::now()).await);
        assert!(matches!(
            owner.publish(&mut *owner.published.write().await, Some(control(20))),
            Err(FxOperationError::Closed)
        ));
        assert!(waiter.await.unwrap().is_err());
        assert!(!finished.load(Ordering::SeqCst));
        assert!(
            owner
                .close_and_drain_until(Instant::now() + Duration::from_secs(1))
                .await
        );
    }
}
