use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};

use async_trait::async_trait;

use super::types::{
    CREDIT_RUNTIME_KEY_TTL_MS, CREDIT_RUNTIME_LEASE_TTL_MS, CREDIT_RUNTIME_MUTATION_TTL_MS,
    CreditRuntimeAdmissionOutcome, CreditRuntimeFacts, CreditRuntimeMutationOutcome,
    CreditRuntimeReplaceOutcome, CreditRuntimeSnapshot, CreditRuntimeStore,
    CreditRuntimeStoreError, query_bounds, runtime_time,
};

#[derive(Clone)]
pub struct MemoryCreditRuntimeStore {
    inner: Arc<Mutex<BTreeMap<i64, MemoryCreditRuntimeState>>>,
}

#[derive(Clone)]
struct MemoryCreditRuntimeState {
    facts: CreditRuntimeFacts,
    verified_at: i64,
    expires_at: i64,
    leases: HashMap<String, i64>,
    mutation: Option<(String, i64)>,
}

impl Default for MemoryCreditRuntimeStore {
    fn default() -> Self {
        Self {
            inner: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }
}

impl MemoryCreditRuntimeStore {
    fn lock(
        &self,
    ) -> Result<
        std::sync::MutexGuard<'_, BTreeMap<i64, MemoryCreditRuntimeState>>,
        CreditRuntimeStoreError,
    > {
        self.inner.lock().map_err(|error| {
            CreditRuntimeStoreError::Unavailable(format!(
                "credit runtime memory lock poisoned: {error}"
            ))
        })
    }

    fn prune(state: &mut MemoryCreditRuntimeState, now_ms: i64) {
        state.leases.retain(|_, expires_at| *expires_at > now_ms);
        if state
            .mutation
            .as_ref()
            .is_some_and(|(_, expires_at)| *expires_at <= now_ms)
        {
            state.mutation = None;
        }
    }

    fn snapshot_of(
        state: &MemoryCreditRuntimeState,
    ) -> Result<CreditRuntimeSnapshot, CreditRuntimeStoreError> {
        Ok(CreditRuntimeSnapshot {
            facts: state.facts.clone(),
            verified_at: state.verified_at,
            in_flight_count: u32::try_from(state.leases.len())
                .map_err(|_| CreditRuntimeStoreError::Integrity("lease count overflow".into()))?,
        })
    }
}

#[async_trait]
impl CreditRuntimeStore for MemoryCreditRuntimeStore {
    fn backend_name(&self) -> &'static str {
        "memory"
    }

    async fn replace_if_newer(
        &self,
        facts: CreditRuntimeFacts,
        verified_at: i64,
    ) -> Result<CreditRuntimeReplaceOutcome, CreditRuntimeStoreError> {
        facts.validate()?;
        runtime_time(verified_at)?;
        let mut guard = self.lock()?;
        let expires_at = verified_at
            .checked_add(CREDIT_RUNTIME_KEY_TTL_MS)
            .ok_or_else(|| {
                CreditRuntimeStoreError::Integrity(
                    "credit runtime expiry timestamp overflow".to_string(),
                )
            })?;
        if guard
            .get(&facts.user_id)
            .is_some_and(|state| state.expires_at <= verified_at)
        {
            guard.remove(&facts.user_id);
        }
        let Some(state) = guard.get_mut(&facts.user_id) else {
            guard.insert(
                facts.user_id,
                MemoryCreditRuntimeState {
                    facts,
                    verified_at,
                    expires_at,
                    leases: HashMap::new(),
                    mutation: None,
                },
            );
            return Ok(CreditRuntimeReplaceOutcome::Inserted);
        };
        Self::prune(state, verified_at);
        match facts.revision.cmp(&state.facts.revision) {
            std::cmp::Ordering::Less => Ok(CreditRuntimeReplaceOutcome::StaleIgnored),
            std::cmp::Ordering::Equal if facts != state.facts => {
                Err(CreditRuntimeStoreError::Integrity(format!(
                    "same revision has different facts for User wallet {}",
                    facts.user_id
                )))
            }
            std::cmp::Ordering::Equal => {
                state.verified_at = state.verified_at.max(verified_at);
                state.expires_at = state.expires_at.max(expires_at);
                Ok(CreditRuntimeReplaceOutcome::Refreshed)
            }
            std::cmp::Ordering::Greater if facts.currency != state.facts.currency => Err(
                CreditRuntimeStoreError::Integrity("User wallet currency is immutable".into()),
            ),
            std::cmp::Ordering::Greater => {
                state.facts = facts;
                state.verified_at = verified_at;
                state.expires_at = state.expires_at.max(expires_at);
                Ok(CreditRuntimeReplaceOutcome::Replaced)
            }
        }
    }

