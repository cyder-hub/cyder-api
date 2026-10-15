//! Current Rate Card identity and immutable effective-time publication contracts.
use super::{PRICING_V4_SCHEMA_VERSION, RateCardV4Error, ValidatedPricingPayloadV4};
use crate::{canonical::ContentDigest, cost::rate_card::CurrencyCode, model::BillingScene};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateCardRootV4 {
    pub id: i64,
    pub name_key: String,
    pub name: String,
    pub description: Option<String>,
    pub scene: BillingScene,
    pub currency_code: CurrencyCode,
    pub revision: i64,
    pub archived_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardVersionV4 {
    pub id: i64,
    pub rate_card_id: i64,
    pub effective_from: i64,
    pub pricing_schema_version: u32,
    pub pricing_payload: String,
    pub schedule_id: Option<i64>,
    pub payload_hash: ContentDigest,
    pub cancelled_at: Option<i64>,
    pub cancellation_reason: Option<String>,
    pub created_at: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardAggregateV4 {
    pub root: RateCardRootV4,
    pub versions: Vec<RateCardVersionV4>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RateCardVersionPlanV4 {
    Create {
        expected_revision: i64,
        new_revision: i64,
        version: RateCardVersionV4,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RateCardCancellationPlanV4 {
    Cancel {
        expected_revision: i64,
        new_revision: i64,
        version_id: i64,
        cancelled_at: i64,
        reason: String,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RateCardLifecycleErrorV4 {
    #[error("Rate Card metadata is invalid")]
    InvalidMetadata,
    #[error("Rate Card timeline is invalid")]
    InvalidTimeline,
    #[error("Rate Card already has a future version")]
    FutureVersionExists,
    #[error("Rate Card revision changed")]
    RevisionConflict,
    #[error("Rate Card is archived")]
    Archived,
    #[error("Rate Card version cannot be cancelled")]
    CancellationNotAllowed,
    #[error("Rate Card revision overflow")]
    Overflow,
    #[error(transparent)]
    Pricing(#[from] RateCardV4Error),
}
pub fn normalize_rate_card_name(name: &str) -> Result<(String, String), RateCardLifecycleErrorV4> {
    if name.trim().is_empty() || name.len() > 120 || name.chars().any(char::is_control) {
        return Err(RateCardLifecycleErrorV4::InvalidMetadata);
    }
    Ok((name.to_owned(), name.trim().to_lowercase()))
}
impl RateCardRootV4 {
    pub fn validate(&self) -> Result<(), RateCardLifecycleErrorV4> {
        normalize_rate_card_name(&self.name)?;
        if self.id <= 0
            || self.name_key.is_empty()
            || self.name_key != self.name_key.trim().to_lowercase()
            || self.revision < 0
            || self.created_at < 0
            || self.updated_at < self.created_at
            || self
                .archived_at
                .is_some_and(|at| at < self.created_at || at > self.updated_at)
            || self
                .description
                .as_ref()
                .is_some_and(|value| value.len() > 1000 || value.chars().any(char::is_control))
        {
            return Err(RateCardLifecycleErrorV4::InvalidMetadata);
        }
        Ok(())
    }
}
impl RateCardVersionV4 {
    pub fn validated_pricing(
        &self,
        root: &RateCardRootV4,
    ) -> Result<ValidatedPricingPayloadV4, RateCardLifecycleErrorV4> {
        if self.id <= 0
            || self.rate_card_id != root.id
            || self.created_at < 0
            || self.effective_from < self.created_at
            || self.cancelled_at.is_some() != self.cancellation_reason.is_some()
            || self
                .cancelled_at
                .is_some_and(|at| at < self.created_at || at >= self.effective_from)
            || self.cancellation_reason.as_ref().is_some_and(|reason| {
                reason.trim().is_empty()
                    || reason.len() > 500
                    || reason.chars().any(char::is_control)
            })
        {
            return Err(RateCardLifecycleErrorV4::InvalidTimeline);
        }
        Ok(ValidatedPricingPayloadV4::decode(
            root.scene,
            self.pricing_schema_version,
            self.schedule_id,
            &self.pricing_payload,
            self.payload_hash,
        )?)
    }
}
impl RateCardAggregateV4 {
    pub fn validate(&self, now: i64) -> Result<(), RateCardLifecycleErrorV4> {
        self.root.validate()?;
        if now < 0 {
            return Err(RateCardLifecycleErrorV4::InvalidTimeline);
        }
        let mut ids = BTreeSet::new();
        let mut effective = BTreeSet::new();
        let mut future = 0;
        for v in &self.versions {
            v.validated_pricing(&self.root)?;
            if !ids.insert(v.id) {
                return Err(RateCardLifecycleErrorV4::InvalidTimeline);
            }
            if v.cancelled_at.is_none() {
                if !effective.insert(v.effective_from) {
                    return Err(RateCardLifecycleErrorV4::InvalidTimeline);
                }
                future += usize::from(v.effective_from > now);
            }
        }
        if future > 1 {
            return Err(RateCardLifecycleErrorV4::FutureVersionExists);
        }
        Ok(())
    }
    pub fn effective_version(&self, at: i64) -> Option<&RateCardVersionV4> {
        self.versions
            .iter()
            .filter(|v| v.cancelled_at.is_none() && v.effective_from <= at)
            .max_by_key(|v| (v.effective_from, v.created_at, v.id))
    }
    pub fn future_version(&self, at: i64) -> Option<&RateCardVersionV4> {
        self.versions
            .iter()
            .filter(|v| v.cancelled_at.is_none() && v.effective_from > at)
            .min_by_key(|v| (v.effective_from, v.created_at, v.id))
    }
    pub fn editing_base(&self, at: i64) -> Option<&RateCardVersionV4> {
        self.effective_version(at)
            .or_else(|| self.future_version(at))
            .or_else(|| {
                self.versions
                    .iter()
                    .max_by_key(|v| (v.effective_from, v.created_at, v.id))
            })
    }
    pub fn plan_version(
        &self,
        expected_revision: i64,
        id: i64,
        effective_from: i64,
        pricing: ValidatedPricingPayloadV4,
        now: i64,
    ) -> Result<RateCardVersionPlanV4, RateCardLifecycleErrorV4> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(RateCardLifecycleErrorV4::RevisionConflict);
        }
        if self.root.archived_at.is_some() {
            return Err(RateCardLifecycleErrorV4::Archived);
        }
        if pricing.scene() != self.root.scene
            || id <= 0
            || self.versions.iter().any(|v| v.id == id)
            || effective_from < now
            || now < self.root.updated_at
        {
            return Err(RateCardLifecycleErrorV4::InvalidTimeline);
        }
        if effective_from > now && self.future_version(now).is_some() {
            return Err(RateCardLifecycleErrorV4::FutureVersionExists);
        }
        if self
            .versions
            .iter()
            .any(|v| v.cancelled_at.is_none() && v.effective_from == effective_from)
        {
            return Err(RateCardLifecycleErrorV4::InvalidTimeline);
        }
        Ok(RateCardVersionPlanV4::Create {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(RateCardLifecycleErrorV4::Overflow)?,
            version: RateCardVersionV4 {
                id,
                rate_card_id: self.root.id,
                effective_from,
                pricing_schema_version: PRICING_V4_SCHEMA_VERSION,
                pricing_payload: pricing.canonical().to_owned(),
                schedule_id: pricing.schedule_id(),
                payload_hash: pricing.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: now,
            },
        })
    }
    pub fn plan_cancel(
        &self,
        expected_revision: i64,
        id: i64,
        now: i64,
        reason: String,
    ) -> Result<RateCardCancellationPlanV4, RateCardLifecycleErrorV4> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(RateCardLifecycleErrorV4::RevisionConflict);
        }
        let v = self
            .versions
            .iter()
            .find(|v| v.id == id)
            .ok_or(RateCardLifecycleErrorV4::CancellationNotAllowed)?;
        let reason = reason.trim().to_owned();
        if v.cancelled_at.is_some()
            || now < self.root.updated_at
            || now < v.created_at
            || now >= v.effective_from
            || reason.is_empty()
            || reason.len() > 500
            || reason.chars().any(char::is_control)
        {
            return Err(RateCardLifecycleErrorV4::CancellationNotAllowed);
        }
        Ok(RateCardCancellationPlanV4::Cancel {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(RateCardLifecycleErrorV4::Overflow)?,
            version_id: id,
            cancelled_at: now,
            reason,
        })
    }
    pub fn validate_archive(
        &self,
        expected_revision: i64,
        now: i64,
    ) -> Result<i64, RateCardLifecycleErrorV4> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(RateCardLifecycleErrorV4::RevisionConflict);
        }
        if self.root.archived_at.is_some() {
            return Err(RateCardLifecycleErrorV4::Archived);
        }
        if now < self.root.updated_at {
            return Err(RateCardLifecycleErrorV4::InvalidMetadata);
        }
        expected_revision
            .checked_add(1)
            .ok_or(RateCardLifecycleErrorV4::Overflow)
    }
}
#[cfg(test)]
mod tests;
