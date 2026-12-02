//! Independent bounded reads. No keys, stored values, TTL or shared results.
#[cfg(test)]
mod tests;
use cyder_database::runtime::{DatabaseRuntime, query_read::QueryReadScope};
use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, oneshot},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

const MAX_READS: usize = 128;
const READ_SLOTS: usize = 2;
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum QueryReadError {
    Timeout,
    Busy,
    Backend(String),
}
pub(crate) struct QueryReadExecutor {
    database: Arc<DatabaseRuntime>,
    timeout: Duration,
    admitted: Arc<Semaphore>,
    concurrent: Arc<Semaphore>,
    stop: CancellationToken,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    #[cfg(any(test, feature = "test-support"))]
    test_gate: Mutex<Option<Arc<QueryReadTestGate>>>,
    #[cfg(any(test, feature = "test-support"))]
    starts: Arc<std::sync::atomic::AtomicU64>,
}
struct ReadOwner {
    _admitted: OwnedSemaphorePermit,
    _concurrent: OwnedSemaphorePermit,
}
struct CallerGuard(QueryReadScope);
impl Drop for CallerGuard {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
impl QueryReadExecutor {
    pub(crate) fn new(database: Arc<DatabaseRuntime>, timeout: Duration) -> Self {
        Self {
            database,
            timeout,
            admitted: Arc::new(Semaphore::new(MAX_READS)),
            concurrent: Arc::new(Semaphore::new(READ_SLOTS)),
            stop: CancellationToken::new(),
            tasks: Mutex::new(Vec::new()),
            #[cfg(any(test, feature = "test-support"))]
            test_gate: Mutex::new(None),
            #[cfg(any(test, feature = "test-support"))]
            starts: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }
    pub(crate) async fn query<T, F, Fut>(&self, fetch: F) -> Result<Arc<T>, QueryReadError>
    where
        T: Send + Sync + 'static,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, String>> + Send + 'static,
    {
        let admitted = Arc::clone(&self.admitted)
            .try_acquire_owned()
            .map_err(|_| QueryReadError::Busy)?;
        if self.stop.is_cancelled() {
            return Err(QueryReadError::Busy);
        }
        let scope = QueryReadScope::new(&self.database, self.timeout)
            .map_err(|_| QueryReadError::Timeout)?;
        let _caller = CallerGuard(scope.clone());
        let observation = crate::service::performance_log::trace::current();
        let admission = cyder_database::runtime::observation::DatabaseObservationScope::phase(
            cyder_database::runtime::observation::DatabaseObservationPhase::Admission,
        );
        let concurrent = Arc::clone(&self.concurrent);
        let stop = self.stop.clone();
        let database = Arc::clone(&self.database);
        let future = fetch();
        #[cfg(any(test, feature = "test-support"))]
        let gate = self.test_gate.lock().unwrap().clone();
        #[cfg(any(test, feature = "test-support"))]
        let starts = Arc::clone(&self.starts);
        let (sender, receiver) = oneshot::channel();
        {
            let mut tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
            if self.stop.is_cancelled() {
                return Err(QueryReadError::Busy);
            }
            tasks.retain(|task| !task.is_finished());
            let task = tokio::spawn(async move {
                let permit = tokio::select! {
                    biased;
                    ()=scope.cancelled()=>return,
                    ()=stop.cancelled()=>{let _=sender.send(Err(QueryReadError::Busy));return;},
                    ()=tokio::time::sleep_until(scope.deadline())=>{let _=sender.send(Err(QueryReadError::Timeout));return;},
                    permit=concurrent.acquire_owned()=>match permit {Ok(permit)=>permit,Err(_)=>{let _=sender.send(Err(QueryReadError::Busy));return;}},
                };
                let owner = Arc::new(ReadOwner {
                    _admitted: admitted,
                    _concurrent: permit,
                });
                scope.retain_owner(owner);
                drop(admission);
                let future = async move {
                    #[cfg(any(test, feature = "test-support"))]
                    {
                        starts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        if let Some(gate) = gate {
                            gate.entered
                                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            gate.release.acquire().await.unwrap().forget();
                        }
                    }
                    future.await
                };
                let future = scope.scope(crate::service::performance_log::trace::propagate(
                    observation,
                    future,
                ));
                tokio::pin!(future);
                tokio::select! {
                    biased;
                // Every admitted DatabaseRuntime operation owns a clone of the
                // scope and its permit. Dropping this receiver cancels queued
                // work while actual SQL retains its owner through cleanup.
                ()=scope.cancelled()=>{},
                ()=stop.cancelled()=>{scope.cancel();let _=sender.send(Err(QueryReadError::Busy));},
                ()=tokio::time::sleep_until(scope.deadline())=>{scope.cancel();let _=sender.send(Err(QueryReadError::Timeout));},
                    result=&mut future=>{let result=if scope.check(&database).is_err(){Err(QueryReadError::Timeout)}else{result.map(Arc::new).map_err(QueryReadError::Backend)};let _=sender.send(result);},
                }
            });
            tasks.push(task);
        }
        let result = receiver
            .await
            .unwrap_or_else(|_| Err(QueryReadError::Backend("query read owner ended".into())));
        if let Err(error) = &result {
            crate::service::performance_log::trace::mark_outcome(match error {
                QueryReadError::Timeout => crate::service::performance_log::Outcome::Timeout,
                QueryReadError::Busy => crate::service::performance_log::Outcome::Busy,
                QueryReadError::Backend(_) => crate::service::performance_log::Outcome::Failure,
            });
        }
        result
    }
    pub(crate) fn close(&self) {
        self.admitted.close();
        self.concurrent.close();
        self.stop.cancel();
    }
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_test_gate(&self, gate: Option<Arc<QueryReadTestGate>>) {
        *self.test_gate.lock().unwrap() = gate;
    }
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn test_snapshot(&self) -> (usize, usize) {
        (
            MAX_READS - self.admitted.available_permits(),
            READ_SLOTS - self.concurrent.available_permits(),
        )
    }
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn test_started(&self) -> u64 {
        self.starts.load(std::sync::atomic::Ordering::SeqCst)
    }
    pub(crate) async fn drain_until(&self, deadline: tokio::time::Instant) -> bool {
        self.close();
        let tasks = std::mem::take(&mut *self.tasks.lock().unwrap_or_else(|e| e.into_inner()));
        let mut complete = true;
        for mut task in tasks {
            if tokio::time::timeout_at(deadline, &mut task).await.is_err() {
                complete = false;
                task.abort();
                let _ = task.await;
            }
        }
        complete
    }
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug)]
pub struct QueryReadTestGate {
    entered: std::sync::atomic::AtomicUsize,
    release: Semaphore,
}
#[cfg(any(test, feature = "test-support"))]
impl QueryReadTestGate {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            entered: std::sync::atomic::AtomicUsize::new(0),
            release: Semaphore::new(0),
        })
    }
    pub fn entered(&self) -> usize {
        self.entered.load(std::sync::atomic::Ordering::SeqCst)
    }
    pub fn release(&self) {
        self.release.add_permits(2);
    }
}
