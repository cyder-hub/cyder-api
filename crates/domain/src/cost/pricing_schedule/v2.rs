//! Version metadata without publication counters; payload/digest remain V1.
use super::{
    PRICING_SCHEDULE_SCHEMA_VERSION, PricingScheduleError, PricingSchedulePreviewV1,
    ValidatedPricingScheduleV1,
};
use crate::canonical::ContentDigest;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PricingScheduleVersionV2 {
    pub id: i64,
    pub schedule_id: i64,
    pub effective_from: i64,
    pub created_at: i64,
    pub cancelled_at: Option<i64>,
    pub cancellation_reason: Option<String>,
    pub schema_version: u32,
    pub canonical_payload: String,
    pub payload_digest: ContentDigest,
}
impl PricingScheduleVersionV2 {
    pub fn validated_payload(&self) -> Result<ValidatedPricingScheduleV1, PricingScheduleError> {
        if self.id <= 0
            || self.schedule_id <= 0
            || self.created_at < 0
            || self.effective_from < self.created_at
            || self.schema_version != PRICING_SCHEDULE_SCHEMA_VERSION
            || self.cancelled_at.is_some() != self.cancellation_reason.is_some()
            || self
                .cancelled_at
                .is_some_and(|at| at < self.created_at || at >= self.effective_from)
            || self.cancellation_reason.as_ref().is_some_and(|r| {
                r.trim().is_empty() || r.len() > 500 || r.chars().any(char::is_control)
            })
        {
            return Err(PricingScheduleError::InvalidTimeline);
        }
        ValidatedPricingScheduleV1::decode(&self.canonical_payload, self.payload_digest)
    }
    pub fn preview_at(
        &self,
        pricing_at: i64,
    ) -> Result<PricingSchedulePreviewV1, PricingScheduleError> {
        self.validated_payload()?
            .preview_at(pricing_at, Some(self.schedule_id), Some(self.id))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PricingScheduleRootV2 {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub archived_at: Option<i64>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PricingScheduleAggregateV2 {
    pub root: PricingScheduleRootV2,
    pub versions: Vec<PricingScheduleVersionV2>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PricingScheduleVersionPlanV2 {
    Create {
        expected_revision: i64,
        new_revision: i64,
        version: PricingScheduleVersionV2,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PricingScheduleCancellationPlanV2 {
    Cancel {
        expected_revision: i64,
        new_revision: i64,
        version_id: i64,
        cancelled_at: i64,
        reason: String,
    },
}

pub fn normalize_schedule_name(name: &str) -> Result<String, PricingScheduleError> {
    let name = name.trim();
    if name.is_empty() || name.len() > 120 || name.chars().any(char::is_control) {
        return Err(PricingScheduleError::InvalidMetadata);
    }
    Ok(name.to_owned())
}
impl PricingScheduleAggregateV2 {
    pub fn validate(&self, now: i64) -> Result<(), PricingScheduleError> {
        let root = &self.root;
        if now < 0
            || root.id <= 0
            || root.name.is_empty()
            || root.name.trim() != root.name
            || root.name.len() > 120
            || root.name.chars().any(char::is_control)
            || root.description.as_ref().is_some_and(|description| {
                description.len() > 1000 || description.chars().any(char::is_control)
            })
            || root.revision < 0
            || root.created_at < 0
            || root.updated_at < root.created_at
            || root.archived_at.is_some_and(|archived_at| {
                archived_at < root.created_at || archived_at > root.updated_at
            })
        {
            return Err(PricingScheduleError::InvalidMetadata);
        }
        let mut ids = BTreeSet::new();
        let mut live_effective = BTreeSet::new();
        let mut future_count = 0;
        for version in &self.versions {
            if version.id <= 0
                || version.schedule_id != root.id
                || version.effective_from < 0
                || version.created_at < 0
                || version.created_at > version.effective_from
                || !ids.insert(version.id)
                || version.cancelled_at.is_some() != version.cancellation_reason.is_some()
                || version.cancellation_reason.as_ref().is_some_and(|reason| {
                    reason.is_empty() || reason.len() > 500 || reason.chars().any(char::is_control)
                })
            {
                return Err(PricingScheduleError::InvalidTimeline);
            }
            if let Some(cancelled_at) = version.cancelled_at {
                if cancelled_at < version.created_at || cancelled_at >= version.effective_from {
                    return Err(PricingScheduleError::InvalidTimeline);
                }
            } else {
                if !live_effective.insert(version.effective_from) {
                    return Err(PricingScheduleError::InvalidTimeline);
                }
                future_count += usize::from(version.effective_from > now);
            }
            version.validated_payload()?;
        }
        if future_count > 1 {
            return Err(PricingScheduleError::FutureVersionExists);
        }
        Ok(())
    }

    pub fn effective_version(
        &self,
        pricing_at: i64,
    ) -> Result<&PricingScheduleVersionV2, PricingScheduleError> {
        if pricing_at < 0 {
            return Err(PricingScheduleError::InvalidTimestamp);
        }
        self.versions
            .iter()
            .filter(|version| {
                version.cancelled_at.is_none() && version.effective_from <= pricing_at
            })
            .max_by_key(|version| (version.effective_from, version.id))
            .ok_or(PricingScheduleError::NoEffectiveVersion)
    }

    pub fn preview_at(
        &self,
        pricing_at: i64,
    ) -> Result<PricingSchedulePreviewV1, PricingScheduleError> {
        self.effective_version(pricing_at)?.preview_at(pricing_at)
    }

    pub fn next_safe_boundary(&self, pricing_at: i64) -> Result<i64, PricingScheduleError> {
        let version = self.effective_version(pricing_at)?;
        let second_boundary = version
            .validated_payload()?
            .next_safe_boundary(pricing_at)?;
        Ok(self
            .versions
            .iter()
            .filter(|candidate| {
                candidate.cancelled_at.is_none() && candidate.effective_from > pricing_at
            })
            .map(|candidate| candidate.effective_from)
            .min()
            .map_or(second_boundary, |effective_from| {
                second_boundary.min(effective_from)
            }))
    }

    pub fn plan_version(
        &self,
        expected_revision: i64,
        version_id: i64,
        effective_from: i64,
        payload: ValidatedPricingScheduleV1,
        now: i64,
    ) -> Result<PricingScheduleVersionPlanV2, PricingScheduleError> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(PricingScheduleError::RevisionConflict);
        }
        if self.root.archived_at.is_some() {
            return Err(PricingScheduleError::Archived);
        }
        if version_id <= 0
            || self.versions.iter().any(|version| version.id == version_id)
            || effective_from < now
        {
            return Err(PricingScheduleError::InvalidTimeline);
        }
        if effective_from > now
            && self
                .versions
                .iter()
                .any(|version| version.cancelled_at.is_none() && version.effective_from > now)
        {
            return Err(PricingScheduleError::FutureVersionExists);
        }
        if self.versions.iter().any(|version| {
            version.cancelled_at.is_none() && version.effective_from == effective_from
        }) {
            return Err(PricingScheduleError::InvalidTimeline);
        }
        let new_revision = expected_revision
            .checked_add(1)
            .ok_or(PricingScheduleError::Overflow)?;
        Ok(PricingScheduleVersionPlanV2::Create {
            expected_revision,
            new_revision,
            version: PricingScheduleVersionV2 {
                id: version_id,
                schedule_id: self.root.id,
                effective_from,
                created_at: now,
                cancelled_at: None,
                cancellation_reason: None,
                schema_version: PRICING_SCHEDULE_SCHEMA_VERSION,
                canonical_payload: payload.canonical,
                payload_digest: payload.digest,
            },
        })
    }

    pub fn plan_cancel(
        &self,
        expected_revision: i64,
        version_id: i64,
        now: i64,
        reason: String,
    ) -> Result<PricingScheduleCancellationPlanV2, PricingScheduleError> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(PricingScheduleError::RevisionConflict);
        }
        if self.root.archived_at.is_some() {
            return Err(PricingScheduleError::Archived);
        }
        let version = self
            .versions
            .iter()
            .find(|version| version.id == version_id)
            .ok_or(PricingScheduleError::CancellationNotAllowed)?;
        let reason = reason.trim().to_owned();
        if version.cancelled_at.is_some()
            || now < version.created_at
            || now >= version.effective_from
            || reason.is_empty()
            || reason.len() > 500
            || reason.chars().any(char::is_control)
        {
            return Err(PricingScheduleError::CancellationNotAllowed);
        }
        Ok(PricingScheduleCancellationPlanV2::Cancel {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(PricingScheduleError::Overflow)?,
            version_id,
            cancelled_at: now,
            reason,
        })
    }

    pub fn validate_archive(
        &self,
        expected_revision: i64,
        now: i64,
    ) -> Result<i64, PricingScheduleError> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(PricingScheduleError::RevisionConflict);
        }
        if self.root.archived_at.is_some() {
            return Err(PricingScheduleError::Archived);
        }
        expected_revision
            .checked_add(1)
            .ok_or(PricingScheduleError::Overflow)
    }

    pub fn validate_physical_delete(
        &self,
        now: i64,
        _references: super::PricingScheduleDeleteReferencesV1,
    ) -> Result<(), PricingScheduleError> {
        self.validate(now)?;
        Err(PricingScheduleError::DeleteNotAllowed)
    }

    pub fn future_version(&self, now: i64) -> Option<&PricingScheduleVersionV2> {
        self.versions
            .iter()
            .filter(|v| v.cancelled_at.is_none() && v.effective_from > now)
            .min_by_key(|v| (v.effective_from, v.id))
    }

    pub fn editing_base(&self, now: i64) -> Option<&PricingScheduleVersionV2> {
        self.effective_version(now)
            .ok()
            .or_else(|| self.future_version(now))
            .or_else(|| {
                self.versions
                    .iter()
                    .max_by_key(|v| (v.effective_from, v.id))
            })
    }
}

#[cfg(test)]
mod tests;
