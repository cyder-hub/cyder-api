use std::{collections::BTreeSet, sync::Arc};

use cyder_database::sensitive_content::{
    SensitivePolicyRepository, SensitivePolicyRepositoryError, SensitivePolicyWrite,
};
use cyder_domain::sensitive_content::{
    CompiledPolicy, ExactRuleId, HashConfig, POLICY_FORMAT_VERSION, PolicyDraft, PolicyError,
    PolicyWarning, Replacement, SensitivePolicy,
};
use tokio_util::sync::CancellationToken;

use crate::service::secret_encryption::{EncryptedSecret, SecretDomain, SensitiveSecret};

use super::{
    PolicySnapshot, SensitiveContentError, SensitiveContentService,
    cache::{MemoryLease, SnapshotCache, UserSlot},
};

#[derive(Debug)]
pub(crate) struct SavedPolicy {
    pub(crate) snapshot: Arc<PolicySnapshot>,
    pub(crate) warnings: Vec<PolicyWarning>,
}
impl SensitiveContentService {
    pub(crate) async fn get_snapshot(
        &self,
        user_id: i64,
    ) -> Result<Arc<PolicySnapshot>, SensitiveContentError> {
        let _operation = self.operation()?;
        if user_id <= 0 {
            return Err(SensitiveContentError::Unavailable);
        }
        let slot = self.cache.slot(user_id)?;
        let _publication = Arc::clone(&slot.publication).lock_owned().await;
        self.load_locked(user_id, &slot).await
    }
    async fn load_locked(
        &self,
        user_id: i64,
        slot: &UserSlot,
    ) -> Result<Arc<PolicySnapshot>, SensitiveContentError> {
        self.ensure_open()?;
        if let Some(snapshot) = slot.snapshot()? {
            return Ok(snapshot);
        }
        let stored = SensitivePolicyRepository::load(&self.database, user_id)
            .await
            .map_err(|_| SensitiveContentError::Unavailable)?;
        let cache = Arc::clone(&self.cache);
        let secrets = Arc::clone(&self.secrets);
        let snapshot = self
            .run_cpu(move |cancel| {
                let (policy, revision, memory) = if let Some(row) = stored {
                    // Reserve decoded containers before AEAD and JSON allocation.
                    // The envelope bytes remain outside the compiled-cache charge.
                    let reserve = row
                        .secret
                        .ciphertext()
                        .len()
                        .checked_mul(32)
                        .and_then(|b| b.checked_add(64 * 1024))
                        .ok_or(SensitiveContentError::Unavailable)?;
                    let memory = cache.reserve(reserve)?;
                    let domain = SecretDomain::UserSensitiveContentPolicy {
                        user_id,
                        policy_revision: row.policy_revision,
                        payload_format_version: row.payload_format_version as u32,
                    };
                    let encrypted = EncryptedSecret::from_stored_envelope(row.secret)
                        .map_err(|_| SensitiveContentError::Unavailable)?;
                    let plain = secrets
                        .decrypt_current(domain, &encrypted)
                        .map_err(|_| SensitiveContentError::Unavailable)?;
                    let policy = SensitivePolicy::decode(plain.expose().as_bytes())
                        .map_err(|_| SensitiveContentError::Unavailable)?;
                    drop(plain);
                    (policy, row.policy_revision, memory)
                } else {
                    let policy = SensitivePolicy::empty();
                    let memory = cache.reserve(reservation(&policy)?)?;
                    (policy, 0, memory)
                };
                compile(&cache, memory, policy, user_id, revision, &cancel)
            })
            .await?;
        self.ensure_open()?;
        slot.publish(Arc::clone(&snapshot))?;
        Ok(snapshot)
    }