    async fn admit(
        &self,
        user_id: i64,
        lease_id: &str,
        now_ms: i64,
    ) -> Result<CreditRuntimeAdmissionOutcome, CreditRuntimeStoreError> {
        runtime_time(now_ms)?;
        let mut guard = self.lock()?;
        if guard
            .get(&user_id)
            .is_some_and(|state| state.expires_at <= now_ms)
        {
            guard.remove(&user_id);
        }
        let Some(state) = guard.get_mut(&user_id) else {
            return Ok(CreditRuntimeAdmissionOutcome::Missing);
        };
        Self::prune(state, now_ms);
        let snapshot = Self::snapshot_of(state)?;
        if !snapshot.trusted_at(now_ms) {
            return Ok(CreditRuntimeAdmissionOutcome::Untrusted(snapshot));
        }
        if state.mutation.is_some() {
            return Ok(CreditRuntimeAdmissionOutcome::MutationBlocked(snapshot));
        }
        if state.facts.available_amount_picos <= 0 {
            return Ok(CreditRuntimeAdmissionOutcome::Exhausted(snapshot));
        }
        let lease_expires_at =
            now_ms
                .checked_add(CREDIT_RUNTIME_LEASE_TTL_MS)
                .ok_or_else(|| {
                    CreditRuntimeStoreError::Integrity(
                        "credit runtime lease timestamp overflow".to_string(),
                    )
                })?;
        state
            .leases
            .entry(lease_id.to_string())
            .or_insert(lease_expires_at);
        state.expires_at = now_ms
            .checked_add(CREDIT_RUNTIME_KEY_TTL_MS)
            .ok_or_else(|| {
                CreditRuntimeStoreError::Integrity(
                    "credit runtime expiry timestamp overflow".to_string(),
                )
            })?;
        Ok(CreditRuntimeAdmissionOutcome::Admitted(Self::snapshot_of(
            state,
        )?))
    }

    async fn release(
        &self,
        user_id: i64,
        lease_id: &str,
        now_ms: i64,
    ) -> Result<(), CreditRuntimeStoreError> {
        runtime_time(now_ms)?;
        let mut guard = self.lock()?;
        if let Some(state) = guard.get_mut(&user_id) {
            Self::prune(state, now_ms);
            state.leases.remove(lease_id);
            state.expires_at = now_ms
                .checked_add(CREDIT_RUNTIME_KEY_TTL_MS)
                .ok_or_else(|| {
                    CreditRuntimeStoreError::Integrity(
                        "credit runtime expiry timestamp overflow".to_string(),
                    )
                })?;
        }
        Ok(())
    }

    async fn begin_mutation(
        &self,
        user_id: i64,
        mutation_id: &str,
        now_ms: i64,
    ) -> Result<CreditRuntimeMutationOutcome, CreditRuntimeStoreError> {
        runtime_time(now_ms)?;
        let mut guard = self.lock()?;
        if guard
            .get(&user_id)
            .is_some_and(|state| state.expires_at <= now_ms)
        {
            guard.remove(&user_id);
        }
        let Some(state) = guard.get_mut(&user_id) else {
            return Ok(CreditRuntimeMutationOutcome::Missing);
        };
        Self::prune(state, now_ms);
        let snapshot = Self::snapshot_of(state)?;
        if !snapshot.trusted_at(now_ms) {
            return Ok(CreditRuntimeMutationOutcome::Untrusted(snapshot));
        }
        if !state.leases.is_empty() {
            return Ok(CreditRuntimeMutationOutcome::InFlight(snapshot));
        }
        if let Some((owner, _)) = state.mutation.as_ref() {
            return if owner == mutation_id {
                Ok(CreditRuntimeMutationOutcome::Acquired(snapshot))
            } else {
                Ok(CreditRuntimeMutationOutcome::Busy(snapshot))
            };
        }
        let mutation_expires_at = now_ms
            .checked_add(CREDIT_RUNTIME_MUTATION_TTL_MS)
            .ok_or_else(|| {
                CreditRuntimeStoreError::Integrity(
                    "credit runtime mutation expiry timestamp overflow".to_string(),
                )
            })?;
        state.mutation = Some((mutation_id.to_string(), mutation_expires_at));
        state.expires_at = state.expires_at.max(mutation_expires_at);
        Ok(CreditRuntimeMutationOutcome::Acquired(Self::snapshot_of(
            state,
        )?))
    }

    async fn end_mutation(
        &self,
        user_id: i64,
        mutation_id: &str,
    ) -> Result<(), CreditRuntimeStoreError> {
        let mut guard = self.lock()?;
        if let Some(state) = guard.get_mut(&user_id)
            && state
                .mutation
                .as_ref()
                .is_some_and(|(owner, _)| owner == mutation_id)
        {
            state.mutation = None;
        }
        Ok(())
    }

    async fn snapshot(
        &self,
        user_id: i64,
        now_ms: i64,
    ) -> Result<Option<CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        runtime_time(now_ms)?;
        let mut guard = self.lock()?;
        if guard
            .get(&user_id)
            .is_some_and(|state| state.expires_at <= now_ms)
        {
            guard.remove(&user_id);
            return Ok(None);
        }
        guard
            .get_mut(&user_id)
            .map(|state| {
                Self::prune(state, now_ms);
                Self::snapshot_of(state)
            })
            .transpose()
    }

    async fn list(
        &self,
        after_user_id: Option<i64>,
        limit: usize,
        now_ms: i64,
    ) -> Result<Vec<CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        query_bounds(after_user_id, limit)?;
        runtime_time(now_ms)?;
        let mut guard = self.lock()?;
        guard.retain(|_, state| state.expires_at > now_ms);
        let after_user_id = after_user_id.unwrap_or(0);
        guard
            .range_mut((
                std::ops::Bound::Excluded(after_user_id),
                std::ops::Bound::Unbounded,
            ))
            .take(limit)
            .map(|(_, state)| {
                Self::prune(state, now_ms);
                Self::snapshot_of(state)
            })
            .collect()
    }
}
