use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

use cyder_domain::sensitive_content::{CompiledPolicy, PolicyWarning};

use super::SensitiveContentError;

// Includes the User lock, Arc headers, and a conservative share of map nodes.
const SLOT_BYTES: usize = 1024;

pub(crate) struct PolicySnapshot {
    pub(crate) user_id: i64,
    pub(crate) revision: i64,
    pub(crate) compiled: CompiledPolicy,
    pub(crate) warnings: Vec<PolicyWarning>,
    // Last field: buffers and automata are dropped before returning the charge.
    _memory: MemoryLease,
}
impl std::fmt::Debug for PolicySnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PolicySnapshot")
            .field("user_id", &self.user_id)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}
impl PolicySnapshot {
    pub(super) fn new(
        user_id: i64,
        revision: i64,
        compiled: CompiledPolicy,
        mut memory: MemoryLease,
    ) -> Result<Self, SensitiveContentError> {
        let warnings = compiled.policy().validation_warnings();
        let bytes = compiled.memory_usage()
            + warnings.capacity() * std::mem::size_of::<PolicyWarning>()
            + warnings
                .iter()
                .map(|w| w.rule_id.as_str().len())
                .sum::<usize>()
            + std::mem::size_of::<Self>()
            + 2 * std::mem::size_of::<usize>();
        if bytes > memory.bytes {
            return Err(SensitiveContentError::Unavailable);
        }
        memory.shrink(bytes);
        Ok(Self {
            user_id,
            revision,
            compiled,
            warnings,
            _memory: memory,
        })
    }
}

pub(super) struct UserSlot {
    pub publication: Arc<tokio::sync::Mutex<()>>,
    snapshot: Mutex<Option<Arc<PolicySnapshot>>>,
    touched: AtomicU64,
    _memory: MemoryLease,
}
impl UserSlot {
    pub fn snapshot(&self) -> Result<Option<Arc<PolicySnapshot>>, SensitiveContentError> {
        Ok(self
            .snapshot
            .lock()
            .map_err(|_| SensitiveContentError::Unavailable)?
            .clone())
    }
    pub fn publish(&self, snapshot: Arc<PolicySnapshot>) -> Result<(), SensitiveContentError> {
        *self
            .snapshot
            .lock()
            .map_err(|_| SensitiveContentError::Unavailable)? = Some(snapshot);
        Ok(())
    }
    pub fn invalidate(&self) {
        if let Ok(mut snapshot) = self.snapshot.lock() {
            *snapshot = None;
        }
    }
    fn idle(&self) -> bool {
        self.snapshot
            .lock()
            .is_ok_and(|snapshot| snapshot.as_ref().is_none_or(|s| Arc::strong_count(s) == 1))
    }
}

pub(super) struct SnapshotCache {
    state: Mutex<CacheState>,
    budget: Arc<MemoryBudget>,
    max_users: usize,
}
struct CacheState {
    slots: BTreeMap<i64, Arc<UserSlot>>,
    clock: u64,
}
struct MemoryBudget {
    used: AtomicUsize,
    limit: usize,
}
pub(super) struct MemoryLease {
    budget: Arc<MemoryBudget>,
    bytes: usize,
}
impl MemoryLease {
    pub fn shrink(&mut self, bytes: usize) {
        assert!(bytes <= self.bytes);
        self.budget
            .used
            .fetch_sub(self.bytes - bytes, Ordering::AcqRel);
        self.bytes = bytes;
    }
}
impl Drop for MemoryLease {
    fn drop(&mut self) {
        self.budget.used.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}
impl SnapshotCache {
    pub fn new(max_users: usize, max_bytes: usize) -> Self {
        Self {
            state: Mutex::new(CacheState {
                slots: BTreeMap::new(),
                clock: 0,
            }),
            budget: Arc::new(MemoryBudget {
                used: AtomicUsize::new(0),
                limit: max_bytes,
            }),
            max_users,
        }
    }
    pub fn slot(&self, user_id: i64) -> Result<Arc<UserSlot>, SensitiveContentError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| SensitiveContentError::Unavailable)?;
        state.clock = state.clock.saturating_add(1);
        if let Some(slot) = state.slots.get(&user_id) {
            slot.touched.store(state.clock, Ordering::Relaxed);
            return Ok(Arc::clone(slot));
        }
        while state.slots.len() >= self.max_users {
            if !evict_idle(&mut state) {
                return Err(SensitiveContentError::Unavailable);
            }
        }
        let memory = self.reserve_locked(&mut state, SLOT_BYTES)?;
        let slot = Arc::new(UserSlot {
            publication: Arc::new(tokio::sync::Mutex::new(())),
            snapshot: Mutex::new(None),
            touched: AtomicU64::new(state.clock),
            _memory: memory,
        });
        state.slots.insert(user_id, Arc::clone(&slot));
        Ok(slot)
    }
    pub fn reserve(&self, bytes: usize) -> Result<MemoryLease, SensitiveContentError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| SensitiveContentError::Unavailable)?;
        self.reserve_locked(&mut state, bytes)
    }
    pub fn resize(
        &self,
        memory: &mut MemoryLease,
        bytes: usize,
    ) -> Result<(), SensitiveContentError> {
        if bytes <= memory.bytes {
            memory.shrink(bytes);
            return Ok(());
        }
        let mut extra = self.reserve(bytes - memory.bytes)?;
        memory.bytes += extra.bytes;
        extra.bytes = 0;
        Ok(())
    }
    fn reserve_locked(
        &self,
        state: &mut CacheState,
        bytes: usize,
    ) -> Result<MemoryLease, SensitiveContentError> {
        if bytes > self.budget.limit {
            return Err(SensitiveContentError::Unavailable);
        }
        loop {
            let mut used = self.budget.used.load(Ordering::Acquire);
            while let Some(next) = used
                .checked_add(bytes)
                .filter(|total| *total <= self.budget.limit)
            {
                match self.budget.used.compare_exchange_weak(
                    used,
                    next,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => {
                        return Ok(MemoryLease {
                            budget: Arc::clone(&self.budget),
                            bytes,
                        });
                    }
                    Err(current) => used = current,
                }
            }
            if !evict_idle(state) {
                return Err(SensitiveContentError::Unavailable);
            }
        }
    }
    pub fn used_bytes(&self) -> usize {
        self.budget.used.load(Ordering::Acquire)
    }
    pub fn users(&self) -> usize {
        self.state.lock().map_or(0, |s| s.slots.len())
    }
    pub fn clear(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.slots.clear();
        }
    }
}
fn evict_idle(state: &mut CacheState) -> bool {
    let oldest = state
        .slots
        .iter()
        .filter(|(_, slot)| Arc::strong_count(slot) == 1 && slot.idle())
        .min_by_key(|(_, slot)| slot.touched.load(Ordering::Relaxed))
        .map(|(id, _)| *id);
    if let Some(id) = oldest {
        state.slots.remove(&id);
        true
    } else {
        false
    }
}
