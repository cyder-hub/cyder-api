use serde::{Deserialize, Serialize};

use crate::{
    channel::ChannelApiId,
    enums::{ActualResponseMode, RequestOperation},
};

use super::OperationsError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RuleKind {
    UpstreamAvailability,
    UpstreamRateLimit,
    CredentialAuthentication,
    SlowResponse,
    OwnerFailure,
    PersistentBacklog,
    CostCompleteness,
}

/// Closed real product owners, never a caller-supplied label or User identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OperationsOwner {
    RequestEvidencePersistence,
    RequestEvidencePostCommit,
    RequestArtifactWriter,
    RequestArtifactReconciler,
    CatalogMemoryCacheCleanup,
    MetricsReconciliation,
    CostAnalysisReconciliation,
    FxRateRefresh,
    CreditReplenishment,
    CreditRuntimeReconciliation,
    ManagerSessionCleanup,
    OpsEventEvaluation,
    OpsNotificationDelivery,
    DatabaseRuntime,
    ArtifactStorage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostGapKind {
    MissingPrice,
    UnknownUsage,
    MissingFx,
    PendingSettlement,
    PendingProjection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum EventScope {
    Service {
        provider_id: i64,
        channel_api: ChannelApiId,
        operation: RequestOperation,
        response_mode: ActualResponseMode,
    },
    Credential {
        credential_id: i64,
    },
    Owner {
        owner: OperationsOwner,
    },
    CostGap {
        category: CostGapKind,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventKey {
    pub rule: RuleKind,
    pub scope: EventScope,
}
impl EventKey {
    /// Kept decodable for saved settings/history; never evaluated or sent.
    pub const fn is_retired(self) -> bool {
        matches!(
            (self.rule, self.scope),
            (
                RuleKind::OwnerFailure | RuleKind::PersistentBacklog,
                EventScope::Owner {
                    owner: OperationsOwner::MetricsReconciliation
                        | OperationsOwner::CostAnalysisReconciliation
                }
            ) | (
                RuleKind::CostCompleteness,
                EventScope::CostGap {
                    category: CostGapKind::PendingProjection | CostGapKind::MissingFx
                }
            )
        )
    }
    pub fn validate(self) -> Result<(), OperationsError> {
        let valid = matches!(
            (self.rule, self.scope),
            (
                RuleKind::UpstreamAvailability
                    | RuleKind::UpstreamRateLimit
                    | RuleKind::SlowResponse,
                EventScope::Service {
                    provider_id: 1..,
                    ..
                }
            ) | (
                RuleKind::CredentialAuthentication,
                EventScope::Credential { credential_id: 1.. }
            ) | (
                RuleKind::OwnerFailure | RuleKind::PersistentBacklog,
                EventScope::Owner { .. }
            ) | (RuleKind::CostCompleteness, EventScope::CostGap { .. })
        );
        valid.then_some(()).ok_or(OperationsError::InvalidScope)
    }
    /// Delivery failures remain read projections; never notify recursively.
    pub const fn permits_notification(self) -> bool {
        !self.is_retired()
            && !matches!(
                self.scope,
                EventScope::Owner {
                    owner: OperationsOwner::OpsNotificationDelivery
                }
            )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum RuleParameters {
    Rate {
        window_ms: i64,
        min_samples: u32,
        trigger_bps: u16,
        recovery_bps: u16,
        hold_ms: i64,
    },
    Authentication {
        window_ms: i64,
        min_failures: u32,
    },
    Latency {
        window_ms: i64,
        min_samples: u32,
        p95_threshold_ms: Option<u64>,
        hold_ms: i64,
    },
    Owner {
        degraded_hold_ms: i64,
        recovery_hold_ms: i64,
    },
    Backlog {
        trigger_bps: u16,
        recovery_bps: u16,
        oldest_ms: i64,
        hold_ms: i64,
    },
    Cost {
        observation_ms: i64,
        min_requests: u32,
    },
}

fn bounded_time(value: i64, allow_zero: bool) -> bool {
    ((if allow_zero { 0 } else { 30_000 })..=86_400_000).contains(&value)
}
fn bounded_samples(value: u32) -> bool {
    (1..=10_000).contains(&value)
}
fn hysteresis(trigger: u16, recovery: u16) -> bool {
    (1..=10_000).contains(&trigger) && recovery > 0 && recovery < trigger
}
impl RuleParameters {
    pub fn defaults(kind: RuleKind) -> Self {
        match kind {
            RuleKind::UpstreamAvailability | RuleKind::UpstreamRateLimit => Self::Rate {
                window_ms: 300_000,
                min_samples: 10,
                trigger_bps: 2000,
                recovery_bps: 1000,
                hold_ms: 120_000,
            },
            RuleKind::CredentialAuthentication => Self::Authentication {
                window_ms: 300_000,
                min_failures: 3,
            },
            RuleKind::SlowResponse => Self::Latency {
                window_ms: 300_000,
                min_samples: 20,
                p95_threshold_ms: None,
                hold_ms: 120_000,
            },
            RuleKind::OwnerFailure => Self::Owner {
                degraded_hold_ms: 120_000,
                recovery_hold_ms: 300_000,
            },
            RuleKind::PersistentBacklog => Self::Backlog {
                trigger_bps: 8000,
                recovery_bps: 5000,
                oldest_ms: 300_000,
                hold_ms: 300_000,
            },
            RuleKind::CostCompleteness => Self::Cost {
                observation_ms: 900_000,
                min_requests: 1,
            },
        }
    }
    pub fn validate(&self, kind: RuleKind) -> Result<(), OperationsError> {
        let valid = match *self {
            Self::Rate {
                window_ms,
                min_samples,
                trigger_bps,
                recovery_bps,
                hold_ms,
            } => {
                matches!(
                    kind,
                    RuleKind::UpstreamAvailability | RuleKind::UpstreamRateLimit
                ) && bounded_time(window_ms, false)
                    && bounded_samples(min_samples)
                    && hysteresis(trigger_bps, recovery_bps)
                    && bounded_time(hold_ms, true)
            }
            Self::Authentication {
                window_ms,
                min_failures,
            } => {
                kind == RuleKind::CredentialAuthentication
                    && bounded_time(window_ms, false)
                    && bounded_samples(min_failures)
            }
            Self::Latency {
                window_ms,
                min_samples,
                p95_threshold_ms,
                hold_ms,
            } => {
                kind == RuleKind::SlowResponse
                    && bounded_time(window_ms, false)
                    && bounded_samples(min_samples)
                    && p95_threshold_ms
                        .is_none_or(|threshold| (1..=86_400_000).contains(&threshold))
                    && bounded_time(hold_ms, true)
            }
            Self::Owner {
                degraded_hold_ms,
                recovery_hold_ms,
            } => {
                kind == RuleKind::OwnerFailure
                    && bounded_time(degraded_hold_ms, true)
                    && bounded_time(recovery_hold_ms, false)
            }
            Self::Backlog {
                trigger_bps,
                recovery_bps,
                oldest_ms,
                hold_ms,
            } => {
                kind == RuleKind::PersistentBacklog
                    && hysteresis(trigger_bps, recovery_bps)
                    && bounded_time(oldest_ms, false)
                    && bounded_time(hold_ms, true)
            }
            Self::Cost {
                observation_ms,
                min_requests,
            } => {
                kind == RuleKind::CostCompleteness
                    && bounded_time(observation_ms, false)
                    && bounded_samples(min_requests)
            }
        };
        valid
            .then_some(())
            .ok_or(OperationsError::InvalidParameters)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleConfig {
    pub kind: RuleKind,
    pub scope: EventScope,
    pub enabled: bool,
    pub parameters: RuleParameters,
    pub repeat_interval_ms: i64,
}
impl RuleConfig {
    pub fn default_for(kind: RuleKind, scope: EventScope) -> Result<Self, OperationsError> {
        let config = Self {
            kind,
            scope,
            enabled: kind != RuleKind::SlowResponse,
            parameters: RuleParameters::defaults(kind),
            repeat_interval_ms: 1_800_000,
        };
        config.validate()?;
        Ok(config)
    }
    pub const fn key(&self) -> EventKey {
        EventKey {
            rule: self.kind,
            scope: self.scope,
        }
    }
    pub fn validate(&self) -> Result<(), OperationsError> {
        self.key().validate()?;
        self.parameters.validate(self.kind)?;
        if self.enabled
            && matches!(
                self.parameters,
                RuleParameters::Latency {
                    p95_threshold_ms: None,
                    ..
                }
            )
        {
            return Err(OperationsError::InvalidParameters);
        }
        if !(60_000..=86_400_000).contains(&self.repeat_interval_ms) {
            return Err(OperationsError::InvalidParameters);
        }
        Ok(())
    }
}

/// Existing retired payloads remain editable alongside live rules. A retired
/// key cannot be newly configured or move from disabled to enabled.
pub fn preserves_retired_rules(current: &[RuleConfig], candidate: &[RuleConfig]) -> bool {
    candidate.iter().all(|rule| {
        !rule.key().is_retired()
            || current
                .iter()
                .find(|old| old.key() == rule.key())
                .is_some_and(|old| old.enabled || !rule.enabled)
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ObservationState {
    Fresh,
    NoSamples,
    Unavailable,
    Building,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleVerdict {
    Fault,
    Healthy,
    Observe,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuleEvaluation {
    pub observation: ObservationState,
    pub verdict: RuleVerdict,
    pub trigger_hold_ms: i64,
    pub recovery_hold_ms: i64,
    pub permanent_gap: bool,
}
impl RuleEvaluation {
    pub const fn unknown(observation: ObservationState) -> Self {
        Self {
            observation,
            verdict: RuleVerdict::Observe,
            trigger_hold_ms: 0,
            recovery_hold_ms: 0,
            permanent_gap: false,
        }
    }
}

/// Inputs are retained facts/current owner state, never raw errors or bodies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleObservation {
    Rate {
        samples: u64,
        failures: u64,
    },
    Authentication {
        failures: u64,
        new_success_at_ms: Option<i64>,
        last_failure_at_ms: Option<i64>,
    },
    Latency {
        samples: u64,
        p95_lower_ms: u64,
        p95_upper_ms: Option<u64>,
    },
    Owner {
        failed: bool,
        degraded: bool,
        permanent_gap: bool,
        new_successful_work: bool,
    },
    Backlog {
        pending: u64,
        capacity: Option<u64>,
        oldest_pending_ms: Option<i64>,
    },
    Cost {
        unresolved_requests: u64,
        oldest_unresolved_ms: Option<i64>,
        current_scan_complete: bool,
    },
    Unknown(ObservationState),
}
impl RuleConfig {
    pub fn evaluate(
        &self,
        input: RuleObservation,
        now_ms: i64,
    ) -> Result<RuleEvaluation, OperationsError> {
        self.validate()?;
        super::checked_time(now_ms)?;
        if let RuleObservation::Unknown(state) = input {
            if state == ObservationState::Fresh {
                return Err(OperationsError::InvalidParameters);
            }
            return Ok(RuleEvaluation::unknown(state));
        }
        let mut result = RuleEvaluation::unknown(ObservationState::Fresh);
        match (&self.parameters, input) {
            (
                RuleParameters::Rate {
                    min_samples,
                    trigger_bps,
                    recovery_bps,
                    hold_ms,
                    ..
                },
                RuleObservation::Rate { samples, failures },
            ) => {
                if failures > samples {
                    return Err(OperationsError::InvalidParameters);
                }
                if samples < u64::from(*min_samples) {
                    return Ok(RuleEvaluation::unknown(ObservationState::NoSamples));
                }
                result.verdict = if u128::from(failures) * 10_000
                    >= u128::from(samples) * u128::from(*trigger_bps)
                {
                    RuleVerdict::Fault
                } else if u128::from(failures) * 10_000
                    < u128::from(samples) * u128::from(*recovery_bps)
                {
                    RuleVerdict::Healthy
                } else {
                    RuleVerdict::Observe
                };
                result.trigger_hold_ms = *hold_ms;
                result.recovery_hold_ms = *hold_ms;
            }
            (
                RuleParameters::Authentication {
                    min_failures,
                    window_ms,
                },
                RuleObservation::Authentication {
                    failures,
                    new_success_at_ms,
                    last_failure_at_ms,
                },
            ) => {
                if new_success_at_ms
                    .into_iter()
                    .chain(last_failure_at_ms)
                    .any(|t| t < 0 || t > now_ms)
                {
                    return Err(OperationsError::InvalidTime);
                }
                result.verdict = if failures >= u64::from(*min_failures) {
                    RuleVerdict::Fault
                } else if new_success_at_ms.is_some_and(|success| {
                    now_ms - success >= *window_ms
                        && last_failure_at_ms.is_none_or(|failure| failure < success)
                }) {
                    RuleVerdict::Healthy
                } else {
                    RuleVerdict::Observe
                };
            }
            (
                RuleParameters::Latency {
                    min_samples,
                    p95_threshold_ms,
                    hold_ms,
                    ..
                },
                RuleObservation::Latency {
                    samples,
                    p95_lower_ms,
                    p95_upper_ms,
                },
            ) => {
                if p95_upper_ms.is_some_and(|upper| upper < p95_lower_ms) {
                    return Err(OperationsError::InvalidParameters);
                }
                if samples < u64::from(*min_samples) {
                    return Ok(RuleEvaluation::unknown(ObservationState::NoSamples));
                }
                let threshold = p95_threshold_ms.ok_or(OperationsError::InvalidParameters)?;
                result.verdict = if p95_lower_ms > threshold {
                    RuleVerdict::Fault
                } else if p95_upper_ms
                    .is_some_and(|upper| u128::from(upper) * 5 < u128::from(threshold) * 4)
                {
                    RuleVerdict::Healthy
                } else {
                    RuleVerdict::Observe
                };
                result.trigger_hold_ms = *hold_ms;
                result.recovery_hold_ms = *hold_ms;
            }
            (
                RuleParameters::Owner {
                    degraded_hold_ms,
                    recovery_hold_ms,
                },
                RuleObservation::Owner {
                    failed,
                    degraded,
                    permanent_gap,
                    new_successful_work,
                },
            ) => {
                result.permanent_gap = permanent_gap;
                result.verdict = if failed || degraded || permanent_gap {
                    RuleVerdict::Fault
                } else if new_successful_work {
                    RuleVerdict::Healthy
                } else {
                    RuleVerdict::Observe
                };
                result.trigger_hold_ms = if failed || permanent_gap {
                    0
                } else {
                    *degraded_hold_ms
                };
                result.recovery_hold_ms = *recovery_hold_ms;
            }
            (
                RuleParameters::Backlog {
                    trigger_bps,
                    recovery_bps,
                    oldest_ms,
                    hold_ms,
                },
                RuleObservation::Backlog {
                    pending,
                    capacity,
                    oldest_pending_ms,
                },
            ) => {
                if capacity == Some(0)
                    || oldest_pending_ms.is_some_and(|t| t < 0 || t > now_ms)
                    || (pending == 0 && oldest_pending_ms.is_some())
                {
                    return Err(OperationsError::InvalidParameters);
                }
                let aged =
                    pending > 0 && oldest_pending_ms.is_some_and(|t| now_ms - t > *oldest_ms);
                let high = capacity.is_some_and(|cap| {
                    u128::from(pending) * 10_000 >= u128::from(cap) * u128::from(*trigger_bps)
                });
                let low = pending == 0
                    || capacity.is_some_and(|cap| {
                        u128::from(pending) * 10_000 < u128::from(cap) * u128::from(*recovery_bps)
                    });
                result.verdict = if aged || high {
                    RuleVerdict::Fault
                } else if low && !aged && (pending == 0 || oldest_pending_ms.is_some()) {
                    RuleVerdict::Healthy
                } else {
                    RuleVerdict::Observe
                };
                result.trigger_hold_ms = if aged { 0 } else { *hold_ms };
                result.recovery_hold_ms = *hold_ms;
            }
            (
                RuleParameters::Cost {
                    observation_ms,
                    min_requests,
                },
                RuleObservation::Cost {
                    unresolved_requests,
                    oldest_unresolved_ms,
                    current_scan_complete,
                },
            ) => {
                if oldest_unresolved_ms.is_some_and(|t| t < 0 || t > now_ms)
                    || (unresolved_requests == 0 && oldest_unresolved_ms.is_some())
                {
                    return Err(OperationsError::InvalidParameters);
                }
                if !current_scan_complete {
                    return Ok(RuleEvaluation::unknown(ObservationState::Building));
                }
                result.verdict = if unresolved_requests == 0 {
                    RuleVerdict::Healthy
                } else if unresolved_requests >= u64::from(*min_requests)
                    && oldest_unresolved_ms.is_some_and(|t| now_ms - t >= *observation_ms)
                {
                    RuleVerdict::Fault
                } else {
                    RuleVerdict::Observe
                };
            }
            _ => return Err(OperationsError::InvalidParameters),
        }
        Ok(result)
    }
}
