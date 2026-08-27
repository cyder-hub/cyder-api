use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{VersionPhase, VersionState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateCardRevisionTarget {
    Card(i64),
    Draft(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateCardMissingTarget {
    Card(i64),
    Version(i64),
    Draft(i64),
    Model(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishedTimelineEntry {
    pub rate_card_id: i64,
    pub version_id: i64,
    pub effective_from: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum PublishedVersionResolutionError {
    #[error("pricing_at must be non-negative")]
    NegativePricingAt,
    #[error("Rate Card {rate_card_id} has no effective published version at {pricing_at}")]
    NoEffectiveVersion { rate_card_id: i64, pricing_at: i64 },
}

pub fn resolve_published_version(
    rate_card_id: i64,
    timeline: &[PublishedTimelineEntry],
    pricing_at: i64,
) -> Result<PublishedTimelineEntry, PublishedVersionResolutionError> {
    if pricing_at < 0 {
        return Err(PublishedVersionResolutionError::NegativePricingAt);
    }
    timeline
        .iter()
        .copied()
        .filter(|entry| entry.rate_card_id == rate_card_id && entry.effective_from <= pricing_at)
        .max_by_key(|entry| (entry.effective_from, entry.version_id))
        .ok_or(PublishedVersionResolutionError::NoEffectiveVersion {
            rate_card_id,
            pricing_at,
        })
}

pub fn derive_version_phase(
    state: VersionState,
    version_id: i64,
    effective_from: Option<i64>,
    current_version_id: Option<i64>,
    now: i64,
) -> VersionPhase {
    match state {
        VersionState::Draft => VersionPhase::Draft,
        VersionState::Cancelled => VersionPhase::Cancelled,
        VersionState::Published if effective_from.is_some_and(|at| at > now) => {
            VersionPhase::Future
        }
        VersionState::Published if current_version_id == Some(version_id) => VersionPhase::Current,
        VersionState::Published => VersionPhase::Historical,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(card: i64, version: i64, at: i64) -> PublishedTimelineEntry {
        PublishedTimelineEntry {
            rate_card_id: card,
            version_id: version,
            effective_from: at,
        }
    }

    #[test]
    fn resolver_selects_latest_effective_entry_independent_of_input_order() {
        let timeline = [entry(1, 12, 300), entry(2, 99, 50), entry(1, 10, 100)];
        assert_eq!(
            resolve_published_version(1, &timeline, 299).unwrap(),
            entry(1, 10, 100)
        );
        assert_eq!(
            resolve_published_version(1, &timeline, 300).unwrap(),
            entry(1, 12, 300)
        );
    }

    #[test]
    fn resolver_reports_negative_or_no_effective_version_without_fallback() {
        let timeline = [entry(1, 10, 100)];
        assert_eq!(
            resolve_published_version(1, &timeline, -1),
            Err(PublishedVersionResolutionError::NegativePricingAt)
        );
        assert_eq!(
            resolve_published_version(1, &timeline, 99),
            Err(PublishedVersionResolutionError::NoEffectiveVersion {
                rate_card_id: 1,
                pricing_at: 99,
            })
        );
        assert!(matches!(
            resolve_published_version(2, &timeline, 1_000),
            Err(PublishedVersionResolutionError::NoEffectiveVersion { .. })
        ));
    }

    #[test]
    fn phase_derivation_keeps_cancelled_and_future_out_of_current() {
        assert_eq!(
            derive_version_phase(VersionState::Draft, 1, None, None, 100),
            VersionPhase::Draft
        );
        assert_eq!(
            derive_version_phase(VersionState::Cancelled, 2, Some(50), Some(2), 100),
            VersionPhase::Cancelled
        );
        assert_eq!(
            derive_version_phase(VersionState::Published, 3, Some(101), Some(2), 100),
            VersionPhase::Future
        );
        assert_eq!(
            derive_version_phase(VersionState::Published, 2, Some(50), Some(2), 100),
            VersionPhase::Current
        );
        assert_eq!(
            derive_version_phase(VersionState::Published, 1, Some(10), Some(2), 100),
            VersionPhase::Historical
        );
    }
}
