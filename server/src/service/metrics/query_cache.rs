//! Bounded in-process query cache for Manager statistics. A shared in-flight
//! cell coalesces identical reads, including one failed read, but only a
//! successful result enters the one-second LRU cache.

use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use tokio::sync::{OnceCell, Semaphore};

const CACHE_TTL: Duration = Duration::from_secs(1);
const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_KEYS: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StatisticsQueryCacheError {
    Timeout,
    Busy,
    Backend(String),
}

#[derive(Debug)]
struct ReadyEntry<T> {
    value: Arc<T>,
    expires_at: Instant,
    last_used: u64,
}

#[derive(Debug)]
struct CacheState<T> {
    ready: HashMap<String, ReadyEntry<T>>,
    in_flight: HashMap<String, InFlight<T>>,
    clock: u64,
}

#[derive(Debug)]
struct InFlight<T> {
    cell: Arc<OnceCell<Result<Arc<T>, StatisticsQueryCacheError>>>,
    waiters: usize,
}

struct InFlightWaiter<'a, T> {
    cache: &'a StatisticsQueryCache<T>,
    key: String,
    cell: Arc<OnceCell<Result<Arc<T>, StatisticsQueryCacheError>>>,
}

impl<T> Drop for InFlightWaiter<'_, T> {
    fn drop(&mut self) {
        let mut state = self.cache.state.lock().unwrap();
        if let Some(current) = state.in_flight.get_mut(&self.key)
            && Arc::ptr_eq(&current.cell, &self.cell)
        {
            current.waiters -= 1;
            if current.waiters == 0 {
                state.in_flight.remove(&self.key);
            }
        }
    }
}

#[derive(Debug)]
pub(crate) struct StatisticsQueryCache<T> {
    state: Mutex<CacheState<T>>,
    concurrent: Semaphore,
}

