//! Current Rate Card identity and immutable effective-time publication contracts.
use super::{RateCardError, ValidatedPricingPayload};
use crate::{cost::rate_card::CurrencyCode, model::BillingScene};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateCardRoot {
    pub id: i64,
    pub name_key: String,
    pub name: String,
    pub description: Option<String>,
    pub scene: BillingScene,
    pub currency_code: CurrencyCode,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardVersion {
    pub id: i64,
    pub rate_card_id: i64,
    pub effective_from: i64,
    pub pricing_payload: String,
    pub schedule_id: Option<i64>,
    pub cancelled_at: Option<i64>,
    pub cancellation_reason: Option<String>,
    pub created_at: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardAggregate {
    pub root: RateCardRoot,
    pub versions: Vec<RateCardVersion>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RateCardVersionPlan {
    Create {
        expected_revision: i64,
        new_revision: i64,
        version: RateCardVersion,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RateCardCancellationPlan {
    Cancel {
        expected_revision: i64,
        new_revision: i64,
        version_id: i64,
        cancelled_at: i64,
        reason: String,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RateCardLifecycleError {
    #[error("Rate Card metadata is invalid")]
    InvalidMetadata,
    #[error("Rate Card timeline is invalid")]
    InvalidTimeline,
    #[error("Rate Card already has a future version")]
    FutureVersionExists,
    #[error("Rate Card revision changed")]
    RevisionConflict,
    #[error("Rate Card version cannot be cancelled")]
    CancellationNotAllowed,
    #[error("Rate Card revision overflow")]
    Overflow,
    #[error(transparent)]
    Pricing(#[from] RateCardError),
}
pub fn normalize_rate_card_name(name: &str) -> Result<(String, String), RateCardLifecycleError> {
    if name.trim().is_empty() || name.len() > 120 || name.chars().any(char::is_control) {
        return Err(RateCardLifecycleError::InvalidMetadata);
    }
    Ok((name.to_owned(), name.trim().to_lowercase()))
}
impl RateCardRoot {
    pub fn validate(&self) -> Result<(), RateCardLifecycleError> {
        normalize_rate_card_name(&self.name)?;
        super::validate_pricing_currency(&self.currency_code)?;
        if self.id <= 0
            || self.name_key.is_empty()
            || self.name_key != self.name_key.trim().to_lowercase()
            || self.revision < 0
            || self.created_at < 0
            || self.updated_at < self.created_at
            || self
                .description
                .as_ref()
                .is_some_and(|value| value.len() > 1000 || value.chars().any(char::is_control))
        {
            return Err(RateCardLifecycleError::InvalidMetadata);
        }
        Ok(())
    }
}
impl RateCardVersion {
    pub fn validated_pricing(
        &self,
        root: &RateCardRoot,
    ) -> Result<ValidatedPricingPayload, RateCardLifecycleError> {
        root.validate()?;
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
            return Err(RateCardLifecycleError::InvalidTimeline);
        }
        Ok(ValidatedPricingPayload::from_json(
            root.scene,
            self.schedule_id,
            &self.pricing_payload,
        )?)
    }
}
impl RateCardAggregate {
    pub fn validate(&self, now: i64) -> Result<(), RateCardLifecycleError> {
        self.root.validate()?;
        if now < 0 {
            return Err(RateCardLifecycleError::InvalidTimeline);
        }
        let mut ids = BTreeSet::new();
        let mut effective = BTreeSet::new();
        let mut future = 0;
        for v in &self.versions {
            v.validated_pricing(&self.root)?;
            if !ids.insert(v.id) {
                return Err(RateCardLifecycleError::InvalidTimeline);
            }
            if v.cancelled_at.is_none() {
                if !effective.insert(v.effective_from) {
                    return Err(RateCardLifecycleError::InvalidTimeline);
                }
                future += usize::from(v.effective_from > now);
            }
        }
        if future > 1 {
            return Err(RateCardLifecycleError::FutureVersionExists);
        }
        Ok(())
    }
    pub fn effective_version(&self, at: i64) -> Option<&RateCardVersion> {
        self.versions
            .iter()
            .filter(|v| v.cancelled_at.is_none() && v.effective_from <= at)
            .max_by_key(|v| (v.effective_from, v.created_at, v.id))
    }
    pub fn future_version(&self, at: i64) -> Option<&RateCardVersion> {
        self.versions
            .iter()
            .filter(|v| v.cancelled_at.is_none() && v.effective_from > at)
            .min_by_key(|v| (v.effective_from, v.created_at, v.id))
    }
    pub fn editing_base(&self, at: i64) -> Option<&RateCardVersion> {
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
        pricing: ValidatedPricingPayload,
        now: i64,
    ) -> Result<RateCardVersionPlan, RateCardLifecycleError> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(RateCardLifecycleError::RevisionConflict);
        }
        if pricing.scene() != self.root.scene
            || id <= 0
            || self.versions.iter().any(|v| v.id == id)
            || effective_from < now
            || now < self.root.updated_at
        {
            return Err(RateCardLifecycleError::InvalidTimeline);
        }
        if effective_from > now && self.future_version(now).is_some() {
            return Err(RateCardLifecycleError::FutureVersionExists);
        }
        if self
            .versions
            .iter()
            .any(|v| v.cancelled_at.is_none() && v.effective_from == effective_from)
        {
            return Err(RateCardLifecycleError::InvalidTimeline);
        }
        Ok(RateCardVersionPlan::Create {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(RateCardLifecycleError::Overflow)?,
            version: RateCardVersion {
                id,
                rate_card_id: self.root.id,
                effective_from,
                pricing_payload: pricing.canonical().to_owned(),
                schedule_id: pricing.schedule_id(),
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
    ) -> Result<RateCardCancellationPlan, RateCardLifecycleError> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(RateCardLifecycleError::RevisionConflict);
        }
        let v = self
            .versions
            .iter()
            .find(|v| v.id == id)
            .ok_or(RateCardLifecycleError::CancellationNotAllowed)?;
        let reason = reason.trim().to_owned();
        if v.cancelled_at.is_some()
            || now < self.root.updated_at
            || now < v.created_at
            || now >= v.effective_from
            || reason.is_empty()
            || reason.len() > 500
            || reason.chars().any(char::is_control)
        {
            return Err(RateCardLifecycleError::CancellationNotAllowed);
        }
        Ok(RateCardCancellationPlan::Cancel {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(RateCardLifecycleError::Overflow)?,
            version_id: id,
            cancelled_at: now,
            reason,
        })
    }
}