    /// The owned task retains the publication lock through commit and publish
    /// even if the browser disconnects. It is counted by AppState shutdown drain.
    pub(crate) async fn save(
        self: &Arc<Self>,
        user_id: i64,
        expected_revision: i64,
        draft: PolicyDraft,
    ) -> Result<SavedPolicy, SensitiveContentError> {
        let operation = self.operation()?;
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let _operation = operation;
            service.save_owned(user_id, expected_revision, draft).await
        })
        .await
        .map_err(|_| SensitiveContentError::ProcessingFailed)?
    }
    async fn save_owned(
        &self,
        user_id: i64,
        expected_revision: i64,
        draft: PolicyDraft,
    ) -> Result<SavedPolicy, SensitiveContentError> {
        if user_id <= 0 || expected_revision < 0 {
            return Err(SensitiveContentError::RevisionConflict);
        }
        let slot = self.cache.slot(user_id)?;
        let _publication = Arc::clone(&slot.publication).lock_owned().await;
        let current = self.load_locked(user_id, &slot).await?;
        if current.revision != expected_revision {
            return Err(SensitiveContentError::RevisionConflict);
        }
        let next = expected_revision
            .checked_add(1)
            .ok_or(SensitiveContentError::RevisionConflict)?;
        let known_ids = current
            .compiled
            .policy()
            .exact_rules()
            .iter()
            .map(|r| r.id.clone())
            .collect::<BTreeSet<_>>();
        drop(current);
        let cache = Arc::clone(&self.cache);
        let secrets = Arc::clone(&self.secrets);
        let (snapshot, secret, warnings) = self
            .run_cpu(move |cancel| {
                let mut memory = cache.reserve(draft_reservation(&draft)?)?;
                validate_ids(&draft, &known_ids)?;
                let (policy, warnings) = SensitivePolicy::from_draft(draft)?;
                check_cancel(&cancel)?;
                cache.resize(&mut memory, reservation(&policy)?)?;
                let compiled = CompiledPolicy::compile(policy)
                    .map_err(|_| SensitiveContentError::ProcessingFailed)?;
                let plaintext = SensitiveSecret::new(
                    serde_json::to_string(compiled.policy())
                        .map_err(|_| SensitiveContentError::ProcessingFailed)?,
                );
                let encrypted = secrets
                    .encrypt_current(
                        SecretDomain::UserSensitiveContentPolicy {
                            user_id,
                            policy_revision: next,
                            payload_format_version: POLICY_FORMAT_VERSION,
                        },
                        &plaintext,
                    )
                    .map_err(|_| SensitiveContentError::Unavailable)?;
                drop(plaintext);
                check_cancel(&cancel)?;
                let snapshot = Arc::new(PolicySnapshot::new(user_id, next, compiled, memory)?);
                Ok((snapshot, encrypted.to_stored_envelope(), warnings))
            })
            .await?;
        self.ensure_open()?;
        #[cfg(test)]
        if self
            .fail_before_commit
            .swap(false, std::sync::atomic::Ordering::AcqRel)
        {
            return Err(SensitiveContentError::Unavailable);
        }
        let result = SensitivePolicyRepository::compare_and_swap(
            &self.database,
            SensitivePolicyWrite {
                user_id,
                expected_revision,
                payload_format_version: POLICY_FORMAT_VERSION as i32,
                secret,
                now_ms: chrono::Utc::now().timestamp_millis(),
            },
        )
        .await;
        if let Err(error) = result {
            // Includes uncertain DB outcomes: read-back must rebuild from DB.
            slot.invalidate();
            return Err(match error {
                SensitivePolicyRepositoryError::RevisionConflict => {
                    SensitiveContentError::RevisionConflict
                }
                _ => SensitiveContentError::Unavailable,
            });
        }
        #[cfg(test)]
        {
            let pause = self.after_commit_pause.lock().unwrap().clone();
            if let Some(pause) = pause {
                pause.entered.notify_one();
                pause.release.notified().await;
            }
            if self
                .fail_after_commit
                .swap(false, std::sync::atomic::Ordering::AcqRel)
            {
                slot.invalidate();
                return Err(SensitiveContentError::Unavailable);
            }
        }
        if self.ensure_open().is_err() {
            slot.invalidate();
            return Err(SensitiveContentError::Unavailable);
        }
        if slot.publish(Arc::clone(&snapshot)).is_err() {
            slot.invalidate();
            return Err(SensitiveContentError::Unavailable);
        }
        Ok(SavedPolicy { snapshot, warnings })
    }
}

fn validate_ids(
    draft: &PolicyDraft,
    known: &BTreeSet<ExactRuleId>,
) -> Result<(), SensitiveContentError> {
    if draft
        .exact_rules
        .iter()
        .filter_map(|r| r.id.as_ref())
        .any(|id| !known.contains(id))
    {
        return Err(PolicyError::InvalidRuleId.into());
    }
    Ok(())
}
fn check_cancel(cancel: &CancellationToken) -> Result<(), SensitiveContentError> {
    if cancel.is_cancelled() {
        Err(SensitiveContentError::Cancelled)
    } else {
        Ok(())
    }
}
pub(super) fn reservation(policy: &SensitivePolicy) -> Result<usize, SensitiveContentError> {
    CompiledPolicy::compilation_reservation_bytes(policy)
        .and_then(|b| b.checked_add(std::mem::size_of::<PolicySnapshot>() + 128))
        .ok_or(SensitiveContentError::Unavailable)
}
fn compile(
    cache: &SnapshotCache,
    mut memory: MemoryLease,
    policy: SensitivePolicy,
    user_id: i64,
    revision: i64,
    cancel: &CancellationToken,
) -> Result<Arc<PolicySnapshot>, SensitiveContentError> {
    check_cancel(cancel)?;
    cache.resize(&mut memory, reservation(&policy)?)?;
    let compiled =
        CompiledPolicy::compile(policy).map_err(|_| SensitiveContentError::ProcessingFailed)?;
    check_cancel(cancel)?;
    Ok(Arc::new(PolicySnapshot::new(
        user_id, revision, compiled, memory,
    )?))
}
pub(super) fn draft_reservation(draft: &PolicyDraft) -> Result<usize, SensitiveContentError> {
    fn hash_bytes(hash: &HashConfig) -> usize {
        hash.prefix
            .capacity()
            .saturating_add(hash.suffix.capacity())
    }
    let buffers = draft
        .exact_rules
        .iter()
        .map(|rule| {
            rule.original
                .capacity()
                .saturating_add(match &rule.replacement {
                    Replacement::Custom { text } => text.capacity(),
                    Replacement::Hash { config } => hash_bytes(config),
                })
        })
        .fold(0_usize, usize::saturating_add);
    let bytes = buffers
        .saturating_add(
            draft
                .presets
                .iter()
                .map(|r| hash_bytes(&r.hash))
                .fold(0, usize::saturating_add),
        )
        .saturating_add(draft.excluded_provider_ids.capacity().saturating_mul(8))
        .saturating_add(
            draft
                .exact_rules
                .capacity()
                .saturating_mul(std::mem::size_of::<
                    cyder_domain::sensitive_content::ExactRuleDraft,
                >()),
        )
        .saturating_add(draft.presets.capacity().saturating_mul(std::mem::size_of::<
            cyder_domain::sensitive_content::PresetRule,
        >()));
    bytes
        .checked_mul(16)
        .and_then(|bytes| bytes.checked_add(64 * 1024))
        .ok_or(SensitiveContentError::Unavailable)
}