impl<T: Send + Sync + 'static> StatisticsQueryCache<T> {
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::new(CacheState {
                ready: HashMap::new(),
                in_flight: HashMap::new(),
                clock: 0,
            }),
            concurrent: Semaphore::new(2),
        }
    }

    pub(crate) async fn query<F, Fut>(
        &self,
        key: String,
        fetch: F,
    ) -> Result<Arc<T>, StatisticsQueryCacheError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, String>>,
    {
        let cell = {
            let mut state = self.state.lock().unwrap();
            state.clock = state.clock.wrapping_add(1);
            let now = Instant::now();
            state.ready.retain(|_, entry| entry.expires_at > now);
            let used = state.clock;
            if let Some(entry) = state.ready.get_mut(&key) {
                entry.last_used = used;
                return Ok(Arc::clone(&entry.value));
            }
            if !state.in_flight.contains_key(&key) {
                while state.ready.len() + state.in_flight.len() >= MAX_KEYS {
                    let Some(oldest) = state
                        .ready
                        .iter()
                        .min_by_key(|(_, entry)| entry.last_used)
                        .map(|(key, _)| key.clone())
                    else {
                        return Err(StatisticsQueryCacheError::Busy);
                    };
                    state.ready.remove(&oldest);
                }
            }
            let flight = state
                .in_flight
                .entry(key.clone())
                .or_insert_with(|| InFlight {
                    cell: Arc::new(OnceCell::new()),
                    waiters: 0,
                });
            flight.waiters += 1;
            Arc::clone(&flight.cell)
        };
        let _waiter = InFlightWaiter {
            cache: self,
            key: key.clone(),
            cell: Arc::clone(&cell),
        };
        let result = cell
            .get_or_init(|| async {
                let operation = async {
                    let _permit = self
                        .concurrent
                        .acquire()
                        .await
                        .map_err(|_| StatisticsQueryCacheError::Timeout)?;
                    fetch()
                        .await
                        .map(Arc::new)
                        .map_err(StatisticsQueryCacheError::Backend)
                };
                tokio::time::timeout(QUERY_TIMEOUT, operation)
                    .await
                    .unwrap_or(Err(StatisticsQueryCacheError::Timeout))
            })
            .await
            .clone();
        let mut state = self.state.lock().unwrap();
        let is_current = state
            .in_flight
            .get(&key)
            .is_some_and(|current| Arc::ptr_eq(&current.cell, &cell));
        if is_current {
            state.in_flight.remove(&key);
            if let Ok(value) = &result {
                state.clock = state.clock.wrapping_add(1);
                let used = state.clock;
                state.ready.insert(
                    key,
                    ReadyEntry {
                        value: Arc::clone(value),
                        expires_at: Instant::now() + CACHE_TTL,
                        last_used: used,
                    },
                );
                while state.ready.len() > MAX_KEYS {
                    if let Some(oldest) = state
                        .ready
                        .iter()
                        .min_by_key(|(_, entry)| entry.last_used)
                        .map(|(key, _)| key.clone())
                    {
                        state.ready.remove(&oldest);
                    }
                }
            }
        }
        result
    }

    #[cfg(test)]
    fn ready_len(&self) -> usize {
        self.state.lock().unwrap().ready.len()
    }

    #[cfg(test)]
    fn in_flight_len(&self) -> usize {
        self.state.lock().unwrap().in_flight.len()
    }

    #[cfg(test)]
    fn total_key_len(&self) -> usize {
        let state = self.state.lock().unwrap();
        state.ready.len() + state.in_flight.len()
    }

    pub(crate) fn clear(&self) {
        let mut state = self.state.lock().unwrap();
        state.ready.clear();
        state.in_flight.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn same_key_coalesces_and_failure_is_not_cached() {
        let cache = Arc::new(StatisticsQueryCache::<usize>::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(tokio::sync::Barrier::new(21));
        let mut tasks = Vec::new();
        for _ in 0..20 {
            let cache = Arc::clone(&cache);
            let calls = Arc::clone(&calls);
            let barrier = Arc::clone(&barrier);
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                cache
                    .query("same".into(), || async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        Ok(7)
                    })
                    .await
                    .unwrap()
            }));
        }
        barrier.wait().await;
        for task in tasks {
            assert_eq!(*task.await.unwrap(), 7);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let failures = AtomicUsize::new(0);
        assert_eq!(
            cache
                .query("failed".into(), || async {
                    failures.fetch_add(1, Ordering::SeqCst);
                    Err::<usize, _>("storage".into())
                })
                .await,
            Err(StatisticsQueryCacheError::Backend("storage".into()))
        );
        assert_eq!(
            *cache
                .query("failed".into(), || async {
                    failures.fetch_add(1, Ordering::SeqCst);
                    Ok(9)
                })
                .await
                .unwrap(),
            9
        );
        assert_eq!(failures.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn cache_enforces_lru_capacity_ttl_and_two_active_queries() {
        let cache = Arc::new(StatisticsQueryCache::<usize>::new());
        for index in 0..129 {
            let value = cache
                .query(format!("key-{index}"), || async move { Ok(index) })
                .await
                .unwrap();
            assert_eq!(*value, index);
        }
        assert_eq!(cache.ready_len(), 128);
        let calls = AtomicUsize::new(0);
        let value = cache
            .query("key-0".into(), || async {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(0)
            })
            .await
            .unwrap();
        assert_eq!(*value, 0);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "oldest key must be evicted"
        );
        tokio::time::sleep(Duration::from_millis(1_010)).await;
        let value = cache
            .query("key-0".into(), || async {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(0)
            })
            .await
            .unwrap();
        assert_eq!(*value, 0);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "expired value must be refreshed"
        );
        assert_eq!(
            cache.ready_len(),
            1,
            "unrelated expired keys must be released"
        );

        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let mut tasks = Vec::new();
        for index in 0..6 {
            let cache = Arc::clone(&cache);
            let active = Arc::clone(&active);
            let peak = Arc::clone(&peak);
            tasks.push(tokio::spawn(async move {
                cache
                    .query(format!("parallel-{index}"), || async move {
                        let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                        peak.fetch_max(current, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        active.fetch_sub(1, Ordering::SeqCst);
                        Ok(index)
                    })
                    .await
                    .unwrap()
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(peak.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn timed_out_read_is_not_cached_or_kept_in_flight() {
        let cache = StatisticsQueryCache::<usize>::new();
        assert_eq!(
            cache
                .query("slow".into(), || async {
                    tokio::time::sleep(Duration::from_secs(4)).await;
                    Ok(1)
                })
                .await,
            Err(StatisticsQueryCacheError::Timeout)
        );
        assert_eq!(cache.ready_len(), 0);
        assert_eq!(
            *cache
                .query("slow".into(), || async { Ok(2) })
                .await
                .unwrap(),
            2
        );
    }

    #[tokio::test]
    async fn cancelled_waiter_releases_key_and_retry_starts_fresh() {
        let cache = Arc::new(StatisticsQueryCache::<usize>::new());
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let task_cache = Arc::clone(&cache);
        let task = tokio::spawn(async move {
            task_cache
                .query("cancelled".into(), || async {
                    started_tx.send(()).unwrap();
                    std::future::pending::<Result<usize, String>>().await
                })
                .await
        });
        started_rx.await.unwrap();
        assert_eq!(cache.in_flight_len(), 1);
        task.abort();
        assert!(task.await.is_err());
        assert_eq!(cache.in_flight_len(), 0);
        assert_eq!(
            *cache
                .query("cancelled".into(), || async { Ok(7) })
                .await
                .unwrap(),
            7
        );
        cache.clear();
        assert_eq!(cache.ready_len(), 0);
    }

    #[tokio::test]
    async fn clear_fences_old_in_flight_result_from_new_epoch() {
        let cache = Arc::new(StatisticsQueryCache::<usize>::new());
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let old_cache = Arc::clone(&cache);
        let old = tokio::spawn(async move {
            old_cache
                .query("same".into(), || async {
                    started_tx.send(()).unwrap();
                    release_rx.await.unwrap();
                    Ok(1)
                })
                .await
                .unwrap()
        });
        started_rx.await.unwrap();
        cache.clear();
        assert_eq!(
            *cache
                .query("same".into(), || async { Ok(2) })
                .await
                .unwrap(),
            2
        );
        release_tx.send(()).unwrap();
        assert_eq!(*old.await.unwrap(), 1);
        assert_eq!(
            *cache
                .query("same".into(), || async { Err("must stay cached".into()) })
                .await
                .unwrap(),
            2
        );
    }

    #[tokio::test]
    async fn in_flight_keys_share_capacity_with_ready_entries() {
        let cache = StatisticsQueryCache::<usize>::new();
        {
            let mut state = cache.state.lock().unwrap();
            for index in 0..MAX_KEYS {
                state.in_flight.insert(
                    format!("held-{index}"),
                    InFlight {
                        cell: Arc::new(OnceCell::new()),
                        waiters: 1,
                    },
                );
            }
        }
        assert_eq!(cache.total_key_len(), MAX_KEYS);
        assert_eq!(
            cache.query("overflow".into(), || async { Ok(1) }).await,
            Err(StatisticsQueryCacheError::Busy)
        );
        assert_eq!(cache.total_key_len(), MAX_KEYS);
        cache.clear();
        assert_eq!(
            *cache
                .query("overflow".into(), || async { Ok(2) })
                .await
                .unwrap(),
            2
        );
    }
}
